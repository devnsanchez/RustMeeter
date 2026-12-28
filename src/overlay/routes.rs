//! One short-lived confirmation per changed send. They use independent
//! windows and deadlines so a fader cannot overwrite a routing change.
use super::{
    HEADPHONES, MIC, MIX, Options, Overlay, Position, SPEAKER, paint::Frame, symbol, window,
};
use crate::{
    endpoints,
    midi::OnRoute,
    profile::{BUS, Profile},
};
use std::{sync::mpsc::Sender, time::Instant};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

pub(super) const MESSAGE: u32 = WM_APP + 1;
pub(super) const TIMER: usize = 2;
const MAX_VISIBLE: usize = 3;

pub(super) struct Notice {
    key: (usize, usize),
    input: Option<String>,
    pub label: String,
    pub destination: String,
    pub glyph: &'static str,
    pub enabled: bool,
}

impl Notice {
    fn new(p: &Profile, strip: usize, bus: usize) -> Self {
        let label = match p.labels[strip].trim() {
            "" => format!("Entrée {}", strip + 1),
            name => name.to_owned(),
        };
        let (glyph, name) = match p.outputs[bus].as_deref() {
            None | Some("") => (MIX, "Sans périphérique"),
            Some(d) if endpoints::identify(d) == Some(endpoints::SEND) => (MIC, "Micro virtuel"),
            Some(d) if symbol(d, true) == HEADPHONES => (HEADPHONES, "Casque"),
            Some(d) if d.starts_with("Haut-parleurs") || d.starts_with("Speakers") => {
                (SPEAKER, "Enceintes")
            }
            Some(d) => (symbol(d, true), d),
        };
        Self {
            key: (strip, bus),
            input: p.inputs[strip]
                .as_ref()
                .filter(|s| s.starts_with(endpoints::LOOPBACK))
                .cloned(),
            label,
            destination: format!("{}  ·  {name}", BUS[bus]),
            glyph,
            enabled: p.channels[strip].routes[bus],
        }
    }
}

pub(super) enum Event {
    Send(Notice),
    Clear,
    Configure(Options),
}

pub(super) fn post(tx: &Sender<Event>, thread_id: u32, event: Event) {
    if tx.send(event).is_ok() {
        unsafe {
            PostThreadMessageW(thread_id, MESSAGE, 0, 0);
        }
    }
}

impl Overlay {
    pub fn route_listener(&self) -> OnRoute {
        let tx = self.sends.clone();
        let id = self.thread_id;
        Box::new(move |p, strip, bus| post(&tx, id, Event::Send(Notice::new(p, strip, bus))))
    }

    pub fn hide_routes(&self) {
        post(&self.sends, self.thread_id, Event::Clear);
    }
}

struct Toast {
    hwnd: HWND,
    frame: Frame,
    origin: POINT,
    notice: Notice,
    icons: window::Icons,
    started: Instant,
    row: Option<usize>,
}

impl Toast {
    fn new(mut notice: Notice, options: Options) -> Option<Self> {
        let (mut frame, origin) = window::frame_at(options.position)?;
        if !options.icons {
            notice.input = None;
        }
        let mut icons = window::Icons::default();
        frame.draw_route(&notice, icons.lookup(notice.input.as_deref()));
        let hwnd = window::create(w!("RustMeeter · Envoi MIDI"));
        if hwnd.is_null() {
            return None;
        }
        Some(Self {
            hwnd,
            frame,
            origin,
            notice,
            icons,
            started: Instant::now(),
            row: None,
        })
    }

    fn show(&mut self, position: Position, row: usize, alpha: u8) {
        let input = self.notice.input.as_deref();
        if alpha == 255 && self.icons.poll(input) {
            self.frame
                .draw_route(&self.notice, self.icons.lookup(input));
        } else if self.row == Some(row) && alpha == 255 {
            return;
        }
        let point = position.row(self.origin, self.frame.size.cy, row);
        window::present(self.hwnd, &self.frame, point, alpha);
        if self.row.is_none() {
            unsafe {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        self.row = Some(row);
    }
}

impl Drop for Toast {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

#[derive(Default)]
pub(super) struct Stack {
    items: Vec<Toast>,
    timing: bool,
    options: Options,
}

impl Stack {
    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Clear => self.items.clear(),
            Event::Configure(options) => {
                self.options = options;
                self.items.clear();
            }
            Event::Send(notice) => {
                if let Some(toast) = Toast::new(notice, self.options) {
                    self.items
                        .retain(|prev| prev.notice.key != toast.notice.key);
                    self.items.insert(0, toast);
                    self.items.truncate(MAX_VISIBLE);
                }
            }
        }
    }

    fn position(&mut self, volume_visible: bool) {
        let mut row = usize::from(volume_visible);
        self.items.retain_mut(|toast| {
            let Some(alpha) = self.options.alpha(toast.started.elapsed()) else {
                return false;
            };
            toast.show(self.options.position, row, alpha);
            row += 1;
            true
        });
    }

    pub fn reserve_volume_space(&mut self) {
        self.position(true);
    }

    pub fn refresh(&mut self, owner: HWND, volume_visible: bool) {
        self.position(volume_visible);
        if self.items.is_empty() {
            if self.timing {
                unsafe {
                    KillTimer(owner, TIMER);
                }
                self.timing = false;
            }
            return;
        }
        if !self.timing {
            self.timing = unsafe { SetTimer(owner, TIMER, 25, None) != 0 };
            if !self.timing {
                self.items.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::{DISPLAY, FADE};
    use std::{ptr::null_mut, thread::sleep, time::Duration};
    use windows_sys::Win32::Foundation::RECT;

    fn profile() -> Profile {
        let mut p = Profile::default();
        p.labels[7] = "EXTRA".into();
        p.labels[6] = "AUX".into();
        p.outputs[0] = Some("Haut-parleurs (Realtek(R) Audio)".into());
        p.outputs[1] = Some("Haut-parleurs (7- Logitech PRO X Wireless Gaming Headset)".into());
        p.outputs[5] = Some(endpoints::SEND.into());
        p.channels[7].routes[1] = true;
        p.channels[7].routes[0] = false;
        p.channels[6].routes[5] = true;
        p
    }

    #[test]
    fn send_uses_actual_device_assignment_and_label() {
        let mut p = profile();
        let speakers = Notice::new(&p, 7, 0);
        assert_eq!(speakers.destination, "A1  ·  Enceintes");
        assert!(!speakers.enabled);
        let b1 = Notice::new(&p, 6, 5);
        assert_eq!(b1.destination, "B1  ·  Micro virtuel");
        assert!(b1.enabled);
        p.labels[7] = "Discussion".into();
        p.inputs[7] = Some(format!("{}{}", endpoints::LOOPBACK, endpoints::AUX));
        p.outputs.swap(0, 1);
        let phones = Notice::new(&p, 7, 0);
        assert_eq!(phones.label, "Discussion");
        assert_eq!(phones.input, p.inputs[7]);
        assert_eq!(Notice::new(&p, 7, 1).input, phones.input);
        p.inputs[7] = Some("Microphone USB".into());
        assert!(Notice::new(&p, 7, 0).input.is_none());
        assert_eq!(phones.glyph, HEADPHONES);
        assert_eq!(phones.destination, "A1  ·  Casque");
        assert_eq!(
            Notice::new(&p, 7, 2).destination,
            "A3  ·  Sans périphérique"
        );
    }

    #[test]
    #[ignore = "Affiche temporairement les notifications de routage sans accès au mix ni au MIDI"]
    fn desktop_send_notifications() {
        let overlay = Overlay::new().unwrap();
        let mut p = profile();
        let send = overlay.route_listener();
        let visible = |title| {
            let mut list = Vec::new();
            let mut hwnd = null_mut();
            unsafe {
                loop {
                    hwnd = FindWindowExW(null_mut(), hwnd, w!("STATIC"), title);
                    if hwnd.is_null() {
                        break;
                    }
                    if GetWindowThreadProcessId(hwnd, null_mut()) == overlay.thread_id
                        && IsWindowVisible(hwnd) != 0
                    {
                        let mut rect = RECT::default();
                        assert_ne!(GetWindowRect(hwnd, &mut rect), 0);
                        list.push(rect);
                    }
                }
            }
            list.sort_by_key(|r| r.top);
            list
        };
        let routes = || visible(w!("RustMeeter · Envoi MIDI"));
        let volumes = || visible(w!("RustMeeter · Volume MIDI"));
        let focus = unsafe { GetForegroundWindow() };
        send(&p, 7, 1);
        send(&p, 7, 0);
        sleep(Duration::from_millis(450));
        let pair = routes();
        assert_eq!(pair.len(), 2);
        assert!(pair[0].bottom <= pair[1].top);
        assert!(volumes().is_empty());
        assert_eq!(unsafe { GetForegroundWindow() }, focus);
        overlay.preview(&p);
        sleep(Duration::from_millis(300));
        assert_eq!(routes().len(), 2);
        assert_eq!(volumes().len(), 1);
        assert!(routes()[1].bottom <= volumes()[0].top);
        p.channels[7].routes[1] = false;
        send(&p, 7, 1);
        sleep(Duration::from_millis(150));
        assert_eq!(routes().len(), 2);
        overlay.hide_routes();
        sleep(Duration::from_millis(150));
        assert!(routes().is_empty());
        assert_eq!(volumes().len(), 1);
        send(&p, 6, 5);
        overlay.hide();
        sleep(Duration::from_millis(150));
        assert_eq!(routes().len(), 1);
        assert!(volumes().is_empty());
        sleep(DISPLAY + FADE + Duration::from_millis(100));
        assert!(routes().is_empty());
    }
}
