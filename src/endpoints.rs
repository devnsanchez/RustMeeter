//! Stable identities for the Windows playback devices and the recording endpoint.
//! Only the inventory may mark a name as present, regardless of saved assignments.
pub const LOOPBACK: &str = "Écoute PC · ";
pub use ondes_pilote::NAMES;
// Existing Windows installations may cache the old display names for the
// same SAR IDs. Both spellings refer to the same slot, including for counts.
pub const LEGACY_NAMES: [&str; NAMES.len()] = [
    "Ondes MASTER",
    "Ondes AUX",
    "Ondes EXTRA",
    "Ondes Send B1",
    "Ondes Micro B1",
    "Ondes MIX 1",
    "Ondes MIX 2",
    "Ondes MIX 3",
];
pub const MASTER: &str = NAMES[0];
pub const AUX: &str = NAMES[1];
pub const EXTRA: &str = NAMES[2];
pub const SEND: &str = NAMES[3];
pub const MIC: &str = NAMES[4];
// Order on the nanoKONTROL2, between Micro and Ligne. Keep the saved strip
// indices independent of both the physical faders and the visual layout.
pub const SOURCES: [&str; 6] = [MASTER, AUX, EXTRA, NAMES[5], NAMES[6], NAMES[7]];
pub const SOURCE_STRIPS: [usize; 6] = [5, 6, 7, 2, 3, 4];

pub fn legacy(name: &str) -> bool {
    let folded = name.to_ascii_lowercase();
    folded.contains("voicemeeter") || folded.contains("voice meeter")
}

// Exact bus label only. Persisted routing and adapter names must not accept
// an arbitrary string containing one of the labels.
pub fn canonical_name(name: &str) -> Option<&'static str> {
    NAMES.into_iter().zip(LEGACY_NAMES).find_map(|(id, old)| {
        (name.eq_ignore_ascii_case(id) || name.eq_ignore_ascii_case(old)).then_some(id)
    })
}

// Windows may prepend e.g. "Haut-parleurs (2- " and append the adapter name.
// B1 must not match B10, nor MASTER match MASTERING.
fn classify(name: &str) -> Result<Option<&'static str>, ()> {
    if let Some(id) = canonical_name(name) {
        return Ok(Some(id));
    }
    let s = name.to_ascii_lowercase();
    let contains = |label: &str| {
        s.match_indices(&label.to_ascii_lowercase()).any(|(i, m)| {
            !s[..i].ends_with(char::is_alphanumeric)
                && !s[i + m.len()..].starts_with(char::is_alphanumeric)
        })
    };
    let mut matching = NAMES
        .into_iter()
        .zip(LEGACY_NAMES)
        .filter_map(|(id, old)| (contains(id) || contains(old)).then_some(id));
    let id = matching.next();
    if matching.next().is_some() {
        Err(())
    } else {
        Ok(id)
    }
}

pub fn identify(name: &str) -> Option<&'static str> {
    classify(name).ok().flatten()
}

// Preserve manual non-VB choices, including the slot they were assigned to.
// No inference from the slot number: a user can put AUX on any input.
pub fn migrate(name: &str, input: bool) -> Option<String> {
    let folded = name.to_ascii_lowercase();
    if legacy(name) {
        if !input || !name.starts_with(LOOPBACK) {
            return None;
        }
        let folded = folded.replace("voice meeter", "voicemeeter");
        let bus = if folded.contains("voicemeeter aux input") {
            AUX
        } else if folded.contains("voicemeeter vaio3 input") {
            EXTRA
        } else if folded.contains("voicemeeter input") {
            MASTER
        } else {
            return None;
        };
        return Some(format!("{LOOPBACK}{bus}"));
    }
    match identify(name) {
        Some(id) if input && id != MIC => Some(format!("{LOOPBACK}{id}")),
        Some(id) => Some(id.into()),
        None => Some(name.to_string()),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub counts: [usize; NAMES.len()],
}

impl Inventory {
    pub fn from_names<'a>(
        render: impl Iterator<Item = &'a str>,
        capture: impl Iterator<Item = &'a str>,
    ) -> Self {
        let mut inventory = Self::default();
        for (name, is_capture) in render.map(|s| (s, false)).chain(capture.map(|s| (s, true))) {
            if !legacy(name)
                && let Some(id) = identify(name)
                && (id == MIC) == is_capture
                && let Some(i) = NAMES.iter().position(|&n| n == id)
            {
                inventory.counts[i] += 1;
            }
        }
        inventory
    }

    pub fn detected(&self) -> usize {
        self.counts.iter().filter(|&&n| n == 1).count()
    }

    pub fn complete(&self) -> bool {
        self.detected() == NAMES.len()
    }

    // Drop wrong-direction and duplicate devices rather than trusting their
    // unstable enumeration order. The full count remains visible in the UI.
    pub fn unique_name(&self, name: &str, capture: bool) -> Option<String> {
        if legacy(name) {
            return None;
        }
        let Some(id) = classify(name).ok()? else {
            return Some(name.to_owned());
        };
        let i = NAMES.iter().position(|&n| n == id)?;
        (self.counts[i] == 1 && (id == MIC) == capture).then(|| id.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_names_share_identity_without_masking_duplicates() {
        for (i, (id, old)) in NAMES.into_iter().zip(LEGACY_NAMES).enumerate() {
            assert_eq!(id, old.replacen("Ondes ", "RustMeeter ", 1));
            for label in [id, old] {
                assert_eq!(canonical_name(label), Some(id));
                let decorated = format!("2- {label} (Synchronous Audio Router)");
                assert_eq!(identify(&decorated), Some(id));
                assert_eq!(canonical_name(&decorated), None);
                assert_eq!(identify(&format!("{label}0")), None);
            }
            let both = [id, old];
            let inventory = if id == MIC {
                Inventory::from_names(std::iter::empty(), both.into_iter())
            } else {
                Inventory::from_names(both.into_iter(), std::iter::empty())
            };
            assert_eq!(inventory.counts[i], 2);
            assert_eq!(inventory.unique_name(id, id == MIC), None);
            assert_eq!(inventory.unique_name(old, id == MIC), None);
        }
        assert_eq!(identify("Ondes MASTER (RustMeeter AUX)"), None);
        assert_eq!(identify("RustMeeter Send B1 (Ondes Micro B1)"), None);
    }

    #[test]
    fn windows_decorations_and_direction_are_handled() {
        let speaker = "Haut-parleurs (2- onDes MASTER) (USB)";
        let mic = "Microphone (Ondes Micro b1) (Carte son)";
        let inv = Inventory::from_names(
            [
                speaker,
                AUX,
                EXTRA,
                SEND,
                MIC,
                "Ondes MIX 1 (Synchronous Audio Router)",
                "2- Ondes MIX 2",
                "Ondes MIX 3",
            ]
            .into_iter(),
            [mic, SEND].into_iter(),
        );
        assert!(inv.complete());
        assert_eq!(inv.unique_name(speaker, false).as_deref(), Some(MASTER));
        assert_eq!(inv.unique_name(mic, true).as_deref(), Some(MIC));
        assert_eq!(inv.unique_name(SEND, true), None);
        assert_eq!(inv.unique_name(MIC, false), None);
        assert_eq!(identify("Ondes Micro B10"), None);
        assert_eq!(identify("Ondes Mastering"), None);
        assert_eq!(identify("Ondes MIX 10"), None);
        assert_eq!(identify("Ondes MIX 2 (Ondes MIX 3)"), None);
        assert_eq!(identify("casque Ondes AUX (Ondes MASTER)"), None);
        assert!(
            inv.unique_name("Ondes Micro B1 (Ondes AUX)", true)
                .is_none()
        );
    }

    #[test]
    fn ambiguous_or_legacy_devices_are_not_advertised_as_available() {
        let inv = Inventory::from_names(
            [MASTER, "2- ONDES master", "Voicemeeter Input (Ondes AUX)"].into_iter(),
            std::iter::empty(),
        );
        assert_eq!(inv.detected(), 0);
        assert_eq!(inv.counts[0], 2);
        assert!(inv.unique_name(MASTER, false).is_none());
        assert!(inv.unique_name("VoiceMeeter Out B1", true).is_none());
        assert!(inv.unique_name("Voicemeeter Input", false).is_none());
        assert_eq!(
            inv.unique_name("Casque USB", false).as_deref(),
            Some("Casque USB")
        );
    }
}
