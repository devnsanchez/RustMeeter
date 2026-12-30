//! Windows may keep a stale MIDI inventory for the lifetime of the mixer.
//! Only the nanoKONTROL2 is eligible for this second, independent WinMM client.
//! The parent keeps the decoder, audio controls and profile. Private inherited
//! pipes carry three-byte CC frames and acknowledgements, never device indexes.
use super::{Event, matches_port};
use midir::{MidiIO, MidiInput, MidiOutput};
use std::io::{self, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub(crate) const RELAY_ARG: &str = "--korg-midi-relay";
pub(super) const KORG: &str = "nanoKONTROL2";
const START: [u8; 3] = [1, 0, 1];
const OUTPUT: [u8; 3] = [2, 0, 0];
const OK: [u8; 3] = [3, 0, 0];
const FAILED: [u8; 3] = [4, 0, 0];

fn control(bytes: &[u8]) -> bool {
    matches!(bytes, [176..=191, 0..=127, 0..=127])
}

fn port<M: MidiIO>(api: &M) -> Option<M::Port> {
    let mut found = api
        .ports()
        .into_iter()
        .filter(|p| api.port_name(p).is_ok_and(|name| matches_port(&name, KORG)));
    let unique = found.next()?;
    found.next().is_none().then_some(unique)
}

fn reply(frame: [u8; 3]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(&frame)?;
    out.flush()
}

// A process started without the handshake cannot open a port. EOF on the
// command pipe ends the relay even if the parent exited unexpectedly.
pub(crate) fn serve() -> io::Result<()> {
    let mut commands = io::stdin().lock();
    let mut frame = [0; 3];
    commands.read_exact(&mut frame)?;
    if frame != START {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let input = MidiInput::new("RustMeeter").map_err(io::Error::other)?;
    let pin = port(&input).ok_or(io::ErrorKind::NotFound)?;
    let (tx, rx) = sync_channel::<[u8; 3]>(1024);
    let _input = input
        .connect(
            &pin,
            "RustMeeter",
            move |_, data, _| {
                if let &[s @ 176..=191, k @ 0..=127, v @ 0..=127] = data {
                    let _ = tx.try_send([s, k, v]);
                }
            },
            (),
        )
        .map_err(|_| io::ErrorKind::NotConnected)?;
    reply(OK)?;
    thread::Builder::new()
        .name("MIDI CC".into())
        .spawn(move || {
            while let Ok(cc) = rx.recv() {
                if reply(cc).is_err() {
                    break;
                }
            }
        })?;

    let mut output = None;
    while commands.read_exact(&mut frame).is_ok() {
        let success = if frame == OUTPUT {
            output = None;
            if let Ok(api) = MidiOutput::new("RustMeeter")
                && let Some(pout) = port(&api)
            {
                output = api.connect(&pout, "RustMeeter").ok();
            }
            output.is_some()
        } else if control(&frame) {
            output.as_mut().is_some_and(|o| o.send(&frame).is_ok())
        } else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        reply(if success { OK } else { FAILED })?;
    }
    Ok(())
}

fn read_events(
    mut source: impl Read,
    events: SyncSender<Event>,
    epoch: u64,
    ack: SyncSender<bool>,
) {
    let mut frame = [0; 3];
    while source.read_exact(&mut frame).is_ok() {
        if control(&frame) {
            let _ = events.try_send(Event::Message(epoch, frame));
        } else if !matches!(frame, OK | FAILED) || ack.try_send(frame == OK).is_err() {
            break;
        }
    }
}

pub(super) struct Relay {
    child: Child,
    commands: Option<ChildStdin>,
    replies: Receiver<bool>,
    reader: Option<thread::JoinHandle<()>>,
}

impl Relay {
    pub(super) fn open(events: SyncSender<Event>, epoch: u64) -> io::Result<Self> {
        Self::start(std::env::current_exe()?, events, epoch)
    }

    fn start(exe: std::path::PathBuf, events: SyncSender<Event>, epoch: u64) -> io::Result<Self> {
        let mut child = Command::new(exe)
            .arg(RELAY_ARG)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (ack, replies) = sync_channel(1);
        let mut relay = Self {
            commands: child.stdin.take(),
            child,
            replies,
            reader: None,
        };
        let source = relay.child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        relay.reader = Some(
            thread::Builder::new()
                .name("MIDI relais".into())
                .spawn(move || read_events(source, events, epoch, ack))?,
        );
        relay.request(START, Duration::from_secs(2))?;
        Ok(relay)
    }

    pub(super) fn alive(&self) -> bool {
        self.commands.is_some() && self.reader.as_ref().is_some_and(|r| !r.is_finished())
    }

    fn request(&mut self, frame: [u8; 3], timeout: Duration) -> io::Result<()> {
        let pipe = self.commands.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        if let Err(e) = pipe.write_all(&frame) {
            self.commands = None;
            return Err(e);
        }
        match self.replies.recv_timeout(timeout) {
            Ok(true) => Ok(()),
            Ok(false) => Err(io::ErrorKind::NotConnected.into()),
            Err(_) => {
                // A late response cannot be credited to a later LED update.
                self.commands = None;
                Err(io::ErrorKind::TimedOut.into())
            }
        }
    }

    pub(super) fn connect_output(&mut self) -> io::Result<()> {
        self.request(OUTPUT, Duration::from_millis(750))
    }

    pub(super) fn send(&mut self, frame: [u8; 3]) -> bool {
        control(&frame) && self.request(frame, Duration::from_millis(250)).is_ok()
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.commands = None;
        let deadline = Instant::now() + Duration::from_millis(300);
        while let Ok(None) = self.child.try_wait() {
            if Instant::now() >= deadline {
                // Only our own headless port process can be stopped here.
                let _ = self.child.kill();
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_valid_cc_frames_keep_the_epoch_and_replies_are_separate() {
        let (tx, rx) = sync_channel(4);
        let (ack, replies) = sync_channel(2);
        let data = [
            OK,
            [176, 48, 127],
            [191, 48, 0],
            FAILED,
            [176, 128, 0],
            [176, 1, 1],
        ]
        .concat();
        read_events(&data[..], tx, 27, ack);
        assert!(matches!(rx.recv(), Ok(Event::Message(27, [176, 48, 127]))));
        assert!(matches!(rx.recv(), Ok(Event::Message(27, [191, 48, 0]))));
        assert!(rx.try_recv().is_err());
        assert_eq!(replies.into_iter().collect::<Vec<_>>(), [true, false]);
    }
}
