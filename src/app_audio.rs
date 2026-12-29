//! Per-application playback preferences. Only an explicit choice, immediate
//! or queued before the first stream, can call Policy::set.
pub(crate) mod assigned;
mod catalog;
mod deferred;
mod policy;
mod processes;
mod sessions;

use crate::{
    endpoints::{SOURCES, canonical_name},
    overlay::apps::icon_pixels,
    windows_audio::Endpoint,
};
use policy::Policy;
use sessions::Session;
use std::{collections::HashSet, path::Path};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};

type Preference = [Option<String>; 3];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Destination {
    Default,
    Ondes(&'static str),
}

impl Destination {
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Par défaut",
            Self::Ondes(name) => name.trim_start_matches("RustMeeter "),
        }
    }

    fn resolve(self, devices: &[Endpoint]) -> Result<Preference, String> {
        let Self::Ondes(name) = self else {
            return Ok(Default::default());
        };
        let device = target(devices, name)
            .ok_or_else(|| format!("{name} est absent ou en double. Actualise la liste."))?;
        Ok(std::array::from_fn(|_| Some(device.id.clone())))
    }
}

// Both cache files store full endpoint labels. Never turn a substring,
// Send B1 or Micro B1 into a routable application destination.
fn saved_source(value: &str) -> Option<&'static str> {
    canonical_name(value).filter(|name| SOURCES.contains(name))
}

// Keep the identity and preference from the exact row the user selected.
// A refreshed list must never redirect a click to a different process.
#[derive(Clone)]
pub struct Selection {
    session: Session,
    before: Preference,
}

pub struct App {
    pub name: String,
    pub path: String,
    pub icon: Option<Vec<u8>>,
    pub active: bool,
    pub window: bool,
    pub waiting: bool,
    pub actual: String,
    pub outputs: Vec<&'static str>,
    pub selected: Option<Destination>,
    pub detail: String,
    pub selection: Option<Selection>,
}

pub struct Snapshot {
    pub available: [bool; SOURCES.len()],
    pub apps: Vec<App>,
    pub warning: Option<String>,
}

pub struct Change {
    pub selection: Selection,
    pub destination: Destination,
}

fn target<'a>(devices: &'a [Endpoint], name: &str) -> Option<&'a Endpoint> {
    if !SOURCES.contains(&name) {
        return None;
    }
    let mut matches = devices.iter().filter(|d| d.ondes(name));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn endpoint_label(devices: &[Endpoint], id: &str) -> String {
    let Some(device) = devices.iter().find(|d| d.id.eq_ignore_ascii_case(id)) else {
        return "Sortie indisponible".into();
    };
    device
        .virtual_bus()
        .map_or_else(|| device.name.clone(), str::to_owned)
}

fn selected(devices: &[Endpoint], prefs: &Preference) -> Option<Destination> {
    if prefs.iter().all(Option::is_none) {
        return Some(Destination::Default);
    }
    SOURCES
        .into_iter()
        .find(|name| {
            target(devices, name).is_some_and(|d| {
                prefs
                    .iter()
                    .all(|id| id.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(&d.id)))
            })
        })
        .map(Destination::Ondes)
}

fn app_name(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_owned()
}

use catalog::rows;

fn apply(policy: &Policy, change: Change) -> Result<(), String> {
    let (devices, sessions) = sessions::scan()?;
    let Selection { session, before } = change.selection;
    let wanted = change.destination.resolve(&devices)?;
    let _handle = session.pin()?;
    if session.endpoint.is_some()
        && !sessions.iter().any(|s| {
            s.pid == session.pid
                && s.created == session.created
                && s.path == session.path
                && s.display_path == session.display_path
        })
    {
        return Err("La session audio a changé. Actualise la liste et réessaie.".into());
    }
    policy.set(session.pid, &before, &wanted)
}

// All COM and WinRT references stay on this worker, never on a sound thread.
struct Apartment;
impl Apartment {
    fn enter() -> Result<Self, String> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|e| e.to_string())?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub fn inspect(change: Option<Change>, cached: &HashSet<String>) -> Result<Snapshot, String> {
    let _apartment = Apartment::enter()?;
    let policy = Policy::open();
    let (mut queue, initial_warning) = match deferred::Queue::load() {
        Ok(q) => (q, None),
        Err(e) if change.is_none() => (deferred::Queue::default(), Some(e)),
        Err(e) => return Err(e),
    };
    let previous = queue.clone();
    let cleared = change
        .as_ref()
        .filter(|c| c.destination == Destination::Default)
        .map(|c| c.selection.session.display_path.clone());
    if let Some(change) = change {
        let live = change.selection.session.endpoint.is_some();
        queue.request(policy.as_ref().map_err(Clone::clone)?, change)?;
        if live {
            std::thread::sleep(std::time::Duration::from_millis(180));
        }
    }
    let (devices, sessions) = sessions::scan()?;
    let available = SOURCES.map(|name| target(&devices, name).is_some());
    let read = |s: &Session| policy.as_ref().map_err(Clone::clone)?.get(s.pid);
    let mut apps = rows(&devices, processes::list()?, sessions, read);
    let mut applied = HashSet::new();
    let warning = queue
        .reconcile(&mut apps, &available, |c| {
            let path = c.selection.session.display_path.clone();
            apply(policy.as_ref().map_err(Clone::clone)?, c)?;
            applied.insert(path);
            Ok(())
        })
        .or(initial_warning);
    if queue != previous {
        queue.save()?;
    }
    if !applied.is_empty() {
        // Refresh the actual stream and the preference used for the next
        // click. Preserve pending rows for other applications.
        std::thread::sleep(std::time::Duration::from_millis(180));
        let (_, sessions) = sessions::scan()?;
        for new in rows(&devices, processes::list()?, sessions, read) {
            if applied.contains(&new.path)
                && let Some(old) = apps.iter_mut().find(|a| a.path == new.path)
            {
                *old = new;
            }
        }
    }
    for app in &mut apps {
        if !cached.contains(&app.path)
            && Path::new(&app.path).is_absolute()
            && !app.path.starts_with(r"\\")
        {
            app.icon = icon_pixels(&app.path);
        }
    }
    assigned::refresh(&devices, &mut apps, cleared.as_deref(), policy.is_ok());
    assigned::publish(&apps);
    Ok(Snapshot {
        available,
        apps,
        warning,
    })
}

pub fn ready_to_route() -> bool {
    let Ok(_apartment) = Apartment::enter() else {
        return false;
    };
    let Ok(queue) = deferred::Queue::load() else {
        return false;
    };
    sessions::scan().is_ok_and(|(_, streams)| queue.pending(&streams))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoints::{MIC, SEND};

    fn device(name: &str) -> Endpoint {
        Endpoint {
            id: format!("id-{name}"),
            name: format!("{name} (Synchronous Audio Router)"),
            capture: name == MIC,
        }
    }

    #[test]
    fn cached_sar_names_resolve_to_the_same_playback_ids_without_hiding_duplicates() {
        let mut devices = vec![device("Ondes AUX"), device("Ondes Send B1")];
        let choice = Destination::Ondes(crate::endpoints::AUX);
        let preference = choice.resolve(&devices).unwrap();
        assert_eq!(preference[0].as_deref(), Some("id-Ondes AUX"));
        assert_eq!(selected(&devices, &preference), Some(choice));
        assert_eq!(choice.label(), "AUX");
        assert_eq!(endpoint_label(&devices, "id-Ondes AUX"), "RustMeeter AUX");
        assert_eq!(endpoint_label(&devices, "id-Ondes Send B1"), SEND);
        devices.push(device(crate::endpoints::AUX));
        assert!(choice.resolve(&devices).is_err());
        assert_eq!(selected(&devices, &preference), None);
    }

    #[test]
    fn only_unique_ondes_playback_devices_can_be_chosen() {
        let mut devices: Vec<_> = SOURCES.into_iter().chain([SEND, MIC]).map(device).collect();
        for name in SOURCES {
            let choice = Destination::Ondes(name);
            assert_eq!(
                selected(&devices, &choice.resolve(&devices).unwrap()),
                Some(choice)
            );
        }
        for name in [MIC, SEND, "Haut-parleurs"] {
            assert!(Destination::Ondes(name).resolve(&devices).is_err());
        }
        let choice = Destination::Ondes(SOURCES[3]);
        let mut partial = choice.resolve(&devices).unwrap();
        partial[2] = None;
        assert_eq!(selected(&devices, &partial), None);
        devices.push(device(SOURCES[3]));
        assert!(choice.resolve(&devices).is_err());
        devices.clear();
        assert!(choice.resolve(&devices).is_err());
        assert_eq!(
            selected(&devices, &Preference::default()),
            Some(Destination::Default)
        );
    }

    #[test]
    fn groups_sessions_by_executable_and_keeps_real_and_requested_routes_separate() {
        let devices = SOURCES.map(device);
        let session = |pid, path: &str, active, index: usize| Session {
            pid,
            created: 1,
            path: path.into(),
            display_path: path.into(),
            endpoint: Some(devices[index].id.clone()),
            active,
        };
        let sessions = vec![
            session(1, r"C:\A\Player.exe", false, 1),
            session(2, r"C:\B\Player.exe", false, 1),
            session(3, r"C:\a\player.exe", true, 2),
            session(4, r"C:\a\player.exe", true, 2),
        ];
        let running = sessions
            .iter()
            .map(|s| processes::Running {
                pid: s.pid,
                parent: 0,
                name: app_name(&s.path),
                window: false,
                info: Some((s.path.clone(), s.created)),
            })
            .collect();
        let apps = rows(&devices, running, sessions, |s| {
            if s.pid == 2 {
                return Err("Indisponible".into());
            }
            Destination::Ondes(SOURCES[4]).resolve(&devices)
        });
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].actual, SOURCES[2]);
        assert_eq!(apps[0].outputs, [SOURCES[4]]);
        assert_eq!(apps[0].selected, Some(Destination::Ondes(SOURCES[4])));
        assert_eq!(apps[0].selection.as_ref().unwrap().session.pid, 3);
        assert!(apps[1].selection.is_none());
    }

    fn process(pid: u32, path: &str, window: bool) -> processes::Running {
        processes::Running {
            pid,
            parent: 0,
            name: app_name(path),
            info: Some((path.into(), pid as u64)),
            window,
        }
    }

    #[test]
    fn all_running_includes_silent_hidden_minimized_and_protected_apps() {
        let player = r"C:\Music\Player.exe";
        let mut protected = process(5, "Protected.exe", false);
        protected.info = None;
        let running = vec![
            process(1, player, false),
            process(2, player, true),
            process(3, r"C:\Other\Player.exe", false),
            process(4, r"C:\Game\Game.exe", true),
            protected,
        ];
        let apps = rows(&[], running, vec![], |_| Ok(Preference::default()));
        assert_eq!(apps.len(), 4);
        assert!(
            apps.iter()
                .all(|a| !a.active && a.actual.is_empty() && a.outputs.is_empty())
        );
        let main = apps.iter().find(|a| a.path == player).unwrap();
        assert_eq!(main.selection.as_ref().unwrap().session.pid, 2);
        assert!(apps.iter().any(|a| !a.window && a.selection.is_some()));
        assert!(
            apps.iter()
                .any(|a| a.name == "Protected" && a.selection.is_none())
        );
    }

    #[test]
    fn webview_audio_uses_one_host_icon_and_the_real_owner() {
        let devices = SOURCES.map(device);
        let host = r"C:\Chat\Dorion.exe";
        let runtime = r"C:\Edge\msedgewebview2.exe";
        let mut child = process(2, runtime, false);
        child.parent = 1;
        let stream = Session {
            pid: 2,
            created: 2,
            path: runtime.into(),
            display_path: host.into(),
            endpoint: Some(devices[2].id.clone()),
            active: true,
        };
        let apps = rows(
            &devices,
            vec![process(1, host, true), child],
            vec![stream],
            |s| {
                assert_eq!(s.pid, 2);
                Ok([
                    Some(devices[2].id.clone()),
                    Some(devices[2].id.clone()),
                    None,
                ])
            },
        );
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].outputs, [SOURCES[2]]);
        assert_eq!(apps[0].path, host);
        assert!(apps[0].active);
    }

    #[test]
    fn paused_default_does_not_leave_an_icon_on_previous_outputs() {
        let devices = SOURCES.map(device);
        let path = r"C:\Player.exe";
        let stream = |i: usize, active| Session {
            pid: 3,
            created: 3,
            path: path.into(),
            display_path: path.into(),
            endpoint: Some(devices[i].id.clone()),
            active,
        };
        for active in [true, false] {
            let apps = rows(
                &devices,
                vec![process(3, path, true)],
                vec![stream(2, false), stream(0, active)],
                |_| Ok(Preference::default()),
            );
            assert_eq!(
                apps[0].outputs,
                if active { vec![SOURCES[0]] } else { vec![] }
            );
        }
    }

    #[test]
    #[ignore = "Client de lecture silencieux de test et pilote RustMeeter actifs requis"]
    fn route_silent_client() {
        let pid: u32 = std::env::var("ONDES_TEST_PID").unwrap().parse().unwrap();
        let _com = Apartment::enter().unwrap();
        let policy = Policy::open().unwrap();
        let (_, sessions) = sessions::scan().unwrap();
        let session = sessions
            .into_iter()
            .find(|s| s.pid == pid && s.active)
            .unwrap();
        let path = Path::new(&session.path);
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("ondes-test-sortie-")
        );
        assert_eq!(
            path.parent().unwrap().canonicalize().unwrap(),
            Path::new("work/app-audio-probe").canonicalize().unwrap()
        );
        let _pin = session.pin().unwrap();
        assert_eq!(policy.get(pid).unwrap(), Preference::default());
        let result = (|| -> Result<(), String> {
            for name in SOURCES {
                let selection = Selection {
                    session: session.clone(),
                    before: policy.get(pid)?,
                };
                let destination = Destination::Ondes(name);
                apply(
                    &policy,
                    Change {
                        selection,
                        destination,
                    },
                )?;
                let mut observed = false;
                for _ in 0..15 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    let (devices, sessions) = sessions::scan()?;
                    let wanted = destination.resolve(&devices)?;
                    if policy.get(pid)? != wanted {
                        return Err("Préférence non confirmée".into());
                    }
                    observed = sessions
                        .iter()
                        .any(|s| s.pid == pid && s.active && s.endpoint == wanted[0]);
                    if observed {
                        break;
                    }
                }
                println!("{name} · préférence confirmée · flux transféré = {observed}");
                if !observed {
                    return Err(format!(
                        "Le client reste sur son ancien périphérique pour {name}."
                    ));
                }
            }
            Ok(())
        })();
        policy
            .set(pid, &policy.get(pid).unwrap(), &Preference::default())
            .unwrap();
        assert_eq!(policy.get(pid).unwrap(), Preference::default());
        result.unwrap();
    }
}
