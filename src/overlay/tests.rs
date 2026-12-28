use super::*;
use crate::midi;

#[test]
fn partial_settings_keep_the_original_popup_defaults() {
    let original = Options {
        position: Position::Bottom,
        lifetime: Lifetime::Normal,
        fade: true,
        icons: true,
    };
    assert_eq!(Options::default(), original);
    let custom: Options = serde_json::from_str(r#"{"icons":false,"position":"TopRight"}"#).unwrap();
    assert_eq!(
        custom,
        Options {
            icons: false,
            position: Position::TopRight,
            ..original
        }
    );
    let json = serde_json::to_string(&custom).unwrap();
    assert_eq!(serde_json::from_str::<Options>(&json).unwrap(), custom);
}

#[test]
fn popup_lifetime_precedes_the_optional_fade() {
    for (lifetime, millis) in [
        (Lifetime::Short, 1000),
        (Lifetime::Normal, 1700),
        (Lifetime::Long, 3000),
    ] {
        let hold = Duration::from_millis(millis);
        let mut options = Options {
            lifetime,
            ..Options::default()
        };
        assert_eq!(options.alpha(hold), Some(255));
        assert_eq!(options.alpha(hold + FADE / 2), Some(127));
        assert_eq!(options.alpha(hold + FADE), None);
        options.fade = false;
        assert_eq!(options.alpha(hold - Duration::from_millis(1)), Some(255));
        assert_eq!(options.alpha(hold), None);
    }
}

#[test]
fn voice_popup_distinguishes_preparation_play_and_stop() {
    let mut p = Profile::default();
    p.voice.set(2, 127);
    let prepared = Volume::new(&p, Action::Voice(2)).unwrap();
    assert_eq!(prepared.label, "Robot · en attente");
    assert_eq!(prepared.percent, 100);
    p.voice.enabled = true;
    assert_eq!(
        Volume::new(&p, Action::Voice(2)).unwrap().label,
        "Voix · Robot"
    );
    assert_eq!(
        Volume::new(&p, Action::VoicePower(true))
            .unwrap()
            .voice_status,
        Some("Play")
    );
    p.voice.enabled = false;
    assert_eq!(
        Volume::new(&p, Action::VoicePower(false)).unwrap().label,
        "Voix naturelle"
    );
}

#[test]
fn value_matches_the_controller_with_both_gain_ranges() {
    let mut profile = Profile::default();
    for limited in [false, true] {
        profile.limit_midi = limited;
        for cc in 0..=127 {
            profile.channels[0].gain = midi::gain(cc, limited);
            let v = Volume::new(&profile, Action::Gain(0)).unwrap();
            let expected = (f32::from(cc) * 100. / 127.).round() as u8;
            assert_eq!(v.percent, expected);
        }
    }
}

#[test]
fn follows_endpoint_not_grid_slot_and_keeps_gain_on_mute() {
    let mut p = Profile::default();
    p.labels[2] = "Discussion".into();
    p.inputs[2] = Some(format!("{}{}", endpoints::LOOPBACK, endpoints::EXTRA));
    p.channels[2].mute = true;
    p.channels[2].gain = -15.;
    let view = Volume::new(&p, Action::Mute(2)).unwrap();
    assert!(view.muted);
    assert_eq!(view.percent, 75);
    assert_eq!(view.label, "Discussion");
    assert_eq!(view.glyph, CHAT);
    assert_eq!(view.input, p.inputs[2]);
    p.outputs[0] = Some("Haut-parleurs (Logitech PRO X Wireless Gaming Headset)".into());
    let view = Volume::new(&p, Action::Master(0)).unwrap();
    assert_eq!(view.glyph, HEADPHONES);
    assert_eq!(view.label, "Sortie A1");
    assert_eq!(view.input, None);
    assert_eq!(symbol("Entrée ligne (Realtek)", false), LINE);
    assert_eq!(symbol("Microphone (Headset)", false), MIC);
    assert_eq!(symbol("Microsoft USB Headset", true), HEADPHONES);
    assert!(Volume::new(&p, Action::Route(2, 1)).is_none());
}

#[test]
#[ignore = "Affiche brièvement la barre sur le bureau, sans ouvrir de port MIDI ou audio"]
fn desktop_volume_popup() {
    use std::{ptr::null_mut, thread::sleep, time::Instant};
    use windows_sys::{
        Win32::{
            Foundation::{POINT, RECT},
            Graphics::Gdi::*,
            UI::{HiDpi::*, WindowsAndMessaging::*},
        },
        core::w,
    };
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let overlay = Overlay::new().unwrap();
    let mut hwnd = null_mut();
    loop {
        hwnd = unsafe {
            FindWindowExW(
                null_mut(),
                hwnd,
                w!("STATIC"),
                w!("RustMeeter · Volume MIDI"),
            )
        };
        assert!(!hwnd.is_null());
        if unsafe { GetWindowThreadProcessId(hwnd, null_mut()) } == overlay.thread_id {
            break;
        }
    }
    let visible = || unsafe { IsWindowVisible(hwnd) != 0 };
    assert!(!visible());
    let mut p = Profile::default();
    p.labels[0] = "Micro".into();
    p.channels[0].gain = -21.;
    let listen = overlay.listener();
    let focus = unsafe { GetForegroundWindow() };
    listen(&p, Action::Gain(0));
    let now = Instant::now();
    while !visible() && now.elapsed() < Duration::from_secs(1) {
        sleep(Duration::from_millis(10));
    }
    assert!(visible());
    let mut area = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut r = RECT::default();
    unsafe {
        assert_eq!(GetForegroundWindow(), focus);
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let flags = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        assert_eq!(style & flags, flags);
        assert_ne!(GetWindowRect(hwnd, &mut r), 0);
        assert_ne!(
            GetMonitorInfoW(
                MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
                &mut area
            ),
            0
        );
        assert_ne!(
            WindowFromPoint(POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2
            }),
            hwnd
        );
    }
    let work = area.rcWork;
    println!(
        "Desktop {}x{}, popup {}x{} at {},{}",
        work.right - work.left,
        work.bottom - work.top,
        r.right - r.left,
        r.bottom - r.top,
        r.left,
        r.top
    );
    assert!((r.left + r.right - work.left - work.right).abs() <= 1);
    assert!(r.bottom < work.bottom && work.bottom - r.bottom < r.bottom - r.top);
    sleep(Duration::from_millis(600));
    overlay.hide();
    sleep(Duration::from_millis(150));
    assert!(!visible());
    p.labels[5] = "MASTER".into();
    p.inputs[5] = Some(format!("{}{}", endpoints::LOOPBACK, endpoints::MASTER));
    p.channels[5].gain = -27.4;
    overlay.preview(&p);
    sleep(Duration::from_millis(1100));
    assert!(visible());
    p.outputs[1] = Some("Casque USB".into());
    p.buses[1].gain = -19.;
    listen(&p, Action::Master(1));
    sleep(Duration::from_millis(1050));
    assert!(visible());
    p.channels[0].mute = true;
    listen(&p, Action::Mute(0));
    sleep(DISPLAY + FADE + Duration::from_millis(200));
    assert!(!visible());
}
