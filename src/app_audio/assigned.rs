//! Local display hints for shared and dedicated strips. The Applications worker
//! already knows the Windows choices, even for programs without a stream.
//! No policy, shell or file calls are made from MIDI or the popup thread.
use super::{App, Change, Destination, Endpoint, SOURCES, icon_pixels, saved_source, target};
use crate::{overlay::apps::AppIcon, profile::data_path};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Arc, LazyLock, Mutex, Weak, mpsc},
    time::{Duration, Instant},
};

type Choices = BTreeMap<String, String>; // display executable -> RustMeeter endpoint
type Icons = [Option<Arc<[AppIcon]>>; SOURCES.len()];

// The Applications worker owns the choices. The popup only reads prepared
// groups, independently of all file access and icon extraction.
static CHOICES: Mutex<Option<Choices>> = Mutex::new(None);
static ICONS: LazyLock<Mutex<Notifications>> = LazyLock::new(Mutex::default);

// The volume bar and up to three send notices share a single scan. A weak
// sender lets the worker exit normally when the console drops its channel.
const LIVE_REFRESH: Duration = Duration::from_millis(350);

#[derive(Default)]
struct Notifications {
    worker: Weak<mpsc::Sender<Option<Change>>>,
    groups: Icons,
    empty: Arc<[AppIcon]>,
    updated: Option<Instant>,
    requested: bool,
}

impl Notifications {
    fn read(
        &mut self,
        source: usize,
        previous: Option<&Arc<[AppIcon]>>,
        now: Instant,
    ) -> Option<Arc<[AppIcon]>> {
        let worker = self.worker.upgrade()?;
        let group = self.groups[source].as_ref().unwrap_or(&self.empty);
        if self
            .updated
            .is_none_or(|at| now.duration_since(at) >= LIVE_REFRESH)
        {
            if !self.requested {
                worker.send(None).ok()?;
                self.requested = true;
            }
            // Don't flash an old group on opening or changing fader. An
            // already visible group can stay until the fresh scan arrives.
            if !previous.is_some_and(|old| Arc::ptr_eq(old, group)) {
                return Some(self.empty.clone());
            }
        }
        // An empty strip is a valid result. It supersedes any single-app
        // WASAPI fallback that might still be finishing in the background.
        Some(group.clone())
    }

    fn publish(&mut self, groups: Icons, now: Instant) {
        self.groups = groups;
        self.updated = Some(now);
        self.requested = false;
    }
}

pub(crate) fn connect(worker: &Arc<mpsc::Sender<Option<Change>>>) {
    if let Ok(mut view) = ICONS.lock() {
        *view = Notifications {
            worker: Arc::downgrade(worker),
            requested: true, // A new worker always starts with a scan.
            ..Default::default()
        };
    }
}

pub(crate) fn icons(target: &str, previous: Option<&Arc<[AppIcon]>>) -> Option<Arc<[AppIcon]>> {
    let source = SOURCES.iter().position(|&s| s == target)?;
    ICONS.lock().ok()?.read(source, previous, Instant::now())
}

pub(crate) fn publish(apps: &[App]) {
    let Ok(previous) = ICONS.lock().map(|view| view.groups.clone()) else {
        return;
    };
    // Keep extraction and pixel copies outside the lock read by the popup.
    let next = groups(apps, &previous);
    if let Ok(mut view) = ICONS.lock() {
        view.publish(next, Instant::now());
    }
}

fn local_exe(path: &str) -> bool {
    let exe = Path::new(path);
    exe.is_absolute()
        && !path.starts_with(['\\', '/'])
        && exe
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        && !exe
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("msedgewebview2.exe"))
}

// Only explicit preferences qualify for persistence. In particular a player
// temporarily using MASTER by default must not claim it when the player exits.
fn explicit(app: &App, devices: &[Endpoint]) -> Option<&'static str> {
    match app.selected {
        Some(Destination::Ondes(name)) => Some(name),
        Some(Destination::Default) => None,
        None => {
            // Different Windows roles can have different overrides. Keep a
            // single clear destination, ignoring roles left on default.
            let mut ids = app.selection.as_ref()?.before.iter().flatten();
            let id = ids.next()?;
            if !ids.all(|other| other.eq_ignore_ascii_case(id)) {
                return None;
            }
            SOURCES
                .into_iter()
                .find(|&name| target(devices, name).is_some_and(|d| d.id.eq_ignore_ascii_case(id)))
        }
    }
}

fn reconcile(choices: &mut Choices, apps: &[App], devices: &[Endpoint], cleared: Option<&str>) {
    // Cancelling a queued choice before playback also clears its display hint.
    if let Some(path) = cleared {
        choices.retain(|key, _| !key.eq_ignore_ascii_case(path));
    }
    for app in apps {
        if !local_exe(&app.path) {
            continue;
        }
        // Windows sometimes reports the default until the app opens its
        // first session. A pending user choice still takes precedence.
        if app.actual.is_empty() && !app.waiting && app.selected == Some(Destination::Default) {
            continue;
        }
        choices.retain(|path, _| !path.eq_ignore_ascii_case(&app.path));
        if let Some(name) = explicit(app, devices) {
            choices.insert(app.path.clone(), name.to_owned());
        }
    }
}

// The catalog already groups processes by executable. Match the console's
// open apps, including silent assignments. Saved paths alone never add icons.
fn groups(apps: &[App], previous: &Icons) -> Icons {
    std::array::from_fn(|i| {
        let members: Vec<_> = apps
            .iter()
            .filter(|app| app.outputs.contains(&SOURCES[i]) && local_exe(&app.path))
            .collect();
        if members.is_empty() {
            return None;
        }
        if let Some(old) = &previous[i]
            && old
                .iter()
                .map(|app| app.path.as_str())
                .eq(members.iter().map(|app| app.path.as_str()))
        {
            return Some(old.clone());
        }
        Some(
            members
                .into_iter()
                .map(|member| {
                    let path = &member.path;
                    let rgba = member
                        .icon
                        .clone()
                        .or_else(|| {
                            previous
                                .iter()
                                .flatten()
                                .flat_map(|group| group.iter())
                                .find(|app| &app.path == path)
                                .map(|app| app.rgba.clone())
                        })
                        .or_else(|| icon_pixels(path))
                        .unwrap_or_default();
                    AppIcon {
                        path: path.clone(),
                        name: member.name.clone(),
                        rgba,
                    }
                })
                .collect(),
        )
    })
}

fn load(file: &Path) -> Choices {
    let mut saved: Choices = fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    saved.retain(|path, source| {
        let Some(name) = saved_source(source) else {
            return false;
        };
        name.clone_into(source);
        local_exe(path)
    });
    saved
}

fn save(file: &Path, choices: &Choices) {
    // The Windows preference is authoritative even in a read-only installation.
    let Ok(data) = serde_json::to_vec_pretty(choices) else {
        return;
    };
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    if fs::write(&tmp, data)
        .and_then(|_| fs::rename(&tmp, file))
        .is_err()
    {
        let _ = fs::remove_file(tmp);
    }
}

pub(super) fn refresh(
    devices: &[Endpoint],
    apps: &mut [App],
    cleared: Option<&str>,
    policy_available: bool,
) {
    let Ok(mut cache) = CHOICES.lock() else {
        return;
    };
    let file = data_path("IconesApplications.json");
    let previous = cache.get_or_insert_with(|| load(&file));
    let mut choices = previous.clone();
    choices.retain(|path, _| Path::new(path).is_file());
    if policy_available {
        reconcile(&mut choices, apps, devices, cleared);
    }
    // Windows may not expose an existing preference until the first stream.
    // Display the last known choice without writing it back automatically.
    for app in apps.iter_mut() {
        if app.actual.is_empty()
            && !app.waiting
            && app.selected == Some(Destination::Default)
            && let Some(source) = choices.get(&app.path)
            && let Some(name) = SOURCES.into_iter().find(|&n| n == source)
        {
            app.selected = Some(Destination::Ondes(name));
            app.outputs.push(name);
        }
    }
    if choices != *previous {
        save(&file, &choices);
        *previous = choices;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_audio::{Selection, Session, app_name};

    fn silent(path: &str, name: &'static str) -> App {
        App {
            name: app_name(path),
            path: path.into(),
            icon: None,
            active: false,
            window: true,
            waiting: true,
            actual: String::new(),
            outputs: vec![name],
            selected: Some(Destination::Ondes(name)),
            detail: String::new(),
            selection: None,
        }
    }

    #[test]
    fn silent_choice_follows_reassignment_and_can_be_cancelled_before_playback() {
        let mut choices = Choices::new();
        let mut app = silent(r"C:\Music\Player.exe", SOURCES[3]);
        reconcile(&mut choices, std::slice::from_ref(&app), &[], None);
        assert_eq!(choices[&app.path], SOURCES[3]);
        app.selected = Some(Destination::Ondes(SOURCES[2]));
        reconcile(&mut choices, std::slice::from_ref(&app), &[], None);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[&app.path], SOURCES[2]);
        app.selected = Some(Destination::Default);
        app.waiting = false;
        reconcile(&mut choices, std::slice::from_ref(&app), &[], None);
        assert_eq!(choices[&app.path], SOURCES[2]);
        reconcile(&mut choices, &[app], &[], Some(r"C:\music\player.exe"));
        assert!(choices.is_empty());
    }

    #[test]
    fn closed_apps_leave_aux_without_losing_their_preferences() {
        let name = SOURCES[1];
        let mut choices = Choices::new();
        let mut apps = [
            silent(r"C:\A\Player.exe", name),
            silent(r"C:\B\Chat.exe", name),
        ];
        for app in &mut apps {
            app.icon = Some(vec![1; 4096]);
            app.waiting = false;
        }
        reconcile(&mut choices, &apps, &[], None);
        let both = groups(&apps, &Icons::default());
        assert_eq!(both[1].as_ref().unwrap().len(), 2);
        let one = groups(&apps[..1], &both);
        let remaining = one[1].as_ref().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].name, "Player");
        let none = groups(&[], &one);
        assert!(none[1].is_none());
        assert_eq!(choices.len(), 2);
        let mut b = silent(r"C:\B\CHAT.exe", name);
        b.icon = Some(vec![2; 4096]);
        b.active = true;
        b.actual = name.into();
        b.waiting = false;
        b.selected = Some(Destination::Default);
        reconcile(&mut choices, std::slice::from_ref(&b), &[], None);
        let reopened = groups(&[b], &none);
        assert_eq!(reopened[1].as_ref().unwrap().len(), 1);
        assert_eq!(reopened[1].as_ref().unwrap()[0].name, "CHAT");
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[&apps[0].path], name);
    }

    #[test]
    fn volume_and_sends_share_refreshes_and_follow_a_silent_app_between_strips() {
        let (tx, rx) = mpsc::channel();
        let worker = Arc::new(tx);
        let mut view = Notifications {
            worker: Arc::downgrade(&worker),
            ..Default::default()
        };
        let mut player = silent(r"C:\Music\Player.exe", SOURCES[1]);
        player.icon = Some(vec![1; 4096]);
        player.waiting = false;
        let start = Instant::now();
        view.publish(groups(std::slice::from_ref(&player), &view.groups), start);
        let aux = view.read(1, None, start).unwrap();
        assert_eq!(aux[0].name, "Player");
        assert!(rx.try_recv().is_err());

        // A held fader keeps its image. A newly opened notice never flashes
        // the old assignment, even during a burst of simultaneous sends.
        let due = start + LIVE_REFRESH;
        for _ in 0..64 {
            assert!(Arc::ptr_eq(&view.read(1, Some(&aux), due).unwrap(), &aux));
            assert!(view.read(1, None, due).unwrap().is_empty());
            assert!(view.read(2, Some(&aux), due).unwrap().is_empty());
        }
        assert!(matches!(rx.try_recv(), Ok(None)));
        assert!(rx.try_recv().is_err());

        player.outputs = vec![SOURCES[2]];
        player.selected = Some(Destination::Ondes(SOURCES[2]));
        player.icon = None;
        view.publish(groups(&[player], &view.groups), due);
        assert!(view.read(1, Some(&aux), due).unwrap().is_empty());
        let extra = view.read(2, None, due).unwrap();
        assert_eq!(extra[0].name, "Player");
        assert_eq!(extra[0].rgba[0], 1);
        let later = due + LIVE_REFRESH;
        assert!(Arc::ptr_eq(
            &view.read(2, Some(&extra), later).unwrap(),
            &extra
        ));
        assert!(matches!(rx.try_recv(), Ok(None)));
        view.publish(Icons::default(), later);
        assert!(view.read(2, Some(&extra), later).unwrap().is_empty());
        drop(worker);
        assert!(view.read(2, None, later).is_none());
    }

    #[test]
    fn groups_reuse_pixels_by_path_across_scans_reordering_and_role_changes() {
        let mut a = silent(r"C:\A\Edge.exe", SOURCES[1]);
        let mut b = silent(r"C:\B\Plex.exe", SOURCES[1]);
        a.icon = Some(vec![1; 4096]);
        b.icon = Some(vec![2; 4096]);
        let mut apps = [a, b];
        let first = groups(&apps, &Icons::default());
        for app in &mut apps {
            app.icon = None;
        }
        let same = groups(&apps, &first);
        let icons = |i: usize| same[i].as_ref().unwrap();
        assert!(Arc::ptr_eq(first[1].as_ref().unwrap(), icons(1)));
        assert_eq!(icons(1).len(), 2);
        apps.swap(0, 1);
        apps[0].outputs.push(SOURCES[4]);
        let updated = groups(&apps, &same);
        let both = updated[1].as_ref().unwrap();
        assert_eq!(both[0].name, "Plex");
        assert_eq!(both[0].rgba[0], 2);
        assert_eq!(both[1].rgba[0], 1);
        assert_eq!(updated[4].as_ref().unwrap()[0].rgba[0], 2);
        assert!(updated[0].is_none());
    }

    #[test]
    fn two_explicit_roles_and_default_communications_identify_the_display_app() {
        let devices = SOURCES.map(|name| Endpoint {
            id: format!("id-{name}"),
            name: format!("{name} (Synchronous Audio Router)"),
            capture: false,
        });
        let mut app = silent(r"C:\Chat\Dorion.exe", SOURCES[2]);
        app.selected = None;
        app.waiting = false;
        app.selection = Some(Selection {
            session: Session {
                pid: 1,
                created: 1,
                path: r"C:\WebView\msedgewebview2.exe".into(),
                display_path: app.path.clone(),
                endpoint: None,
                active: false,
            },
            before: [
                Some(devices[2].id.clone()),
                Some(devices[2].id.clone()),
                None,
            ],
        });
        assert_eq!(explicit(&app, &devices), Some(SOURCES[2]));
        app.selection.as_mut().unwrap().before[2] = Some(devices[1].id.clone());
        assert_eq!(explicit(&app, &devices), None);
    }

    #[test]
    fn cached_icons_follow_renamed_sources_and_exclude_reserved_buses() {
        let file = std::env::temp_dir().join(format!("legacy-icons-{}.json", std::process::id()));
        let path = r"C:\Music\Player.exe";
        let choices = [
            (path.to_owned(), "Ondes MIX 2".into()),
            (r"C:\Other\Chat.exe".into(), "Ondes Send B1".into()),
            (r"C:\Other\Calls.exe".into(), "RustMeeter Micro B1".into()),
        ]
        .into();
        save(&file, &choices);
        let loaded = load(&file);
        fs::remove_file(file).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[path], "RustMeeter MIX 2");
    }

    #[test]
    fn local_hints_survive_restart_and_exclude_network_paths_and_generic_hosts() {
        let file = std::env::temp_dir().join(format!("ondes-icons-{}.json", std::process::id()));
        let path = r"C:\A\Player.exe";
        let choices = [
            path,
            r"\\server\share\player.exe",
            "relative.exe",
            r"C:\WebView\msedgewebview2.exe",
        ]
        .map(|s| (s.to_string(), SOURCES[4].to_string()))
        .into();
        save(&file, &choices);
        let loaded = load(&file);
        fs::remove_file(file).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[path], SOURCES[4]);
    }
}
