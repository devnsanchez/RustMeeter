//! Local display hints for shared and dedicated strips. The Applications worker
//! already knows the Windows choices, even for programs without a stream.
//! No policy, shell or file calls are made from MIDI or the popup thread.
use super::{App, Destination, Endpoint, SOURCES, app_name, icon_pixels, saved_source, target};
use crate::{overlay::apps::AppIcon, profile::data_path};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Arc, Mutex, RwLock},
};

type Choices = BTreeMap<String, String>; // display executable -> RustMeeter endpoint
type Icons = [Option<Arc<[AppIcon]>>; SOURCES.len()];

// The Applications worker owns the choices. The popup only reads prepared
// groups, independently of all file access and icon extraction.
static CHOICES: Mutex<Option<Choices>> = Mutex::new(None);
static ICONS: RwLock<Icons> = RwLock::new([const { None }; SOURCES.len()]);

pub(crate) fn icons(target: &str) -> Option<Arc<[AppIcon]>> {
    let source = SOURCES.iter().position(|&s| s == target)?;
    ICONS.read().ok()?[source].clone()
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

// Follow the console's order and include the actual Windows role assignments
// as well as default playback. Remembered, closed apps come last.
fn members<'a>(choices: &'a Choices, apps: &'a [App], source: &str) -> Vec<&'a str> {
    let running = apps
        .iter()
        .filter(|app| app.outputs.contains(&source) && local_exe(&app.path))
        .map(|app| app.path.as_str());
    let remembered = choices
        .iter()
        .filter(|(_, target)| *target == source)
        .map(|(path, _)| path.as_str());
    let mut paths: Vec<&str> = Vec::new();
    for path in running.chain(remembered) {
        if !paths.iter().any(|other| other.eq_ignore_ascii_case(path)) {
            paths.push(path);
        }
    }
    paths
}

fn groups(choices: &Choices, apps: &[App], previous: &Icons) -> Icons {
    std::array::from_fn(|i| {
        let paths = members(choices, apps, SOURCES[i]);
        if paths.is_empty() {
            return None;
        }
        if let Some(old) = &previous[i]
            && old
                .iter()
                .map(|app| app.path.as_str())
                .eq(paths.iter().copied())
        {
            return Some(old.clone());
        }
        Some(
            paths
                .into_iter()
                .map(|path| {
                    let rgba = apps
                        .iter()
                        .find(|app| app.path == path)
                        .and_then(|app| app.icon.clone())
                        .or_else(|| {
                            previous
                                .iter()
                                .flatten()
                                .flat_map(|group| group.iter())
                                .find(|app| app.path == path)
                                .map(|app| app.rgba.clone())
                        })
                        .or_else(|| icon_pixels(path))
                        .unwrap_or_default();
                    AppIcon {
                        path: path.into(),
                        name: app_name(path),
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
    let Ok(old_icons) = ICONS.read().map(|icons| icons.clone()) else {
        return;
    };
    let icons = groups(&choices, apps, &old_icons);
    if let Ok(mut current) = ICONS.write() {
        *current = icons;
    }
    if choices != *previous {
        save(&file, &choices);
        *previous = choices;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_audio::{Selection, Session};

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
        assert_eq!(members(&choices, &[], SOURCES[3]), [app.path.as_str()]);
        app.selected = Some(Destination::Ondes(SOURCES[2]));
        reconcile(&mut choices, std::slice::from_ref(&app), &[], None);
        assert!(members(&choices, &[], SOURCES[3]).is_empty());
        assert_eq!(members(&choices, &[], SOURCES[2]), [app.path.as_str()]);
        app.selected = Some(Destination::Default);
        app.waiting = false;
        reconcile(&mut choices, std::slice::from_ref(&app), &[], None);
        assert_eq!(members(&choices, &[], SOURCES[2]), [app.path.as_str()]);
        reconcile(&mut choices, &[app], &[], Some(r"C:\music\player.exe"));
        assert!(choices.is_empty());
    }

    #[test]
    fn shared_lines_show_all_assignments_but_default_playback_is_not_saved() {
        let name = SOURCES[0];
        let mut choices = Choices::new();
        let a = silent(r"C:\A\Player.exe", name);
        let b = silent(r"C:\B\Chat.exe", name);
        reconcile(&mut choices, &[a, b], &[], None);
        assert_eq!(
            members(&choices, &[], name),
            [r"C:\A\Player.exe", r"C:\B\Chat.exe"]
        );
        let mut b = silent(r"C:\B\CHAT.exe", name);
        b.active = true;
        b.actual = name.into();
        b.waiting = false;
        b.selected = Some(Destination::Default);
        reconcile(&mut choices, std::slice::from_ref(&b), &[], None);
        assert_eq!(
            members(&choices, &[b], name),
            [r"C:\B\CHAT.exe", r"C:\A\Player.exe"]
        );
        assert_eq!(members(&choices, &[], name), [r"C:\A\Player.exe"]);
    }

    #[test]
    fn groups_reuse_pixels_by_path_across_scans_reordering_and_role_changes() {
        let mut a = silent(r"C:\A\Edge.exe", SOURCES[1]);
        let mut b = silent(r"C:\B\Plex.exe", SOURCES[1]);
        a.icon = Some(vec![1; 4096]);
        b.icon = Some(vec![2; 4096]);
        let mut apps = [a, b];
        let mut choices = Choices::new();
        reconcile(&mut choices, &apps, &[], None);
        let first = groups(&choices, &apps, &Icons::default());
        for app in &mut apps {
            app.icon = None;
        }
        let same = groups(&choices, &apps, &first);
        let icons = |i: usize| same[i].as_ref().unwrap();
        assert!(Arc::ptr_eq(first[1].as_ref().unwrap(), icons(1)));
        assert_eq!(icons(1).len(), 2);
        apps.swap(0, 1);
        apps[0].outputs.push(SOURCES[4]);
        let updated = groups(&choices, &apps, &same);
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
        assert_eq!(members(&loaded, &[], "RustMeeter MIX 2"), [path]);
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
        assert_eq!(members(&loaded, &[], SOURCES[4]), [path]);
    }
}
