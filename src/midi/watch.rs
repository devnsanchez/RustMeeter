//! Wake-up hint for the nanoKONTROL2. Actual port discovery stays on the MIDI
//! worker. Device notifications never open a port, wait or call into the UI.
use std::{
    ffi::c_void,
    mem::{ManuallyDrop, offset_of, size_of},
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use windows_sys::Win32::Devices::{
    DeviceAndDriverInstallation::{
        CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
        CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
        CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification,
        CM_Unregister_Notification, CR_SUCCESS, HCMNOTIFICATION,
    },
    Display::GUID_DEVINTERFACE_MONITOR,
    Usb::{GUID_DEVINTERFACE_USB_DEVICE, GUID_DEVINTERFACE_USB_HUB},
};

pub(super) struct Watch {
    registrations: Vec<HCMNOTIFICATION>,
    changes: ManuallyDrop<Arc<AtomicU64>>,
}

impl Watch {
    pub(super) fn new() -> Option<Self> {
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            ..Default::default()
        };
        let changes = Arc::new(AtomicU64::new(0));
        let mut registrations = Vec::with_capacity(3);
        for class in [
            GUID_DEVINTERFACE_USB_DEVICE,
            GUID_DEVINTERFACE_USB_HUB,
            GUID_DEVINTERFACE_MONITOR,
        ] {
            filter.u.DeviceInterface.ClassGuid = class;
            let mut registration = null_mut();
            // SAFETY: the filter and output handle are valid for the call. The
            // callback context outlives every registration, including during Drop.
            let status = unsafe {
                CM_Register_Notification(
                    &filter,
                    Arc::as_ptr(&changes).cast(),
                    Some(notify),
                    &mut registration,
                )
            };
            if status == CR_SUCCESS {
                registrations.push(registration);
            }
        }
        if registrations.is_empty() {
            return None;
        }
        Some(Self {
            registrations,
            changes: ManuallyDrop::new(changes),
        })
    }

    pub(super) fn generation(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: called once by the owner, never from notify. Unregister waits
        // for outstanding callbacks. If it fails, retaining one atomic is safer
        // than freeing memory that Windows might still reference.
        unsafe {
            let mut complete = true;
            for registration in self.registrations.drain(..) {
                complete &= CM_Unregister_Notification(registration) == CR_SUCCESS;
            }
            if complete {
                ManuallyDrop::drop(&mut self.changes);
            }
        }
    }
}

// This known USB symbolic-link prefix is only a hotplug hint. Other naming
// schemes fall back to port polling. The final '#' excludes longer product IDs
// and deliberately leaves the instance (which can change upon replug) open.
const KORG: &[u8] = br"\\?\USB#VID_0944&PID_0117#";
// The PG32UCDMR exposes an ASUS hub and a separate Aura interface. On
// some power cycles only the monitor or Aura is re-enumerated by Windows.
const HUB: &[u8] = br"\\?\USB#VID_0B05&PID_1C9E#";
const AURA: &[u8] = br"\\?\USB#VID_0B05&PID_1C9B#";
const DISPLAY: &[u8] = br"\\?\DISPLAY#AUSAA08#";
const LINK: usize = offset_of!(CM_NOTIFY_EVENT_DATA, u.DeviceInterface.SymbolicLink);

pub(super) fn has_prefix(link: &[u16], prefix: &[u8]) -> bool {
    link.len() >= prefix.len()
        && link
            .iter()
            .zip(prefix)
            .all(|(&unit, byte)| unit <= 127 && (unit as u8).eq_ignore_ascii_case(byte))
}

fn relevant(link: &[u16], action: CM_NOTIFY_ACTION) -> bool {
    has_prefix(link, KORG)
        || (action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL
            && [HUB, AURA, DISPLAY].iter().any(|id| has_prefix(link, id)))
}

unsafe extern "system" fn notify(
    _: HCMNOTIFICATION,
    context: *const c_void,
    action: CM_NOTIFY_ACTION,
    data: *const CM_NOTIFY_EVENT_DATA,
    size: u32,
) -> u32 {
    if !matches!(
        action,
        CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL | CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL
    ) || data.is_null()
        || context.is_null()
        || (size as usize) < LINK + DISPLAY.len() * size_of::<u16>()
    {
        return 0;
    }
    // SAFETY: Configuration Manager supplies a valid event buffer for this
    // callback. Check the discriminator before accessing its variable-size
    // union member, then read only the size-checked UTF-16 prefix.
    unsafe {
        if (*data).FilterType == CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE {
            let link = data.cast::<u8>().add(LINK).cast::<u16>();
            let units = (size as usize - LINK) / size_of::<u16>();
            if relevant(
                std::slice::from_raw_parts(link, units.min(KORG.len())),
                action,
            ) {
                // Only a count is shared. Two transitions before the worker
                // polls must remain distinguishable from no transition.
                (*context.cast::<AtomicU64>()).fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn passive_registration_starts_at_zero_and_unregisters() {
        let watch = Watch::new().expect("Inscription aux notifications USB Windows");
        assert_eq!(watch.registrations.len(), 3);
        assert_eq!(watch.generation(), 0);
        drop(watch);
    }

    #[test]
    fn matches_only_the_usb_product_without_binding_to_a_port() {
        let matches = |s: &str| has_prefix(&s.encode_utf16().collect::<Vec<_>>(), KORG);
        assert!(matches(r"\\?\USB#VID_0944&PID_0117#6&af21&0&3#{USB}"));
        assert!(matches(r"\\?\usb#vid_0944&pid_0117#another-port#{usb}"));
        assert!(!matches(r"\\?\USB#VID_0944&PID_0116#6&af21"));
        assert!(!matches(r"\\?\USB#VID_0944&PID_01170#6&af21"));
        assert!(!matches(r"\\?\USB#VID_0900&PID_0117#6&af21"));
        assert!(!matches(r"\\?\HID#VID_0944&PID_0117#6&af21"));
        assert!(!matches(r"\\?\USB#VID_0944&PID_0117"));
        assert!(!matches(r"\\?\USB#VID_0944&PID_011ŗ#6&af21"));
    }

    #[test]
    fn only_the_rog_monitor_and_its_usb_interfaces_trigger_on_return() {
        for path in [
            r"\\?\DISPLAY#AUSAA08#unit",
            r"\\?\USB#VID_0b05&PID_1c9b#unit",
            r"\\?\USB#VID_0B05&PID_1C9E#hub",
        ] {
            let path: Vec<u16> = path.encode_utf16().take(KORG.len()).collect();
            assert!(relevant(&path, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL));
            assert!(!relevant(&path, CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL));
        }
        let other: Vec<u16> = r"\\?\DISPLAY#ACI24A5#other".encode_utf16().collect();
        assert!(!relevant(&other, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL));
    }

    #[test]
    fn quick_replug_counts_both_edges_and_rejects_incomplete_payloads() {
        #[repr(C)]
        struct Event {
            kind: i32,
            reserved: u32,
            class: windows_sys::core::GUID,
            link: [u16; 64],
        }
        assert_eq!(offset_of!(Event, link), LINK);
        let mut event = Event {
            kind: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            reserved: 0,
            class: GUID_DEVINTERFACE_USB_DEVICE,
            link: [0; 64],
        };
        for (dst, src) in event
            .link
            .iter_mut()
            .zip(r"\\?\USB#VID_0944&PID_0117#test".encode_utf16())
        {
            *dst = src;
        }
        let count = AtomicU64::new(0);
        let emit = |action, bytes| unsafe {
            notify(
                null_mut(),
                (&raw const count).cast(),
                action,
                (&raw const event).cast(),
                bytes,
            )
        };
        let full = size_of::<Event>() as u32;
        emit(CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, full);
        emit(CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, full);
        emit(CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, LINK as u32 + 2);
        emit(-1, full);
        assert_eq!(count.load(Ordering::Relaxed), 2);
    }
}
