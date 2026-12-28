//! A failed USB start can leave the Korg present without a WinMM port.
//! Only inspect present devices, on a missing input. Never reset a driver here.
use super::watch::has_prefix;
use windows_sys::{
    Win32::Devices::DeviceAndDriverInstallation::{
        CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT, CM_Get_DevNode_Status,
        CM_Get_Device_ID_List_SizeW, CM_Get_Device_ID_ListW, CM_LOCATE_DEVNODE_NORMAL,
        CM_Locate_DevNodeW, CM_PROB_DISABLED, CM_PROB_FAILED_START, CR_BUFFER_SMALL, CR_SUCCESS,
        DN_HAS_PROBLEM,
    },
    core::w,
};

const DEVICE: &[u8] = br"USB\VID_0944&PID_0117\";

fn unique_instance(ids: &[u16]) -> Option<&[u16]> {
    let mut found = ids
        .split_inclusive(|&c| c == 0)
        .take_while(|id| id.len() > 1)
        .filter(|id| {
            id.len() > DEVICE.len() + 1 && id.last() == Some(&0) && has_prefix(id, DEVICE)
        });
    let id = found.next()?;
    found.next().is_none().then_some(id)
}

fn usb_problem() -> Option<u32> {
    const FLAGS: u32 = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    for _ in 0..3 {
        let mut len = 0;
        // SAFETY: cfgmgr32 counts UTF-16 units including the final NULs.
        // A hotplug between the calls can require a larger buffer.
        if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, w!("USB"), FLAGS) } != CR_SUCCESS
            || !(2..=1_048_576).contains(&len)
        {
            return None;
        }
        let mut ids = vec![0; len as usize];
        match unsafe { CM_Get_Device_ID_ListW(w!("USB"), ids.as_mut_ptr(), len, FLAGS) } {
            CR_BUFFER_SMALL => continue,
            CR_SUCCESS => {}
            _ => return None,
        }
        let id = unique_instance(&ids)?;
        let (mut node, mut status, mut problem) = (0, 0, 0);
        // SAFETY: id is NUL-terminated and backed by ids for the entire call.
        if unsafe { CM_Locate_DevNodeW(&mut node, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) }
            != CR_SUCCESS
            || unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) } != CR_SUCCESS
        {
            return None;
        }
        return Some(if status & DN_HAS_PROBLEM != 0 {
            problem
        } else {
            0
        });
    }
    None
}

pub(super) fn missing_input(name: &str) -> String {
    describe(name, usb_problem)
}

fn describe(name: &str, probe: impl FnOnce() -> Option<u32>) -> String {
    if name.trim().eq_ignore_ascii_case("nanoKONTROL2") {
        match probe() {
            Some(CM_PROB_FAILED_START) => {
                return "Windows n’a pas pu démarrer le Korg USB (code 10).".into();
            }
            Some(CM_PROB_DISABLED) => return "Korg désactivé dans Windows (code 22).".into(),
            Some(0) => return "Korg détecté en USB. Port MIDI indisponible.".into(),
            Some(code) => return format!("Korg détecté en USB. Erreur Windows (code {code})."),
            None => {}
        }
    }
    format!("{name} introuvable. Vérifie la connexion USB.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_single_present_korg_with_a_complete_id_is_identifiable() {
        let id = "usb\\vid_0944&pid_0117\\port2\0";
        let devices: Vec<_> = format!("USB\\VID_0944&PID_01170\\other\0{id}\0")
            .encode_utf16()
            .collect();
        assert_eq!(
            unique_instance(&devices).unwrap(),
            id.encode_utf16().collect::<Vec<_>>()
        );
        for invalid in [
            format!("{id}{id}\0"),
            "USB\\VID_0944&PID_0117\\\0\0".into(),
            "HID\\VID_0944&PID_0117\\port2\0\0".into(),
            "USB\\VID_0944&PID_0117\\incomplete".into(),
        ] {
            assert!(unique_instance(&invalid.encode_utf16().collect::<Vec<_>>()).is_none());
        }
    }

    #[test]
    fn diagnoses_driver_failure_separately_from_an_unplugged_or_disabled_controller() {
        let message = |code| describe(" nanoKONTROL2 ", || code);
        assert!(message(None).contains("introuvable"));
        assert!(message(Some(0)).contains("Port MIDI"));
        assert!(message(Some(10)).contains("code 10"));
        assert!(message(Some(22)).contains("désactivé"));
        assert!(message(Some(43)).contains("code 43"));
        for other in ["Autre", "nanoKONTROL2 3"] {
            assert!(describe(other, || panic!("explicit port")).contains(other));
        }
    }
}
