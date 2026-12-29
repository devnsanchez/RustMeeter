//! Some processes keep an incomplete WinMM inventory even when the Korg is
//! already published by Windows. Resolve it by name through Windows.Devices.Midi
//! only when missing, never by borrowing a numeric port ID from another process.
use super::{Event, matches_port};
use std::{
    sync::mpsc::SyncSender,
    time::{Duration, Instant},
};
use windows::{
    Devices::{
        Enumeration::DeviceInformation,
        Midi::{
            IMidiMessage, IMidiOutPort, MidiControlChangeMessage, MidiInPort,
            MidiMessageReceivedEventArgs, MidiMessageType, MidiOutPort,
        },
    },
    Foundation::{AsyncStatus, EventRegistrationToken, IAsyncOperation, TypedEventHandler},
    Win32::{
        Foundation::ERROR_TIMEOUT,
        System::{
            Com::{CO_MTA_USAGE_COOKIE, CoDecrementMTAUsage, CoIncrementMTAUsage},
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
    },
    core::{HRESULT, HSTRING, Interface, Result, RuntimeType},
};

// windows-rs caches agile MIDI factories across calls. Keep the MTA alive
// between short inventory threads and across MIDI disconnects/reconnects.
pub(crate) struct Runtime(CO_MTA_USAGE_COOKIE);

impl Runtime {
    pub(crate) fn keep_alive() -> Result<Self> {
        // SAFETY: called during startup, with one matching decrement on exit.
        unsafe { CoIncrementMTAUsage() }.map(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: this guard uniquely owns the successful increment.
        let _ = unsafe { CoDecrementMTAUsage(self.0) };
    }
}

// The completion delegate can stall despite a completed Windows operation.
// Check the operation itself on the worker and keep disconnects bounded.
fn finish<T: RuntimeType + 'static>(op: IAsyncOperation<T>) -> Result<T> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while op.Status()? == AsyncStatus::Started {
        if Instant::now() >= deadline {
            let _ = op.Cancel();
            return Err(HRESULT::from_win32(ERROR_TIMEOUT.0).into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    op.GetResults()
}

pub(super) struct Apartment;

impl Apartment {
    pub(super) fn enter() -> Result<Self> {
        // SAFETY: enter on a dedicated thread, before creating any ports.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: paired with a successful RoInitialize on this thread.
        unsafe { RoUninitialize() }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Input,
    Output,
}

pub(super) fn korg(name: &str) -> bool {
    matches_port(name, "nanoKONTROL2")
}

pub(super) fn ports(direction: Direction) -> Result<Vec<(String, HSTRING)>> {
    let selector = match direction {
        Direction::Input => MidiInPort::GetDeviceSelector()?,
        Direction::Output => MidiOutPort::GetDeviceSelector()?,
    };
    let list = finish(DeviceInformation::FindAllAsyncAqsFilter(&selector)?)?;
    let mut ports = Vec::new();
    for i in 0..list.Size()? {
        let device = list.GetAt(i)?;
        let name = device.Name()?.to_string_lossy();
        if korg(&name) && device.IsEnabled()? {
            ports.push((name, device.Id()?));
        }
    }
    Ok(ports)
}

// The console can be in a single-threaded apartment. Keep WinRT waits on
// a separate MTA thread, with a bounded wait for this read-only inventory.
pub(super) fn supplement(inputs: &mut Vec<String>, outputs: &mut Vec<String>) {
    let need_input = !inputs.iter().any(|name| korg(name));
    let need_output = !outputs.iter().any(|name| korg(name));
    if !need_input && !need_output {
        return;
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let _ = std::thread::Builder::new()
        .name("Inventaire MIDI Windows".into())
        .spawn(move || {
            let Ok(_apartment) = Apartment::enter() else {
                return;
            };
            let names = |direction| {
                ports(direction)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>()
            };
            let _ = tx.send((
                need_input.then(|| names(Direction::Input)),
                need_output.then(|| names(Direction::Output)),
            ));
        });
    if let Ok((ins, outs)) = rx.recv_timeout(Duration::from_millis(500)) {
        inputs.extend(ins.into_iter().flatten());
        outputs.extend(outs.into_iter().flatten());
    }
}

fn cc(message: &IMidiMessage) -> Result<Option<[u8; 3]>> {
    if message.Type()? != MidiMessageType::ControlChange {
        return Ok(None);
    }
    let change: MidiControlChangeMessage = message.cast()?;
    Ok(Some([
        0xb0 | change.Channel()?,
        change.Controller()?,
        change.ControlValue()?,
    ]))
}

pub(super) struct Listener {
    port: MidiInPort,
    token: EventRegistrationToken,
}

impl Listener {
    pub(super) fn open(id: &HSTRING, tx: SyncSender<Event>, epoch: u64) -> Result<Self> {
        let port = finish(MidiInPort::FromIdAsync(id)?)?;
        let handler =
            TypedEventHandler::<MidiInPort, MidiMessageReceivedEventArgs>::new(move |_, args| {
                if let Some(args) = args
                    && let Ok(Some(bytes)) = args.Message().and_then(|message| cc(&message))
                {
                    let _ = tx.try_send(Event::Message(epoch, bytes));
                }
                Ok(())
            });
        match port.MessageReceived(&handler) {
            Ok(token) => Ok(Self { port, token }),
            Err(error) => {
                let _ = port.Close();
                Err(error)
            }
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.port.RemoveMessageReceived(self.token);
        let _ = self.port.Close();
    }
}

pub(super) struct Output(IMidiOutPort);

impl Output {
    pub(super) fn open(id: &HSTRING) -> Result<Self> {
        finish(MidiOutPort::FromIdAsync(id)?).map(Self)
    }

    pub(super) fn send(&self, bytes: &[u8; 3]) -> Result<()> {
        let message = MidiControlChangeMessage::CreateMidiControlChangeMessage(
            bytes[0] & 15,
            bytes[1],
            bytes[2],
        )?;
        self.0.SendMessage(&message)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Devices::Midi::MidiNoteOnMessage;

    #[test]
    fn windows_messages_preserve_controller_channel_and_release_without_opening_a_port() {
        let _apartment = Apartment::enter().unwrap();
        for (channel, number, value) in [(0, 2, 63), (15, 48, 127), (15, 48, 0)] {
            let change =
                MidiControlChangeMessage::CreateMidiControlChangeMessage(channel, number, value)
                    .unwrap();
            assert_eq!(
                cc(&change.cast().unwrap()).unwrap(),
                Some([176 + channel, number, value])
            );
        }
        let note = MidiNoteOnMessage::CreateMidiNoteOnMessage(0, 48, 127).unwrap();
        assert_eq!(cc(&note.cast().unwrap()).unwrap(), None);
    }
}
