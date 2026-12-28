//! Keep the winit window alive when hidden. The MIDI and audio workers stay
//! attached to the same Console until the user actually chooses Quit.
use super::*;
use crate::{
    instance,
    tray::{Event, Tray},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, SW_HIDE, ShowWindow};

#[derive(Default)]
pub(super) struct Desktop {
    hwnd: isize,
    tray: Option<Tray>,
    hidden: bool,
}

impl Desktop {
    pub(super) fn notify_update(&self, version: &str) -> bool {
        self.tray
            .as_ref()
            .is_some_and(|tray| tray.notify_update(version))
    }

    pub(super) fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut desktop = Self::default();
        if let Ok(handle) = cc.window_handle()
            && let RawWindowHandle::Win32(win) = handle.as_raw()
        {
            desktop.hwnd = win.hwnd.get();
            instance::register(desktop.hwnd);
        }
        desktop
    }

    fn hide(&mut self) {
        if let Some(tray) = &self.tray {
            tray.schedule_hidden_updates();
        }
        // Both hide and restore use Win32, so winit's cached visibility does
        // not swallow subsequent transitions after a second launch.
        unsafe { ShowWindow(self.hwnd as _, SW_HIDE) };
        self.hidden = true;
    }

    pub(super) fn hidden(&mut self) -> bool {
        if self.hidden && unsafe { IsWindowVisible(self.hwnd as _) } != 0 {
            self.hidden = false;
        }
        self.hidden
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        if self.hwnd != 0 {
            instance::unregister(self.hwnd);
        }
    }
}

#[derive(Debug, PartialEq)]
enum Close {
    Hide,
    Ask,
    Exit,
}

fn close_action(
    explicit_quit: bool,
    preferences: settings::Preferences,
    icon_ready: bool,
) -> Close {
    if !explicit_quit && preferences.close_to_tray {
        // Never vanish if Explorer cannot show the tray icon.
        if icon_ready { Close::Hide } else { Close::Ask }
    } else if preferences.confirm_close {
        Close::Ask
    } else {
        Close::Exit
    }
}

impl Console {
    pub(super) fn configure_tray(&mut self, ctx: &Context, hidden: bool) {
        self.settings.tray_error = None;
        if !hidden && !self.settings.prefs.close_to_tray {
            self.desktop.tray = None;
        } else if self.desktop.tray.is_none() {
            let maximize = self.settings.prefs.maximize;
            match Tray::new(self.desktop.hwnd, ctx.clone(), hidden.then_some(maximize)) {
                Ok(icon) => {
                    self.desktop.tray = Some(icon);
                    self.desktop.hidden = hidden;
                }
                Err(message) => {
                    // Without a way to restore it, leave the console visible.
                    self.settings.tray_error = Some(message);
                    if hidden && maximize {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
                    }
                }
            }
        }
    }

    pub(super) fn exit_now(&mut self, ctx: &Context) {
        self.closing = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
        ctx.request_repaint();
    }

    pub(super) fn save_and_exit(&mut self, ctx: &Context) {
        if self.session.flush(&self.mix).is_ok() {
            self.exit_now(ctx);
        } else {
            self.confirm_close = true;
            ctx.request_repaint();
        }
    }

    pub(super) fn quit(&mut self, ctx: &Context) {
        if close_action(true, self.settings.prefs, self.desktop.tray.is_some()) == Close::Ask {
            self.confirm_close = true;
        } else {
            self.save_and_exit(ctx);
        }
    }

    pub(super) fn window_events(&mut self, ctx: &Context) {
        if self.closing {
            return;
        }
        match self.desktop.tray.as_ref().and_then(Tray::poll) {
            Some(Event::Quit) => {
                self.quit(ctx);
                return;
            }
            Some(Event::Unavailable) => {
                self.desktop.tray = None;
                self.settings.tray_error =
                    Some("L’icône Windows est indisponible. Réessaie dans Paramètres.".into());
                self.message = self.settings.tray_error.clone().unwrap_or_default();
            }
            Some(Event::Open) if !self.settings.prefs.close_to_tray => {
                // Starting hidden and hiding on close are independent choices.
                self.desktop.tray = None;
            }
            Some(Event::Open) | None => {}
        }
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let action = close_action(false, self.settings.prefs, self.desktop.tray.is_some());
        if action != Close::Exit {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        match action {
            Close::Hide => {
                self.confirm_close = false;
                self.desktop.hide();
            }
            Close::Ask => self.confirm_close = true,
            Close::Exit => {
                if self.session.flush(&self.mix).is_ok() {
                    self.closing = true;
                } else {
                    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                    self.confirm_close = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sign_in_can_defer_showing_and_maximizing_the_window() {
        let mut settings = Settings::default();
        settings.prefs.maximize = true;
        for close_to_tray in [false, true] {
            settings.prefs.close_to_tray = close_to_tray;
            for start_in_tray in [false, true] {
                settings.prefs.start_in_tray = start_in_tray;
                for autostart in [false, true] {
                    let hidden = autostart && start_in_tray;
                    let viewport = settings.viewport(
                        ViewportBuilder::default(),
                        settings.starts_hidden(autostart),
                    );
                    assert_eq!(settings.starts_hidden(autostart), hidden);
                    assert_eq!(viewport.maximized, Some(!hidden));
                    assert_eq!(viewport.visible.unwrap_or(true), !hidden);
                    assert_eq!(viewport.active.unwrap_or(true), !hidden);
                }
            }
        }
    }

    #[test]
    fn closing_hides_only_with_a_working_icon_and_quit_always_bypasses_hide() {
        let mut p = settings::Preferences::default();
        assert_eq!(close_action(false, p, true), Close::Hide);
        assert_eq!(close_action(false, p, false), Close::Ask);
        assert_eq!(close_action(true, p, true), Close::Exit);
        p.confirm_close = true;
        assert_eq!(close_action(false, p, true), Close::Hide);
        assert_eq!(close_action(true, p, true), Close::Ask);
        p.close_to_tray = false;
        assert_eq!(close_action(false, p, false), Close::Ask);
        p.confirm_close = false;
        assert_eq!(close_action(false, p, false), Close::Exit);
    }
}
