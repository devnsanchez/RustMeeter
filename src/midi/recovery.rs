//! Own both MIDI handles on the MIDI thread. Neither enumeration nor a USB
//! reset waits for an egui repaint or holds the controls lock during I/O.
use super::{
    Decoder, Event, State, korg, matches_port,
    relay::{KORG, Relay},
    watch::Watch,
    winrt,
};
use midir::{
    MidiIO, MidiInput, MidiInputConnection, MidiInputPort, MidiOutput, MidiOutputConnection,
    MidiOutputPort,
};
use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, RecvTimeoutError, SyncSender},
};
use std::time::{Duration, Instant};
use windows::{
    Win32::Foundation::ERROR_TIMEOUT,
    core::{HRESULT, HSTRING},
};

const TICK: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(850);
const RETRY: Duration = Duration::from_secs(1);
const CHECK: Duration = Duration::from_secs(2);

trait Hardware {
    type Input: PartialEq;
    type Output: PartialEq;
    type Listener;
    type Sender;
    fn input(&self) -> Result<Self::Input, String>;
    fn output(&self) -> Result<Self::Output, String>;
    fn listen(&self, port: &Self::Input, epoch: u64) -> Result<Self::Listener, String>;
    fn alive(_listener: &Self::Listener) -> bool {
        true
    }
    fn isolated(_listener: &Self::Listener) -> bool {
        false
    }
    fn connect(
        &self,
        port: &Self::Output,
        listener: &mut Self::Listener,
    ) -> Result<Self::Sender, String>;
    fn send(listener: &mut Self::Listener, sender: &mut Self::Sender, bytes: &[u8; 3]) -> bool;
}

struct WinMidi {
    input: String,
    output: String,
    events: SyncSender<Event>,
    runtime: Option<winrt::Apartment>,
}

#[derive(PartialEq, Debug)]
enum Backend<M, R> {
    WinMm(M),
    WinRt(R),
}

enum LinkPort<M, R, I> {
    WinMm(M),
    WinRt(R),
    Isolated(I),
}

fn can_isolate(name: &str, error: HRESULT) -> bool {
    name.trim().eq_ignore_ascii_case(KORG) && error == HRESULT::from_win32(ERROR_TIMEOUT.0)
}

fn unique<T>(
    name: &str,
    ports: impl IntoIterator<Item = (String, T)>,
) -> Result<Option<T>, String> {
    let mut matches = ports
        .into_iter()
        .filter(|(actual, _)| matches_port(actual, name));
    let first = matches.next();
    if matches.next().is_some() {
        return Err(format!("Plusieurs ports portent le nom {name}."));
    }
    Ok(first.map(|(_, port)| port))
}

fn choose<T>(
    name: &str,
    ports: impl IntoIterator<Item = (String, T)>,
    fallback: impl FnOnce() -> Vec<(String, HSTRING)>,
    missing: impl FnOnce() -> String,
) -> Result<Backend<T, HSTRING>, String> {
    if let Some(port) = unique(name, ports)? {
        return Ok(Backend::WinMm(port));
    }
    if winrt::korg(name)
        && let Some(id) = unique(name, fallback())?
    {
        return Ok(Backend::WinRt(id));
    }
    Err(missing())
}

impl WinMidi {
    fn port<T: MidiIO>(
        &self,
        api: &T,
        name: &str,
        direction: winrt::Direction,
        missing: impl FnOnce() -> String,
    ) -> Result<Backend<T::Port, HSTRING>, String> {
        let ports = api
            .ports()
            .into_iter()
            .filter_map(|p| api.port_name(&p).ok().map(|n| (n, p)));
        choose(
            name,
            ports,
            || {
                self.runtime
                    .as_ref()
                    .and_then(|_| winrt::ports(direction).ok())
                    .unwrap_or_default()
            },
            missing,
        )
    }
}

impl Hardware for WinMidi {
    type Input = Backend<MidiInputPort, HSTRING>;
    type Output = Backend<MidiOutputPort, HSTRING>;
    type Listener = LinkPort<MidiInputConnection<()>, winrt::Listener, Relay>;
    type Sender = LinkPort<MidiOutputConnection, winrt::Output, ()>;

    fn input(&self) -> Result<Self::Input, String> {
        self.port(
            &MidiInput::new("RustMeeter").map_err(|e| e.to_string())?,
            &self.input,
            winrt::Direction::Input,
            || korg::missing_input(&self.input),
        )
    }

    fn output(&self) -> Result<Self::Output, String> {
        self.port(
            &MidiOutput::new("RustMeeter").map_err(|e| e.to_string())?,
            &self.output,
            winrt::Direction::Output,
            || format!("Sortie {} introuvable.", self.output),
        )
    }

    fn listen(&self, port: &Self::Input, epoch: u64) -> Result<Self::Listener, String> {
        let tx = self.events.clone();
        let port = match port {
            Backend::WinMm(port) => port,
            Backend::WinRt(id) => {
                return match winrt::Listener::open(id, tx, epoch) {
                    Ok(listener) => Ok(LinkPort::WinRt(listener)),
                    Err(e) if can_isolate(&self.input, e.code()) => Relay::open(
                        self.events.clone(),
                        epoch,
                    )
                    .map(LinkPort::Isolated)
                    .map_err(|_| {
                        "Délai MIDI dépassé. Le Korg ne répond pas non plus en accès séparé.".into()
                    }),
                    Err(e) => Err(format!("Entrée {} indisponible · {e}", self.input)),
                };
            }
        };
        MidiInput::new("RustMeeter")
            .map_err(|e| e.to_string())?
            .connect(
                port,
                "RustMeeter",
                move |_, data, _| {
                    if let &[s @ 176..=191, k, v] = data {
                        let _ = tx.try_send(Event::Message(epoch, [s, k, v]));
                    }
                },
                (),
            )
            .map(LinkPort::WinMm)
            .map_err(|_| format!("Port {} occupé ou indisponible.", self.input))
    }

    fn alive(listener: &Self::Listener) -> bool {
        !matches!(listener, LinkPort::Isolated(relay) if !relay.alive())
    }

    fn isolated(listener: &Self::Listener) -> bool {
        matches!(listener, LinkPort::Isolated(_))
    }

    fn connect(
        &self,
        port: &Self::Output,
        listener: &mut Self::Listener,
    ) -> Result<Self::Sender, String> {
        if self.output.trim().eq_ignore_ascii_case(KORG)
            && let LinkPort::Isolated(relay) = listener
        {
            return relay
                .connect_output()
                .map(|()| LinkPort::Isolated(()))
                .map_err(|_| "Port de sortie du Korg indisponible.".into());
        }
        match port {
            Backend::WinMm(port) => MidiOutput::new("RustMeeter")
                .map_err(|e| e.to_string())?
                .connect(port, "RustMeeter")
                .map(LinkPort::WinMm)
                .map_err(|e| e.to_string()),
            Backend::WinRt(id) => winrt::Output::open(id)
                .map(LinkPort::WinRt)
                .map_err(|e| e.to_string()),
        }
    }

    fn send(listener: &mut Self::Listener, sender: &mut Self::Sender, bytes: &[u8; 3]) -> bool {
        match sender {
            LinkPort::WinMm(out) => out.send(bytes).is_ok(),
            LinkPort::WinRt(out) => out.send(bytes).is_ok(),
            LinkPort::Isolated(()) => match listener {
                LinkPort::Isolated(relay) => relay.send(*bytes),
                _ => false,
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Led {
    bytes: [u8; 3],
    off: u8,
}

fn send_led_changes(sent: &[Led], current: &[Led], mut send: impl FnMut(&[u8; 3]) -> bool) -> bool {
    // Fader movement usually leaves all LEDs untouched.
    if sent == current {
        return true;
    }
    // A reordering must not send an off message to a still assigned button.
    for (i, old) in sent.iter().enumerate() {
        let [status, cc, value] = old.bytes;
        if value == old.off
            || current
                .get(i)
                .is_some_and(|led| led.bytes[..2] == [status, cc])
        {
            continue;
        }
        if !current.iter().any(|led| led.bytes[..2] == [status, cc])
            && !send(&[status, cc, old.off])
        {
            return false;
        }
    }
    current
        .iter()
        .enumerate()
        .all(|(i, led)| sent.get(i).is_some_and(|old| old.bytes == led.bytes) || send(&led.bytes))
}

struct Session<H: Hardware> {
    input: Option<(H::Input, H::Listener)>,
    output: Option<(H::Output, H::Sender)>,
    // Drop the ports before the WinRT apartment owned by the backend.
    hardware: H,
    shared: Arc<Mutex<State>>,
    feedback: bool,
    decoder: Decoder,
    sent: Vec<Led>,
    pending: Vec<Led>,
    usb_generation: u64,
    epoch: u64,
    next: Instant,
}

impl<H: Hardware> Session<H> {
    fn new(hardware: H, shared: Arc<Mutex<State>>, feedback: bool, now: Instant) -> Self {
        Self {
            hardware,
            shared,
            feedback,
            input: None,
            output: None,
            sent: Vec::new(),
            pending: Vec::new(),
            decoder: Decoder::default(),
            usb_generation: 0,
            epoch: 0,
            next: now,
        }
    }

    fn reset(&mut self, warning: String) {
        // Old callbacks may still have queued CC events. A button can also
        // have been held across a power loss without a corresponding release.
        self.epoch = self.epoch.wrapping_add(1);
        self.decoder = Decoder::default();
        self.sent.clear();
        {
            let mut state = self.shared.lock().unwrap();
            state.connected = false;
            state.isolated = false;
            state.last.clear();
            state.warning = warning;
            state.led_count = 0;
        }
        self.input = None;
        self.output = None;
    }

    fn replug(&mut self, now: Instant) {
        self.reset("Reconnexion automatique du contrôleur USB…".into());
        self.next = now + SETTLE;
    }

    fn tick(&mut self, now: Instant, generation: u64) {
        if self.usb_generation != generation {
            self.usb_generation = generation;
            self.replug(now);
        }
        if now < self.next {
            return;
        }
        self.next = now + RETRY;
        let pin = match self.hardware.input() {
            Ok(p) => p,
            Err(e) => {
                self.reset(format!("Reconnexion automatique · {e}"));
                return;
            }
        };
        if self
            .input
            .as_ref()
            .is_some_and(|(old, listener)| old != &pin || !H::alive(listener))
        {
            self.reset(String::new());
        }
        if self.input.is_none() {
            match self.hardware.listen(&pin, self.epoch) {
                Ok(listener) => {
                    let isolated = H::isolated(&listener);
                    self.input = Some((pin, listener));
                    let mut state = self.shared.lock().unwrap();
                    state.connected = true;
                    state.isolated = isolated;
                    state.connections = state.connections.saturating_add(1);
                    state.warning.clear();
                }
                Err(e) => {
                    self.reset(format!("Reconnexion automatique · {e}"));
                    // A timed-out open may already have consumed RETRY. Leave
                    // Windows time to release the cancelled port before retrying.
                    self.next = now.max(Instant::now()) + RETRY;
                    return;
                }
            }
        }
        if self.feedback {
            if let Err(e) = self.ensure_output() {
                self.led_error(format!("Retour LED en attente · {e}"));
                return;
            }
            if !self.sync_leds() {
                return;
            }
        }
        self.next = now + CHECK;
    }

    fn ensure_output(&mut self) -> Result<(), String> {
        let pout = self.hardware.output()?;
        if self.output.as_ref().is_some_and(|(old, _)| old == &pout) {
            return Ok(());
        }
        self.output = None;
        self.sent.clear();
        let (_, listener) = self.input.as_mut().ok_or("Entrée MIDI absente")?;
        let connection = self.hardware.connect(&pout, listener)?;
        self.output = Some((pout, connection));
        Ok(())
    }

    fn led_error(&mut self, warning: String) {
        self.output = None;
        self.sent.clear();
        let mut state = self.shared.lock().unwrap();
        state.warning = warning;
        state.led_count = 0;
    }

    fn sync_leds(&mut self) -> bool {
        let Some((_, sender)) = self.output.as_mut() else {
            return false;
        };
        let Some((_, listener)) = self.input.as_mut() else {
            return false;
        };
        self.pending.clear();
        {
            let state = self.shared.lock().unwrap();
            let p = &state.profile;
            self.pending.extend(p.bindings.iter().filter_map(|b| {
                Some(Led {
                    bytes: b.led(p)?,
                    off: b.off,
                })
            }));
        }
        if !send_led_changes(&self.sent, &self.pending, |bytes| {
            H::send(listener, sender, bytes)
        }) {
            self.led_error("Reconnexion automatique des voyants…".into());
            return false;
        }
        std::mem::swap(&mut self.sent, &mut self.pending);
        let mut state = self.shared.lock().unwrap();
        state.warning.clear();
        state.led_count = self.sent.len();
        true
    }

    fn message(&mut self, epoch: u64, msg: [u8; 3]) {
        if self.input.is_some() && self.epoch == epoch {
            let applied = self.shared.lock().unwrap().receive(&mut self.decoder, msg);
            // Faders and voice amounts never change a button LED. Keep the
            // explicit refresh for UI edits, binding changes and reconnects.
            if applied.is_some_and(|action| !action.continuous()) {
                self.sync_leds();
            }
        }
    }
}

pub(super) fn listen(
    shared: Arc<Mutex<State>>,
    events: SyncSender<Event>,
    rx: Receiver<Event>,
    feedback: bool,
) {
    let runtime = winrt::Apartment::enter().ok();
    let hardware = {
        let state = shared.lock().unwrap();
        WinMidi {
            input: state.profile.midi_in.clone(),
            output: state.profile.midi_out.clone(),
            events,
            runtime,
        }
    };
    let feedback = feedback && !hardware.output.trim().is_empty();
    let watch = hardware
        .input
        .trim()
        .eq_ignore_ascii_case("nanoKONTROL2")
        .then(Watch::new)
        .flatten();
    let mut session = Session::new(hardware, shared, feedback, Instant::now());
    session.tick(Instant::now(), watch.as_ref().map_or(0, Watch::generation));
    loop {
        let event = rx.recv_timeout(TICK);
        if matches!(event, Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected)) {
            break;
        }
        // Check the USB generation before acting on queued callbacks.
        session.tick(Instant::now(), watch.as_ref().map_or(0, Watch::generation));
        match event {
            Ok(Event::Reconnect) => session.replug(Instant::now()),
            Ok(Event::Resume) => {
                session.shared.lock().unwrap().resume(&mut session.decoder);
                session.sync_leds();
            }
            Ok(Event::Refresh) => {
                session.sync_leds();
            }
            Ok(Event::Message(epoch, bytes)) => session.message(epoch, bytes),
            _ => {}
        }
    }
}

#[test]
fn remapped_leds_use_the_previous_off_value_and_respect_the_channel() {
    let active = Led {
        bytes: [176, 48, 127],
        off: 6,
    };
    let moved = Led {
        bytes: [177, 48, 127],
        off: 0,
    };
    let inactive = Led {
        bytes: [176, 49, 0],
        off: 0,
    };
    let mut messages = Vec::new();
    assert!(send_led_changes(&[active, inactive], &[moved], |bytes| {
        messages.push(*bytes);
        true
    }));
    assert_eq!(messages, [[176, 48, 6], [177, 48, 127]]);
    assert!(send_led_changes(&[moved], &[moved], |_| panic!(
        "unchanged"
    )));
    assert!(!send_led_changes(&[moved], &[], |bytes| {
        assert_eq!(*bytes, [177, 48, 0]);
        false
    }));
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
