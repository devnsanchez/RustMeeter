//! Read-only WASAPI helpers shared by the overlay and application list.
use crate::endpoints::{self, LOOPBACK};
use std::{collections::HashMap, path::Path};
use windows::{
    Win32::{
        Devices::Properties::DEVPKEY_Device_FriendlyName,
        Foundation::{CloseHandle, FILETIME, HANDLE, S_FALSE, S_OK, STILL_ACTIVE},
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory,
            WICConvertBitmapSource,
        },
        Media::Audio::{
            AudioSessionStateActive, DEVICE_STATE_ACTIVE, IAudioSessionControl,
            IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceCollection,
            IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
        },
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, STGM_READ,
            },
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::{
            Shell::{PropertiesSystem::PROPERTYKEY, SHDefExtractIconW},
            WindowsAndMessaging::{DestroyIcon, HICON},
        },
    },
    core::{BSTR, HSTRING, Interface, PWSTR},
};

pub(crate) struct AppIcon {
    pub path: String,
    pub name: String,
    pub rgba: Vec<u8>,
}

// Keep COM interfaces scoped inside the apartment, including early exits.
struct Apartment;
impl Apartment {
    fn enter() -> Option<Self> {
        // S_OK and S_FALSE both require a matching CoUninitialize.
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok() {
            Some(Self)
        } else {
            None
        }
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub(super) fn resolve(input: &str) -> Option<AppIcon> {
    let target = input.strip_prefix(LOOPBACK)?;
    let _com = Apartment::enter()?;
    let exe = active_app(&render_device(target)?)?;
    let name = Path::new(&exe).file_stem()?.to_str()?.to_owned();
    let rgba = icon_pixels(&exe)?;
    Some(AppIcon {
        path: exe,
        name,
        rgba,
    })
}

pub(crate) fn render_devices() -> windows::core::Result<IMMDeviceCollection> {
    let api: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) }?;
    unsafe { api.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
}

pub(crate) fn device_name(device: &IMMDevice) -> Option<String> {
    let key = PROPERTYKEY {
        fmtid: DEVPKEY_Device_FriendlyName.fmtid,
        pid: DEVPKEY_Device_FriendlyName.pid,
    };
    let value = unsafe { device.OpenPropertyStore(STGM_READ).ok()?.GetValue(&key) }.ok()?;
    Some(BSTR::try_from(&value).ok()?.to_string())
}

fn render_device(target: &str) -> Option<IMMDevice> {
    let devices = render_devices().ok()?;
    let mut matched = None;
    for i in 0..unsafe { devices.GetCount() }.ok()? {
        let device = unsafe { devices.Item(i) }.ok()?;
        let name = device_name(&device)?;
        if !endpoints::legacy(&name) && endpoints::identify(&name).unwrap_or(&name) == target {
            if matched.is_some() {
                return None;
            }
            matched = Some(device);
        }
    }
    matched
}

// Skip system sounds and our own sessions. Ambiguous owners invalidate a
// single-app icon but only exclude that one session from the application list.
pub(crate) fn session_pid(session: &IAudioSessionControl) -> Result<Option<u32>, ()> {
    let session: IAudioSessionControl2 = session.cast().map_err(|_| ())?;
    match unsafe { session.IsSystemSoundsSession() } {
        S_OK => return Ok(None),
        S_FALSE => {}
        _ => return Err(()),
    }
    // The generated GetProcessId wrapper discards the distinction between
    // S_OK and AUDCLNT_S_NO_SINGLE_PROCESS. Only trust a single owner.
    let mut pid = 0;
    let status = unsafe { (session.vtable().GetProcessId)(session.as_raw(), &mut pid) };
    if status != S_OK || pid == 0 {
        return Err(());
    }
    Ok((pid != std::process::id()).then_some(pid))
}

fn active_app(device: &IMMDevice) -> Option<String> {
    let manager: IAudioSessionManager2 =
        unsafe { device.Activate(CLSCTX_INPROC_SERVER, None) }.ok()?;
    let sessions = unsafe { manager.GetSessionEnumerator() }.ok()?;
    let mut paths = Vec::new();
    let parents = std::cell::OnceCell::new();
    for i in 0..unsafe { sessions.GetCount() }.ok()? {
        let session = unsafe { sessions.GetSession(i) }.ok()?;
        if unsafe { session.GetState() }.ok()? != AudioSessionStateActive {
            continue;
        }
        if let Some(pid) = session_pid(&session).ok()? {
            paths.push(app_path(pid, process_info, |child| {
                parents.get_or_init(parent_ids).get(&child).copied()
            })?);
        }
    }
    unique_app(paths)
}

pub(crate) fn external_app(path: &str) -> bool {
    Path::new(path).file_name().is_some_and(|s| {
        !s.eq_ignore_ascii_case("RustMeeter.exe") && !s.eq_ignore_ascii_case("Ondes.exe")
    })
}

fn unique_app(paths: Vec<String>) -> Option<String> {
    let mut apps = paths.into_iter().filter(|p| external_app(p));
    let first = apps.next()?;
    apps.all(|path| path.eq_ignore_ascii_case(&first))
        .then_some(first)
}

// The audio client of a WebView2 application (e.g. Dorion) belongs to its
// embedded browser. Only follow that specific runtime, never an arbitrary
// process tree. Reject missing parents and PIDs reused after a child started.
pub(crate) fn app_path(
    mut pid: u32,
    info: impl Fn(u32) -> Option<(String, u64)>,
    parent: impl Fn(u32) -> Option<u32>,
) -> Option<String> {
    let mut latest = u64::MAX;
    for _ in 0..8 {
        let (path, created) = info(pid)?;
        if created > latest {
            return None;
        }
        if !Path::new(&path)
            .file_name()?
            .eq_ignore_ascii_case("msedgewebview2.exe")
        {
            return Some(path);
        }
        latest = created;
        pid = parent(pid)?;
    }
    None
}

pub(crate) fn parent_ids() -> HashMap<u32, u32> {
    let mut ids = HashMap::new();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return ids;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    unsafe {
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next.is_ok() {
            ids.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    ids
}

pub(crate) struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Process {
    pub(crate) fn open(pid: u32) -> Option<Self> {
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .ok()
            .map(Self)
    }

    pub(crate) fn info(&self) -> Option<(String, u64)> {
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        let mut code = 0;
        unsafe {
            QueryFullProcessImageNameW(
                self.0,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut len,
            )
            .ok()?;
            GetProcessTimes(self.0, &mut start, &mut end, &mut kernel, &mut user).ok()?;
            GetExitCodeProcess(self.0, &mut code).ok()?;
        }
        if code != STILL_ACTIVE.0 as u32 {
            return None;
        }
        let created = u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime);
        Some((String::from_utf16(&path[..len as usize]).ok()?, created))
    }
}

pub(crate) fn process_info(pid: u32) -> Option<(String, u64)> {
    Process::open(pid)?.info()
}

pub(crate) fn icon_pixels(exe: &str) -> Option<Vec<u8>> {
    const SIZE: u32 = 32;
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let mut icon = HICON::default();
    let status =
        unsafe { SHDefExtractIconW(&HSTRING::from(exe), 0, 0, Some(&mut icon), None, SIZE) };
    if status != S_OK || icon.is_invalid() {
        return None;
    }
    let bitmap = unsafe { factory.CreateBitmapFromHICON(icon) };
    let _ = unsafe { DestroyIcon(icon) };
    let bitmap = bitmap.ok()?;
    let source = unsafe { WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &bitmap) }.ok()?;
    let mut rgba = vec![0; (SIZE * SIZE * 4) as usize];
    unsafe { source.CopyPixels(std::ptr::null(), SIZE * 4, &mut rgba) }.ok()?;
    rgba.as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] > 0)
        .then_some(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webview_belongs_to_its_host_only_while_the_process_chain_is_valid() {
        let info = |id| match id {
            1 => Some(("Dorion.exe".to_owned(), 10)),
            2 => Some(("msedgewebview2.exe".to_owned(), 20)),
            3 => Some(("MsEdgeWebView2.exe".to_owned(), 30)),
            4 => Some(("Other.exe".to_owned(), 40)),
            _ => None,
        };
        assert_eq!(
            app_path(3, info, |id| Some(id - 1)).as_deref(),
            Some("Dorion.exe")
        );
        assert_eq!(app_path(2, info, |_| Some(4)), None);
        assert_eq!(app_path(2, info, |_| None), None);
        assert_eq!(app_path(2, info, |_| Some(2)), None);
        assert_eq!(
            app_path(4, info, |_| panic!()).as_deref(),
            Some("Other.exe")
        );
    }

    #[test]
    fn uses_one_executable_across_sessions_and_excludes_the_mixer() {
        let app = r"C:\Apps\Player.exe";
        assert_eq!(unique_app(vec!["Ondes.exe".into()]), None);
        assert_eq!(unique_app(vec![r"C:\Apps\RustMeeter.exe".into()]), None);
        assert_eq!(
            unique_app(vec![
                "rustmeeter.EXE".into(),
                "ondes.exe".into(),
                app.into(),
                app.to_ascii_uppercase()
            ])
            .as_deref(),
            Some(app)
        );
        assert_eq!(
            unique_app(vec![app.into(), r"C:\Other\Player.exe".into()]),
            None
        );
        assert!(resolve("Microphone").is_none());
    }

    #[test]
    #[ignore = "Requires the Windows Explorer executable"]
    fn extracts_a_real_windows_icon() {
        let _com = Apartment::enter().unwrap();
        let exe = Path::new(&std::env::var("WINDIR").unwrap()).join("explorer.exe");
        let rgba = icon_pixels(exe.to_str().unwrap()).unwrap();
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert!(rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
    }
}
