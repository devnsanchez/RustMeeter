//! Independent, non-activating volume and routing windows on the primary display.
use super::paint::Frame;
use super::{Command, Options, Pending, Position, Volume, apps, routes};
use crate::{
    app_audio::assigned,
    endpoints::{self, LOOPBACK},
};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::thread;
use std::time::Instant;
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT, RECT, SIZE},
        Graphics::Gdi::*,
        System::Threading::GetCurrentThreadId,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

pub(super) fn start(
    pending: Pending,
    routes_rx: std::sync::mpsc::Receiver<routes::Event>,
) -> Result<u32, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    thread::Builder::new()
        .name("Barre MIDI".into())
        .spawn(move || {
            // All HWND and DC operations stay on this thread. The built-in
            // STATIC class supplies a window procedure, no Rust callback needed.
            unsafe {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            let hwnd = create(w!("RustMeeter · Volume MIDI"));
            if hwnd.is_null() {
                let _ = tx.send(Err(std::io::Error::last_os_error().to_string()));
                return;
            }
            if tx.send(Ok(unsafe { GetCurrentThreadId() })).is_ok() {
                run(hwnd, pending, routes_rx);
            }
            unsafe {
                DestroyWindow(hwnd);
            }
        })
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?
}

pub(super) fn create(title: PCWSTR) -> HWND {
    unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("STATIC"),
            title,
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    }
}

pub(super) fn wake(id: u32) -> bool {
    unsafe { PostThreadMessageW(id, WM_APP, 0, 0) != 0 }
}

pub(super) fn stop(id: u32) {
    unsafe {
        PostThreadMessageW(id, WM_QUIT, 0, 0);
    }
}

struct Popup {
    frame: Frame,
    point: POINT,
    options: Options,
    volume: Volume,
    updated: Instant,
}

impl Popup {
    fn update(previous: Option<Self>, mut volume: Volume, options: Options) -> Option<Self> {
        if !options.icons {
            volume.input = None;
        }
        // Keep the backing bitmap for the whole gesture. Re-check the work
        // area and DPI when opening again, e.g. after a monitor reconnect.
        if let Some(mut view) = previous.filter(|view| view.options == options) {
            view.volume = volume;
            view.updated = Instant::now();
            return Some(view);
        }
        let (frame, point) = frame_at(options.position)?;
        Some(Self {
            frame,
            point,
            options,
            volume,
            updated: Instant::now(),
        })
    }

    fn present(&self, hwnd: HWND, alpha: u8) {
        present(hwnd, &self.frame, self.point, alpha);
    }
}

impl Position {
    fn at_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::Top | Self::TopRight)
    }

    fn origin(self, area: RECT, size: SIZE, margin: i32) -> POINT {
        let width = area.right - area.left - size.cx;
        let height = area.bottom - area.top - size.cy;
        let edge = margin.min((width / 2).max(0));
        let x = match self {
            Self::TopLeft | Self::BottomLeft => edge,
            Self::Top | Self::Bottom => width / 2,
            Self::TopRight | Self::BottomRight => width - edge,
        };
        let gap = margin.min((height / 2).max(0));
        POINT {
            x: area.left + x,
            y: area.top + if self.at_top() { gap } else { height - gap },
        }
    }

    pub(super) fn row(self, mut origin: POINT, height: i32, index: usize) -> POINT {
        origin.y += index as i32 * if self.at_top() { height } else { -height };
        origin
    }
}

pub(super) fn frame_at(position: Position) -> Option<(Frame, POINT)> {
    let monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut y) = (96, 96);
    unsafe {
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y);
    }
    let scale = (dpi as f32 / 96.).clamp(1., 5.);
    let frame = Frame::new(scale)?;
    let point = position.origin(info.rcWork, frame.size, (16. * scale).round() as i32);
    Some((frame, point))
}

pub(super) fn present(hwnd: HWND, frame: &Frame, point: POINT, alpha: u8) {
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: alpha,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        UpdateLayeredWindow(
            hwnd,
            null_mut(),
            &point,
            &frame.size,
            frame.dc,
            &POINT::default(),
            0,
            &blend,
            ULW_ALPHA,
        );
    }
}

// The Applications worker refreshes virtual strips while a notice is visible.
// Other loopbacks retain their one-off WASAPI lookup outside the display thread.
#[derive(Default)]
pub(super) struct Icons {
    assigned: Option<Arc<[apps::AppIcon]>>,
    pending: Option<thread::JoinHandle<(String, Option<apps::AppIcon>)>>,
    cached: Option<(String, Option<apps::AppIcon>)>,
}

impl Icons {
    fn for_strip(&self, input: Option<&str>) -> Option<Arc<[apps::AppIcon]>> {
        let target = endpoints::identify(input?.strip_prefix(LOOPBACK)?)?;
        assigned::icons(target, self.assigned.as_ref())
    }

    pub(super) fn lookup(&mut self, input: Option<&str>) -> &[apps::AppIcon] {
        self.assigned = self.for_strip(input);
        if let Some(group) = &self.assigned {
            self.cached = None;
            return group;
        }
        let Some(input) = input else { return &[] };
        if let Some((key, icon)) = &self.cached
            && key == input
        {
            return icon.as_slice();
        }
        if self.pending.is_none() {
            let name = input.to_owned();
            self.pending = thread::Builder::new()
                .name("Icône MIDI".into())
                .spawn(move || {
                    let icon = apps::resolve(&name);
                    (name, icon)
                })
                .ok();
        }
        &[]
    }

    pub(super) fn poll(&mut self, input: Option<&str>) -> bool {
        if self.pending.as_ref().is_some_and(|h| h.is_finished()) {
            self.cached = self.pending.take().and_then(|h| h.join().ok());
            return true;
        }
        // A refresh in Applications may finish during this notification.
        let current = self.for_strip(input);
        match (&current, &self.assigned) {
            (Some(now), Some(previous)) => !Arc::ptr_eq(now, previous),
            (None, None) => false,
            _ => true,
        }
    }
}

fn run(hwnd: HWND, pending: Pending, rx: std::sync::mpsc::Receiver<routes::Event>) {
    let mut popup: Option<Popup> = None;
    let mut sends = routes::Stack::default();
    let mut icons = Icons::default();
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        match msg.message {
            routes::MESSAGE if msg.hwnd.is_null() => {
                for event in rx.try_iter() {
                    sends.handle(event);
                }
                sends.refresh(hwnd, popup.is_some());
                continue;
            }
            WM_TIMER if msg.hwnd == hwnd && msg.wParam == routes::TIMER => {
                sends.refresh(hwnd, popup.is_some());
                continue;
            }
            WM_APP if msg.hwnd.is_null() => {
                let command = pending.lock().ok().and_then(|mut slot| {
                    slot.command.take().map(|command| (command, slot.options))
                });
                let Some((command, options)) = command else {
                    continue;
                };
                let opening = popup.is_none();
                if let Command::Show(volume) = command
                    && let Some(mut view) = Popup::update(popup.take(), volume, options)
                {
                    let icon = icons.lookup(view.volume.input.as_deref());
                    view.frame.draw(&view.volume, icon);
                    view.present(hwnd, 255);
                    if opening {
                        sends.reserve_volume_space();
                        unsafe {
                            if SetTimer(hwnd, 1, 25, None) == 0 {
                                continue;
                            }
                            SetWindowPos(
                                hwnd,
                                HWND_TOPMOST,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                            );
                        }
                    }
                    popup = Some(view);
                    continue;
                }
            }
            WM_TIMER if msg.hwnd == hwnd && msg.wParam == 1 => {
                let Some(view) = &mut popup else { continue };
                if let Some(alpha) = view.options.alpha(view.updated.elapsed()) {
                    if alpha < 255 {
                        view.present(hwnd, alpha);
                    } else if icons.poll(view.volume.input.as_deref()) {
                        let icon = icons.lookup(view.volume.input.as_deref());
                        view.frame.draw(&view.volume, icon);
                        view.present(hwnd, 255);
                    }
                    continue;
                }
            }
            _ => {
                unsafe {
                    DispatchMessageW(&msg);
                }
                continue;
            }
        }
        unsafe {
            KillTimer(hwnd, 1);
            ShowWindow(hwnd, SW_HIDE);
        }
        popup = None;
        icons = Icons::default();
        sends.refresh(hwnd, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_audio::{App, Destination};

    #[test]
    fn volume_and_send_redraw_when_the_last_silent_aux_app_closes() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let worker = Arc::new(tx);
        assigned::connect(&worker);
        let aux = endpoints::AUX;
        let input = format!("{LOOPBACK}{aux}");
        let mut volume = Icons::default();
        let mut send = Icons::default();
        assigned::publish(&[App {
            path: r"C:\Music\Player.exe".into(),
            name: "Player".into(),
            icon: Some(vec![1; 4096]),
            active: false,
            window: false,
            waiting: false,
            actual: String::new(),
            outputs: vec![aux],
            selected: Some(Destination::Ondes(aux)),
            detail: String::new(),
            selection: None,
        }]);
        for notice in [&mut volume, &mut send] {
            assert_eq!(notice.lookup(Some(&input))[0].name, "Player");
            assert!(!notice.poll(Some(&input)));
        }
        assigned::publish(&[]);
        for notice in [&mut volume, &mut send] {
            assert!(notice.poll(Some(&input)));
            assert!(notice.lookup(Some(&input)).is_empty());
            assert!(notice.pending.is_none());
            assert!(!notice.poll(Some(&input)));
        }
    }

    #[test]
    fn six_anchors_stack_sends_inward_from_the_volume_bar() {
        let area = RECT {
            left: 32,
            top: 48,
            right: 1952,
            bottom: 1128,
        };
        // 150% scaling, with space reserved along the top and left edges.
        let size = SIZE { cx: 522, cy: 138 };
        for (position, x, y, dy) in [
            (Position::TopLeft, 56, 72, 138),
            (Position::Top, 731, 72, 138),
            (Position::TopRight, 1406, 72, 138),
            (Position::BottomLeft, 56, 966, -138),
            (Position::Bottom, 731, 966, -138),
            (Position::BottomRight, 1406, 966, -138),
        ] {
            let origin = position.origin(area, size, 24);
            for index in 0..=3 {
                let point = position.row(origin, size.cy, index);
                assert_eq!((point.x, point.y), (x, y + index as i32 * dy));
                assert!(point.y >= area.top && point.y + size.cy <= area.bottom);
            }
        }
    }
}
