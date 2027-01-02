use crate::dsp::{Bus, Channel, Voice};
use crate::endpoints::{self, SEND};
use crate::midi::{self, Action, Binding};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

#[path = "profile/library.rs"]
pub mod library;

pub const BUS: [&str; 8] = ["A1", "A2", "A3", "A4", "A5", "B1", "B2", "B3"];

const MAX_PROFILE: usize = 4 * 1024 * 1024;
const MAX_LIBRARY: usize = 32 * 1024 * 1024;
pub(crate) const MAX_SETTINGS: usize = 256 * 1024;
pub(crate) const MAX_APP_CHOICES: usize = 4 * 1024 * 1024;

pub(crate) fn read_bounded(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    // Inspect the opened file itself. A concurrent atomic replacement must
    // never make us read a different file from the one we checked.
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Fichier ordinaire requis",
        ));
    }
    if meta.len() > limit as u64 {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize + 1);
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

fn too_large() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Fichier JSON trop volumineux")
}

// Never truncate an existing temporary file. Publish only validated data
// after Windows has flushed it, leaving the previous session intact on error.
pub(crate) fn save_json(path: &Path, value: &impl Serialize, limit: usize) -> io::Result<()> {
    let data = serde_json::to_vec_pretty(value)?;
    if data.len() > limit {
        return Err(too_large());
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&tmp)?;
    let write = file.write_all(&data).and_then(|_| file.sync_all());
    drop(file);
    write.and_then(|_| fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub name: String,
    pub midi_in: String,
    pub midi_out: String,
    #[serde(default = "limited")]
    pub limit_midi: bool,
    #[serde(default)]
    pub toggle_hardware: bool,
    #[serde(default = "limited")]
    pub led_feedback: bool,
    #[serde(default = "limited")]
    pub show_midi_volume: bool,
    #[serde(default = "limited")]
    pub show_midi_routes: bool,
    #[serde(default)]
    pub custom_bindings: bool,
    pub bindings: Vec<Binding>,
    pub labels: [String; 8],
    pub inputs: [Option<String>; 8],
    pub outputs: [Option<String>; 8],
    pub channels: [Channel; 8],
    pub buses: [Bus; 8],
    #[serde(default)]
    pub voice: Voice,
}
fn limited() -> bool {
    true
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: "Nouveau mix".into(),
            midi_in: String::new(),
            midi_out: String::new(),
            limit_midi: true,
            toggle_hardware: false,
            led_feedback: true,
            show_midi_volume: true,
            show_midi_routes: true,
            custom_bindings: false,
            bindings: Vec::new(),
            labels: std::array::from_fn(|i| format!("Entrée {}", i + 1)),
            inputs: Default::default(),
            outputs: Default::default(),
            channels: [Channel::default(); 8],
            buses: [Bus::default(); 8],
            voice: Voice::default(),
        }
    }
}

pub fn data_path(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

impl Profile {
    pub fn load(path: &Path) -> Result<Self, String> {
        let data = read_bounded(path, MAX_PROFILE).map_err(|e| e.to_string())?;
        let p: Self = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        p.validate()?;
        Ok(p.prepared())
    }

    fn validate(&self) -> Result<(), String> {
        // MIDI CC has at most 16 channels × 128 distinct controllers.
        if self.bindings.len() > 16 * 128
            || self.bindings.iter().any(|b| {
                b.action().is_none()
                    || !(176..=191).contains(&b.status)
                    || b.cc > 127
                    || b.on > 127
                    || b.off > 127
            })
        {
            return Err("Commande MIDI incompatible dans le profil".into());
        }
        if self.channels.iter().any(|c| {
            !(-60.0..=12.0).contains(&c.gain)
                || !(-1.0..=1.0).contains(&c.pan)
                || !(-80.0..=-10.0).contains(&c.gate)
                || !(0.0..=1.0).contains(&c.comp)
        }) || self.buses.iter().any(|b| !(-60.0..=12.0).contains(&b.gain))
        {
            return Err("Niveau hors limites dans le profil".into());
        }
        if self.voice.amounts.iter().any(|&v| v > 127)
            || (self.voice.amounts[0] != 0 && self.voice.amounts[1] != 0)
        {
            return Err("Réglage de voix incompatible dans le profil".into());
        }
        Ok(())
    }

    fn prepared(mut self) -> Self {
        // A free control in an edited profile can be an intentional deletion.
        if !self.custom_bindings {
            self.add_patou_mixes();
            self.add_patou_voice();
        }
        self.migrate_devices();
        self
    }

    // Keep every learned assignment. Never move or duplicate an existing
    // action, even if a custom profile maps it to another MIDI channel.
    fn add_patou_voice(&mut self) {
        if self.name != "Patou" || !midi::matches_port(&self.midi_in, "nanoKONTROL2") {
            return;
        }
        for (cc, id) in [
            (18, "Voice1"),
            (19, "Voice2"),
            (20, "Voice3"),
            (21, "Voice4"),
            (22, "Voice5"),
            (23, "Voice6"),
            (41, "VoicePlay"),
            (42, "VoiceStop"),
        ] {
            if self
                .bindings
                .iter()
                .any(|b| (b.status == 0xb0 && b.cc == cc) || b.id == id)
            {
                continue;
            }
            self.bindings.push(Binding {
                id: id.into(),
                status: 0xb0,
                cc,
                feedback: cc >= 41,
                on: 127,
                off: 0,
            });
        }
    }

    // Patou left three empty inputs between Ligne and MASTER. Check before
    // migrating legacy devices so an unsupported assignment never looks free.
    fn add_patou_mixes(&mut self) {
        if self.name != "Patou" || !midi::matches_port(&self.midi_in, "nanoKONTROL2") {
            return;
        }
        let unused = Channel {
            routes: [false; 8],
            ..Channel::default()
        };
        for (fader, (name, strip)) in (4u8..=6).zip(
            endpoints::SOURCES
                .into_iter()
                .zip(endpoints::SOURCE_STRIPS)
                .skip(3),
        ) {
            let number = strip + 1;
            if self.inputs[strip].is_some()
                || self.labels[strip] != format!("Entrée {number}")
                || self.channels[strip] != unused
                || self
                    .inputs
                    .iter()
                    .chain(&self.outputs)
                    .flatten()
                    .any(|d| endpoints::identify(d) == Some(name))
            {
                continue;
            }
            // Reserve the entire group or none. Keeping the bindings also
            // preserves a later explicit choice of "Aucun" on session reload.
            let bindings = [
                (fader, format!("InGainFader{number}")),
                (fader + 48, format!("InMute{number}")),
                (fader + 32, format!("Strip{number}A1")),
                (fader + 64, format!("Strip{number}A2")),
            ];
            if self.bindings.iter().any(|b| {
                (b.status == 0xb0 && bindings.iter().any(|(cc, _)| b.cc == *cc))
                    || matches!(b.action(), Some(Action::Gain(i) | Action::Mute(i) | Action::Route(i, _)) if i == strip)
            }) {
                continue;
            }
            self.inputs[strip] = Some(format!("{}{name}", endpoints::LOOPBACK));
            self.labels[strip] = name.trim_start_matches("RustMeeter ").into();
            self.channels[strip].gain = -24.;
            self.channels[strip].routes[0] = true;
            self.bindings.extend(bindings.map(|(cc, id)| Binding {
                id,
                status: 0xb0,
                cc,
                feedback: cc != fader,
                on: 127,
                off: 0,
            }));
        }
    }

    // Apply the same migration at startup, on reload and in --verify.
    // The original file is untouched until an explicit save to Session.json.
    fn migrate_devices(&mut self) {
        let old = self
            .inputs
            .iter()
            .chain(&self.outputs)
            .flatten()
            .any(|d| endpoints::legacy(d));
        for (fields, input) in [(&mut self.inputs, true), (&mut self.outputs, false)] {
            for slot in fields {
                if let Some(name) = slot {
                    *slot = endpoints::migrate(name, input);
                }
            }
        }
        if old && self.outputs[5].is_none() && !self.outputs.iter().flatten().any(|d| d == SEND) {
            self.outputs[5] = Some(SEND.into());
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        save_json(path, self, MAX_PROFILE).map_err(|e| e.to_string())
    }

    pub fn reconcile(&mut self, ins: &[String], outs: &[String]) {
        for (fields, available) in [(&mut self.inputs, ins), (&mut self.outputs, outs)] {
            for name in fields.iter_mut().flatten() {
                if available.contains(name) {
                    continue;
                }
                let needle = canonical(name);
                let mut candidates = available.iter().filter(|n| {
                    let actual = canonical(n);
                    actual == needle || (needle.len() >= 30 && actual.starts_with(&needle))
                });
                if let Some(found) = candidates.next()
                    && candidates.next().is_none()
                {
                    name.clone_from(found);
                }
            }
        }
    }

    pub fn missing(&self, ins: &[String], outs: &[String]) -> usize {
        self.inputs
            .iter()
            .flatten()
            .filter(|v| !ins.contains(v))
            .count()
            + self
                .outputs
                .iter()
                .flatten()
                .filter(|v| !outs.contains(v))
                .count()
    }
}

// Windows can renumber a USB headset and MME truncates device names at 31 characters.
fn canonical(name: &str) -> String {
    let name = name.trim().to_lowercase();
    if let Some((head, tail)) = name.split_once('(')
        && let Some((num, rest)) = tail.split_once("- ")
        && num.parse::<u16>().is_ok()
    {
        return format!("{head}({rest}");
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    fn patou() -> Profile {
        let mut p = Profile {
            name: "Patou".into(),
            midi_in: "nanoKONTROL2".into(),
            ..Profile::default()
        };
        for ch in &mut p.channels[2..5] {
            ch.routes.fill(false);
        }
        p.channels[0].mute = true;
        p.channels[5].gain = -27.4;
        p.channels[6].routes[5] = true;
        p.buses[5].gain = -6.0;
        for (cc, id) in [
            (0, "InGainFader1"),
            (7, "InGainFader2"),
            (1, "VInGainFader1"),
            (2, "VInGainFader2"),
            (3, "VInGainFader3"),
            (16, "OutGainFader1"),
            (17, "OutGainFader2"),
            (48, "InMute1"),
            (55, "InMute2"),
            (49, "VInMute1"),
            (50, "VInMute2"),
            (51, "VInMute3"),
            (64, "Strip1A2"),
            (39, "Strip2A1"),
            (71, "Strip2A2"),
            (33, "Strip6A1"),
            (65, "Strip6A2"),
            (34, "Strip7A1"),
            (66, "Strip7A2"),
            (32, "Strip7B1"),
            (35, "Strip8A1"),
            (67, "Strip8A2"),
        ] {
            p.bindings.push(Binding {
                id: id.into(),
                status: 176,
                cc,
                feedback: cc >= 32,
                on: 127,
                off: 0,
            });
        }
        assert_eq!(p.bindings.len(), 22);
        assert_eq!(p.bindings.iter().filter(|b| b.feedback).count(), 15);
        p
    }

    #[test]
    fn shipped_profile_is_portable_and_muted() {
        let p = Profile::load(Path::new("Patou.json")).unwrap();
        assert!(p.inputs[..2].iter().all(Option::is_none));
        assert_eq!(p.outputs[5].as_deref(), Some(SEND));
        assert_eq!(p.outputs.iter().flatten().count(), 1);
        assert!(p.channels[0].mute && p.channels[0].routes[5]);
        assert!(!p.voice.enabled);
        for (bus, i) in endpoints::SOURCES.into_iter().zip(endpoints::SOURCE_STRIPS) {
            assert_eq!(p.inputs[i], Some(format!("{}{bus}", endpoints::LOOPBACK)));
            assert!(!p.channels[i].routes[5]);
        }
        assert_eq!(p.bindings.len(), 42);
        assert_eq!(p.bindings.iter().filter_map(|b| b.led(&p)).count(), 26);
    }

    #[test]
    fn custom_shortcuts_survive_reload_without_reclaiming_freed_controls() {
        let mut legacy = serde_json::to_value(patou()).unwrap();
        legacy.as_object_mut().unwrap().remove("custom_bindings");
        let mut mix = serde_json::from_value::<Profile>(legacy)
            .unwrap()
            .prepared();
        assert_eq!(mix.bindings.len(), 42);
        mix.custom_bindings = true;
        mix.inputs[2] = None;
        mix.labels[2] = "Entrée 3".into();
        mix.channels[2] = patou().channels[2];
        mix.bindings
            .retain(|b| !matches!(b.cc, 4 | 18 | 36 | 41 | 52 | 68));
        mix.bindings[0].status = 182;
        mix.bindings[0].cc = 104;
        let reload = |p: &Profile| {
            let saved = serde_json::to_vec(p).unwrap();
            let restored: Profile = serde_json::from_slice(&saved).unwrap();
            restored.prepared()
        };
        assert_eq!(reload(&mix), mix);
        mix.bindings.clear();
        assert_eq!(reload(&mix), mix);
    }

    #[test]
    fn voice_bindings_preserve_faders_and_all_existing_commands() {
        let mut p = patou();
        p.add_patou_mixes();
        let original = p.clone();
        p.add_patou_voice();
        p.add_patou_voice();
        assert_eq!(p.bindings.len(), 42);
        assert_eq!(p.bindings[..34], original.bindings);
        assert_eq!(p.bindings.iter().filter_map(|b| b.led(&p)).count(), 26);
        assert_eq!(p.channels, original.channels);
        assert_eq!(p.buses, original.buses);
        let mut d = midi::Decoder::default();
        for (i, cc) in (18..=23).enumerate() {
            assert_eq!(d.apply(&mut p, [176, cc, 90]), Some(34 + i));
            assert_eq!(p.voice.amounts[i], 90);
        }
        assert_eq!(p.voice.amounts, [0, 90, 90, 90, 90, 90]);
        assert!(!p.voice.enabled);
        let led = |p: &Profile, cc| {
            p.bindings
                .iter()
                .find(|b| b.cc == cc)
                .unwrap()
                .led(p)
                .unwrap()[2]
        };
        for (cc, on) in [(41, true), (41, true), (42, false), (42, false)] {
            assert!(d.apply(&mut p, [176, cc, 127]).is_some());
            assert_eq!(d.apply(&mut p, [176, cc, 127]), None);
            assert_eq!(d.apply(&mut p, [176, cc, 0]), None);
            assert_eq!(p.voice.enabled, on);
            assert_eq!(
                (led(&p, 41), led(&p, 42)),
                if on { (127, 0) } else { (0, 127) }
            );
        }
        assert_eq!(p.voice.amounts, [0, 90, 90, 90, 90, 90]);
        assert_eq!(p.channels, original.channels);
        assert_eq!(p.buses, original.buses);
        d.apply(&mut p, [176, 18, 0]);
        assert_eq!(p.voice.amounts[1], 90);
        d.apply(&mut p, [176, 18, 42]);
        assert_eq!(p.voice.amounts[..2], [42, 0]);
        d.apply(&mut p, [176, 16, 0]);
        d.apply(&mut p, [176, 17, 0]);
        assert_eq!([p.buses[0].gain, p.buses[1].gain], [-60., -60.]);
        assert_eq!(p.voice.amounts, [42, 0, 90, 90, 90, 90]);
    }

    #[test]
    fn voice_migration_skips_occupied_knobs_and_other_controllers() {
        let mut p = patou();
        p.bindings[0].cc = 19;
        p.midi_in = "Autre".into();
        p.add_patou_voice();
        assert_eq!(p.bindings.len(), 22);
        p.midi_in = "nanoKONTROL2".into();
        p.add_patou_voice();
        assert_eq!(p.bindings.iter().filter(|b| b.cc == 19).count(), 1);
        assert_eq!(p.bindings[0].action(), Some(Action::Gain(0)));
        assert!(
            !p.bindings
                .iter()
                .any(|b| b.action() == Some(Action::Voice(1)))
        );
    }

    #[test]
    fn midi_to_b1_changes_only_the_microphone_and_stop_restores_dry_audio() {
        let mut p = patou();
        p.add_patou_voice();
        p.channels[0].mute = false;
        p.channels[0].routes.fill(false);
        p.channels[0].routes[5] = true;
        p.channels[0].routes[1] = true;
        p.buses[0].gain = 0.;
        p.buses[1].gain = 0.;
        p.buses[5].gain = 0.;
        p.channels[6].routes[5] = false;
        let mut d = midi::Decoder::default();
        let mut processor = crate::dsp::Processor::default();
        let mut frame = [[0.; 2]; 8];
        frame[7] = [0.25, -0.5];
        for cc in 18..=23 {
            assert!(d.apply(&mut p, [176, cc, 110]).is_some());
            for enabled in [false, true, false] {
                let key = if enabled { 41 } else { 42 };
                d.apply(&mut p, [176, key, 127]);
                d.apply(&mut p, [176, key, 0]);
                let mut delta = 0.;
                processor.prepare(&p.channels, &p.buses, &p.voice);
                for n in 0..18000 {
                    frame[0] = [(n as f32 * 0.023).sin() * 0.15; 2];
                    let out = processor.mix(frame);
                    if n > 1024 {
                        assert_eq!(out[0], frame[7]);
                        assert_eq!(out[1], out[5]);
                        delta += (out[5][0] - frame[0][0]).abs();
                    }
                }
                if enabled {
                    assert!(delta > 10., "CC {cc}");
                } else {
                    assert_eq!(delta, 0.);
                }
            }
            d.apply(&mut p, [176, cc, 0]);
        }
    }

    #[test]
    fn three_free_faders_control_three_independent_windows_outputs() {
        let mut p = patou();
        let old = p.clone();
        p.add_patou_mixes();
        assert_eq!(p.bindings.len(), 34);
        assert_eq!(
            p.bindings.iter().filter(|b| b.led(&p).is_some()).count(),
            24
        );
        assert_eq!(p.bindings[..22], old.bindings);
        assert_eq!(p.buses, old.buses);
        assert_eq!(p.outputs, old.outputs);
        for i in [0, 1, 5, 6, 7] {
            assert_eq!(p.channels[i], old.channels[i]);
            assert_eq!(p.inputs[i], old.inputs[i]);
            assert_eq!(p.labels[i], old.labels[i]);
        }
        let mut decoder = midi::Decoder::default();
        decoder.limit = true;
        for (i, fader) in [(2, 4), (3, 5), (4, 6)] {
            assert_eq!(p.labels[i], format!("MIX {}", i - 1));
            assert_eq!(
                p.inputs[i],
                Some(format!("Écoute PC · RustMeeter MIX {}", i - 1))
            );
            assert_eq!(
                p.channels[i],
                Channel {
                    gain: -24.,
                    ..Channel::default()
                }
            );
            let mut expected = p.clone();
            expected.channels[i].gain = 0.;
            expected.channels[i].routes[0] = false;
            expected.channels[i].routes[1] = true;
            expected.channels[i].mute = true;
            for cc in [fader, fader + 32, fader + 64, fader + 48] {
                let at = decoder.apply(&mut p, [0xb0, cc, 127]).unwrap();
                if cc != fader {
                    assert_eq!(decoder.apply(&mut p, [0xb0, cc, 0]), None);
                    let value = if cc == fader + 32 { 0 } else { 127 };
                    assert_eq!(p.bindings[at].led(&p), Some([0xb0, cc, value]));
                }
            }
            assert_eq!(p, expected);
        }
    }

    #[test]
    fn patou_keeps_custom_assignments_and_other_controllers_intact() {
        let mut p = patou();
        p.inputs[2] = Some("Synthé".into());
        p.bindings[0].cc = 53;
        p.channels[4].routes[5] = true;
        let before = p.clone();
        p.add_patou_mixes();
        assert_eq!(p, before);
        let mut p = patou();
        p.midi_in = "Autre".into();
        let before = p.clone();
        p.add_patou_mixes();
        assert_eq!(p, before);
    }

    #[test]
    fn legacy_migration_preserves_levels_sends_and_all_midi_commands() {
        let mut p = patou();
        let original = p.clone();
        p.inputs[5] = Some("Écoute PC · Voicemeeter Input (VB-Audio Voicemeeter VAIO)".into());
        p.inputs[6] = Some("Écoute PC · Voicemeeter AUX Input".into());
        p.inputs[7] = Some("Écoute PC · VOICEMEETER VAIO3 Input".into());
        p.outputs[5] = None;
        p.migrate_devices();
        assert_eq!(
            p.inputs[5].as_deref(),
            Some("Écoute PC · RustMeeter MASTER")
        );
        assert_eq!(p.inputs[6].as_deref(), Some("Écoute PC · RustMeeter AUX"));
        assert_eq!(p.inputs[7].as_deref(), Some("Écoute PC · RustMeeter EXTRA"));
        assert_eq!(p.outputs[5].as_deref(), Some(SEND));
        assert_eq!(p.channels, original.channels);
        assert_eq!(p.buses, original.buses);
        assert_eq!(p.bindings, original.bindings);
        assert_eq!(p.labels, original.labels);
        let migrated = p.clone();
        p.migrate_devices();
        assert_eq!(p, migrated);
        p.inputs[5] = Some("Mon casque USB".into());
        p.inputs[3] = Some("Voicemeeter Out A1".into());
        p.outputs[5] = Some("Sortie manuelle".into());
        p.migrate_devices();
        assert!(p.inputs[3].is_none());
        assert_eq!(p.inputs[5].as_deref(), Some("Mon casque USB"));
        assert_eq!(p.outputs[5].as_deref(), Some("Sortie manuelle"));
    }
    #[test]
    fn ondes_rename_keeps_custom_order_routes_and_midi() {
        let mut current = Profile::load(Path::new("Patou.json")).unwrap();
        current.inputs.swap(2, 7);
        current.inputs[0] = Some("Microphone (3- USB)".into());
        current.outputs[0] = Some("Haut-parleurs USB".into());
        current.labels[2] = "Mes appels".into();
        current.channels[2].gain = -9.;
        current.channels[2].routes[1] = true;
        current.bindings[0].cc = 120;
        let mut old = current.clone();
        for name in old.inputs.iter_mut().chain(&mut old.outputs).flatten() {
            *name = name.replace("RustMeeter ", "Ondes ");
        }
        old.outputs[5] = Some("2- Ondes Send B1 (Synchronous Audio Router)".into());
        old.add_patou_mixes();
        old.migrate_devices();
        assert_eq!(old, current);
        old.outputs[5] = None;
        old.migrate_devices();
        assert!(old.outputs[5].is_none());
    }

    #[test]
    fn older_profiles_enable_the_volume_bar() {
        let mut legacy = serde_json::to_value(Profile::default()).unwrap();
        legacy.as_object_mut().unwrap().remove("show_midi_volume");
        let p: Profile = serde_json::from_value(legacy).unwrap();
        assert!(p.show_midi_volume);
    }

    #[test]
    fn older_profiles_keep_volume_choice_and_enable_send_notifications() {
        let mut legacy = serde_json::to_value(Profile::default()).unwrap();
        legacy["show_midi_volume"] = false.into();
        legacy.as_object_mut().unwrap().remove("show_midi_routes");
        let p: Profile = serde_json::from_value(legacy).unwrap();
        assert!(p.show_midi_routes);
        assert!(!p.show_midi_volume);
    }

    #[test]
    fn excessive_midi_tables_are_rejected_before_use() {
        let mut profile = patou();
        profile
            .bindings
            .resize(16 * 128, profile.bindings[0].clone());
        assert!(profile.validate().is_ok());
        profile.bindings.push(profile.bindings[0].clone());
        assert!(profile.validate().is_err());
    }

    #[test]
    fn invalid_or_interrupted_save_preserves_the_last_mix() {
        let path = std::env::temp_dir().join(format!("rm-safe-mix-{}.json", std::process::id()));
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mix = Profile::default();
        mix.save(&path).unwrap();
        let original = fs::read(&path).unwrap();
        assert!(read_bounded(&path, original.len() - 1).is_err());
        assert_eq!(read_bounded(&path, original.len()).unwrap(), original);
        assert!(save_json(&path, &mix, original.len() - 1).is_err());
        let mut changed = mix.clone();
        changed.channels[0].gain = f32::NAN;
        assert!(changed.save(&path).is_err());
        changed.channels[0].gain = -18.;
        fs::File::create_new(&tmp)
            .unwrap()
            .write_all(b"busy")
            .unwrap();
        assert!(changed.save(&path).is_err());
        assert_eq!(fs::read(&tmp).unwrap(), b"busy");
        assert_eq!(Profile::load(&path).unwrap(), mix);
        fs::remove_file(tmp).unwrap();
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn session_round_trip_and_replacement() {
        let path = std::env::temp_dir().join(format!(
            "ondes-test-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut p = Profile::default();
        p.save(&path).unwrap();
        p.channels[6].routes[5] = true;
        p.labels[0] = "Entrée casque".into();
        p.show_midi_volume = false;
        p.show_midi_routes = false;
        p.save(&path).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), p);
        patou().save(&path).unwrap();
        let mut upgraded = Profile::load(&path).unwrap();
        assert_eq!(upgraded.bindings.len(), 42);
        upgraded.inputs[2] = None;
        upgraded.labels[2] = "Entrée 3".into();
        upgraded.channels[2] = patou().channels[2];
        upgraded.labels[3] = "Jeu".into();
        upgraded.channels[4].gain = -14.;
        upgraded.channels[4].routes[1] = true;
        upgraded.voice.set(2, 87);
        upgraded.voice.enabled = true;
        upgraded.save(&path).unwrap();
        upgraded.voice.enabled = false;
        assert_eq!(Profile::load(&path).unwrap(), upgraded);
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn matches_only_unique_devices() {
        let mut p = Profile::default();
        p.inputs[0] = Some("Microphone (5- Logitech PRO X)".into());
        p.outputs[0] = Some("Haut-parleurs (Realtek(R) Audio".into());
        let a = "Microphone (7- Logitech PRO X)".to_string();
        let b = "Haut-parleurs (Realtek(R) Audio)".to_string();
        p.reconcile(
            &[a.clone(), "Microphone (8- Logitech PRO X)".into()],
            std::slice::from_ref(&b),
        );
        assert_eq!(
            p.inputs[0].as_deref(),
            Some("Microphone (5- Logitech PRO X)")
        );
        assert_eq!(p.outputs[0], Some(b));
        p.reconcile(std::slice::from_ref(&a), &[]);
        assert_eq!(p.inputs[0], Some(a));
    }
}
