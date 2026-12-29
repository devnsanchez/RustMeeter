//! Own both MIDI handles on the MIDI thread. Neither enumeration nor a USB
//! reset waits for an egui repaint or holds the controls lock during I/O.
use super::{Decoder, Event, State, korg, matches_port, watch::Watch, winrt};
use midir::{
    MidiIO, MidiInput, MidiInputConnection, MidiInputPort, MidiOutput, MidiOutputConnection,
    MidiOutputPort,
};
use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, RecvTimeoutError, SyncSender},
};
use std::time::{Duration, Instant};
use windows::core::HSTRING;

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
    fn connect(&self, port: &Self::Output) -> Result<Self::Sender, String>;
    fn send(sender: &mut Self::Sender, bytes: &[u8; 3]) -> bool;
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
    type Listener = Backend<MidiInputConnection<()>, winrt::Listener>;
    type Sender = Backend<MidiOutputConnection, winrt::Output>;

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
                return winrt::Listener::open(id, tx, epoch)
                    .map(Backend::WinRt)
                    .map_err(|e| format!("Entrée {} indisponible · {e}", self.input));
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
            .map(Backend::WinMm)
            .map_err(|_| format!("Port {} occupé ou indisponible.", self.input))
    }

    fn connect(&self, port: &Self::Output) -> Result<Self::Sender, String> {
        match port {
            Backend::WinMm(port) => MidiOutput::new("RustMeeter")
                .map_err(|e| e.to_string())?
                .connect(port, "RustMeeter")
                .map(Backend::WinMm)
                .map_err(|e| e.to_string()),
            Backend::WinRt(id) => winrt::Output::open(id)
                .map(Backend::WinRt)
                .map_err(|e| e.to_string()),
        }
    }

    fn send(sender: &mut Self::Sender, bytes: &[u8; 3]) -> bool {
        match sender {
            Backend::WinMm(out) => out.send(bytes).is_ok(),
            Backend::WinRt(out) => out.send(bytes).is_ok(),
        }
    }
}

struct Session<H: Hardware> {
    input: Option<(H::Input, H::Listener)>,
    output: Option<(H::Output, H::Sender)>,
    // Drop the ports before the WinRT apartment owned by the backend.
    hardware: H,
    shared: Arc<Mutex<State>>,
    feedback: bool,
    decoder: Decoder,
    sent: Vec<[u8; 3]>,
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
        if self.input.as_ref().is_some_and(|(old, _)| old != &pin) {
            self.reset(String::new());
        }
        if self.input.is_none() {
            match self.hardware.listen(&pin, self.epoch) {
                Ok(listener) => {
                    self.input = Some((pin, listener));
                    let mut state = self.shared.lock().unwrap();
                    state.connected = true;
                    state.connections = state.connections.saturating_add(1);
                    state.warning.clear();
                }
                Err(e) => {
                    self.reset(format!("Reconnexion automatique · {e}"));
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
        let connection = self.hardware.connect(&pout)?;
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
        let current: Vec<_> = {
            let state = self.shared.lock().unwrap();
            let p = &state.profile;
            p.bindings.iter().filter_map(|b| b.led(p)).collect()
        };
        for (i, bytes) in current.iter().enumerate() {
            if self.sent.get(i) != Some(bytes) && !H::send(sender, bytes) {
                self.led_error("Reconnexion automatique des voyants…".into());
                return false;
            }
        }
        self.sent = current;
        let mut state = self.shared.lock().unwrap();
        state.warning.clear();
        state.led_count = self.sent.len();
        true
    }

    fn message(&mut self, epoch: u64, msg: [u8; 3]) {
        if self.input.is_some() && self.epoch == epoch {
            let applied = self.shared.lock().unwrap().receive(&mut self.decoder, msg);
            if applied {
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
            Ok(Event::Refresh) => {
                session.sync_leds();
            }
            Ok(Event::Message(epoch, bytes)) => session.message(epoch, bytes),
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
