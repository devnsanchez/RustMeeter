//! Read-only inventory on the routing worker's MTA. Only render endpoints
//! are enumerated, including physical outputs and inactive audio sessions.
use crate::{
    overlay::apps,
    windows_audio::{Endpoint, device_id},
};
use std::{cell::OnceCell, collections::HashMap};
use windows::Win32::{
    Media::Audio::{
        AudioSessionStateActive as ACTIVE, AudioSessionStateInactive as INACTIVE,
        IAudioSessionManager2, IMMDevice,
    },
    System::Com::CLSCTX_INPROC_SERVER,
};

#[derive(Clone, Debug)]
pub(super) struct Session {
    pub pid: u32,
    pub created: u64,
    pub path: String,
    // A WebView2 host provides a recognisable icon and label. Windows routes
    // by the actual audio owner above, never by the display process.
    pub display_path: String,
    // None until the process opens its first playback stream.
    pub endpoint: Option<String>,
    pub active: bool,
}

impl Session {
    // A PID from an earlier scan may already belong to a different process.
    // Hold the validated process object until the policy operation is over.
    pub(super) fn pin(&self) -> Result<impl Drop + use<>, String> {
        let process = apps::Process::open(self.pid)
            .filter(|p| {
                p.info()
                    .is_some_and(|(path, created)| created == self.created && path == self.path)
            })
            .ok_or("L’application a changé ou s’est fermée. Actualise la liste.")?;
        Ok(process)
    }
}

pub(super) fn scan() -> Result<(Vec<Endpoint>, Vec<Session>), String> {
    let failure = |e| format!("Impossible de lister les sorties Windows · {e}");
    let devices = apps::render_devices().map_err(failure)?;
    let mut endpoints = Vec::new();
    let mut sessions = Vec::new();
    let parents = OnceCell::new();
    for i in 0..unsafe { devices.GetCount() }.map_err(failure)? {
        let Ok(device) = (unsafe { devices.Item(i) }) else {
            continue;
        };
        let Ok(id) = device_id(&device) else {
            continue;
        };
        let name = apps::device_name(&device).unwrap_or_else(|| "Sortie inconnue".into());
        // A disappearing endpoint, inaccessible process or faulty driver
        // must not hide sessions on other devices or disable this target.
        collect(&device, &id, &parents, &mut sessions);
        endpoints.push(Endpoint {
            id,
            name,
            capture: false,
        });
    }
    Ok((endpoints, sessions))
}

fn collect(
    device: &IMMDevice,
    endpoint: &str,
    parents: &OnceCell<HashMap<u32, u32>>,
    result: &mut Vec<Session>,
) {
    let Ok(manager) =
        (unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_INPROC_SERVER, None) })
    else {
        return;
    };
    let Ok(list) = (unsafe { manager.GetSessionEnumerator() }) else {
        return;
    };
    for i in 0..unsafe { list.GetCount() }.unwrap_or_default() {
        let Ok(session) = (unsafe { list.GetSession(i) }) else {
            continue;
        };
        let active = match unsafe { session.GetState() } {
            Ok(ACTIVE) => true,
            Ok(INACTIVE) => false,
            _ => continue,
        };
        let Ok(Some(pid)) = apps::session_pid(&session) else {
            continue;
        };
        let Some((path, created)) = apps::process_info(pid) else {
            continue;
        };
        let display_path = apps::app_path(
            pid,
            |id| {
                if id == pid {
                    Some((path.clone(), created))
                } else {
                    apps::process_info(id)
                }
            },
            |child| parents.get_or_init(apps::parent_ids).get(&child).copied(),
        )
        .unwrap_or_else(|| path.clone());
        if apps::external_app(&path) && apps::external_app(&display_path) {
            result.push(Session {
                pid,
                created,
                path,
                display_path,
                endpoint: Some(endpoint.into()),
                active,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_checks_the_audio_executable_and_birth_time_even_for_a_known_pid() {
        let pid = std::process::id();
        let (path, created) = apps::process_info(pid).unwrap();
        let mut session = Session {
            pid,
            created,
            path: path.clone(),
            display_path: "Dorion.exe".into(),
            endpoint: Some("mix".into()),
            active: false,
        };
        let _guard = session.pin().unwrap();
        session.created += 1;
        assert!(session.pin().is_err());
        session.created = created;
        session.path.clone_from(&session.display_path);
        assert!(session.pin().is_err());
        session.path = path;
        session.pid = 0;
        assert!(session.pin().is_err());
    }
}
