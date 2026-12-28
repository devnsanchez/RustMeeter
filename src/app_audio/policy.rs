//! Preferences for one application's playback sessions, never the system defaults.
//! RoInitialize is held by the caller for the lifetime of the factory.
use std::{ffi::c_void, mem::MaybeUninit};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOINTERFACE, ERROR_NOT_FOUND},
        Media::Audio::{EDataFlow, ERole, eCommunications, eConsole, eMultimedia, eRender},
        System::WinRT::RoGetActivationFactory,
    },
    core::{GUID, HRESULT, HSTRING, IInspectable_Vtbl, IUnknown, Interface, Param},
};

const ROLES: [ERole; 3] = [eConsole, eMultimedia, eCommunications];
type Preferences = [Option<String>; 3];
const PREFIX: &str = r"\\?\SWD#MMDEVAPI#";
const RENDER: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";

// The internal WinRT class isn't in the SDK. Both documented-in-source
// variants in EarTrumpet/Interop/MMDeviceAPI/IAudioPolicyConfigFactoryVariant*
// use slots 25 and 26 (including IInspectable). No global reset is bound.
type Set =
    unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, MaybeUninit<HSTRING>) -> HRESULT;
type Get = unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut HSTRING) -> HRESULT;

#[repr(C)]
struct Vtable {
    base: IInspectable_Vtbl,
    reserved: [usize; 19],
    set: Set,
    get: Get,
}

#[repr(transparent)]
#[derive(Clone)]
struct Factory<const MODERN: bool>(IUnknown);

// SAFETY: Each factory is requested by its own IID and owns one COM reference.
unsafe impl<const MODERN: bool> Interface for Factory<MODERN> {
    type Vtable = Vtable;
    const IID: GUID = GUID::from_u128(if MODERN {
        0xab3d4648_e242_459f_b02f_541c70306324
    } else {
        0x2a59116d_6c4f_45e0_a74f_707e3fef9258
    });
}

pub(super) struct Policy {
    factory: IUnknown,
    read: Get,
    write: Set,
}

impl Policy {
    pub(super) fn open() -> Result<Self, String> {
        let name = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
        match Self::activate::<true>(&name) {
            Err(e) if e.code() == E_NOINTERFACE => Self::activate::<false>(&name),
            result => result,
        }
        .map_err(|e| format!("Affectation audio par application indisponible sur ce Windows · {e}"))
    }

    fn activate<const MODERN: bool>(name: &HSTRING) -> windows::core::Result<Self> {
        let api = unsafe { RoGetActivationFactory::<Factory<MODERN>>(name) }?;
        Ok(Self {
            read: api.vtable().get,
            write: api.vtable().set,
            factory: api.0,
        })
    }

    fn role(&self, pid: u32, index: usize) -> Result<Option<String>, String> {
        let mut id = HSTRING::new();
        // The returned HSTRING is caller-owned, including early exits.
        let hr = unsafe { (self.read)(self.factory.as_raw(), pid, eRender, ROLES[index], &mut id) };
        // On 25H2 an existing process without a saved choice returns E_INVALIDARG.
        if id.is_empty()
            && (hr.is_ok() || hr == E_INVALIDARG || hr == HRESULT::from_win32(ERROR_NOT_FOUND.0))
        {
            return Ok(None);
        }
        hr.ok()
            .map_err(|e| format!("Lecture de la sortie impossible · {e}"))?;
        let path = String::try_from(id).map_err(|e| e.to_string())?;
        unpack(&path).map(|id| Some(id.to_owned()))
    }

    pub(super) fn get(&self, pid: u32) -> Result<Preferences, String> {
        if pid == 0 {
            return Err("Application introuvable.".into());
        }
        Ok([self.role(pid, 0)?, self.role(pid, 1)?, self.role(pid, 2)?])
    }

    pub(super) fn set(
        &self,
        pid: u32,
        before: &Preferences,
        preference: &Preferences,
    ) -> Result<(), String> {
        if self.get(pid)? != *before {
            return Err("La sortie a changé entre-temps. Actualise la liste.".into());
        }
        change(
            before,
            preference,
            |i| self.role(pid, i),
            |i, id| {
                // A null HSTRING removes just this process/flow/role override.
                let arg = Param::Owned(pack(id));
                unsafe { (self.write)(self.factory.as_raw(), pid, eRender, ROLES[i], arg.abi()) }
                    .ok()
                    .map_err(|e| format!("Windows a refusé la sortie de cette application · {e}"))
            },
        )
    }
}

fn pack(id: Option<&str>) -> HSTRING {
    id.map(|id| HSTRING::from(format!("{PREFIX}{id}{RENDER}")))
        .unwrap_or_default()
}

fn unpack(value: &str) -> Result<&str, String> {
    let bad_id = "Identifiant de sortie Windows non reconnu.";
    let end = value.len().checked_sub(RENDER.len()).ok_or(bad_id)?;
    if !value
        .get(..PREFIX.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(PREFIX))
        || !value
            .get(end..)
            .is_some_and(|s| s.eq_ignore_ascii_case(RENDER))
    {
        return Err(bad_id.into());
    }
    value
        .get(PREFIX.len()..end)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad_id.into())
}

fn same(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        (None, None) => true,
        _ => false,
    }
}

// Windows can couple roles. Re-read each one, then verify the set as a whole.
// On failure restore only values that can be attributed to this operation.
fn change(
    before: &Preferences,
    target: &Preferences,
    read: impl Fn(usize) -> Result<Option<String>, String>,
    mut write: impl FnMut(usize, Option<&str>) -> Result<(), String>,
) -> Result<(), String> {
    let mut attempted = [false; 3];
    let ours =
        |id: &Option<String>, flags: &[bool; 3]| (0..3).any(|i| flags[i] && same(id, &target[i]));
    let result = (|| {
        for i in 0..3 {
            let now = read(i)?;
            if same(&now, &target[i]) {
                continue;
            }
            if !same(&now, &before[i]) && !ours(&now, &attempted) {
                return Err("La sortie de l’application a changé. Actualise la liste.".into());
            }
            attempted[i] = true;
            write(i, target[i].as_deref())?;
        }
        for (i, id) in target.iter().enumerate() {
            if !same(&read(i)?, id) {
                return Err("Windows n’a pas confirmé la sortie demandée.".into());
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        if attempted.contains(&true) {
            for (i, old) in before.iter().enumerate() {
                if let Ok(now) = read(i)
                    && !same(&now, old)
                    && ours(&now, &attempted)
                {
                    let _ = write(i, old.as_deref());
                }
            }
            if !before
                .iter()
                .enumerate()
                .all(|(i, old)| read(i).is_ok_and(|now| same(&now, old)))
            {
                return Err(format!(
                    "{e} Vérifie la sortie de cette application, sa restauration est incomplète."
                ));
            }
        }
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn choice(name: &str) -> Preferences {
        std::array::from_fn(|_| Some(name.into()))
    }

    #[test]
    fn render_handles_round_trip_and_default_is_null() {
        assert!(pack(None).is_empty());
        let id = "{0.0.0.00000000}.{12345678-9abc-4def-8012-3456789abcde}";
        let path = pack(Some(id)).to_string();
        assert_eq!(unpack(&path).unwrap(), id);
        assert_eq!(unpack(&path.to_ascii_lowercase()).unwrap(), id);
        assert!(unpack(&path.replace(RENDER, "#{2eef81be-33fa-4800-9670-1cd474972c3f}")).is_err());
        assert!(unpack("invalid").is_err());
    }

    #[test]
    fn assigning_and_removing_a_coupled_preference_needs_one_write_each() {
        let mut writes = 0;
        let state = RefCell::new(Preferences::default());
        for target in [choice("mix1"), choice("MIX1"), Preferences::default()] {
            let before = state.borrow().clone();
            change(
                &before,
                &target,
                |i| Ok(state.borrow()[i].clone()),
                |_, id| {
                    writes += 1;
                    state.borrow_mut().fill(id.map(str::to_owned));
                    Ok(())
                },
            )
            .unwrap();
        }
        assert_eq!(writes, 2);
        assert_eq!(*state.borrow(), Preferences::default());
    }

    #[test]
    fn rejected_or_unconfirmed_assignments_restore_previous_roles() {
        let before = [Some("a".into()), None, Some("c".into())];
        for rejected in [false, true] {
            let state = RefCell::new(before.clone());
            let result = change(
                &before,
                &choice("mix2"),
                |i| Ok(state.borrow()[i].clone()),
                |i, id| {
                    if i == 1 && id == Some("mix2") {
                        if rejected {
                            return Err("refus".into());
                        }
                        return Ok(());
                    }
                    state.borrow_mut()[i] = id.map(str::to_owned);
                    Ok(())
                },
            );
            assert!(result.is_err());
            assert_eq!(*state.borrow(), before);
        }
    }

    #[test]
    fn preserves_manual_changes_observed_during_assignment() {
        let before = Preferences::default();
        let state = RefCell::new(before.clone());
        let result = change(
            &before,
            &choice("mix3"),
            |i| Ok(state.borrow()[i].clone()),
            |i, id| {
                state.borrow_mut()[i] = id.map(str::to_owned);
                state.borrow_mut()[1] = Some("casque".into());
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(*state.borrow(), [None, Some("casque".into()), None]);
    }
}
