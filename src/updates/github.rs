//! Public stable releases only. Run these synchronous calls on the update worker.
use semver::Version;
use serde::Deserialize;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Networking::WinHttp::*,
        Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
    },
    core::w,
};

const API: &str = "api.github.com";
const GITHUB: &str = "github.com";
const LATEST: &str = "/repos/devnsanchez/RustMeeter/releases/latest";
const MAX_JSON: usize = 512 * 1024;
const MAX_SETUP: u64 = 128 * 1024 * 1024;
const INVALID: &str = "La publication GitHub de RustMeeter est invalide.";

#[derive(Clone, Debug)]
pub(crate) struct Release {
    pub version: String,
    pub notes: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Publication {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

fn stable(text: &str) -> Result<Version, String> {
    let version = Version::parse(text).map_err(|_| INVALID)?;
    if !version.pre.is_empty() || !version.build.is_empty() {
        return Err(INVALID.into());
    }
    Ok(version)
}

fn filename(version: &str) -> String {
    format!("RustMeeter-{version}-windows-x64-setup.exe")
}

fn setup_path(version: &str) -> String {
    format!(
        "/devnsanchez/RustMeeter/releases/download/v{version}/{}",
        filename(version)
    )
}

fn parse(bytes: &[u8], current: &str) -> Result<(String, Option<Release>), String> {
    let release: Publication = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if release.draft || release.prerelease {
        return Ok((String::new(), None));
    }
    let version = release.tag_name.strip_prefix('v').ok_or(INVALID)?;
    if stable(version)? <= stable(current)? {
        return Ok((version.into(), None));
    }
    let expected = filename(version);
    let mut found = release.assets.iter().filter(|a| a.name == expected);
    let asset = found
        .next()
        .ok_or("L’installateur Windows x64 est absent de la publication.")?;
    if found.next().is_some()
        || asset.state != "uploaded"
        || !(1..=MAX_SETUP).contains(&asset.size)
        || asset.browser_download_url != format!("https://{GITHUB}{}", setup_path(version))
    {
        return Err(INVALID.into());
    }
    let digest = asset
        .digest
        .as_deref()
        .and_then(|v| v.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Empreinte SHA-256 absente ou invalide sur GitHub.")?;
    // Display notes only as text. Never use a link or command from the release body.
    let notes = release
        .body
        .unwrap_or_default()
        .chars()
        .filter(|&c| {
            c == '\n'
                || (!c.is_control()
                    && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
        .take(4096)
        .collect();
    Ok((
        version.into(),
        Some(Release {
            version: version.into(),
            notes,
            size: asset.size,
            sha256: digest.to_ascii_lowercase(),
        }),
    ))
}

pub(crate) fn latest(current: &str) -> Result<(String, Option<Release>), String> {
    let bytes = fetch(API, LATEST, MAX_JSON, |_| true)?;
    parse(&bytes, current)
}

// Return false from the progress callback to close the connection on this block.
pub(crate) fn download(
    release: &Release,
    progress: impl FnMut(u64) -> bool,
) -> Result<Vec<u8>, String> {
    stable(&release.version)?;
    if !(1..=MAX_SETUP).contains(&release.size) {
        return Err(INVALID.into());
    }
    // Reconstruct from the validated version, never request an arbitrary asset URL.
    let bytes = fetch(
        GITHUB,
        &setup_path(&release.version),
        release.size as usize,
        progress,
    )?;
    verify(release, &bytes)?;
    Ok(bytes)
}

fn verify(release: &Release, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 != release.size || sha256(bytes)? != release.sha256 {
        return Err("Téléchargement incomplet ou empreinte SHA-256 incorrecte.".into());
    }
    if !bytes.starts_with(b"MZ") {
        return Err("Le fichier reçu n’est pas un installateur Windows.".into());
    }
    Ok(())
}

pub(crate) fn sha256(bytes: &[u8]) -> Result<String, String> {
    let len = u32::try_from(bytes.len()).map_err(|_| "Fichier trop volumineux.")?;
    let mut hash = [0_u8; 32];
    // Windows 10+ supplies this SHA-256 pseudo-handle. The call is synchronous,
    // both buffers remain valid and the provider does not need to be closed.
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            bytes.as_ptr(),
            len,
            hash.as_mut_ptr(),
            hash.len() as u32,
        )
    };
    if status < 0 {
        return Err("Impossible de calculer l’empreinte SHA-256.".into());
    }
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

// Keep signed CDN query strings private. Only GitHub's installer endpoint may
// redirect, and only once to a known HTTPS release asset host on port 443.
fn redirect(location: &str) -> Result<(&str, &str), String> {
    let denied = "Redirection de téléchargement refusée.";
    let rest = location.strip_prefix("https://").ok_or(denied)?;
    let (host, path) = rest.split_at(rest.find('/').ok_or(denied)?);
    if !matches!(
        host,
        "release-assets.githubusercontent.com" | "objects.githubusercontent.com"
    ) || !path.starts_with("/github-production-release-asset/")
        || !path
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'\\' | b'#'))
    {
        return Err(denied.into());
    }
    Ok((host, path))
}

struct Handle(*mut c_void);

fn check(ok: bool) -> Result<(), String> {
    if ok {
        return Ok(());
    }
    let code = std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or_default();
    Err(format!(
        "Connexion à GitHub impossible (Windows {code}). Vérifie ta connexion Internet."
    ))
}

impl Drop for Handle {
    fn drop(&mut self) {
        // Each non-null synchronous WinHTTP handle has one owner.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, String> {
        check(!raw.is_null())?;
        Ok(Self(raw))
    }

    fn location(&self) -> Result<String, String> {
        let mut buf = vec![0_u16; 8192];
        let mut len = (buf.len() * 2) as u32;
        // WinHTTP accepts a byte count and returns bytes excluding the terminator.
        unsafe {
            check(
                WinHttpQueryHeaders(
                    self.0,
                    WINHTTP_QUERY_LOCATION,
                    null(),
                    buf.as_mut_ptr().cast(),
                    &mut len,
                    null_mut(),
                ) != 0,
            )?;
        }
        String::from_utf16(&buf[..len as usize / 2]).map_err(|_| INVALID.into())
    }
}

fn fetch(
    host: &str,
    path: &str,
    limit: usize,
    mut progress: impl FnMut(u64) -> bool,
) -> Result<Vec<u8>, String> {
    let since = Instant::now();
    let timeout = Duration::from_secs(if host == API { 30 } else { 180 });
    let mut target = (host.to_owned(), path.to_owned());
    // Synchronous mode. Handles drop in request, connection, session order.
    // TLS certificates are verified by Windows with the default trust policy.
    let session = unsafe {
        Handle::new(WinHttpOpen(
            w!("RustMeeter-Updater"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?
    };
    unsafe { check(WinHttpSetTimeouts(session.0, 5000, 8000, 8000, 15000) != 0)? };
    loop {
        let server: Vec<_> = target.0.encode_utf16().chain([0]).collect();
        let uri: Vec<_> = target.1.encode_utf16().chain([0]).collect();
        let mut status = 0_u32;
        let mut len = size_of::<u32>() as u32;
        let disabled =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES;
        let headers = if host == API {
            w!("Accept: application/vnd.github+json\r\n")
        } else {
            w!("Accept: application/octet-stream\r\n")
        };
        // Only fixed or validated HTTPS destinations above reach this block.
        // Keep all UTF-16 strings and output buffers alive through the calls.
        let connection;
        let request;
        unsafe {
            connection = Handle::new(WinHttpConnect(session.0, server.as_ptr(), 443, 0))?;
            request = Handle::new(WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                uri.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
            ))?;
            check(
                WinHttpSetOption(
                    request.0,
                    WINHTTP_OPTION_DISABLE_FEATURE,
                    (&raw const disabled).cast(),
                    size_of::<u32>() as u32,
                ) != 0,
            )?;
            check(WinHttpSendRequest(request.0, headers, u32::MAX, null(), 0, 0, 0) != 0)?;
            check(WinHttpReceiveResponse(request.0, null_mut()) != 0)?;
            check(
                WinHttpQueryHeaders(
                    request.0,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    null(),
                    (&raw mut status).cast(),
                    &mut len,
                    null_mut(),
                ) != 0,
            )?;
        }
        match status {
            200 => {}
            301 | 302 | 303 | 307 | 308 if target.0 == GITHUB => {
                let location = request.location()?;
                let (cdn, uri) = redirect(&location)?;
                target = (cdn.into(), uri.into());
                continue;
            }
            403 | 429 => {
                return Err("GitHub refuse temporairement la requête. Réessaie plus tard.".into());
            }
            _ => return Err(format!("GitHub a renvoyé une erreur HTTP {status}.")),
        }
        let mut data = Vec::new();
        if host == GITHUB {
            // The exact asset size is already validated. Avoid geometric
            // growth beyond that limit and handle allocation failure here.
            data.try_reserve_exact(limit)
                .map_err(|_| "Mémoire insuffisante pour cette mise à jour.")?;
        }
        let mut buf = vec![0_u8; 64 * 1024];
        loop {
            if since.elapsed() >= timeout {
                return Err("Délai de téléchargement dépassé.".into());
            }
            let mut n = 0_u32;
            // The buffer is writable for exactly the requested number of bytes.
            unsafe {
                check(
                    WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
                        != 0,
                )?;
            }
            if n == 0 {
                return Ok(data);
            }
            if data.len() + n as usize > limit {
                return Err("La réponse de GitHub dépasse la taille prévue.".into());
            }
            data.extend_from_slice(&buf[..n as usize]);
            if !progress(data.len() as u64) {
                return Err("Téléchargement annulé.".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn fixture() -> Value {
        json!({
            "tag_name":"v0.2.12", "draft":false, "prerelease":false,
            "body":"Mise à jour\r\nNouveautés",
            "assets":[{
                "name":"RustMeeter-0.2.12-windows-x64-setup.exe",
                "state":"uploaded",
                "size":6,
                "digest":format!("sha256:{}", sha256(b"MZtest").unwrap()),
                "browser_download_url":"https://github.com/devnsanchez/RustMeeter/releases/download/v0.2.12/RustMeeter-0.2.12-windows-x64-setup.exe"
            }]
        })
    }

    fn offered(value: &Value) -> Result<Option<Release>, String> {
        parse(value.to_string().as_bytes(), "0.2.9").map(|(_, asset)| asset)
    }

    #[test]
    fn compares_stable_versions_numerically_and_skips_rollbacks() {
        let public = fixture();
        let release = offered(&public).unwrap().unwrap();
        assert_eq!(release.version, "0.2.12");
        assert_eq!(release.notes, "Mise à jour\nNouveautés");
        for current in ["0.2.12", "0.2.13", "1.0.0"] {
            let (stable, offer) = parse(public.to_string().as_bytes(), current).unwrap();
            assert_eq!(stable, "0.2.12");
            assert!(offer.is_none());
        }
        for field in ["draft", "prerelease"] {
            let mut hidden = public.clone();
            hidden[field] = json!(true);
            assert!(offered(&hidden).unwrap().is_none());
        }
        for tag in [
            "v0.2.12-beta",
            "v0.2.12+build",
            "v0.3",
            "0.2.12",
            "v0.2.12/../x",
        ] {
            let mut invalid = public.clone();
            invalid["tag_name"] = json!(tag);
            assert!(offered(&invalid).is_err());
        }
    }

    #[test]
    fn refuses_wrong_or_ambiguous_installer_metadata() {
        for (field, value) in [
            ("name", json!("setup.exe")),
            ("state", json!("open")),
            ("size", json!(0)),
            ("size", json!(MAX_SETUP + 1)),
            ("digest", Value::Null),
            ("digest", json!("sha256:wrong")),
            ("digest", json!(format!("sha256:{}", "z".repeat(64)))),
            (
                "browser_download_url",
                json!("https://example.org/setup.exe"),
            ),
        ] {
            let mut bad = fixture();
            bad["assets"][0][field] = value;
            assert!(offered(&bad).is_err(), "{field}");
        }
        let mut bad = fixture();
        let duplicate = bad["assets"][0].clone();
        bad["assets"].as_array_mut().unwrap().push(duplicate);
        assert!(offered(&bad).is_err());
    }

    #[test]
    fn only_a_github_release_cdn_can_receive_the_redirect() {
        let cdn = "release-assets.githubusercontent.com";
        let path = "/github-production-release-asset/42/x?param=1%2F2&z=2";
        assert_eq!(
            redirect(&format!("https://{cdn}{path}")).unwrap(),
            (cdn, path)
        );
        for origin in [
            format!("http://{cdn}"),
            format!("https://{cdn}.example.com"),
            format!("https://{cdn}@example.com"),
            format!("https://{cdn}:4321"),
            "https://github.com".into(),
        ] {
            assert!(redirect(&format!("{origin}{path}")).is_err());
        }
        assert!(redirect(&format!("https://{cdn}{path}\r\n")).is_err());
        assert!(redirect(&format!("https://{cdn}/other")).is_err());
    }

    #[test]
    fn verifies_the_windows_sha256_and_exact_installer_bytes() {
        assert_eq!(
            sha256(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let release = offered(&fixture()).unwrap().unwrap();
        assert!(verify(&release, b"MZtest").is_ok());
        assert!(verify(&release, b"MZtes").is_err());
        assert!(verify(&release, b"MZtesX").is_err());
        assert!(verify(&release, b"MZtestX").is_err());
    }

    #[test]
    #[ignore = "Interroge GitHub et valide en mémoire l’installateur public, sans l’exécuter"]
    fn live_public_installer() {
        let (version, offer) = latest("0.2.11").unwrap();
        let release = offer.unwrap();
        assert_eq!(version, release.version);
        assert_eq!(
            download(&release, |_| false).unwrap_err(),
            "Téléchargement annulé."
        );
        let mut received = 0;
        let bytes = download(&release, |n| {
            assert!(n > received);
            received = n;
            true
        })
        .unwrap();
        assert_eq!(received, release.size);
        assert_eq!(sha256(&bytes).unwrap(), release.sha256);
        println!(
            "RustMeeter {} · {received} octets · SHA-256 {}",
            release.version, release.sha256
        );
    }
}
