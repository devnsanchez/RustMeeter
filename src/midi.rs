use crate::audio::{Controls, Publisher};
use crate::dsp::VOICE_NAMES;
use crate::profile::{BUS, Profile};
use midir::{MidiInput, MidiOutput};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc, Mutex,
    mpsc::{SyncSender, sync_channel},
};

#[path = "midi/korg.rs"]
mod korg;
#[path = "midi/learn.rs"]
pub(crate) mod learn;
#[path = "midi/recovery.rs"]
mod recovery;
#[path = "midi/relay.rs"]
pub(crate) mod relay;
#[path = "midi/watch.rs"]
mod watch;
#[path = "midi/winrt.rs"]
mod winrt;

pub(crate) fn keep_runtime() -> Option<impl Drop> {
    winrt::Runtime::keep_alive().ok()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Binding {
    pub id: String,
    pub status: u8,
    pub cc: u8,
    pub feedback: bool,
    pub on: u8,
    pub off: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Gain(usize),
    Master(usize),
    Mute(usize),
    Solo(usize),
    BusMute(usize),
    BusMono(usize),
    Route(usize, usize),
    Voice(usize),
    VoicePower(bool),
}

impl Action {
    pub fn id(self) -> String {
        let input = |kind: &str, i: usize| {
            if i < 5 {
                format!("In{kind}{}", i + 1)
            } else {
                format!("VIn{kind}{}", i - 4)
            }
        };
        match self {
            Self::Gain(i) => input("GainFader", i),
            Self::Mute(i) => input("Mute", i),
            Self::Solo(i) => input("Solo", i),
            Self::Master(i) => format!("OutGainFader{}", i + 1),
            Self::BusMute(i) => format!("OutMute{}", i + 1),
            Self::BusMono(i) => format!("OutMono{}", i + 1),
            Self::Route(i, bus) => format!("Strip{}{}", i + 1, BUS[bus]),
            Self::Voice(i) => format!("Voice{}", i + 1),
            Self::VoicePower(true) => "VoicePlay".into(),
            Self::VoicePower(false) => "VoiceStop".into(),
        }
    }

    pub fn description(self, p: &Profile) -> String {
        match self {
            Self::Gain(i) => format!("{} · Volume", p.labels[i]),
            Self::Mute(i) => format!("{} · Mute", p.labels[i]),
            Self::Solo(i) => format!("{} · Solo", p.labels[i]),
            Self::Master(i) => format!("Sortie {} · Volume", BUS[i]),
            Self::BusMute(i) => format!("Sortie {} · Mute", BUS[i]),
            Self::BusMono(i) => format!("Sortie {} · Mono", BUS[i]),
            Self::Route(i, bus) => format!("{} vers {}", p.labels[i], BUS[bus]),
            Self::Voice(i) => format!("Voix · {}", VOICE_NAMES[i]),
            Self::VoicePower(true) => "Play · Activer les effets".into(),
            Self::VoicePower(false) => "Stop · Voix normale".into(),
        }
    }

    pub fn continuous(self) -> bool {
        matches!(self, Self::Gain(_) | Self::Master(_) | Self::Voice(_))
    }
}

// Only enqueue the notification here. Windowing and application discovery
// must never run on the MIDI worker or depend on a mixer repaint.
pub type OnVolume = Box<dyn Fn(&Profile, Action) + Send>;
pub type OnRoute = Box<dyn Fn(&Profile, usize, usize) + Send>;

fn index(name: &str, count: usize) -> Option<usize> {
    name.parse::<usize>()
        .ok()?
        .checked_sub(1)
        .filter(|i| *i < count)
}

impl Binding {
    pub fn action(&self) -> Option<Action> {
        let id = self.id.as_str();
        if let Some(control) = id.strip_prefix("Voice") {
            return Some(match control {
                "Play" => Action::VoicePower(true),
                "Stop" => Action::VoicePower(false),
                n => Action::Voice(index(n, VOICE_NAMES.len())?),
            });
        }
        if let Some(n) = id.strip_prefix("InGainFader") {
            return Some(Action::Gain(index(n, 5)?));
        }
        if let Some(n) = id.strip_prefix("VInGainFader") {
            return Some(Action::Gain(index(n, 3)? + 5));
        }
        if let Some(n) = id.strip_prefix("OutGainFader") {
            return Some(Action::Master(index(n, BUS.len())?));
        }
        if let Some(n) = id.strip_prefix("OutMute") {
            return Some(Action::BusMute(index(n, BUS.len())?));
        }
        if let Some(n) = id.strip_prefix("OutMono") {
            return Some(Action::BusMono(index(n, BUS.len())?));
        }
        if let Some(n) = id.strip_prefix("InMute") {
            return Some(Action::Mute(index(n, 5)?));
        }
        if let Some(n) = id.strip_prefix("VInMute") {
            return Some(Action::Mute(index(n, 3)? + 5));
        }
        if let Some(n) = id.strip_prefix("InSolo") {
            return Some(Action::Solo(index(n, 5)?));
        }
        if let Some(n) = id.strip_prefix("VInSolo") {
            return Some(Action::Solo(index(n, 3)? + 5));
        }
        let (strip, bus) = id.strip_prefix("Strip")?.split_at_checked(1)?;
        Some(Action::Route(
            index(strip, 8)?,
            BUS.iter().position(|v| *v == bus)?,
        ))
    }

    pub fn description(&self, p: &Profile) -> String {
        self.action()
            .map_or_else(|| self.id.clone(), |action| action.description(p))
    }

    pub fn led(&self, p: &Profile) -> Option<[u8; 3]> {
        if !self.feedback {
            return None;
        }
        let active = match self.action()? {
            Action::Mute(i) => p.channels[i].mute,
            Action::Solo(i) => p.channels[i].solo,
            Action::BusMute(i) => p.buses[i].mute,
            Action::BusMono(i) => p.buses[i].mono,
            Action::Route(i, b) => p.channels[i].routes[b],
            Action::VoicePower(on) => p.voice.enabled == on,
            _ => return None,
        };
        Some([
            self.status,
            self.cc,
            if active { self.on } else { self.off },
        ])
    }
}

// Calibrated separately from the controller bindings. The original XML
// contains the learned CC number but does not store a gain response table.
pub fn gain(value: u8, limit: bool) -> f32 {
    let max = if limit { 0.0 } else { 12.0 };
    ((-60.0 + f32::from(value) * (max + 60.0) / 127.0) * 10.0).round() / 10.0
}

#[derive(Default)]
pub struct Decoder {
    held: std::collections::HashSet<(u8, u8)>,
    pub toggle_hardware: bool,
    pub limit: bool,
}

impl Decoder {
    pub fn apply(&mut self, p: &mut Profile, msg: [u8; 3]) -> Option<usize> {
        self.apply_with_action(p, msg).map(|(index, _)| index)
    }

    fn apply_with_action(
        &mut self,
        p: &mut Profile,
        [s, k, v]: [u8; 3],
    ) -> Option<(usize, Action)> {
        if s >> 4 != 11 || k > 127 || v > 127 {
            return None;
        }
        let at = p.bindings.iter().position(|b| b.status == s && b.cc == k)?;
        let action = p.bindings[at].action()?;
        match action {
            Action::Gain(i) => p.channels[i].gain = gain(v, self.limit),
            Action::Master(i) => p.buses[i].gain = gain(v, self.limit),
            Action::Voice(i) => p.voice.set(i, v),
            Action::VoicePower(on) => {
                // In hardware Toggle mode each edge is a new press. In
                // Momentary mode a release must never undo the other key.
                if !self.toggle_hardware {
                    if v == 0 {
                        self.held.remove(&(s, k));
                        return None;
                    }
                    if !self.held.insert((s, k)) {
                        return None;
                    }
                }
                p.voice.enabled = on;
            }
            _ => {
                let field = match action {
                    Action::Mute(i) => &mut p.channels[i].mute,
                    Action::Solo(i) => &mut p.channels[i].solo,
                    Action::BusMute(i) => &mut p.buses[i].mute,
                    Action::BusMono(i) => &mut p.buses[i].mono,
                    Action::Route(i, b) => &mut p.channels[i].routes[b],
                    _ => unreachable!(),
                };
                if self.toggle_hardware {
                    *field = v >= 64
                } else if v == 0 {
                    self.held.remove(&(s, k));
                    return None;
                } else if self.held.insert((s, k)) {
                    *field = !*field
                } else {
                    return None;
                }
            }
        }
        Some((at, action))
    }
}

pub struct Link {
    shared: Arc<Mutex<State>>,
    events: SyncSender<Event>,
    worker: Option<std::thread::JoinHandle<()>>,
    before: Controls,
    pub last: String,
    pub warning: String,
    pub connected: bool,
    pub isolated: bool,
    pub connections: u32,
    pub led_count: usize,
}

enum Event {
    Message(u64, [u8; 3]),
    Refresh,
    Resume,
    Reconnect,
    Stop,
}

struct State {
    profile: Profile,
    capture: Option<learn::Capture>,
    publisher: Option<Publisher>,
    on_volume: Option<OnVolume>,
    on_route: Option<OnRoute>,
    last: String,
    warning: String,
    connected: bool,
    isolated: bool,
    connections: u32,
    led_count: usize,
}

impl State {
    fn new(profile: Profile) -> Self {
        Self {
            profile,
            capture: None,
            publisher: None,
            on_volume: None,
            on_route: None,
            last: String::new(),
            warning: String::new(),
            connected: false,
            isolated: false,
            connections: 0,
            led_count: 0,
        }
    }

    fn receive(&mut self, decoder: &mut Decoder, msg: [u8; 3]) -> Option<Action> {
        if let Some(capture) = &mut self.capture {
            capture.receive(msg, self.profile.toggle_hardware);
            return None;
        }
        decoder.limit = self.profile.limit_midi;
        decoder.toggle_hardware = self.profile.toggle_hardware;
        // A latching controller can repeat an explicit on/off value. The
        // decoder still handles it normally, but only notify on a transition.
        let previous = decoder
            .toggle_hardware
            .then(|| self.profile.channels.each_ref().map(|c| c.routes));
        let (_, action) = decoder.apply_with_action(&mut self.profile, msg)?;
        use std::fmt::Write;
        self.last.clear();
        let _ = write!(
            self.last,
            "CC {:02}   {}   ·   {}",
            msg[1],
            action.description(&self.profile),
            msg[2]
        );
        self.publish();
        if self.profile.show_midi_volume
            && let Some(notify) = &self.on_volume
            && !matches!(action, Action::Route(..))
        {
            notify(&self.profile, action);
        }
        if self.profile.show_midi_routes
            && let Some(notify) = &self.on_route
            && let Action::Route(strip, bus) = action
            && previous
                .is_none_or(|old| old[strip][bus] != self.profile.channels[strip].routes[bus])
        {
            notify(&self.profile, strip, bus);
        }
        Some(action)
    }

    fn publish(&self) {
        if let Some(tx) = &self.publisher {
            tx.write((
                self.profile.channels,
                self.profile.buses,
                self.profile.voice,
            ))
        }
    }

    // Merge only actual edits. A MIDI event received during rendering must
    // not be undone by stale controls from the UI on the following frame.
    fn merge(&mut self, p: &Profile, before: &Controls) {
        let current = &mut self.profile;
        if before.2.enabled != p.voice.enabled {
            current.voice.enabled = p.voice.enabled;
        }
        for (i, &v) in p.voice.amounts.iter().enumerate() {
            if before.2.amounts[i] != v {
                current.voice.set(i, v);
            }
        }
        for i in 0..8 {
            let old = before.0[i];
            let new = p.channels[i];
            let ch = &mut current.channels[i];
            if old.gain != new.gain {
                ch.gain = new.gain;
            }
            if old.mute != new.mute {
                ch.mute = new.mute;
            }
            for j in 0..8 {
                if old.routes[j] != new.routes[j] {
                    ch.routes[j] = new.routes[j];
                }
            }
            if old.solo != new.solo {
                ch.solo = new.solo;
            }
            ch.mono = new.mono;
            ch.comp = new.comp;
            ch.pan = new.pan;
            ch.gate = new.gate;
            let bus = &mut current.buses[i];
            if before.1[i].gain != p.buses[i].gain {
                bus.gain = p.buses[i].gain;
            }
            if before.1[i].mute != p.buses[i].mute {
                bus.mute = p.buses[i].mute;
            }
            if before.1[i].mono != p.buses[i].mono {
                bus.mono = p.buses[i].mono;
            }
        }
        self.publish()
    }

    fn sync_display(&mut self, p: &Profile) {
        self.profile.show_midi_volume = p.show_midi_volume;
        self.profile.show_midi_routes = p.show_midi_routes;
        if self.profile.labels != p.labels {
            self.profile.labels.clone_from(&p.labels);
        }
        if self.profile.inputs != p.inputs {
            self.profile.inputs.clone_from(&p.inputs);
        }
        if self.profile.outputs != p.outputs {
            self.profile.outputs.clone_from(&p.outputs);
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.events.send(Event::Stop);
        if let Some(thread) = self.worker.take() {
            let _ = thread.join();
        }
    }
}

// Windows can number another USB instance. Only accept this exact model
// with a numeric prefix/suffix, never a partial match to another controller.
pub fn matches_port(actual: &str, name: &str) -> bool {
    let (actual, name) = (actual.trim(), name.trim());
    if actual.eq_ignore_ascii_case(name) {
        return true;
    }
    let numbered = |n: &str, model: &str| {
        n.parse::<u16>().is_ok_and(|i| i > 0) && model.trim().eq_ignore_ascii_case(name)
    };
    name.eq_ignore_ascii_case("nanoKONTROL2")
        && (actual
            .split_once('-')
            .is_some_and(|(n, model)| numbered(n, model))
            || actual
                .rsplit_once(' ')
                .is_some_and(|(model, n)| numbered(n, model)))
}

pub fn input_warning(inputs: &[String], name: &str) -> Option<String> {
    if name.trim().is_empty() || inputs.iter().any(|port| matches_port(port, name)) {
        return None;
    }
    Some(korg::missing_input(name))
}

pub fn ports() -> Result<(Vec<String>, Vec<String>), String> {
    let input = MidiInput::new("RustMeeter").map_err(|e| e.to_string())?;
    let out = MidiOutput::new("RustMeeter").map_err(|e| e.to_string())?;
    let mut inputs = input
        .ports()
        .iter()
        .filter_map(|p| input.port_name(p).ok())
        .collect();
    let mut outputs = out
        .ports()
        .iter()
        .filter_map(|p| out.port_name(p).ok())
        .collect();
    winrt::supplement(&mut inputs, &mut outputs);
    Ok((inputs, outputs))
}

// Probe the alternative inventory independently in --verify, even on a
// machine where WinMM currently sees both ports. Never open either port.
pub fn korg_winrt_ports() -> (Vec<String>, Vec<String>) {
    let (mut inputs, mut outputs) = (Vec::new(), Vec::new());
    winrt::supplement(&mut inputs, &mut outputs);
    (inputs, outputs)
}

impl Link {
    pub fn connect(
        p: &Profile,
        feedback: bool,
        on_volume: Option<OnVolume>,
        on_route: Option<OnRoute>,
    ) -> Result<Self, String> {
        if p.midi_in.trim().is_empty() {
            return Err("Aucun port MIDI indiqué dans le profil.".into());
        }
        let (events, rx) = sync_channel(1024);
        let mut initial = State::new(p.clone());
        initial.on_volume = on_volume;
        initial.on_route = on_route;
        let shared = Arc::new(Mutex::new(initial));
        let state = shared.clone();
        let tx = events.clone();
        let worker = std::thread::Builder::new()
            .name("MIDI".into())
            .spawn(move || recovery::listen(state, tx, rx, feedback))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            shared,
            events,
            worker: Some(worker),
            before: (p.channels, p.buses, p.voice),
            last: String::new(),
            warning: String::new(),
            connected: false,
            isolated: false,
            connections: 0,
            led_count: 0,
        })
    }

    pub fn reconnect(&self) {
        let _ = self.events.try_send(Event::Reconnect);
    }

    pub fn pull(&mut self, p: &mut Profile) {
        let Ok(state) = self.shared.lock() else {
            return;
        };
        p.channels = state.profile.channels;
        p.buses = state.profile.buses;
        p.voice = state.profile.voice;
        self.before = (p.channels, p.buses, p.voice);
        self.last.clone_from(&state.last);
        self.warning.clone_from(&state.warning);
        self.connected = state.connected;
        self.isolated = state.isolated;
        self.connections = state.connections;
        self.led_count = state.led_count;
    }
    pub fn commit(&self, p: &Profile, publisher: Option<Publisher>) {
        let Ok(mut state) = self.shared.lock() else {
            return;
        };
        let attached = publisher.is_some() && state.publisher.is_none();
        state.publisher = publisher;
        state.sync_display(p);
        if attached || (p.channels, p.buses, p.voice) != self.before {
            state.merge(p, &self.before);
            let _ = self.events.try_send(Event::Refresh);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_numbering_is_accepted_only_for_the_expected_korg() {
        for n in ["nanoKONTROL2", "2- nanoKONTROL2", " nanokontrol2 3 "] {
            assert!(matches_port(n, "nanoKONTROL2"));
        }
        for n in [
            "nanoKONTROL",
            "nanoKONTROL2 MIDI",
            "other-nanoKONTROL2",
            "nanoKONTROL20",
        ] {
            assert!(!matches_port(n, "nanoKONTROL2"));
        }
        assert!(!matches_port("2- synth", "synth"));
    }

    #[test]
    #[ignore = "Vérifie uniquement l’ouverture du port MIDI IN du profil Patou"]
    fn patou_input_only() {
        let p = Profile::load(std::path::Path::new("Patou.json")).unwrap();
        assert_eq!(p.midi_in, "nanoKONTROL2");
        let mut link = Link::connect(&p, false, None, None).unwrap();
        let mut ui = p;
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            link.pull(&mut ui);
            if link.connected {
                return;
            }
        }
        panic!("Accès au port MIDI IN : {}", link.warning);
    }

    #[test]
    fn volume_notifications_follow_applied_commands_and_live_settings() {
        let mut p = Profile {
            bindings: vec![
                binding("InGainFader1", 0),
                binding("OutGainFader2", 17),
                binding("InMute1", 48),
                binding("Strip7B1", 32),
            ],
            ..Profile::default()
        };
        let mut state = State::new(p.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        state.on_volume = Some(Box::new(move |p, action| {
            tx.send((
                action,
                p.channels[0].gain,
                p.channels[0].mute,
                p.labels[0].clone(),
            ))
            .unwrap();
        }));
        let mut d = Decoder::default();
        p.show_midi_volume = false;
        state.sync_display(&p);
        assert_eq!(state.receive(&mut d, [176, 0, 27]), Some(Action::Gain(0)));
        assert_eq!(state.profile.channels[0].gain, gain(27, true));
        p.show_midi_volume = true;
        p.labels[0] = "Voix".into();
        state.sync_display(&p);
        for (cc, value) in [
            (0, 69),
            (32, 127),
            (48, 127),
            (48, 127),
            (48, 0),
            (17, 127),
            (88, 42),
        ] {
            state.receive(&mut d, [176, cc, value]);
        }
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            vec![
                (Action::Gain(0), -27.4, false, "Voix".to_owned()),
                (Action::Mute(0), -27.4, true, "Voix".to_owned()),
                (Action::Master(1), -27.4, true, "Voix".to_owned()),
            ]
        );
    }

    #[test]
    fn only_effective_midi_send_changes_notify_even_with_the_volume_bar_off() {
        let mut p = Profile {
            show_midi_volume: false,
            bindings: vec![
                binding("Strip8A2", 67),
                binding("Strip8A1", 35),
                binding("Strip7B1", 32),
                binding("VInGainFader3", 3),
                binding("VInMute3", 51),
            ],
            ..Profile::default()
        };
        let mut s = State::new(p.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        s.on_route = Some(Box::new(move |p, i, b| {
            tx.send((i, b, p.channels[i].routes[b])).unwrap();
        }));
        let mut decoder = Decoder::default();
        for cc in [67, 35, 3, 51, 32, 32, 99] {
            for value in [127, 127, 0] {
                s.receive(&mut decoder, [176, cc, value]);
            }
        }
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [(7, 1, true), (7, 0, false), (6, 5, true), (6, 5, false)]
        );
        s.profile.toggle_hardware = true;
        for value in [127, 127, 0, 0, 127] {
            s.receive(&mut decoder, [176, 67, value]);
        }
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [(7, 1, false), (7, 1, true)]
        );
        p.show_midi_routes = false;
        p.show_midi_volume = true;
        s.sync_display(&p);
        assert!(s.receive(&mut decoder, [176, 67, 0]).is_some());
        assert!(!s.profile.channels[7].routes[1]);
        assert_eq!(s.profile.bindings[0].led(&s.profile), Some([176, 67, 0]));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn voice_edits_merge_with_live_midi_and_transport_buttons_are_independent() {
        let mut ui = Profile {
            bindings: vec![
                binding("VoicePlay", 41),
                binding("VoiceStop", 42),
                binding("Voice2", 19),
                binding("Voice5", 22),
            ],
            ..Profile::default()
        };
        let before = (ui.channels, ui.buses, ui.voice);
        let mut s = State::new(ui.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        s.on_volume = Some(Box::new(move |_, a| tx.send(a).unwrap()));
        let mut d = Decoder::default();
        for (cc, v) in [(41, 127), (19, 90), (22, 55), (42, 127), (41, 0), (42, 0)] {
            s.receive(&mut d, [176, cc, v]);
        }
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [
                Action::VoicePower(true),
                Action::Voice(1),
                Action::Voice(4),
                Action::VoicePower(false)
            ]
        );
        ui.voice.set(0, 32);
        ui.channels[7].gain = -21.;
        s.merge(&ui, &before);
        assert_eq!(s.profile.voice.amounts, [32, 0, 0, 0, 55, 0]);
        assert!(!s.profile.voice.enabled);
        assert_eq!(s.profile.channels[7].gain, -21.);
        s.profile.toggle_hardware = true;
        for value in [127, 0] {
            s.receive(&mut d, [176, 41, value]);
            assert!(s.profile.voice.enabled);
            s.receive(&mut d, [176, 42, value]);
            assert!(!s.profile.voice.enabled);
        }
    }

    #[test]
    fn midi_background_events_survive_concurrent_ui_edits() {
        let mut ui = Profile {
            bindings: vec![
                binding("VInGainFader1", 1),
                binding("Strip7B1", 32),
                binding("InMute1", 48),
            ],
            ..Profile::default()
        };
        let before = (ui.channels, ui.buses, ui.voice);
        let shared = Arc::new(Mutex::new(State::new(ui.clone())));
        let state = shared.clone();
        let thread = std::thread::spawn(move || {
            let mut decoder = Decoder::default();
            for (k, v) in [(1, 69), (32, 127), (32, 0), (48, 127), (48, 0)] {
                state.lock().unwrap().receive(&mut decoder, [176, k, v]);
            }
        });
        thread.join().unwrap();
        ui.channels[6].routes[1] = true;
        ui.buses[1].gain = -12.0;
        let mut s = shared.lock().unwrap();
        s.merge(&ui, &before);
        assert!(s.profile.channels[0].mute);
        assert!(s.profile.channels[6].routes[1] && s.profile.channels[6].routes[5]);
        assert_eq!(s.profile.channels[5].gain, -27.4);
        assert_eq!(s.profile.buses[1].gain, -12.0);
    }
    #[test]
    fn patou_levels_are_reachable_in_limited_mode() {
        for (value, level) in [
            (126, -0.5),
            (80, -22.2),
            (69, -27.4),
            (42, -40.2),
            (68, -27.9),
            (127, 0.0),
        ] {
            assert_eq!(gain(value, true), level);
        }
    }
    fn binding(id: &str, cc: u8) -> Binding {
        Binding {
            id: id.into(),
            status: 176,
            cc,
            feedback: true,
            on: 127,
            off: 0,
        }
    }
    #[test]
    fn route_b1_once_and_feedback() {
        let mut p = Profile {
            bindings: vec![binding("Strip7B1", 32)],
            ..Profile::default()
        };
        let mut d = Decoder::default();
        for msg in [[177, 32, 127], [176, 32, 127], [176, 32, 127], [176, 32, 0]] {
            d.apply(&mut p, msg);
        }
        assert!(p.channels[6].routes[5]);
        assert_eq!(p.bindings[0].led(&p), Some([176, 32, 127]));
        d.apply(&mut p, [176, 32, 127]);
        assert_eq!(p.bindings[0].led(&p), Some([176, 32, 0]));
    }

    #[test]
    fn shortcut_ids_round_trip_across_all_strips_buses_and_voice_controls() {
        let p = Profile::default();
        let mut ids = std::collections::HashSet::new();
        let mut check = |action: Action, continuous: bool| {
            let id = action.id();
            let b = binding(&id, 19);
            assert_eq!(b.action(), Some(action), "{id}");
            assert_eq!(action.continuous(), continuous, "{id}");
            assert_eq!(b.led(&p).is_some(), !continuous, "{id}");
            assert!(!action.description(&p).is_empty());
            assert!(ids.insert(id));
        };
        for i in 0..8 {
            check(Action::Gain(i), true);
            check(Action::Master(i), true);
            check(Action::Mute(i), false);
            check(Action::Solo(i), false);
            check(Action::BusMute(i), false);
            check(Action::BusMono(i), false);
            for bus in 0..BUS.len() {
                check(Action::Route(i, bus), false);
            }
        }
        for i in 0..VOICE_NAMES.len() {
            check(Action::Voice(i), true);
        }
        check(Action::VoicePower(true), false);
        check(Action::VoicePower(false), false);
        for id in [
            "InSolo0",
            "InSolo6",
            "VInSolo4",
            "OutMute9",
            "OutMono0",
            "OutGainFader9",
        ] {
            assert_eq!(binding(id, 0).action(), None);
        }
    }

    #[test]
    fn solo_and_bus_buttons_follow_the_controller_without_losing_concurrent_edits() {
        for toggle_hardware in [false, true] {
            let mut ui = Profile {
                toggle_hardware,
                bindings: vec![
                    binding("VInSolo3", 32),
                    binding("OutMute8", 48),
                    binding("OutMono8", 64),
                    binding("OutGainFader8", 7),
                ],
                ..Profile::default()
            };
            let before = (ui.channels, ui.buses, ui.voice);
            let mut state = State::new(ui.clone());
            let mut decoder = Decoder::default();
            for cc in [32, 48, 64, 7] {
                assert!(state.receive(&mut decoder, [176, cc, 127]).is_some());
            }
            ui.channels[7].gain = -19.;
            state.merge(&ui, &before);
            let p = &state.profile;
            assert!(p.channels[7].solo && p.buses[7].mute && p.buses[7].mono);
            assert_eq!(p.channels[7].gain, -19.);
            assert_eq!(p.buses[7].gain, 0.);
            for b in &p.bindings[..3] {
                assert_eq!(b.led(p), Some([176, b.cc, 127]));
            }
            for cc in [32, 48, 64] {
                state.receive(&mut decoder, [176, cc, 0]);
                if !toggle_hardware {
                    state.receive(&mut decoder, [176, cc, 127]);
                }
            }
            let p = &state.profile;
            assert!(!p.channels[7].solo && !p.buses[7].mute && !p.buses[7].mono);
            for b in &p.bindings[..3] {
                assert_eq!(b.led(p), Some([176, b.cc, 0]));
            }
        }
    }

    #[test]
    fn all_slots_and_bounds() {
        for n in 1..=8 {
            for (i, bus) in BUS.iter().enumerate() {
                assert_eq!(
                    binding(&format!("Strip{n}{bus}"), 0).action(),
                    Some(Action::Route(n - 1, i))
                );
            }
        }
        assert_eq!(gain(0, false), -60.0);
        assert_eq!(gain(127, false), 12.0);
        assert_eq!(gain(127, true), 0.0);
        for id in ["InGainFader0", "VInMute4", "Strip9B1", "Strip3A0"] {
            assert_eq!(binding(id, 0).action(), None);
        }
    }

    #[test]
    fn buttons_in_latching_mode() {
        let mut p = Profile {
            bindings: vec![binding("VInMute1", 49)],
            ..Profile::default()
        };
        let mut d = Decoder {
            toggle_hardware: true,
            ..Default::default()
        };
        d.apply(&mut p, [176, 49, 127]);
        assert!(p.channels[5].mute);
        d.apply(&mut p, [176, 49, 0]);
        assert!(!p.channels[5].mute);
    }
}
