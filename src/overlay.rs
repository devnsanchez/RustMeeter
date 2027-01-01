//! A small independent Windows popup. MIDI only replaces the pending value:
//! rendering, application lookup and expiry still work with RustMeeter minimized.
pub(crate) mod apps;
mod paint;
mod routes;
mod window;

use crate::{
    endpoints,
    midi::{Action, OnVolume},
    profile::{BUS, Profile},
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DISPLAY: Duration = Duration::from_millis(1700);
const FADE: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Position {
    TopLeft,
    Top,
    TopRight,
    BottomLeft,
    #[default]
    Bottom,
    BottomRight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Lifetime {
    Short,
    #[default]
    Normal,
    Long,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Options {
    pub position: Position,
    pub lifetime: Lifetime,
    pub fade: bool,
    pub icons: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            position: Position::default(),
            lifetime: Lifetime::default(),
            fade: true,
            icons: true,
        }
    }
}

impl Options {
    // Both kinds of popup use the same timeline, with independent start times.
    fn alpha(self, elapsed: Duration) -> Option<u8> {
        let display = match self.lifetime {
            Lifetime::Short => Duration::from_secs(1),
            Lifetime::Normal => DISPLAY,
            Lifetime::Long => Duration::from_secs(3),
        };
        if elapsed < display {
            return Some(255);
        }
        if !self.fade || elapsed >= display + FADE {
            return None;
        }
        Some((255. * (1. - (elapsed - display).as_secs_f32() / FADE.as_secs_f32())) as u8)
    }
}

struct Volume {
    label: String,
    input: Option<String>,
    glyph: &'static str,
    percent: u8,
    muted: bool,
    voice_status: Option<&'static str>,
}

// Segoe MDL2 Assets (Windows 10 and 11).
const MIC: &str = "\u{E720}";
const LINE: &str = "\u{E9D9}";
const SPEAKER: &str = "\u{E767}";
const HEADPHONES: &str = "\u{E7F6}";
const MUSIC: &str = "\u{E8D6}";
const CHAT: &str = "\u{E8BD}";
const MIX: &str = "\u{E9E9}";

fn symbol(name: &str, output: bool) -> &'static str {
    if name.starts_with(endpoints::LOOPBACK) {
        return match endpoints::identify(name) {
            Some(endpoints::MASTER) => SPEAKER,
            Some(endpoints::AUX) => MUSIC,
            Some(endpoints::EXTRA) => CHAT,
            _ => MIX,
        };
    }
    let lower = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|s| lower.contains(s));
    if lower == "mic" || lower == "micro" || has(&["microphone", "micro ", "mic ", "mikro"]) {
        MIC
    } else if output {
        if has(&["casque", "headset", "headphone", "écouteur", "earbud"]) {
            HEADPHONES
        } else {
            SPEAKER
        }
    } else if has(&["ligne", "line"]) {
        LINE
    } else {
        MIX
    }
}

impl Volume {
    fn new(p: &Profile, action: Action) -> Option<Self> {
        let (label, device, gain, muted, output) = match action {
            Action::Voice(i) => {
                let name = crate::dsp::VOICE_NAMES[i];
                return Some(Self {
                    label: if p.voice.enabled {
                        format!("Voix · {name}")
                    } else {
                        format!("{name} · en attente")
                    },
                    input: None,
                    glyph: MIC,
                    percent: (f32::from(p.voice.amounts[i]) * 100. / 127.).round() as u8,
                    muted: false,
                    voice_status: None,
                });
            }
            Action::VoicePower(on) => {
                let count = p.voice.amounts.iter().filter(|&&v| v != 0).count();
                let label = match (on, count) {
                    (false, _) => "Voix naturelle".into(),
                    (true, 0) => "Tourne un potard".into(),
                    (true, 1) => "1 effet de voix".into(),
                    _ => format!("{count} effets de voix"),
                };
                return Some(Self {
                    label,
                    input: None,
                    glyph: MIC,
                    percent: 0,
                    muted: false,
                    voice_status: Some(if on { "Play" } else { "Stop" }),
                });
            }
            Action::Gain(i) | Action::Mute(i) => {
                let c = p.channels[i];
                let label = match p.labels[i].trim() {
                    "" => format!("Entrée {}", i + 1),
                    s => s.to_owned(),
                };
                (label, &p.inputs[i], c.gain, c.mute, false)
            }
            Action::Master(i) | Action::BusMute(i) => {
                let b = p.buses[i];
                (
                    format!("Sortie {}", BUS[i]),
                    &p.outputs[i],
                    b.gain,
                    b.mute,
                    true,
                )
            }
            Action::Route(..) | Action::Solo(_) | Action::BusMono(_) => return None,
        };
        let glyph = symbol(device.as_deref().unwrap_or(&label), output);
        let input = device
            .as_ref()
            .filter(|s| !output && s.starts_with(endpoints::LOOPBACK))
            .cloned();
        // Invert the MIDI calibration, including its optional 0 dB ceiling.
        // Mute never changes the stored fader position.
        let range = crate::midi::gain(127, p.limit_midi) + 60.;
        let cc = ((gain + 60.) * 127. / range).round().clamp(0., 127.);
        let percent = (cc * 100. / 127.).round() as u8;
        Some(Self {
            label,
            input,
            glyph,
            percent,
            muted,
            voice_status: None,
        })
    }
}

enum Command {
    Show(Volume),
    Hide,
}

#[derive(Default)]
struct Mailbox {
    options: Options,
    command: Option<Command>,
}

impl Mailbox {
    fn post(&mut self, id: u32, command: Command) {
        if self.command.replace(command).is_none() && !window::wake(id) {
            self.command = None;
        }
    }
}

type Pending = Arc<Mutex<Mailbox>>;

pub struct Overlay {
    pending: Pending,
    sends: std::sync::mpsc::Sender<routes::Event>,
    thread_id: u32,
}

impl Overlay {
    pub fn new() -> Result<Self, String> {
        let pending = Pending::default();
        let (sends, rx) = std::sync::mpsc::channel();
        let thread_id = window::start(pending.clone(), rx)?;
        Ok(Self {
            pending,
            sends,
            thread_id,
        })
    }

    pub fn configure(&self, options: Options) {
        // Existing MIDI listeners keep their handles. Retire the previous
        // windows so a change of position or privacy takes effect immediately.
        if let Ok(mut slot) = self.pending.lock()
            && slot.options != options
        {
            slot.options = options;
            routes::post(
                &self.sends,
                self.thread_id,
                routes::Event::Configure(options),
            );
            slot.post(self.thread_id, Command::Hide);
        }
    }

    pub fn listener(&self) -> OnVolume {
        let pending = self.pending.clone();
        let thread_id = self.thread_id;
        Box::new(move |p, action| {
            if let Some(volume) = Volume::new(p, action) {
                Self::post(&pending, thread_id, Command::Show(volume));
            }
        })
    }

    pub fn preview(&self, p: &Profile) {
        let master = p
            .inputs
            .iter()
            .position(|d| d.as_deref().and_then(endpoints::identify) == Some(endpoints::MASTER));
        if let Some(volume) = Volume::new(p, Action::Gain(master.unwrap_or(0))) {
            Self::post(&self.pending, self.thread_id, Command::Show(volume));
        }
    }

    pub fn hide(&self) {
        Self::post(&self.pending, self.thread_id, Command::Hide);
    }

    fn post(pending: &Pending, id: u32, command: Command) {
        if let Ok(mut slot) = pending.lock() {
            slot.post(id, command);
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        window::stop(self.thread_id);
    }
}

#[cfg(test)]
mod tests;
