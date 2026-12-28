//! Windows can reject SetPersistedDefaultAudioEndpoint before the first
//! session exists. Save explicit requests by executable, never by a stale PID.
use super::{App, Change, Destination, Policy, SOURCES, Session, apply, saved_source};
use crate::profile::data_path;
use std::{collections::BTreeMap, fs, path::Path};

const FILE: &str = "RoutagesEnAttente.json";

#[derive(Default, PartialEq, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Queue(BTreeMap<String, String>);

impl Queue {
    pub fn load() -> Result<Self, String> {
        let data = match fs::read(data_path(FILE)) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        serde_json::from_slice(&data).map_err(|e| format!("{FILE} illisible · {e}"))
    }

    pub fn save(&self) -> Result<(), String> {
        let file = data_path(FILE);
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&tmp, data)
            .and_then(|_| fs::rename(&tmp, file))
            .map_err(|e| format!("Impossible de mémoriser le choix · {e}"))
    }

    pub fn pending(&self, streams: &[Session]) -> bool {
        streams.iter().any(|s| self.get(&s.display_path).is_some())
    }

    fn get(&self, path: &str) -> Option<Destination> {
        let value = self.0.get(&path.to_lowercase())?;
        if value.is_empty() {
            return Some(Destination::Default);
        }
        saved_source(value).map(Destination::Ondes)
    }

    fn remember(&mut self, path: &str, choice: Destination) {
        let value = match choice {
            Destination::Default => "",
            Destination::Ondes(name) => name,
        };
        self.0.insert(path.to_lowercase(), value.to_owned());
    }

    pub fn request(&mut self, policy: &Policy, change: Change) -> Result<(), String> {
        let client = &change.selection.session;
        let path = client.display_path.to_lowercase();
        if client.endpoint.is_none() {
            let _guard = client.pin()?;
            if !Path::new(&path).is_absolute() {
                return Err("Impossible d’identifier cette application.".into());
            }
            if change.destination == Destination::Default
                && change.selection.before.iter().all(Option::is_none)
                && self.get(&path).is_some()
            {
                self.0.remove(&path);
            } else {
                self.remember(&path, change.destination);
            }
        } else {
            apply(policy, change)?;
            self.0.remove(&path);
        }
        Ok(())
    }

    // Exactly one attempt when the application becomes routable. No retries
    // overwriting a subsequent manual choice made in Windows.
    pub fn reconcile(
        &mut self,
        apps: &mut [App],
        available: &[bool; SOURCES.len()],
        mut send: impl FnMut(Change) -> Result<(), String>,
    ) -> Option<String> {
        let mut warning = None;
        for app in apps {
            let Some(dest) = self.get(&app.path) else {
                continue;
            };
            let Some(selection) = &app.selection else {
                continue;
            };
            // A stream can appear during sign-in before the virtual driver
            // has published its devices. Keep the request until it is usable.
            let ready = match dest {
                Destination::Default => true,
                Destination::Ondes(name) => SOURCES
                    .iter()
                    .zip(available)
                    .any(|(&n, &ready)| n == name && ready),
            };
            if selection.session.endpoint.is_some() && ready {
                self.0.remove(&app.path.to_lowercase());
                if app.selected == Some(dest) {
                    continue;
                }
                let change = Change {
                    selection: selection.clone(),
                    destination: dest,
                };
                if let Err(e) = send(change) {
                    warning = Some(format!("{} · {e}", app.name));
                    continue;
                }
            } else {
                app.waiting = true;
            }
            app.selected = Some(dest);
            app.outputs.clear();
            if let Destination::Ondes(name) = dest {
                app.outputs.push(name);
            }
        }
        warning
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_audio::{Preference, processes::Running, rows};

    const PLAYER: &str = r"C:\Music\Player.exe";

    fn client(pid: u32, audio: bool) -> Vec<App> {
        let process = Running {
            pid,
            parent: 0,
            name: "Player.exe".into(),
            info: Some((PLAYER.into(), pid as u64)),
            window: false,
        };
        let streams = if audio {
            vec![Session {
                pid,
                created: pid as u64,
                path: PLAYER.into(),
                display_path: PLAYER.into(),
                endpoint: Some("default".into()),
                active: true,
            }]
        } else {
            Vec::new()
        };
        rows(&[], vec![process], streams, |_| Ok(Preference::default()))
    }

    #[test]
    fn queued_legacy_routes_follow_the_same_source_and_exclude_reserved_buses() {
        let mut q = Queue::default();
        for value in [
            "Ondes Send B1",
            "Ondes Micro B1",
            "Ondes MIX 10",
            "Copie Ondes AUX",
        ] {
            q.0.insert(PLAYER.to_lowercase(), value.into());
            assert_eq!(q.get(PLAYER), None);
        }
        q.0.insert(PLAYER.to_lowercase(), "Ondes MIX 3".into());
        let mut active = client(2, true);
        q.reconcile(&mut active, &[false; SOURCES.len()], |_| {
            panic!("device unavailable")
        });
        assert_eq!(active[0].outputs, ["RustMeeter MIX 3"]);
        let mut writes = 0;
        q.reconcile(&mut client(3, true), &[true; SOURCES.len()], |change| {
            assert_eq!(change.destination, Destination::Ondes(SOURCES[5]));
            writes += 1;
            Ok(())
        });
        assert_eq!(writes, 1);
        assert!(q.0.is_empty());
    }

    #[test]
    fn deferred_choice_survives_restart_and_waits_for_exact_executable() {
        let mut q = Queue::default();
        q.remember(PLAYER, Destination::Ondes(SOURCES[3]));
        q.remember(PLAYER, Destination::Ondes(SOURCES[5]));
        let mut q: Queue = serde_json::from_slice(&serde_json::to_vec(&q).unwrap()).unwrap();
        assert!(q.get(r"C:\Other\Player.exe").is_none());
        let mut idle = client(1, false);
        q.reconcile(&mut idle, &[true; SOURCES.len()], |_| panic!("no stream"));
        assert!(idle[0].waiting);
        assert_eq!(idle[0].outputs, [SOURCES[5]]);
        q.reconcile(&mut client(2, true), &[false; SOURCES.len()], |_| {
            panic!("driver still starting")
        });
        let mut active = client(2, true);
        let mut writes = 0;
        q.reconcile(&mut active, &[true; SOURCES.len()], |change| {
            assert_eq!(change.selection.session.pid, 2);
            assert_eq!(change.destination, Destination::Ondes(SOURCES[5]));
            writes += 1;
            Ok(())
        });
        assert_eq!(writes, 1);
        q.reconcile(&mut client(3, true), &[true; SOURCES.len()], |_| {
            panic!("already sent")
        });
        assert!(q.0.is_empty());
    }

    #[test]
    fn failed_write_is_reported_without_claiming_an_assignment_or_looping() {
        let mut q = Queue::default();
        q.remember(PLAYER, Destination::Ondes(SOURCES[2]));
        let mut active = client(2, true);
        let warning = q.reconcile(&mut active, &[true; SOURCES.len()], |_| Err("refus".into()));
        assert!(warning.unwrap().contains("refus"));
        assert_eq!(active[0].selected, Some(Destination::Default));
        assert!(q.0.is_empty());
    }
}
