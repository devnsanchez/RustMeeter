//! A second launch reopens the existing console, including in physical-only
//! mode where no virtual driver holds the separate Ondes device lock.
use crate::tray;
use std::{
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND},
        System::Threading::CreateMutexW,
        UI::WindowsAndMessaging::{FindWindowExW, GetPropW, RemovePropW, SetPropW},
    },
    core::{PCWSTR, w},
};

const MARK: PCWSTR = w!("RustMeeter.Console.Root.1");

pub(crate) struct Instance(HANDLE);

impl Instance {
    // A failed lock cannot prove exclusive ownership of the audio session.
    fn checked(handle: HANDLE) -> Option<Self> {
        if handle.is_null() {
            return None;
        }
        Some(Self(handle))
    }

    pub(crate) fn acquire(autostart: bool) -> Option<Self> {
        let handle = unsafe { CreateMutexW(null(), 0, w!("Local\\RustMeeter.Console.1")) };
        let error = unsafe { GetLastError() };
        let instance = Self::checked(handle)?;
        if error != ERROR_ALREADY_EXISTS {
            return Some(instance);
        }
        drop(instance);
        if !autostart {
            // A double-click can precede creation of the first window.
            for _ in 0..50 {
                if let Some(hwnd) = existing() {
                    tray::restore(hwnd as isize);
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        None
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn existing() -> Option<HWND> {
    let mut previous = null_mut();
    loop {
        // FindWindowEx includes hidden top-level windows. Check the property
        // too so an unrelated window with the same caption is never activated.
        let hwnd = unsafe { FindWindowExW(null_mut(), previous, null(), w!("RustMeeter")) };
        if hwnd.is_null() {
            return None;
        }
        if unsafe { GetPropW(hwnd, MARK) } == hwnd {
            return Some(hwnd);
        }
        previous = hwnd;
    }
}

pub(crate) fn register(hwnd: isize) {
    unsafe { SetPropW(hwnd as HWND, MARK, hwnd as HANDLE) };
}

pub(crate) fn unregister(hwnd: isize) {
    unsafe { RemovePropW(hwnd as HWND, MARK) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_mutex_cannot_start_another_console() {
        assert!(Instance::checked(null_mut()).is_none());
    }
}
