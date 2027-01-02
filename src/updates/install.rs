//! The installer must run after the mixer releases both its executable and
//! its single-instance mutex. Use a copy of this executable in a fresh local
//! directory, with a private pipe for the final, post-save confirmation.
use super::{
    github::{self, Release},
    identity::Image,
};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, Write},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{ChildStdin, Command, Stdio},
    ptr::null_mut,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ,
    },
    System::Com::{CoCreateGuid, CoTaskMemFree},
    UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_SUCCESS, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
            Threading::{
                CREATE_NO_WINDOW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
            },
        },
    },
    core::w,
};

const APP: &str = "RustMeeter.exe";
const HELPER: &str = "RustMeeter-Update.exe";
const SETUP: &str = "setup.exe";
const HANDOFF: &str = "--apply-rustmeeter-update";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPORT: &str = "result.txt";
const UNAVAILABLE: &str = "Installation Windows de RustMeeter introuvable.";
const INVALID: &str = "Vérification du programme de mise à jour impossible.";
type Result<T> = std::result::Result<T, String>;

fn local() -> Result<PathBuf> {
    // Use the shell's known folder, not a path or an executable from argv.
    let raw = unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None) }
        .map_err(|_| UNAVAILABLE)?;
    let path = PathBuf::from(OsString::from_wide(unsafe { raw.as_wide() }));
    unsafe { CoTaskMemFree(Some(raw.as_ptr().cast())) };
    Ok(path)
}

fn registration(value: &str) -> Option<OsString> {
    let value: Vec<_> = value.encode_utf16().chain([0]).collect();
    let mut buffer = vec![0u16; 32768];
    let mut size = size_of_val(buffer.as_slice()) as u32;
    // SAFETY: the string buffer is writable for size bytes and the value name
    // is terminated. RegGetValueW appends a terminator to a successful REG_SZ.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\RustMeeter"),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let end = buffer.iter().position(|&n| n == 0)?;
    Some(OsString::from_wide(&buffer[..end]))
}

fn plain(path: &Path, directory: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
            && if directory { m.is_dir() } else { m.is_file() }
    })
}

// Only these two destinations are trusted, never an arbitrary path from the registry.
fn install_dirs(base: &Path) -> [PathBuf; 2] {
    [
        base.join(r"Programs\RustMeeter"),
        base.join(r"Programs\Ondes"),
    ]
}

fn installation(version: &str) -> Result<PathBuf> {
    let registered = registration("InstallLocation").ok_or(UNAVAILABLE)?;
    let dir = install_dirs(&local()?)
        .into_iter()
        .find(|path| registered.eq_ignore_ascii_case(path.as_os_str()))
        .ok_or(UNAVAILABLE)?;
    if !dir.parent().is_some_and(|p| plain(p, true))
        || !plain(&dir, true)
        || !plain(&dir.join(APP), false)
        || !plain(&dir.join("Uninstall-RustMeeter.exe"), false)
        || registration("DisplayVersion").is_none_or(|s| s != version)
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(dir)
}

pub(crate) const RESUME_HIDDEN: &str = "--resume-in-tray";

pub(crate) fn installed() -> bool {
    installation(CURRENT).is_ok_and(|dir| {
        std::env::current_exe().is_ok_and(|exe| {
            exe.as_os_str()
                .eq_ignore_ascii_case(dir.join(APP).as_os_str())
        })
    })
}

// A file lock by itself does not pin the names of its parent directories.
// Open each component below LocalAppData without following reparse points.
fn pin(dir: &Path) -> io::Result<File> {
    let guard = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(dir)?;
    let meta = guard.metadata()?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::Error::other("Dossier de mise à jour inattendu."));
    }
    Ok(guard)
}

fn pinned_installation() -> Result<(PathBuf, [File; 2])> {
    let app = installation(CURRENT)?;
    let programs = pin(app.parent().ok_or(INVALID)?).map_err(|e| e.to_string())?;
    let folder = pin(&app).map_err(|e| e.to_string())?;
    Ok((app, [programs, folder]))
}

fn root(name: &str) -> Result<(PathBuf, [File; 2])> {
    let base = local()?.join("RustMeeter");
    let path = base.join(name);
    let open = |item: &Path| {
        match fs::create_dir(item) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
        pin(item).map_err(|e| e.to_string())
    };
    let locks = [open(&base)?, open(&path)?];
    Ok((path, locks))
}

fn job_name(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .and_then(|s| s.strip_prefix("job-"))
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

// Exclude writers and renames while an executable is checked and launched,
// and while the installer runs with the original settings in place.
fn locked(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::Error::other("Fichier de mise à jour inattendu."));
    }
    Ok(file)
}

fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut out = File::create_new(path)?;
    out.write_all(bytes)?;
    out.sync_all()
}

// Check the helper image and JSON backups in bounded chunks, including the
// final partial block, without loading two full copies into the mixing process.
fn same_contents(mut a: &File, mut b: &File) -> io::Result<bool> {
    let size = a.metadata()?.len();
    if size != b.metadata()?.len() {
        return Ok(false);
    }
    a.rewind()?;
    b.rewind()?;
    let mut buffer = vec![0u8; 128 * 1024];
    let (left, right) = buffer.split_at_mut(64 * 1024);
    let mut remaining = size;
    while remaining > 0 {
        let n = remaining.min(left.len() as u64) as usize;
        a.read_exact(&mut left[..n])?;
        b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(true)
}

fn copy_locked(source: &Path, destination: &Path) -> io::Result<(File, File)> {
    let mut original = locked(source)?;
    let mut output = File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(destination)?;
    io::copy(&mut original, &mut output)?;
    output.sync_all()?;
    drop(output);
    let copy = locked(destination)?;
    if !same_contents(&original, &copy)? {
        return Err(io::Error::other("Copie de mise à jour incorrecte."));
    }
    Ok((original, copy))
}

fn verified(path: &Path, size: u64, hash: &str) -> Result<File> {
    let mut file = locked(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() != size {
        return Err(INVALID.into());
    }
    let size = usize::try_from(size).map_err(|_| INVALID)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| INVALID)?;
    bytes.resize(size, 0);
    file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    if github::sha256(&bytes)? != hash {
        return Err(INVALID.into());
    }
    Ok(file)
}

#[derive(Debug)]
pub(crate) struct Staged(Mutex<Option<ChildStdin>>);

/// All slow operations happen on the download worker, while the mix stays live.
pub(crate) fn stage(release: &Release, bytes: Vec<u8>) -> Result<Staged> {
    let (app, _installation) = pinned_installation()?;
    let source = app.join(APP);
    if !std::env::current_exe()
        .is_ok_and(|exe| exe.as_os_str().eq_ignore_ascii_case(source.as_os_str()))
    {
        return Err(UNAVAILABLE.into());
    }
    if bytes.len() as u64 != release.size || github::sha256(&bytes)? != release.sha256 {
        return Err(INVALID.into());
    }
    let (updates, _roots) = root("Updates")?;
    let id = unsafe { CoCreateGuid() }.map_err(|e| e.to_string())?;
    let dir = updates.join(format!("job-{:032x}", id.to_u128()));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let _job = pin(&dir).map_err(|e| e.to_string())?;
    create(&dir.join(SETUP), &bytes).map_err(|e| e.to_string())?;
    drop(bytes);
    let helper = dir.join(HELPER);
    let _images = copy_locked(&source, &helper).map_err(|e| e.to_string())?;
    if !Image::Console.matches(&helper, CURRENT) {
        return Err(INVALID.into());
    }
    let mut child = Command::new(&helper)
        .arg(HANDOFF)
        .current_dir(&dir)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Démarrage de la mise à jour impossible · {e}"))?;
    let mut answer = String::new();
    BufReader::new(child.stdout.take().ok_or(INVALID)?)
        .take(2048)
        .read_line(&mut answer)
        .map_err(|e| e.to_string())?;
    if answer.trim_end() != format!("READY {} {}", release.version, release.sha256) {
        return Err(answer
            .strip_prefix("ERROR ")
            .unwrap_or(INVALID)
            .trim()
            .to_owned());
    }
    Ok(Staged(Mutex::new(child.stdin.take())))
}

/// Dropping Staged without a successful write closes the pipe and cancels.
pub(crate) fn launch(staged: &Staged, hidden: bool) -> Result<()> {
    let mut pipe = staged
        .0
        .lock()
        .map_err(|_| INVALID)?
        .take()
        .ok_or(INVALID)?;
    pipe.write_all(if hidden { b"H" } else { b"V" })
        .map_err(|e| e.to_string())
}

fn parent_handle(executable: &Path) -> Result<OwnedHandle> {
    // SAFETY: all handles are wrapped immediately. The process handle acquired
    // here, rather than a PID from argv, is used for the entire exit wait.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(INVALID.into());
        }
        let snap = OwnedHandle::from_raw_handle(snap);
        let mut item: PROCESSENTRY32W = std::mem::zeroed();
        item.dwSize = size_of_val(&item) as u32;
        let mut ok = Process32FirstW(snap.as_raw_handle(), &mut item);
        while ok != 0 && item.th32ProcessID != std::process::id() {
            ok = Process32NextW(snap.as_raw_handle(), &mut item);
        }
        if ok == 0 {
            return Err(INVALID.into());
        }
        let raw = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            item.th32ParentProcessID,
        );
        if raw.is_null() {
            return Err(INVALID.into());
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(raw, 0, path.as_mut_ptr(), &mut len) == 0
            || !OsString::from_wide(&path[..len as usize])
                .eq_ignore_ascii_case(executable.as_os_str())
        {
            return Err(INVALID.into());
        }
        Ok(handle)
    }
}

struct Backup {
    folder: PathBuf,
    _guard: File,
    originals: Vec<(File, File)>,
}

impl Backup {
    fn save(dir: &Path, folder: PathBuf) -> io::Result<Self> {
        fs::create_dir(&folder)?;
        let guard = pin(&folder)?;
        let mut originals = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if !entry
                .path()
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let backup = folder.join(entry.file_name());
            originals.push(copy_locked(&entry.path(), &backup)?);
        }
        Ok(Self {
            folder,
            _guard: guard,
            originals,
        })
    }

    fn verify(&self) -> io::Result<()> {
        for (original, copy) in &self.originals {
            if !same_contents(original, copy)? {
                return Err(io::Error::other("Vérifiez la sauvegarde des réglages."));
            }
        }
        Ok(())
    }
}

fn protected_install(dir: &Path, folder: &Path, setup: &mut Command) -> Result<bool> {
    let backup =
        Backup::save(dir, folder.to_owned()).map_err(|e| format!("Sauvegarde impossible · {e}"))?;
    let result = setup
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    backup
        .verify()
        .map_err(|e| format!("{e} · {}", backup.folder.display()))?;
    result
        .map(|status| status.success())
        .map_err(|e| e.to_string())
}

fn install(dir: &Path, setup: &Path, version: &str) -> Result<String> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis();
    let (backups, _roots) = root("Sauvegardes")?;
    let folder = backups.join(format!("avant-{version}-{timestamp}"));
    let mut command = Command::new(setup);
    command
        .arg("/S")
        .current_dir(setup.parent().ok_or(INVALID)?);
    if !protected_install(dir, &folder, &mut command)?
        || !installation(version).is_ok_and(|new_dir| new_dir == dir)
    {
        return Err(format!(
            "Installation non confirmée. Sauvegarde dans {}",
            folder.display()
        ));
    }
    Ok(success_report(version))
}

fn success_report(version: &str) -> String {
    format!("RustMeeter {version} installé · réglages conservés.")
}

fn approval() -> Option<bool> {
    let mut byte = [0];
    io::stdin().read_exact(&mut byte).ok()?;
    match byte[0] {
        b'H' => Some(true),
        b'V' => Some(false),
        _ => None,
    }
}

fn helper() -> Result<()> {
    let (app, _installation) = pinned_installation()?;
    let executable = app.join(APP);
    let parent = parent_handle(&executable)?;
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let job = own.parent().ok_or(INVALID)?;
    let (updates, _roots) = root("Updates")?;
    if !job_name(job) || job.parent() != Some(&updates) || own != job.join(HELPER) {
        return Err(INVALID.into());
    }
    let _job = pin(job).map_err(|e| e.to_string())?;
    // No executable, version, digest or URL from a command line or manifest.
    // Check the official release again in this process *before* asking the
    // mixer to close, and keep the verified file locked through setup.
    let release = github::latest(CURRENT)?
        .1
        .ok_or("La publication a changé. Vérifie à nouveau.")?;
    let setup = job.join(SETUP);
    let lock = verified(&setup, release.size, &release.sha256)?;
    if !Image::Setup.matches(&setup, &release.version) {
        return Err("Produit ou version de l’installateur Windows incorrect.".into());
    }
    let mut answer = io::stdout().lock();
    writeln!(answer, "READY {} {}", release.version, release.sha256)
        .and_then(|_| answer.flush())
        .map_err(|e| e.to_string())?;
    drop(answer);
    let Some(hidden) = approval() else {
        return Ok(());
    };
    if unsafe { WaitForSingleObject(parent.as_raw_handle(), 60_000) } != WAIT_OBJECT_0 {
        return Err("Fermeture de RustMeeter non confirmée.".into());
    }
    let result = installation(CURRENT).and_then(|dir| {
        if dir != app {
            return Err(UNAVAILABLE.into());
        }
        install(&dir, &setup, &release.version)
    });
    drop(lock);
    let _ = fs::remove_file(setup);
    // A failed setup may leave either the previous or the new image in
    // place. Never launch an unexpected image, even on the recovery path.
    let _image = locked(&executable).map_err(|e| e.to_string())?;
    if !Image::Console.matches(&executable, &release.version)
        && (result.is_ok() || !Image::Console.matches(&executable, CURRENT))
    {
        let reason = "Relance annulée. Version de RustMeeter non confirmée.";
        let _ = create(&updates.join(REPORT), reason.as_bytes());
        return Err(reason.into());
    }
    let text = match result {
        Ok(message) => message,
        Err(e) => format!("Échec de la mise à jour · {e}"),
    };
    let _ = create(&updates.join(REPORT), text.as_bytes());
    let mut command = Command::new(executable);
    if hidden {
        command.arg(RESUME_HIDDEN);
    }
    command
        .current_dir(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn run_helper(args: &[OsString]) -> Option<i32> {
    if args.get(1).is_none_or(|arg| arg != HANDOFF) {
        return None;
    }
    if args.len() != 2 {
        return Some(1);
    }
    match helper() {
        Ok(()) => Some(0),
        Err(e) => {
            let _ = writeln!(io::stdout(), "ERROR {e}");
            Some(1)
        }
    }
}

pub(crate) fn take_report() -> Option<String> {
    // Setup can fail between replacing the executable and updating DisplayVersion.
    // Allow this copy to explain that failure, without enabling another upgrade.
    let exe = std::env::current_exe().ok()?;
    if !install_dirs(&local().ok()?).iter().any(|dir| {
        exe.as_os_str()
            .eq_ignore_ascii_case(dir.join(APP).as_os_str())
    }) {
        return None;
    }
    let (folder, _roots) = root("Updates").ok()?;
    // A previous helper cannot delete its own mapped executable. Remove only
    // our two fixed filenames in real job directories, never a subtree.
    if let Ok(jobs) = fs::read_dir(&folder) {
        for item in jobs.flatten() {
            let job = item.path();
            if job_name(&job)
                && let Ok(guard) = pin(&job)
            {
                let _ = fs::remove_file(job.join(HELPER));
                let _ = fs::remove_file(job.join(SETUP));
                drop(guard);
                let _ = fs::remove_dir(job);
            }
        }
    }
    let path = folder.join(REPORT);
    let mut text = String::new();
    locked(&path)
        .ok()?
        .take(2048)
        .read_to_string(&mut text)
        .ok()?;
    fs::remove_file(path).ok()?;
    startup_report(text, installed())
}

fn startup_report(text: String, installed: bool) -> Option<String> {
    // A previous helper also writes a report on success. Silence it only
    // after confirming that the installed build is the one now running.
    if installed && text == success_report(CURRENT) {
        None
    } else {
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_and_updater_agree_on_new_and_legacy_installations() {
        let setup = include_str!("../../tools/installer.nsi");
        let dirs = install_dirs(Path::new("$LOCALAPPDATA"));
        for (name, dir) in ["DEST", "LEGACY"].into_iter().zip(dirs) {
            assert!(setup.contains(&format!("!define {name} \"{}\"", dir.display())));
        }
        assert!(setup.contains(r#"CreateShortcut "${MENU}\RustMeeter.lnk" "$INSTDIR\RustMeeter.exe" "" "$INSTDIR\RustMeeter.exe" 0"#));
    }

    #[test]
    fn relaunch_is_silent_only_after_a_verified_upgrade() {
        assert_eq!(startup_report(success_report(CURRENT), true), None);
        assert!(startup_report(success_report(CURRENT), false).is_some());
        assert!(startup_report(success_report("other"), true).is_some());
        assert!(startup_report("Échec de la mise à jour".into(), true).is_some());
    }

    // Both child processes below are copies of this unit test harness. No
    // installed application, real setup, network or Windows profile is used.
    #[test]
    fn isolated_handoff_requires_confirmation_and_preserves_a_session() {
        const MODE: &str = "RUSTMEETER_UNIT_UPDATE_CHILD";
        const TEST: &str = "updates::install::tests::isolated_handoff_requires_confirmation_and_preserves_a_session";
        let exe = std::env::current_exe().unwrap();
        let fixture = |name: &str, mode: &str| {
            let mut cmd = Command::new(exe.parent().unwrap().join(name));
            cmd.env(MODE, mode).env("TEST_PARENT", &exe).args([
                "--exact",
                TEST,
                "--nocapture",
                "--quiet",
            ]);
            cmd
        };
        if let Some(mode) = std::env::var_os(MODE) {
            let dir = exe.parent().unwrap();
            assert!(job_name(dir) && dir.parent() == Some(std::env::temp_dir().as_path()));
            let _guard = pin(dir).unwrap();
            let settings = dir.join("Session.json");
            let parent = PathBuf::from(std::env::var_os("TEST_PARENT").unwrap());
            let _running = parent_handle(&parent).unwrap();
            if mode == "setup" {
                assert!(fs::write(settings, b"damaged").is_err());
                create(&dir.join("installed"), b"done").unwrap();
            } else {
                let setup = dir.join(SETUP);
                let image = fs::read(&exe).unwrap();
                let _lock =
                    verified(&setup, image.len() as u64, &github::sha256(&image).unwrap()).unwrap();
                writeln!(io::stdout(), "READY").unwrap();
                if let Some(hidden) = approval() {
                    assert!(hidden);
                    assert!(
                        protected_install(dir, &dir.join("backup"), &mut fixture(SETUP, "setup"))
                            .unwrap()
                    );
                }
            }
            return;
        }
        let id = unsafe { CoCreateGuid() }.unwrap().to_u128();
        let dir = std::env::temp_dir().join(format!("job-{id:032x}"));
        fs::create_dir(&dir).unwrap();
        let job = pin(&dir).unwrap();
        let images = copy_locked(&exe, &dir.join(HELPER)).unwrap();
        fs::copy(&exe, dir.join(SETUP)).unwrap();
        let session = b"saved mix";
        create(&dir.join("Session.json"), session).unwrap();
        for install in [false, true] {
            let mut child = Command::new(dir.join(HELPER))
                .args(["--exact", TEST, "--nocapture", "--quiet"])
                .current_dir(&dir)
                .env(MODE, "helper")
                .env("TEST_PARENT", &exe)
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut lines = BufReader::new(child.stdout.take().unwrap());
            let mut line = String::new();
            while !line.contains("READY") {
                assert!(lines.read_line(&mut line).unwrap() > 0, "{line}");
            }
            assert!(!dir.join("installed").exists());
            let staged = Staged(Mutex::new(child.stdin.take()));
            if install {
                launch(&staged, true).unwrap();
                assert!(launch(&staged, true).is_err());
            }
            drop(staged);
            assert!(child.wait().unwrap().success());
            assert_eq!(dir.join("installed").exists(), install);
            assert_eq!(fs::read(dir.join("Session.json")).unwrap(), session);
        }
        assert_eq!(fs::read(dir.join("backup/Session.json")).unwrap(), session);
        drop(images);
        drop(job);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_private_helper_command_can_enter_update_mode() {
        assert_eq!(run_helper(&[APP.into()]), None);
        assert_eq!(run_helper(&[APP.into(), "--autostart".into()]), None);
        assert_eq!(
            run_helper(&[APP.into(), HANDOFF.into(), "setup.exe".into()]),
            Some(1)
        );
        assert!(job_name(Path::new("job-0123456789abcdef0123456789abcdef")));
        assert!(!job_name(Path::new("job-user-data")));
    }

    #[test]
    fn backup_preserves_all_json_and_blocks_writes_during_setup() {
        let dir = std::env::temp_dir().join(format!("rustmeeter-backup-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let names = [
            "Session.json",
            "Profils.json",
            "Patou.json",
            "Preferences.json",
            "RepliWindows.json",
            "Ma série.JSON",
        ];
        for name in names {
            fs::write(dir.join(name), name).unwrap();
        }
        fs::write(dir.join(APP), b"dummy").unwrap();
        let backup = Backup::save(&dir, dir.join("backup")).unwrap();
        assert_eq!(backup.originals.len(), names.len());
        assert!(!backup.folder.join(APP).exists());
        for name in names {
            assert_eq!(fs::read(backup.folder.join(name)).unwrap(), name.as_bytes());
            assert!(fs::write(dir.join(name), b"changed").is_err());
        }
        backup.verify().unwrap();
        assert!(fs::write(backup.folder.join("Patou.json"), b"bad backup").is_err());
        assert!(fs::rename(&backup.folder, dir.join("other")).is_err());
        drop(backup);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn checked_copy_detects_tail_differences_and_never_overwrites() {
        let id = unsafe { CoCreateGuid() }.unwrap().to_u128();
        let dir = std::env::temp_dir().join(format!("job-{id:032x}"));
        fs::create_dir(&dir).unwrap();
        let source = dir.join("source");
        let target = dir.join("copy");
        let mut bytes = vec![42; 2 * 64 * 1024 + 19];
        create(&source, &bytes).unwrap();
        assert!(pin(&source).is_err());
        let (original, copy) = copy_locked(&source, &target).unwrap();
        assert!(same_contents(&original, &copy).unwrap());
        assert!(fs::write(&source, b"changed").is_err());
        assert!(fs::write(&target, b"changed").is_err());
        drop(copy);
        *bytes.last_mut().unwrap() = 0;
        fs::write(&target, &bytes).unwrap();
        assert!(copy_locked(&source, &target).is_err());
        assert!(!same_contents(&original, &locked(&target).unwrap()).unwrap());
        fs::write(&target, &bytes[..64 * 1024]).unwrap();
        assert!(!same_contents(&original, &locked(&target).unwrap()).unwrap());
        drop(original);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tampered_setup_is_rejected_and_verified_setup_stays_locked() {
        let path = std::env::temp_dir().join(format!("rustmeeter-staged-{}", std::process::id()));
        create(&path, b"test").unwrap();
        let digest = github::sha256(b"test").unwrap();
        assert!(verified(&path, 8, &digest).is_err());
        assert!(verified(&path, 4, &github::sha256(b"fake").unwrap()).is_err());
        let pin = verified(&path, 4, &digest).unwrap();
        assert!(fs::write(&path, b"fake").is_err());
        drop(pin);
        fs::remove_file(path).unwrap();
    }
}
