//! Check the product and version resources produced by our RC and NSIS scripts.
//! These checks catch packaging mistakes. They do not authenticate the publisher.
use std::{os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};
use windows::{
    Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VFT_APP, VS_FFI_SIGNATURE, VS_FIXEDFILEINFO,
        VerQueryValueW,
    },
    core::{PCWSTR, w},
};

pub(super) enum Image {
    Setup,
    Console,
}

impl Image {
    // The caller holds a read lock on the file from verification through launch.
    pub(super) fn matches(&self, path: &Path, version: &str) -> bool {
        let description = match self {
            Self::Setup => "Installation de RustMeeter pour Windows x64",
            Self::Console => "RustMeeter",
        };
        resources(path).is_some_and(|(info, data)| {
            let hi = info.dwFileVersionMS;
            let lo = info.dwFileVersionLS;
            info.dwSignature == VS_FFI_SIGNATURE as u32
                && info.dwFileType == VFT_APP.0 as u32
                && (hi, lo) == (info.dwProductVersionMS, info.dwProductVersionLS)
                && lo as u16 == 0
                && version == format!("{}.{}.{}", hi >> 16, hi as u16, lo >> 16)
                && field(
                    &data,
                    w!(r"\StringFileInfo\040c04b0\ProductName"),
                    "RustMeeter",
                )
                && field(
                    &data,
                    w!(r"\StringFileInfo\040c04b0\FileDescription"),
                    description,
                )
        })
    }
}

fn resources(path: &Path) -> Option<(VS_FIXEDFILEINFO, Vec<u16>)> {
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let name = PCWSTR(wide.as_ptr());
    // SAFETY: name is terminated. The buffer covers size bytes. Check that the
    // complete fixed resource lies inside it before reading the unaligned value.
    unsafe {
        let size = GetFileVersionInfoSizeW(name, None);
        if !(1..=4 * 1024 * 1024).contains(&size) {
            return None;
        }
        let mut data = vec![0u16; (size as usize).div_ceil(2)];
        let base = data.as_mut_ptr().cast();
        GetFileVersionInfoW(name, 0, size, base).ok()?;
        let mut root = null_mut();
        let mut len = 0;
        if !VerQueryValueW(base, w!("\\"), &mut root, &mut len).as_bool()
            || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
            || (root as usize)
                .checked_sub(base as usize)?
                .checked_add(size_of::<VS_FIXEDFILEINFO>())?
                > size as usize
        {
            return None;
        }
        Some((root.cast::<VS_FIXEDFILEINFO>().read_unaligned(), data))
    }
}

fn field(data: &[u16], key: PCWSTR, expected: &str) -> bool {
    let base = data.as_ptr().cast();
    let mut value = null_mut();
    let mut chars = 0;
    // SAFETY: data is the live buffer returned by GetFileVersionInfoW, key is
    // a static terminated string. Use the returned offset only in a safe slice.
    if !unsafe { VerQueryValueW(base, key, &mut value, &mut chars) }.as_bool() {
        return false;
    }
    let Some(offset) = (value as usize).checked_sub(base as usize) else {
        return false;
    };
    offset.is_multiple_of(2)
        && data
            .get(offset / 2..)
            .and_then(|tail| tail.get(..chars as usize))
            .is_some_and(|text| text.iter().copied().eq(expected.encode_utf16().chain([0])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_different_windows_executable_is_not_a_rustmeeter_setup() {
        let path = std::env::current_exe().unwrap();
        assert!(!Image::Setup.matches(&path, env!("CARGO_PKG_VERSION")));
    }

    #[test]
    #[ignore = "Contrôle les ressources du paquet local extrait, sans lancer ses exécutables"]
    fn packaged_images_match_only_their_own_role_and_version() {
        let version = env!("CARGO_PKG_VERSION");
        let dir = std::env::var_os("RUSTMEETER_TEST_PACKAGE").unwrap();
        let dir = Path::new(&dir);
        for (file, role, other) in [
            ("setup.exe", Image::Setup, Image::Console),
            ("RustMeeter.exe", Image::Console, Image::Setup),
        ] {
            let path = dir.join(file);
            assert!(role.matches(&path, version), "{file}");
            assert!(!other.matches(&path, version));
            assert!(!role.matches(&path, "0.0.0"));
        }
    }
}
