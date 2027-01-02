//! One-shot restoration for the Patou sign-in profile. The mixer must have
//! published all devices before calling this. No background enforcement.

use crate::endpoints::{EXTRA, LEGACY_NAMES, MASTER, MIC, NAMES, SEND, canonical_name};
use std::ffi::c_void;
use windows::{
    Win32::{
        Devices::Properties::{DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_FriendlyName},
        Foundation::RPC_E_CHANGED_MODE,
        Media::Audio::{
            DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator,
            MMDeviceEnumerator, eCapture, eCommunications, eConsole, eMultimedia, eRender,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, STGM_READ,
            StructuredStorage::{PVCHF_DEFAULT, PropVariantChangeType},
        },
        System::Variant::VT_LPWSTR,
        UI::Shell::PropertiesSystem::PROPERTYKEY,
    },
    core::{BSTR, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, PROPVARIANT},
};

// Console / multimedia first, communications last. Windows can update the
// other roles in the same direction when the console role is changed.
const ROLES: [ERole; 3] = [eConsole, eMultimedia, eCommunications];
const WANTED: [&str; 6] = [MASTER, MASTER, EXTRA, MIC, MIC, MIC];
type Defaults = [String; 6];

// An installation may explicitly recognise six previous default IDs.
// Without this private file, leave unrelated physical devices alone.
fn local_fallbacks() -> Result<Defaults, String> {
    match crate::profile::read_bounded(
        &crate::profile::data_path("RepliWindows.json"),
        crate::profile::MAX_SETTINGS,
    ) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| "RepliWindows.json doit contenir six identifiants.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Defaults::default()),
        Err(e) => Err(format!("Lecture de RepliWindows.json impossible · {e}")),
    }
}

pub(crate) struct Endpoint {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) capture: bool,
}

fn unnumbered(name: &str) -> &str {
    if let Some((n, name)) = name.split_once("- ")
        && n.parse::<u16>().is_ok()
    {
        return name;
    }
    name
}

impl Endpoint {
    // Windows may keep the previous friendly name for a stable SAR endpoint ID.
    // Accept an exact alias only after checking the adapter and direction.
    pub(crate) fn virtual_bus(&self) -> Option<&'static str> {
        let (label, adapter) = self.name.strip_suffix(')')?.rsplit_once(" (")?;
        if !unnumbered(adapter).eq_ignore_ascii_case("Synchronous Audio Router") {
            return None;
        }
        let bus = canonical_name(unnumbered(label))?;
        (self.capture == (bus == MIC)).then_some(bus)
    }

    pub(crate) fn ondes(&self, bus: &str) -> bool {
        self.virtual_bus() == Some(bus)
    }

    fn fallback(&self, previous: &str) -> bool {
        (!previous.is_empty() && self.id.eq_ignore_ascii_case(previous))
            || self.ondes(SEND)
            || self
                .name
                .strip_suffix(')')
                .and_then(|s| s.rsplit_once(" ("))
                .is_some_and(|(_, adapter)| {
                    unnumbered(adapter).eq_ignore_ascii_case("VB-Audio Voicemeeter VAIO")
                })
    }
}

fn plan(devices: &[Endpoint], before: &Defaults, previous: &Defaults) -> Result<Defaults, String> {
    let mut desired = before.clone();
    for bus in NAMES {
        let mut matches = devices.iter().filter(|d| d.ondes(bus));
        let target = matches
            .next()
            .ok_or_else(|| format!("{bus} introuvable dans Windows."))?;
        if matches.next().is_some() {
            return Err(format!("Plusieurs périphériques portent le nom {bus}."));
        }
        for i in 0..6 {
            if WANTED[i] != bus {
                continue;
            }
            let current = devices
                .iter()
                .find(|d| d.capture == (i >= 3) && d.id.eq_ignore_ascii_case(&before[i]))
                .ok_or_else(|| {
                    "Le périphérique par défaut a changé pendant la détection.".to_owned()
                })?;
            if current.fallback(&previous[i]) {
                desired[i].clone_from(&target.id);
            }
        }
    }
    Ok(desired)
}

trait Policy {
    fn get(&self, index: usize) -> Result<String, String>;
    fn set(&mut self, index: usize, id: &str) -> Result<(), String>;
}

fn apply(
    policy: &mut impl Policy,
    devices: &[Endpoint],
    previous: &Defaults,
) -> Result<(), String> {
    let before = defaults(policy)?;
    let desired = plan(devices, &before, previous)?;
    switch(policy, &before, &desired)
}

fn defaults(policy: &impl Policy) -> Result<Defaults, String> {
    let mut before = Defaults::default();
    for (i, id) in before.iter_mut().enumerate() {
        *id = policy.get(i)?;
    }
    Ok(before)
}

fn switch(policy: &mut impl Policy, before: &Defaults, desired: &Defaults) -> Result<(), String> {
    let mut attempted = [false; 6];
    let ours = |i: usize, id: &str, attempted: &[bool; 6]| {
        (0..6).any(|j| i / 3 == j / 3 && attempted[j] && desired[j].eq_ignore_ascii_case(id))
    };
    let result = (|| {
        for i in 0..6 {
            let current = policy.get(i)?;
            if current.eq_ignore_ascii_case(&desired[i]) {
                continue;
            }
            // Preserve a new manual selection. An automatic adjustment to
            // a role we just wrote in this transaction is safe to correct.
            if !current.eq_ignore_ascii_case(&before[i]) && !ours(i, &current, &attempted) {
                return Err("Les choix audio Windows ont changé pendant le démarrage.".to_owned());
            }
            if desired[i] != before[i] {
                attempted[i] = true;
            }
            policy.set(i, &desired[i])?;
        }
        for (i, wanted) in desired.iter().enumerate() {
            if !policy.get(i)?.eq_ignore_ascii_case(wanted) {
                return Err("Windows n’a pas confirmé les périphériques audio demandés.".to_owned());
            }
        }
        Ok(())
    })();

    if let Err(error) = result {
        // Also undo automatic changes propagated by Windows to related roles.
        // Leave any unrelated selection made in the meantime alone.
        let mut incomplete = false;
        let mut restored = [false; 6];
        for (i, original) in before.iter().enumerate() {
            let group = i / 3 * 3;
            if !attempted[group..group + 3].contains(&true) {
                continue;
            }
            let Ok(now) = policy.get(i) else {
                incomplete = true;
                continue;
            };
            let coupled = (group..i).any(|j| restored[j] && before[j].eq_ignore_ascii_case(&now));
            if !now.eq_ignore_ascii_case(original) && (ours(i, &now, &attempted) || coupled) {
                restored[i] = policy.set(i, original).is_ok();
                incomplete |= !restored[i];
            }
        }
        return Err(if incomplete {
            format!("{error} Restauration incomplète, vérifie les sorties et entrées Windows.")
        } else {
            error
        });
    }
    Ok(())
}

// IPolicyConfig is not part of the public Windows SDK. Request this exact
// interface only. SetPropertyValue and SetDefaultEndpoint are slots 12 and 13.
#[repr(C)]
struct PolicyVtable {
    base: IUnknown_Vtbl,
    unused: [usize; 9],
    set_property: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        i32,
        *const PROPERTYKEY,
        *const PROPVARIANT,
    ) -> HRESULT,
    set_default: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
}

#[derive(Clone)]
#[repr(transparent)]
struct PolicyConfig(IUnknown);

// SAFETY: this wrapper owns one COM reference and uses the ABI of the IID below.
unsafe impl Interface for PolicyConfig {
    type Vtable = PolicyVtable;
    const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
}

struct Windows {
    audio: IMMDeviceEnumerator,
    policy: Option<PolicyConfig>,
}

pub(crate) fn device_id(device: &IMMDevice) -> Result<String, String> {
    // IMMDevice::GetId transfers a null-terminated CoTaskMem allocation.
    let raw = unsafe { device.GetId() }.map_err(|e| e.to_string())?;
    if raw.is_null() {
        return Err("Identifiant de périphérique audio indisponible.".into());
    }
    let id = unsafe { raw.to_string() };
    unsafe { CoTaskMemFree(Some(raw.as_ptr().cast())) };
    id.map_err(|e| e.to_string())
}

fn direction(index: usize) -> EDataFlow {
    if index < 3 { eRender } else { eCapture }
}

impl Windows {
    fn config(&mut self) -> Result<&PolicyConfig, String> {
        const CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
        if self.policy.is_none() {
            self.policy = Some(
                unsafe { CoCreateInstance(&CLIENT, None, CLSCTX_INPROC_SERVER) }
                    .map_err(|e| format!("Sélection audio Windows indisponible · {e}"))?,
            );
        }
        Ok(self.policy.as_ref().unwrap())
    }

    fn devices(&self) -> Result<Vec<Endpoint>, String> {
        let key = PROPERTYKEY {
            fmtid: DEVPKEY_Device_FriendlyName.fmtid,
            pid: DEVPKEY_Device_FriendlyName.pid,
        };
        let mut devices = Vec::new();
        for flow in [eRender, eCapture] {
            // The apartment is active throughout enumeration. Property stores
            // are read-only and the returned PROPVARIANTs are RAII-owned.
            let items = unsafe { self.audio.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) }
                .map_err(|e| e.to_string())?;
            for i in 0..unsafe { items.GetCount() }.map_err(|e| e.to_string())? {
                let device = unsafe { items.Item(i) }.map_err(|e| e.to_string())?;
                let value = unsafe {
                    device
                        .OpenPropertyStore(STGM_READ)
                        .and_then(|s| s.GetValue(&key))
                }
                .map_err(|e| e.to_string())?;
                let name = BSTR::try_from(&value)
                    .map_err(|e| e.to_string())?
                    .to_string();
                devices.push(Endpoint {
                    id: device_id(&device)?,
                    name,
                    capture: flow == eCapture,
                });
            }
        }
        Ok(devices)
    }
}

impl Policy for Windows {
    fn get(&self, index: usize) -> Result<String, String> {
        let device = unsafe {
            self.audio
                .GetDefaultAudioEndpoint(direction(index), ROLES[index % 3])
        }
        .map_err(|e| e.to_string())?;
        device_id(&device)
    }

    fn set(&mut self, index: usize, id: &str) -> Result<(), String> {
        let config = self.config()?;
        let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
        // Both the COM interface and the UTF-16 argument outlive the call.
        unsafe {
            (config.vtable().set_default)(config.as_raw(), PCWSTR(wide.as_ptr()), ROLES[index % 3])
        }
        .ok()
        .map_err(|e| format!("Échec de la sélection audio Windows · {e}"))
    }
}

fn with_audio<T>(
    f: impl FnOnce(&mut Windows, &[Endpoint]) -> Result<T, String>,
) -> Result<T, String> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _apartment = if init == RPC_E_CHANGED_MODE {
        None // The caller already owns an apartment of a different type.
    } else {
        init.ok().map_err(|e| e.to_string())?;
        Some(Apartment)
    };
    let mut api = Windows {
        audio: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| e.to_string())?,
        policy: None,
    };
    let devices = api.devices()?;
    f(&mut api, &devices)
}

pub fn restore_ondes_defaults() -> Result<(), String> {
    with_audio(|api, devices| apply(api, devices, &local_fallbacks()?))
}

const PRIVATE_BACKUP: &str = "AudioAvantRustMeeter.json";

fn endpoint<'a>(devices: &'a [Endpoint], i: usize, id: &str) -> Result<&'a Endpoint, String> {
    devices
        .iter()
        .find(|e| e.capture == (i >= 3) && e.id.eq_ignore_ascii_case(id))
        .ok_or_else(|| "Un périphérique audio est absent. Rebranche-le puis réessaie.".into())
}

fn write_backup(path: &std::path::Path, original: &Defaults) -> Result<(), String> {
    use std::{fs::File, io::Write};
    let bytes = serde_json::to_vec(original).map_err(|e| e.to_string())?;
    let mut file = File::create_new(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            "Une sauvegarde existe déjà. Elle est conservée.".to_owned()
        } else {
            "Impossible de créer la sauvegarde des périphériques Windows.".into()
        }
    })?;
    if file
        .write_all(&bytes)
        .and_then(|_| file.sync_all())
        .is_err()
    {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err("Écriture de la sauvegarde interrompue.".into());
    }
    Ok(())
}

pub fn save_first_defaults() -> Result<(), String> {
    with_audio(|api, devices| {
        let original = defaults(api)?;
        for (i, id) in original.iter().enumerate() {
            if endpoint(devices, i, id)?.virtual_bus().is_some() {
                return Err(
                    "Choisis tes périphériques habituels dans Windows avant de les sauvegarder."
                        .into(),
                );
            }
        }
        write_backup(&crate::profile::data_path(PRIVATE_BACKUP), &original)
    })
}

#[derive(Debug, PartialEq, Eq)]
pub struct Restore {
    before: Defaults,
    desired: Defaults,
    pub changes: Vec<String>,
}

fn prepare(devices: &[Endpoint], before: Defaults, original: &Defaults) -> Result<Restore, String> {
    let mut desired = before.clone();
    let mut changes = vec![];
    let roles = [
        "Lecture · console",
        "Lecture · multimédia",
        "Lecture · appels",
        "Micro · console",
        "Micro · multimédia",
        "Micro · appels",
    ];
    for (i, now) in before.iter().enumerate() {
        let current = endpoint(devices, i, now)?;
        // A later selection belonging to another app or device wins.
        if current.virtual_bus().is_none() {
            continue;
        }
        let target = endpoint(devices, i, &original[i])?;
        if target.virtual_bus().is_some() {
            return Err("Sauvegarde incompatible. Vérifie les choix Windows.".into());
        }
        desired[i].clone_from(&target.id);
        changes.push(format!("{} → {}", roles[i], target.name));
    }
    Ok(Restore {
        before,
        desired,
        changes,
    })
}
fn preview(api: &impl Policy, devices: &[Endpoint]) -> Result<Restore, String> {
    let bytes = crate::profile::read_bounded(
        &crate::profile::data_path(PRIVATE_BACKUP),
        crate::profile::MAX_SETTINGS,
    )
    .map_err(|_| "Aucune sauvegarde lisible. Vérifie les périphériques dans Windows.")?;
    let original =
        serde_json::from_slice(&bytes).map_err(|_| "Sauvegarde de périphériques invalide.")?;
    prepare(devices, defaults(api)?, &original)
}
pub fn preview_restore() -> Result<Restore, String> {
    with_audio(|api, devices| preview(api, devices))
}
pub fn confirm_restore(review: Restore) -> Result<(), String> {
    with_audio(|api, devices| {
        if preview(api, devices)? != review {
            return Err("Les périphériques ont changé. Recommence la vérification.".into());
        }
        switch(api, &review.before, &review.desired)
    })
}

// Windows keeps the description chosen when a given SAR ID first appeared.
// Migrate only the original factory description of our own endpoint. Never
// rewrite a custom name, move a default role, or remove/recreate an endpoint.
fn replacement(bus: &str, sar_id: &str, description: &str) -> Option<&'static str> {
    let i = NAMES.iter().position(|&n| n == bus)?;
    (sar_id == ondes_pilote::IDS[i] && description == LEGACY_NAMES[i]).then_some(NAMES[i])
}

pub fn migrate_endpoint_names() -> Result<usize, String> {
    const SAR_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xf4b15b6f_8c3f_48b6_a115_42fde19ef05b),
        pid: 0,
    };
    const DESCRIPTION: PROPERTYKEY = PROPERTYKEY {
        fmtid: DEVPKEY_Device_DeviceDesc.fmtid,
        pid: DEVPKEY_Device_DeviceDesc.pid,
    };
    with_audio(|api, devices| {
        let mut renamed = 0;
        for endpoint in devices {
            let Some(bus) = endpoint.virtual_bus() else {
                continue;
            };
            if !endpoint.name.contains("Ondes ")
                || devices.iter().filter(|d| d.ondes(bus)).count() != 1
            {
                continue;
            }
            let wide: Vec<u16> = endpoint.id.encode_utf16().chain([0]).collect();
            let id = PCWSTR(wide.as_ptr());
            // SAFETY: the endpoint ID and property keys live throughout the calls.
            let store = unsafe {
                api.audio
                    .GetDevice(id)
                    .and_then(|d| d.OpenPropertyStore(STGM_READ))
            }
            .map_err(|e| e.to_string())?;
            let read = |key: &PROPERTYKEY| {
                let value = unsafe { store.GetValue(key) }.ok()?;
                BSTR::try_from(&value).ok().map(|s| s.to_string())
            };
            let (Some(sar), Some(old)) = (read(&SAR_ID), read(&DESCRIPTION)) else {
                continue;
            };
            let Some(name) = replacement(bus, &sar, &old) else {
                continue;
            };
            let mut value = PROPVARIANT::default();
            let config = api.config()?;
            // PKEY_Device_DeviceDesc is a VT_LPWSTR in the non-effects store.
            unsafe {
                PropVariantChangeType(
                    &mut value,
                    &PROPVARIANT::from(name),
                    PVCHF_DEFAULT,
                    VT_LPWSTR,
                )
                .and_then(|_| {
                    (config.vtable().set_property)(config.as_raw(), id, 0, &DESCRIPTION, &value)
                        .ok()
                })
            }
            .map_err(|e| format!("Nom Windows de {name} · {e}"))?;
            renamed += 1;
        }
        Ok(renamed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_matching_sar_identity_and_factory_name_can_be_renamed() {
        for (i, bus) in NAMES.into_iter().enumerate() {
            let id = ondes_pilote::IDS[i];
            assert_eq!(replacement(bus, id, LEGACY_NAMES[i]), Some(bus));
            assert_eq!(replacement(bus, id, bus), None);
            assert_eq!(replacement(bus, "Autre", LEGACY_NAMES[i]), None);
            assert_eq!(replacement(bus, id, "Mon casque"), None);
            assert_eq!(
                replacement(bus, id, LEGACY_NAMES[(i + 1) % NAMES.len()]),
                None
            );
        }
    }

    const OLD_RENDER: &str = "old-render";
    const OLD_RECORD: &str = "old-record";
    const OLD_CALLS: &str = "old-calls";
    const FALLBACK: [&str; 6] = [
        OLD_RENDER, OLD_RENDER, OLD_RENDER, OLD_RECORD, OLD_RECORD, OLD_CALLS,
    ];

    fn apply(policy: &mut Mock, devices: &[Endpoint]) -> Result<(), String> {
        super::apply(policy, devices, &FALLBACK.map(str::to_owned))
    }

    #[test]
    fn portable_install_preserves_physical_defaults() {
        let (devices, mut mock) = setup();
        super::apply(&mut mock, &devices, &Defaults::default()).unwrap();
        assert!(mock.writes.is_empty());
        mock.ids[0] = format!("id-{SEND}");
        mock.ids[2] = "ancien".into();
        super::apply(&mut mock, &devices, &Defaults::default()).unwrap();
        assert_eq!(mock.writes, [0, 2]);
        assert_eq!(mock.ids[0], format!("id-{MASTER}"));
        assert_eq!(mock.ids[2], format!("id-{EXTRA}"));
    }

    #[test]
    fn preview_preserves_manual_changes_and_validates_every_target() {
        let (devices, mut mock) = setup();
        let original = mock.ids.clone();
        mock.ids = WANTED.map(|name| format!("id-{name}"));
        mock.ids[1] = "casque".into();
        let plan = prepare(&devices, mock.ids.clone(), &original).unwrap();
        assert_eq!(plan.changes.len(), 5);
        assert!(mock.writes.is_empty());
        let mut bad = original.clone();
        bad[2] = OLD_RECORD.into();
        assert!(prepare(&devices, mock.ids.clone(), &bad).is_err());
        bad[2] = format!("id-{SEND}");
        assert!(prepare(&devices, mock.ids.clone(), &bad).is_err());
        mock.link_roles = true;
        switch(&mut mock, &plan.before, &plan.desired).unwrap();
        assert_eq!(mock.ids[1], "casque");
        assert_eq!(mock.ids[5], OLD_CALLS);
    }
    #[test]
    fn first_backup_is_never_replaced() {
        let path = std::env::temp_dir().join(format!(
            "rustmeeter-first-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let original = FALLBACK.map(str::to_owned);
        write_backup(&path, &original).unwrap();
        assert!(write_backup(&path, &Defaults::default()).is_err());
        assert_eq!(
            serde_json::from_slice::<Defaults>(&std::fs::read(&path).unwrap()).unwrap(),
            original
        );
        std::fs::remove_file(&path).unwrap();
    }

    #[derive(Default)]
    struct Mock {
        ids: Defaults,
        writes: Vec<usize>,
        fail_once: Option<usize>,
        link_roles: bool,
        user_change: bool,
    }

    impl Policy for Mock {
        fn get(&self, index: usize) -> Result<String, String> {
            Ok(self.ids[index].clone())
        }

        fn set(&mut self, index: usize, id: &str) -> Result<(), String> {
            self.writes.push(index);
            if self.fail_once == Some(index) {
                self.fail_once = None;
                return Err("Indisponible".into());
            }
            self.ids[index] = id.to_owned();
            if self.link_roles && index.is_multiple_of(3) {
                self.ids[index + 1] = id.to_owned();
                self.ids[index + 2] = id.to_owned();
            }
            if self.user_change && self.writes.len() == 1 {
                self.ids[1] = "casque".into();
            }
            Ok(())
        }
    }

    fn setup() -> (Vec<Endpoint>, Mock) {
        let mut devices: Vec<_> = NAMES
            .into_iter()
            .map(|name| Endpoint {
                id: format!("id-{name}"),
                name: format!("{name} (Synchronous Audio Router)"),
                capture: name == MIC,
            })
            .collect();
        for (id, name, capture) in [
            (OLD_RENDER, "Ancienne sortie", false),
            (OLD_RECORD, "Ancienne entrée", true),
            (OLD_CALLS, "Ancien micro", true),
            ("casque", "Casque USB", false),
            (
                "ancien",
                "Voicemeeter AUX Input (VB-Audio Voicemeeter VAIO)",
                false,
            ),
        ] {
            devices.push(Endpoint {
                id: id.into(),
                name: name.into(),
                capture,
            });
        }
        let mock = Mock {
            ids: FALLBACK.map(str::to_owned),
            ..Default::default()
        };
        (devices, mock)
    }

    #[test]
    fn resolves_dynamic_ids_and_respects_the_six_roles() {
        let (devices, mut mock) = setup();
        mock.ids[0] = format!("id-{SEND}");
        mock.ids[1] = "ancien".into();
        apply(&mut mock, &devices).unwrap();
        assert_eq!(mock.ids, WANTED.map(|name| format!("id-{name}")));
        assert_eq!(mock.writes, [0, 1, 2, 3, 4, 5]);
        mock.writes.clear();
        apply(&mut mock, &devices).unwrap();
        assert!(mock.writes.is_empty());
    }

    #[test]
    fn communications_is_corrected_after_automatic_windows_selection() {
        let (devices, mut mock) = setup();
        mock.link_roles = true;
        apply(&mut mock, &devices).unwrap();
        assert_eq!(mock.ids, WANTED.map(|name| format!("id-{name}")));
        assert_eq!(mock.writes, [0, 2, 3]);
    }

    #[test]
    fn unknown_defaults_and_other_ondes_choices_are_kept() {
        let (devices, mut mock) = setup();
        mock.ids[0] = "casque".into();
        mock.ids[1] = format!("id-{}", crate::endpoints::AUX);
        apply(&mut mock, &devices).unwrap();
        assert_eq!(mock.ids[0], "casque");
        assert_eq!(mock.ids[1], format!("id-{}", crate::endpoints::AUX));
        assert_eq!(mock.writes, [2, 3, 4, 5]);
    }

    #[test]
    fn cached_aliases_keep_sar_ids_and_are_checked_before_restoring_defaults() {
        let (mut devices, mut mock) = setup();
        for (device, old) in devices.iter_mut().zip(crate::endpoints::LEGACY_NAMES) {
            device.name = format!("2- {old} (3- Synchronous Audio Router)");
        }
        mock.ids[0] = format!("id-{SEND}");
        apply(&mut mock, &devices).unwrap();
        assert_eq!(mock.ids, WANTED.map(|name| format!("id-{name}")));
        assert_eq!(devices[3].virtual_bus(), Some(SEND));
        assert_eq!(devices[4].virtual_bus(), Some(MIC));
        devices[4].capture = false;
        assert_eq!(devices[4].virtual_bus(), None);
        devices[4].capture = true;
        mock.writes.clear();
        devices.push(Endpoint {
            id: "duplicate".into(),
            name: format!("{MASTER} (Synchronous Audio Router)"),
            capture: false,
        });
        assert!(apply(&mut mock, &devices).is_err());
        assert!(mock.writes.is_empty());
    }

    #[test]
    fn rejects_missing_duplicate_or_wrong_adapter_before_any_write() {
        let (mut devices, mut mock) = setup();
        devices.push(Endpoint {
            id: "autre".into(),
            name: devices[0].name.clone(),
            capture: false,
        });
        assert!(apply(&mut mock, &devices).is_err());
        devices.pop();
        for invalid in [
            "Ondes MASTER (Casque USB)",
            "RustMeeter MASTER (Casque USB)",
            "Ondes MASTERING (Synchronous Audio Router)",
            "Copie RustMeeter MASTER (Synchronous Audio Router)",
        ] {
            devices[0].name = invalid.into();
            assert!(apply(&mut mock, &devices).is_err());
        }
        assert!(mock.writes.is_empty());
    }

    #[test]
    fn rollback_restores_previous_values_and_spares_a_concurrent_choice() {
        let (devices, mut mock) = setup();
        mock.fail_once = Some(5);
        assert!(apply(&mut mock, &devices).is_err());
        assert_eq!(mock.ids, FALLBACK);
        mock.writes.clear();
        mock.user_change = true;
        assert!(apply(&mut mock, &devices).is_err());
        assert_eq!(mock.ids[0], OLD_RENDER);
        assert_eq!(mock.ids[1], "casque");
        assert_eq!(mock.writes, [0, 0]);
    }
}
