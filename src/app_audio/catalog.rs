//! Join the desktop inventory with playback. A process can own zero, one or
//! many streams. Neither an audio stream nor an open window is required.
use super::{
    App, Destination, Endpoint, Preference, SOURCES, Selection, Session, app_name, endpoint_label,
    processes::Running, selected,
};
use crate::overlay::apps;
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
struct Group {
    path: String,
    window: bool,
    clients: Vec<Session>,
}

fn groups(running: Vec<Running>, sessions: Vec<Session>) -> Vec<Group> {
    let processes: HashMap<_, _> = running.iter().map(|p| (p.pid, p)).collect();
    let mut groups = BTreeMap::<String, Group>::new();
    for p in &running {
        let Some((path, created)) = &p.info else {
            // Protected processes remain visible but have no writable identity.
            let group = groups.entry(p.name.to_lowercase()).or_default();
            group.path.clone_from(&p.name);
            group.window |= p.window;
            continue;
        };
        let display = apps::app_path(
            p.pid,
            |id| processes.get(&id)?.info.clone(),
            |id| Some(processes.get(&id)?.parent),
        )
        .unwrap_or_else(|| path.clone());
        let group = groups.entry(display.to_lowercase()).or_default();
        group.window |= p.window;
        group.path.clone_from(&display);
        group.clients.push(Session {
            pid: p.pid,
            created: *created,
            path: path.clone(),
            display_path: display,
            endpoint: None,
            active: false,
        });
    }
    for s in sessions {
        // Never mix in a session from another desktop or a recycled PID.
        if processes
            .get(&s.pid)
            .and_then(|p| p.info.as_ref())
            .is_some_and(|(path, created)| *created == s.created && path == &s.path)
            && let Some(group) = groups.get_mut(&s.display_path.to_lowercase())
        {
            group.clients.push(s);
        }
    }
    for group in groups.values_mut() {
        // Prefer the actual audio owner. For a silent app prefer its main
        // process to a helper, then the oldest instance of the same exe.
        group.clients.sort_by_key(|s| {
            (
                !s.active,
                s.endpoint.is_none(),
                s.path != s.display_path,
                !processes[&s.pid].window,
                s.created,
                s.pid,
            )
        });
    }
    groups.into_values().collect()
}

pub(super) fn rows(
    devices: &[Endpoint],
    running: Vec<Running>,
    sessions: Vec<Session>,
    mut read: impl FnMut(&Session) -> Result<Preference, String>,
) -> Vec<App> {
    let mut apps = Vec::new();
    for group in groups(running, sessions) {
        let first = group.clients.first();
        let active = first.is_some_and(|s| s.active);
        let mut playing: Vec<_> = group
            .clients
            .iter()
            .filter(|s| s.active == active)
            .filter_map(|s| s.endpoint.as_deref())
            .map(|id| endpoint_label(devices, id))
            .collect();
        playing.sort();
        playing.dedup();
        let name = app_name(&group.path);
        let mut outputs = Vec::new();
        let mut detail = String::new();
        let mut choice = None;
        let mut selection = None;
        if let Some(client) = first {
            let result = if apps::external_app(&client.path) && apps::external_app(&group.path) {
                read(client)
            } else {
                Err("Le mixeur gère directement ses périphériques.".into())
            };
            match result {
                Ok(before) => {
                    choice = selected(devices, &before);
                    for (role, id) in ["Console", "Multimédia", "Communications"]
                        .into_iter()
                        .zip(&before)
                    {
                        let label = id
                            .as_deref()
                            .map_or_else(|| "Par défaut".into(), |id| endpoint_label(devices, id));
                        if let Some(output) = SOURCES.into_iter().find(|&n| n == label)
                            && !outputs.contains(&output)
                        {
                            outputs.push(output);
                        }
                        if choice.is_none() {
                            detail.push_str(&format!("\n{role} · {label}"));
                        }
                    }
                    selection = Some(Selection {
                        session: client.clone(),
                        before,
                    });
                }
                Err(e) => detail = e,
            }
            if client.display_path != client.path {
                detail.push_str(
                    "\nWebView2 · Windows peut partager ce choix entre plusieurs applications.",
                );
            }
        } else {
            detail.push_str("Windows ne donne pas accès à ce processus.");
        }
        // Show explicit assignments before playback, including separate role
        // preferences. For default playback show only live streams, never a
        // stale paused session left behind after switching outputs.
        if active && !matches!(choice, Some(Destination::Ondes(_))) {
            for output in SOURCES {
                if playing.iter().any(|label| label == output) && !outputs.contains(&output) {
                    outputs.push(output);
                }
            }
        }
        apps.push(App {
            name,
            path: group.path,
            icon: None,
            active,
            window: group.window,
            waiting: false,
            actual: playing.join(" + "),
            selected: choice,
            outputs,
            selection,
            detail,
        });
    }
    apps.sort_by_key(|a| {
        (
            !a.active,
            a.outputs.is_empty(),
            !a.window,
            a.actual.is_empty(),
            a.name.to_lowercase(),
        )
    });
    apps
}
