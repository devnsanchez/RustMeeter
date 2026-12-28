//! Processes in this Windows session, regardless of playback or window state.
use crate::overlay::apps;
use std::collections::{HashMap, HashSet};
use windows::Win32::{
    Foundation::{BOOL, CloseHandle, ERROR_NO_MORE_FILES, HWND, LPARAM, TRUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        RemoteDesktop::{
            ProcessIdToSessionId, WTS_CURRENT_SERVER_HANDLE, WTSEnumerateProcessesW, WTSFreeMemory,
        },
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible,
    },
};

#[derive(Debug)]
pub(super) struct Running {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    // Keep an entry even when Windows won't grant limited query rights.
    pub info: Option<(String, u64)>,
    pub window: bool,
}

fn session_id(pid: u32) -> windows::core::Result<u32> {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(pid, &mut session) }?;
    Ok(session)
}

// Get session IDs in bulk, including processes that cannot be opened
// individually. Fall back to the per-PID API if this service isn't available.
fn session_ids() -> HashMap<u32, u32> {
    let mut ids = HashMap::new();
    let mut entries = std::ptr::null_mut();
    let mut count = 0;
    unsafe {
        if WTSEnumerateProcessesW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut entries, &mut count).is_ok()
            && !entries.is_null()
        {
            // WTS owns an array of count records until the WTSFreeMemory call.
            for entry in std::slice::from_raw_parts(entries, count as usize) {
                ids.insert(entry.ProcessId, entry.SessionId);
            }
            WTSFreeMemory(entries.cast());
        }
    }
    ids
}

fn main_windows() -> HashSet<u32> {
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        // EnumWindows calls us synchronously with a pointer to the local set.
        // A minimized window still has WS_VISIBLE. No titles are needed.
        unsafe {
            if IsWindowVisible(hwnd).as_bool() && GetWindow(hwnd, GW_OWNER) == HWND::default() {
                let mut pid = 0;
                if GetWindowThreadProcessId(hwnd, Some(&mut pid)) != 0 {
                    (*(data.0 as *mut HashSet<u32>)).insert(pid);
                }
            }
        }
        TRUE
    }
    let mut pids = HashSet::new();
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(std::ptr::from_mut(&mut pids) as isize)) };
    pids
}

fn running(entry: &PROCESSENTRY32W, window: bool) -> Running {
    let pid = entry.th32ProcessID;
    let name = entry
        .szExeFile
        .split(|&ch| ch == 0)
        .next()
        .unwrap_or_default();
    Running {
        pid,
        parent: entry.th32ParentProcessID,
        name: String::from_utf16_lossy(name),
        info: apps::process_info(pid),
        window,
    }
}

pub(super) fn list() -> Result<Vec<Running>, String> {
    let failure = |e| format!("Impossible de lister les applications Windows · {e}");
    let own_pid = std::process::id();
    let own_session = session_id(own_pid).map_err(failure)?;
    let sessions = session_ids();
    let windows = main_windows();
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(failure)?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut processes = Vec::new();
    let mut next = unsafe { Process32FirstW(snapshot, &mut entry) };
    while next.is_ok() {
        let pid = entry.th32ProcessID;
        if pid != 0 && pid != own_pid {
            let window = windows.contains(&pid);
            let session = sessions.get(&pid).copied().or_else(|| session_id(pid).ok());
            // A main window on the current desktop also proves membership
            // if both session queries failed for this protected process.
            if session.map_or(window, |id| id == own_session) {
                processes.push(running(&entry, window));
            }
        }
        next = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    let _ = unsafe { CloseHandle(snapshot) };
    if let Err(e) = next
        && e.code() != windows::core::HRESULT::from_win32(ERROR_NO_MORE_FILES.0)
    {
        return Err(failure(e));
    }
    Ok(processes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inaccessible_background_app_keeps_its_executable_and_parent() {
        let mut entry = PROCESSENTRY32W {
            th32ProcessID: u32::MAX,
            th32ParentProcessID: 29,
            ..Default::default()
        };
        for (dest, ch) in entry
            .szExeFile
            .iter_mut()
            .zip("Écoute.exe\0suffixe".encode_utf16())
        {
            *dest = ch;
        }
        let app = running(&entry, false);
        assert_eq!(app.name, "Écoute.exe");
        assert_eq!(app.parent, 29);
        assert!(!app.window);
        assert!(app.info.is_none());
    }

    #[test]
    fn inventory_includes_our_silent_test_runner_but_excludes_ourselves() {
        let pid = std::process::id();
        let runner = apps::parent_ids()[&pid];
        let apps = list().unwrap();
        assert!(!apps.iter().any(|a| a.pid == 0 || a.pid == pid));
        if session_id(runner).ok() == session_id(pid).ok() {
            assert!(apps.iter().any(|a| a.pid == runner));
        }
    }
}
