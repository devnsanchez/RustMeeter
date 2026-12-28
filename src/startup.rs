//! The user's Startup shortcut is the source of truth. Never change it when
//! loading, resetting or copying Preferences.json to another installation.
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{BOOLEAN, GENERIC_READ, HANDLE, RPC_E_CHANGED_MODE},
        Storage::FileSystem::{
            DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FileDispositionInfo, MoveFileW,
            SetFileInformationByHandle,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateGuid, CoCreateInstance,
            CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, IPersistStream,
        },
        UI::Shell::{
            FOLDERID_Startup, IShellLinkW, KF_FLAG_DEFAULT, SHCreateMemStream,
            SHGetKnownFolderPath, ShellLink,
        },
    },
    core::{HSTRING, Interface},
};

const NAME: &str = "RustMeeter.lnk";
const ARG: &str = "--autostart";
type ResultOf<T> = Result<T, Box<dyn std::error::Error>>;

pub(crate) fn enabled() -> Result<bool, String> {
    shortcut(None)
}

pub(crate) fn set_enabled(enabled: bool) -> Result<(), String> {
    shortcut(Some(enabled)).map(|_| ())
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn apartment() -> ResultOf<Option<Apartment>> {
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if init == RPC_E_CHANGED_MODE {
        // The caller already owns a different apartment.
        return Ok(None);
    }
    init.ok()?;
    Ok(Some(Apartment))
}

fn shortcut(change: Option<bool>) -> Result<bool, String> {
    fn run(change: Option<bool>) -> ResultOf<bool> {
        let _apartment = apartment()?;
        let raw = unsafe { SHGetKnownFolderPath(&FOLDERID_Startup, KF_FLAG_DEFAULT, None)? };
        let dir = PathBuf::from(OsString::from_wide(unsafe { raw.as_wide() }));
        unsafe { CoTaskMemFree(Some(raw.as_ptr().cast())) };
        update(&dir.join(NAME), &std::env::current_exe()?, change)
    }
    run(change).map_err(|e| format!("Démarrage Windows · {e}"))
}

fn shell_link() -> ResultOf<IShellLinkW> {
    Ok(unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? })
}

fn create(path: &Path, exe: &Path) -> ResultOf<()> {
    let link = shell_link()?;
    let target = HSTRING::from(exe);
    let dir = exe
        .parent()
        .ok_or("Emplacement du programme introuvable.")?;
    let file: IPersistFile = link.cast()?;
    unsafe {
        link.SetPath(&target)?;
        link.SetArguments(&HSTRING::from(ARG))?;
        link.SetWorkingDirectory(&HSTRING::from(dir))?;
        link.SetIconLocation(&target, 0)?;
    }
    // IPersistFile::Save overwrites an existing file. Stage it outside Startup
    // and publish with MoveFileW, which refuses to replace a concurrent edit.
    let id = unsafe { CoCreateGuid()? };
    let tmp = std::env::temp_dir().join(format!("RustMeeter-{id:?}.lnk"));
    let result = unsafe {
        let source = HSTRING::from(tmp.as_path());
        file.Save(&source, false)
            .and_then(|_| MoveFileW(&source, &HSTRING::from(path)))
    };
    if let Err(e) = result {
        let _ = fs::remove_file(tmp);
        return Err(e.into());
    }
    Ok(())
}

fn read_owned(path: &Path, exe: &Path, removing: bool) -> ResultOf<Option<File>> {
    let mut file = match OpenOptions::new()
        .read(true)
        .access_mode(GENERIC_READ.0 | if removing { DELETE.0 } else { 0 })
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || meta.len() > 1024 * 1024 {
        return Err("Raccourci inhabituel, fichier conservé.".into());
    }
    // Decode the bytes of this locked file, without resolving or launching it.
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let link = shell_link()?;
    let stream = unsafe { SHCreateMemStream(Some(&bytes)) }.ok_or("Raccourci illisible.")?;
    let mut target = vec![0; 32768];
    let mut args = vec![0; 32768];
    unsafe {
        link.cast::<IPersistStream>()?.Load(&stream)?;
        link.GetPath(&mut target, std::ptr::null_mut(), 0)?;
        link.GetArguments(&mut args)?;
    }
    let text = |s: &[u16]| OsString::from_wide(s.split(|&v| v == 0).next().unwrap_or_default());
    if !text(&target).eq_ignore_ascii_case(exe.as_os_str()) || text(&args) != ARG {
        return Err("RustMeeter.lnk vise une autre installation ou utilise d’autres options. Raccourci conservé.".into());
    }
    Ok(Some(file))
}

fn update(path: &Path, exe: &Path, change: Option<bool>) -> ResultOf<bool> {
    let owned = read_owned(path, exe, change == Some(false))?;
    let Some(want) = change else {
        return Ok(owned.is_some());
    };
    match (want, owned) {
        (true, None) => create(path, exe)?,
        (false, Some(file)) => {
            // Delete only the handle that was checked. A path-based removal
            // could target a replacement shortcut between the check and unlink.
            let info = FILE_DISPOSITION_INFO {
                DeleteFile: BOOLEAN(1),
            };
            unsafe {
                SetFileInformationByHandle(
                    HANDLE(file.as_raw_handle() as isize),
                    FileDispositionInfo,
                    std::ptr::from_ref(&info).cast(),
                    size_of_val(&info) as u32,
                )?;
            }
        }
        _ => return Ok(want),
    }
    if read_owned(path, exe, false)?.is_some() != want {
        return Err("Le raccourci de démarrage a changé. Vérifie le dossier Démarrage.".into());
    }
    Ok(want)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_shortcut_round_trip_and_foreign_target_protection() -> ResultOf<()> {
        let _apartment = apartment()?;
        let id = unsafe { CoCreateGuid()? };
        let dir = std::env::temp_dir().join(format!("RustMeeter essai séparé {id:?}"));
        fs::create_dir(&dir)?;
        let path = dir.join(NAME);
        let exe = std::env::current_exe()?;
        assert!(!update(&path, &exe, None)?);
        assert!(update(&path, &exe, Some(true))?);
        let bytes = fs::read(&path)?;
        assert!(update(&path, &exe, Some(true))?);
        assert!(update(&path, &exe, None)?);
        let other = dir.join("RustMeeter.exe");
        for change in [None, Some(true), Some(false)] {
            assert!(update(&path, &other, change).is_err());
            assert_eq!(fs::read(&path)?, bytes);
        }
        assert!(!update(&path, &exe, Some(false))?);
        assert!(!path.try_exists()?);
        assert!(!update(&path, &exe, Some(false))?);
        fs::write(&path, b"invalid")?;
        assert!(update(&path, &exe, Some(true)).is_err());
        assert!(update(&path, &exe, Some(false)).is_err());
        assert_eq!(fs::read(&path)?, b"invalid");
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }
}
