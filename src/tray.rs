//! Notification area for the root window. Explorer messages and menu commands
//! run on its UI thread, independently of the audio streams and MIDI worker.
use eframe::egui::Context;
use std::{
    cell::Cell,
    ptr,
    rc::Rc,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CALLBACK: u32 = WM_APP + 0x524;
const OPEN_CONSOLE: u32 = CALLBACK + 1;
const HIDDEN_TIMER: usize = CALLBACK as usize;
const ICON_ID: u32 = 1;
const KEY_SELECT: u32 = NIN_SELECT | NINF_KEY;
const OPEN: i32 = 1;
const QUIT: i32 = 2;
const RETRY_DELAY: Duration = Duration::from_secs(2);
const HIDDEN_GRACE: Duration = Duration::from_secs(15);
const CHECK_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Event {
    Open,
    Quit,
}

// Keep the window subclass alive across shell restarts. A working callback
// alone does not mean the shell still has our icon.
struct Registration {
    missing_since: Option<Instant>,
    next_check: Instant,
}

impl Registration {
    fn new(now: Instant) -> Self {
        Self {
            missing_since: Some(now),
            next_check: now,
        }
    }

    fn due(&self, now: Instant, hidden: bool) -> bool {
        (hidden || self.missing_since.is_some()) && now >= self.next_check
    }

    fn record(&mut self, now: Instant, success: bool) {
        self.next_check = if success {
            self.missing_since = None;
            now + CHECK_INTERVAL
        } else {
            let deadline = *self.missing_since.get_or_insert(now) + HIDDEN_GRACE;
            if now < deadline {
                (now + RETRY_DELAY).min(deadline)
            } else {
                now + CHECK_INTERVAL
            }
        };
    }

    fn timed_out(&self, now: Instant) -> bool {
        self.missing_since
            .is_some_and(|since| now >= since + HIDDEN_GRACE)
    }
}

struct State {
    ctx: Context,
    taskbar_created: u32,
    pending: Cell<Option<Event>>,
    attached: Cell<bool>,
    // Some(maximize) while waiting for the first explicit open at sign-in.
    deferred_show: Cell<Option<bool>>,
    shell_changed: Cell<bool>,
}

pub(crate) struct Tray {
    hwnd: HWND,
    state: Rc<State>,
    registration: Registration,
}

impl Tray {
    pub(crate) fn new(
        hwnd: isize,
        ctx: Context,
        deferred_show: Option<bool>,
    ) -> Result<Self, String> {
        let hwnd = hwnd as HWND;
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        if hwnd.is_null() || taskbar_created == 0 {
            return Err("Zone de notification Windows indisponible.".into());
        }
        let mut existing = 0;
        if unsafe { GetWindowSubclass(hwnd, Some(callback), CALLBACK as usize, &mut existing) } != 0
        {
            return Err("Cette fenêtre possède déjà une icône.".into());
        }
        let state = Rc::new(State {
            ctx,
            taskbar_created,
            pending: Cell::new(None),
            attached: Cell::new(true),
            deferred_show: Cell::new(deferred_show),
            shell_changed: Cell::new(false),
        });
        // The subclass owns one reference until detach, even if Windows
        // destroys the window before eframe drops the application.
        let data = Rc::into_raw(state.clone());
        if unsafe { SetWindowSubclass(hwnd, Some(callback), CALLBACK as usize, data as usize) } == 0
        {
            unsafe { drop(Rc::from_raw(data)) };
            return Err("Impossible de recevoir les commandes de l’icône Windows.".into());
        }
        let mut tray = Self {
            hwnd,
            state,
            registration: Registration::new(Instant::now()),
        };
        if deferred_show.is_some() && !tray.schedule_hidden_updates() {
            return Err("Impossible de démarrer la console en arrière-plan.".into());
        }
        tray.refresh();
        Ok(tray)
    }

    pub(crate) fn schedule_hidden_updates(&self) -> bool {
        // A hidden HWND can stop receiving winit's redraw requests. Keep
        // device discovery, sign-in retries and MIDI synchronization running.
        unsafe { SetTimer(self.hwnd, HIDDEN_TIMER, 400, None) != 0 }
    }

    pub(crate) fn notify_update(&self, version: &str) -> bool {
        if !self.ready() {
            return false;
        }
        let notice = update_notice(self.hwnd, version);
        // Explorer can suppress the notification. Never force the window open.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &notice) != 0 }
    }

    pub(crate) fn ready(&self) -> bool {
        self.state.attached.get()
            && !self.state.shell_changed.get()
            && self.registration.missing_since.is_none()
    }

    pub(crate) fn refresh(&mut self) {
        let check_existing = self.ready();
        self.state.shell_changed.set(false);
        let success = self.state.attached.get()
            && ensure_icon(
                self.hwnd,
                check_existing,
                load_icon,
                |command, icon| unsafe { Shell_NotifyIconW(command, icon) != 0 },
            );
        self.registration.record(Instant::now(), success);
    }

    pub(crate) fn poll(&mut self, hidden: bool, closing_to_tray: bool) -> Option<Event> {
        if closing_to_tray
            || self.state.shell_changed.get()
            || self.registration.due(Instant::now(), hidden)
        {
            self.refresh();
        }
        if !self.ready() {
            self.state.ctx.request_repaint_after(
                self.registration
                    .next_check
                    .saturating_duration_since(Instant::now()),
            );
        }
        if let Some(event) = self.state.pending.take() {
            return Some(event);
        }
        if hidden && self.registration.timed_out(Instant::now()) && self.state.attached.get() {
            // Avoid stranding the mixer or taking focus during a shell outage.
            self.state.deferred_show.set(None);
            unsafe { ShowWindow(self.hwnd, SW_SHOWMINNOACTIVE) };
            return Some(Event::Open);
        }
        None
    }
}

impl State {
    fn reveal(&self, hwnd: HWND, event: Event) {
        if event != Event::Open || self.pending.get().is_none() {
            self.pending.set(Some(event));
        }
        let maximize = self.deferred_show.take().unwrap_or(false);
        unsafe { KillTimer(hwnd, HIDDEN_TIMER) };
        show(hwnd, maximize);
        self.ctx.request_repaint();
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        detach(self.hwnd, &self.state);
    }
}

fn detach(hwnd: HWND, state: &Rc<State>) {
    if !state.attached.replace(false) {
        return;
    }
    unsafe {
        KillTimer(hwnd, HIDDEN_TIMER);
        if RemoveWindowSubclass(hwnd, Some(callback), CALLBACK as usize) != 0 {
            drop(Rc::from_raw(Rc::as_ptr(state)));
        }
        Shell_NotifyIconW(NIM_DELETE, &identity(hwnd));
    }
}

fn identity(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn shell_text<const N: usize>(text: &str) -> [u16; N] {
    let mut buffer = [0; N];
    for (unit, value) in buffer
        .iter_mut()
        .take(N.saturating_sub(1))
        .zip(text.encode_utf16())
    {
        *unit = value;
    }
    buffer
}

fn update_notice(hwnd: HWND, version: &str) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME,
        szInfoTitle: shell_text("Mise à jour de RustMeeter"),
        szInfo: shell_text(&format!(
            "La version {version} est disponible. Ouvre la console pour découvrir les nouveautés et choisir quand l’installer."
        )),
        ..identity(hwnd)
    }
}

fn load_icon() -> HICON {
    // Resource 1 in RustMeeter.rc. LR_SHARED keeps ownership with Windows.
    unsafe {
        LoadImageW(
            GetModuleHandleW(ptr::null()),
            ptr::without_provenance(1),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        )
    }
}

fn ensure_icon(
    hwnd: HWND,
    check_existing: bool,
    load: impl FnOnce() -> HICON,
    mut notify: impl FnMut(u32, &NOTIFYICONDATAW) -> bool,
) -> bool {
    let mut icon = identity(hwnd);
    icon.uCallbackMessage = CALLBACK;
    // Probe the same HWND and ID without replacing the image or sending a balloon.
    icon.uFlags = NIF_MESSAGE;
    if check_existing && notify(NIM_MODIFY, &icon) {
        return true;
    }
    icon.uFlags |= NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    icon.szTip = shell_text(&format!("{} · Ouvrir la console", crate::APP_VERSION));
    icon.hIcon = load();
    if icon.hIcon.is_null() || (!notify(NIM_ADD, &icon) && !notify(NIM_MODIFY, &icon)) {
        return false;
    }
    icon.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    if !notify(NIM_SETVERSION, &icon) {
        return false;
    }
    // Some shells acknowledge ADD and SETVERSION even if they discarded
    // the icon. Confirm the callback before making the mixer inaccessible.
    icon.uFlags = NIF_MESSAGE;
    notify(NIM_MODIFY, &icon)
}

pub(crate) fn restore(hwnd: isize) {
    let hwnd = hwnd as HWND;
    // Ask the owning thread to release the first-show guard, including when
    // the user starts a second copy from a desktop shortcut.
    if unsafe { IsWindowVisible(hwnd) == 0 && PostMessageW(hwnd, OPEN_CONSOLE, 0, 0) != 0 } {
        return;
    }
    show(hwnd, false);
}

fn show(hwnd: HWND, maximize: bool) {
    unsafe {
        // SW_RESTORE on an already maximized window would unmaximize it.
        let mode = if maximize {
            SW_MAXIMIZE
        } else if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        if GetWindowThreadProcessId(hwnd, ptr::null_mut()) == GetCurrentThreadId() {
            ShowWindow(hwnd, mode);
        } else {
            ShowWindowAsync(hwnd, mode);
        }
        SetForegroundWindow(hwnd);
    }
}

fn menu(hwnd: HWND, mut anchor: POINT) -> Option<Event> {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return Some(Event::Open);
        }
        let ready = AppendMenuW(menu, MF_STRING, OPEN as usize, w!("Ouvrir RustMeeter")) != 0
            && AppendMenuW(menu, MF_STRING, QUIT as usize, w!("Quitter RustMeeter")) != 0;
        if !ready {
            DestroyMenu(menu);
            return Some(Event::Open);
        }
        if anchor.x == -1 && anchor.y == -1 {
            GetCursorPos(&mut anchor);
        }
        SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            anchor.x,
            anchor.y,
            0,
            hwnd,
            ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match choice {
            OPEN => Some(Event::Open),
            QUIT => Some(Event::Quit),
            _ => {
                Shell_NotifyIconW(NIM_SETFOCUS, &identity(hwnd));
                None
            }
        }
    }
}

enum Notification {
    Open,
    Menu(POINT),
}

fn notification(wparam: WPARAM, lparam: LPARAM) -> Option<Notification> {
    // Version 4 places the icon ID in the high word of LPARAM. The point
    // can be negative, e.g. for a taskbar left of the primary display.
    if (lparam as u32 >> 16) != ICON_ID {
        return None;
    }
    match (lparam as u32) & 0xffff {
        NIN_SELECT | KEY_SELECT | WM_LBUTTONUP | NIN_BALLOONUSERCLICK => Some(Notification::Open),
        WM_CONTEXTMENU => Some(Notification::Menu(POINT {
            x: wparam as i16 as i32,
            y: (wparam >> 16) as i16 as i32,
        })),
        _ => None,
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    let ptr = data as *const State;
    // All callbacks run on the installing thread. Take a temporary reference
    // across nested message loops (notably TrackPopupMenu and ShowWindow).
    let state = unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };
    if state.deferred_show.get().is_some() && lparam != 0 {
        // eframe forces a show after its first render. winit then rewrites
        // the style including WS_VISIBLE. Suppress both before the window
        // can be displayed. Windows owns these structures for the callback.
        match message {
            WM_WINDOWPOSCHANGING => unsafe {
                let pos = &mut *(lparam as *mut WINDOWPOS);
                pos.flags = (pos.flags & !SWP_SHOWWINDOW) | SWP_NOACTIVATE;
            },
            WM_STYLECHANGING if wparam as i32 == GWL_STYLE => unsafe {
                (*(lparam as *mut STYLESTRUCT)).styleNew &= !WS_VISIBLE;
            },
            _ => {}
        }
    }
    if message == WM_TIMER && wparam == HIDDEN_TIMER {
        unsafe {
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                PostMessageW(hwnd, WM_PAINT, 0, 0);
            } else {
                KillTimer(hwnd, HIDDEN_TIMER);
            }
        }
        return 0;
    }
    if message == WM_NCDESTROY {
        detach(hwnd, &state);
    } else if state.attached.get()
        && (message == CALLBACK || message == OPEN_CONSOLE || message == state.taskbar_created)
    {
        let event = if message == OPEN_CONSOLE {
            Some(Event::Open)
        } else if message == state.taskbar_created {
            // Defer shell calls until after this broadcast has returned.
            state.shell_changed.set(true);
            state.ctx.request_repaint();
            None
        } else {
            match notification(wparam, lparam) {
                Some(Notification::Open) => Some(Event::Open),
                Some(Notification::Menu(anchor)) => menu(hwnd, anchor),
                None => None,
            }
        };
        if let Some(event) = event
            && state.attached.get()
        {
            state.reveal(hwnd, event);
        }
        return 0;
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_restart_retries_even_with_the_console_open() {
        let start = Instant::now();
        let mut icon = Registration::new(start);
        icon.record(start, true);
        assert!(!icon.due(start + CHECK_INTERVAL, false));
        assert!(icon.due(start + CHECK_INTERVAL, true));

        let lost = start + CHECK_INTERVAL;
        icon.record(lost, false);
        assert!(!icon.due(lost, true));
        assert!(icon.due(lost + RETRY_DELAY, false));
        icon.record(lost + RETRY_DELAY, true);
        assert!(!icon.timed_out(lost + HIDDEN_GRACE));
        assert!(!icon.due(lost + HIDDEN_GRACE, true));
    }

    #[test]
    fn repeated_failures_do_not_postpone_access_or_stop_recovery() {
        let start = Instant::now();
        let mut icon = Registration::new(start);
        let deadline = start + HIDDEN_GRACE;
        for second in 0..15 {
            let now = start + Duration::from_secs(second);
            icon.record(now, false);
            assert!(!icon.timed_out(now));
        }
        assert!(icon.due(deadline, true));
        icon.record(deadline, false);
        assert!(icon.timed_out(deadline));
        assert!(!icon.due(deadline + RETRY_DELAY, false));
        assert!(icon.due(deadline + CHECK_INTERVAL, false));
        icon.record(deadline + CHECK_INTERVAL, true);
        assert!(icon.missing_since.is_none());
    }

    #[test]
    fn close_checks_the_callback_without_changing_a_working_icon() {
        assert!(ensure_icon(
            ptr::null_mut(),
            true,
            || panic!("unexpected reload"),
            |cmd, data| {
                assert_eq!(cmd, NIM_MODIFY);
                assert_eq!(data.uID, ICON_ID);
                assert_eq!(data.uFlags, NIF_MESSAGE);
                assert_eq!(data.uCallbackMessage, CALLBACK);
                true
            }
        ));
    }

    #[test]
    fn lost_icon_is_recreated_and_partial_registration_is_repaired() {
        let hwnd = ptr::dangling_mut();
        let mut calls = Vec::new();
        let restored = ensure_icon(hwnd, true, ptr::dangling_mut, |cmd, data| {
            calls.push(cmd);
            assert_eq!((data.hWnd, data.uID), (hwnd, ICON_ID));
            if cmd == NIM_SETVERSION {
                assert_eq!(unsafe { data.Anonymous.uVersion }, NOTIFYICON_VERSION_4);
            }
            calls.len() != 1
        });
        assert!(restored);
        assert_eq!(calls, [NIM_MODIFY, NIM_ADD, NIM_SETVERSION, NIM_MODIFY]);

        for version_accepted in [false, true] {
            calls.clear();
            let ready = ensure_icon(hwnd, false, ptr::dangling_mut, |cmd, data| {
                calls.push(cmd);
                assert_eq!(data.uFlags & NIF_ICON != 0, calls.len() <= 3);
                cmd == NIM_MODIFY || (cmd == NIM_SETVERSION && version_accepted)
            });
            assert_eq!(ready, version_accepted);
            let mut expected = vec![NIM_ADD, NIM_MODIFY, NIM_SETVERSION];
            if version_accepted {
                expected.push(NIM_MODIFY);
            }
            assert_eq!(calls, expected);
        }
    }

    #[test]
    fn a_shell_acknowledging_but_discarding_the_icon_cannot_hide_the_mixer() {
        assert!(!ensure_icon(
            ptr::null_mut(),
            false,
            ptr::dangling_mut,
            |cmd, _| { matches!(cmd, NIM_ADD | NIM_SETVERSION) }
        ));
    }

    #[test]
    fn unavailable_shell_cannot_confirm_an_icon_through_setversion_alone() {
        assert!(!ensure_icon(
            ptr::null_mut(),
            true,
            ptr::dangling_mut,
            |cmd, _| {
                assert_ne!(cmd, NIM_SETVERSION);
                false
            }
        ));
    }

    #[test]
    fn update_notice_is_silent_and_opens_only_on_explicit_click() {
        let notice = update_notice(ptr::null_mut(), "1.2.34");
        assert_eq!(notice.uID, ICON_ID);
        assert_eq!(notice.uFlags, NIF_INFO);
        assert_eq!(
            notice.dwInfoFlags,
            NIIF_INFO | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME
        );
        assert!(String::from_utf16_lossy(&notice.szInfoTitle).contains("RustMeeter"));
        assert!(String::from_utf16_lossy(&notice.szInfo).contains("1.2.34"));
        assert_eq!(shell_text::<4>("1234"), [49, 50, 51, 0]);
        let msg = |event| ((ICON_ID << 16) | event) as LPARAM;
        for event in [NIN_BALLOONSHOW, NIN_BALLOONTIMEOUT, NIN_BALLOONHIDE] {
            assert!(notification(0, msg(event)).is_none());
        }
        assert!(matches!(
            notification(0, msg(NIN_BALLOONUSERCLICK)),
            Some(Notification::Open)
        ));
        assert!(notification(0, NIN_BALLOONUSERCLICK as LPARAM).is_none());
    }

    #[test]
    fn mouse_keyboard_and_menu_events_are_scoped_to_our_icon() {
        let msg = |event| ((ICON_ID << 16) | event) as LPARAM;
        for event in [NIN_SELECT, KEY_SELECT, WM_LBUTTONUP] {
            assert!(matches!(
                notification(0, msg(event)),
                Some(Notification::Open)
            ));
        }
        assert!(notification(0, NIN_SELECT as LPARAM).is_none());
        assert!(notification(0, msg(WM_MOUSEMOVE)).is_none());
        let point = (125 << 16) | ((-310_i16) as u16 as usize);
        let Some(Notification::Menu(pos)) = notification(point, msg(WM_CONTEXTMENU)) else {
            panic!("menu demandé");
        };
        assert_eq!((pos.x, pos.y), (-310, 125));
    }
}
