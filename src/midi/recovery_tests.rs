use super::*;
use crate::{midi::Binding, profile::Profile};
use std::cell::Cell;

#[test]
fn only_the_default_korg_can_use_isolation_after_a_windows_timeout() {
    let timeout = HRESULT::from_win32(0x5b4);
    assert!(can_isolate(" nanoKONTROL2 ", timeout));
    assert!(!can_isolate("nanoKONTROL2 3", timeout));
    assert!(!can_isolate("2- nanoKONTROL2", timeout));
    assert!(!can_isolate("Synth", timeout));
    assert!(!can_isolate("nanoKONTROL2", HRESULT::from_win32(5)));
}

#[test]
fn missing_korg_uses_only_a_unique_matching_windows_endpoint() {
    let name = "nanoKONTROL2";
    let windows = || vec![("2- nanoKONTROL2".to_owned(), HSTRING::from("in"))];
    let none = Vec::<(String, u8)>::new();
    let missing = || "absent".to_owned();
    assert_eq!(
        choose(name, none.clone(), windows, missing),
        Ok(Backend::WinRt(HSTRING::from("in")))
    );
    assert_eq!(
        choose("nanoKONTROL2 3", none.clone(), windows, missing),
        Err(missing())
    );
    assert_eq!(
        choose(
            "Autre",
            none.clone(),
            || panic!("wrong controller"),
            missing
        ),
        Err(missing())
    );
    let duplicate = || [windows(), windows()].concat();
    assert!(
        choose(name, none, duplicate, missing)
            .unwrap_err()
            .contains("Plusieurs")
    );
    let matched = (name.to_owned(), 1);
    assert_eq!(
        choose(
            name,
            [matched.clone()],
            || panic!("already present"),
            missing
        ),
        Ok(Backend::WinMm(1))
    );
    assert!(
        choose(
            name,
            [matched.clone(), matched],
            || panic!("ambiguous"),
            missing
        )
        .unwrap_err()
        .contains("Plusieurs")
    );
}

#[derive(Default)]
struct Fake {
    input: Option<u8>,
    input_problem: Option<String>,
    output: Option<u8>,
    busy: bool,
    opens: Cell<usize>,
    sends: Arc<Mutex<Vec<[u8; 3]>>>,
    broken: Arc<std::sync::atomic::AtomicBool>,
}

impl Hardware for Fake {
    type Input = u8;
    type Output = u8;
    type Listener = u64;
    type Sender = (Arc<Mutex<Vec<[u8; 3]>>>, Arc<std::sync::atomic::AtomicBool>);

    fn input(&self) -> Result<u8, String> {
        self.input.ok_or_else(|| {
            self.input_problem
                .clone()
                .unwrap_or_else(|| "USB absent".into())
        })
    }
    fn output(&self) -> Result<u8, String> {
        self.output.ok_or_else(|| "LED absentes".into())
    }
    fn listen(&self, _: &u8, epoch: u64) -> Result<u64, String> {
        if self.busy {
            return Err("Port occupé".into());
        }
        self.opens.set(self.opens.get() + 1);
        Ok(epoch)
    }
    fn alive(listener: &u64) -> bool {
        *listener != u64::MAX
    }
    fn connect(&self, _: &u8, _: &mut Self::Listener) -> Result<Self::Sender, String> {
        Ok((self.sends.clone(), self.broken.clone()))
    }
    fn send(_: &mut Self::Listener, sender: &mut Self::Sender, bytes: &[u8; 3]) -> bool {
        if sender.1.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        sender.0.lock().unwrap().push(*bytes);
        true
    }
}

fn setup(feedback: bool) -> (Instant, Session<Fake>) {
    let now = Instant::now();
    let mut profile = Profile::default();
    profile.channels[0].mute = true;
    profile.channels[0].routes[5] = true;
    for (cc, id) in [(48, "InMute1"), (67, "Strip8A2"), (1, "VInGainFader1")] {
        profile.bindings.push(Binding {
            status: 176,
            cc,
            id: id.into(),
            feedback: cc != 1,
            on: 127,
            off: 0,
        });
    }
    let hardware = Fake {
        input: Some(1),
        output: Some(2),
        ..Default::default()
    };
    let mut s = Session::new(
        hardware,
        Arc::new(Mutex::new(State::new(profile))),
        feedback,
        now,
    );
    s.tick(now, 0);
    (now, s)
}

#[test]
fn continuous_controls_leave_led_buffers_alone_until_a_button_or_refresh() {
    let (_, mut s) = setup(true);
    let epoch = s.epoch;
    let initial = s.sent.as_ptr();
    assert_eq!(s.sent.len(), 2);
    for v in 0..=127 {
        s.message(epoch, [176, 1, v]);
    }
    assert_eq!(s.sent.as_ptr(), initial);
    assert!(s.pending.is_empty());
    assert_eq!(s.shared.lock().unwrap().profile.channels[5].gain, 0.0);
    s.message(epoch, [176, 48, 127]);
    assert_eq!(s.hardware.sends.lock().unwrap().last(), Some(&[176, 48, 0]));
    s.shared.lock().unwrap().profile.channels[0].mute = true;
    assert!(s.sync_leds());
    assert_eq!(s.sent.as_ptr(), initial);
    assert_eq!(
        s.hardware.sends.lock().unwrap().last(),
        Some(&[176, 48, 127])
    );
}

#[test]
#[ignore = "Mesure synthétique du traitement MIDI, sans ouvrir de port"]
fn benchmark_midi_faders_with_feedback() {
    let (_, mut session) = setup(true);
    let profile = Profile::load(std::path::Path::new("Patou.json")).unwrap();
    let messages: Vec<_> = profile
        .bindings
        .iter()
        .filter(|b| b.action().is_some_and(|action| action.continuous()))
        .map(|b| [b.status, b.cc, 0])
        .collect();
    assert!(!messages.is_empty());
    session.shared.lock().unwrap().profile = profile;
    assert!(session.sync_leds());
    let sent = session.hardware.sends.lock().unwrap().len();
    let mut samples = Vec::new();
    for batch in 0..1100 {
        let start = Instant::now();
        for i in 0..256 {
            let mut msg = messages[i % messages.len()];
            msg[2] = ((i + batch) % 128) as u8;
            session.message(session.epoch, std::hint::black_box(msg));
        }
        if batch >= 100 {
            samples.push(start.elapsed().as_nanos());
        }
    }
    assert_eq!(sent, session.hardware.sends.lock().unwrap().len());
    assert!(!session.shared.lock().unwrap().last.is_empty());
    samples.sort_unstable();
    println!(
        "MIDI · 1 000 lots de 256 CC, p50/p95/p99 (ns par lot) = {}/{}/{}",
        samples[499], samples[949], samples[989]
    );
}

#[test]
fn same_id_between_polls_reopens_once_per_cycle_and_resends_all_leds() {
    let (mut now, mut s) = setup(true);
    for cycle in 1..=12 {
        now += Duration::from_secs(10);
        let edges = cycle * 2;
        s.tick(now, edges);
        assert!(s.input.is_none() && s.output.is_none());
        s.tick(now + SETTLE - Duration::from_millis(1), edges);
        assert!(!s.shared.lock().unwrap().connected);
        s.tick(now + SETTLE, edges);
        s.tick(now + SETTLE + CHECK, edges);
        let state = s.shared.lock().unwrap();
        assert_eq!(state.connections as u64, cycle + 1);
        assert!(state.connected && state.warning.is_empty());
        assert_eq!(state.led_count, 2);
        assert_eq!(
            s.hardware.sends.lock().unwrap().len(),
            (cycle as usize + 1) * 2
        );
    }
}

#[test]
fn stale_button_and_fader_events_are_ignored_and_next_press_works() {
    let (now, mut s) = setup(true);
    let old = s.input.unwrap().1;
    s.message(old, [176, 48, 127]); // mic live, release lost on unplug
    s.message(old, [176, 1, 69]);
    s.tick(now + TICK, 1);
    {
        let mut state = s.shared.lock().unwrap();
        state.profile.channels[7].routes[1] = true; // changed in UI while offline
        state.profile.buses[1].gain = -14.2;
    }
    let live = s.shared.lock().unwrap().profile.clone();
    assert!(!live.channels[0].mute && live.channels[0].routes[5]);
    assert_eq!(live.channels[5].gain, -27.4);
    s.tick(now + TICK * 2, 2);
    s.tick(now + TICK * 2 + SETTLE, 2);
    s.message(old, [176, 48, 127]);
    s.message(old, [176, 1, 127]);
    assert_eq!(s.shared.lock().unwrap().profile, live);
    assert!(
        s.hardware
            .sends
            .lock()
            .unwrap()
            .ends_with(&[[176, 48, 0], [176, 67, 127]])
    );
    s.message(s.input.unwrap().1, [176, 48, 127]);
    assert!(s.shared.lock().unwrap().profile.channels[0].mute);
}

#[test]
fn dead_relay_with_the_same_port_id_reopens_and_refreshes_leds_once() {
    let (now, mut s) = setup(true);
    let saved = s.shared.lock().unwrap().profile.clone();
    let old = s.epoch;
    s.input.as_mut().unwrap().1 = u64::MAX;
    s.tick(now + CHECK, 0);
    s.message(old, [176, 48, 127]);
    s.tick(now + CHECK * 2, 0);
    let state = s.shared.lock().unwrap();
    assert_eq!(state.profile, saved);
    assert!(state.connected);
    assert_eq!(state.connections, 2);
    assert_eq!(s.hardware.sends.lock().unwrap().len(), 4);
}

#[test]
fn polling_survives_absence_busy_port_and_changed_id_without_usb_notifications() {
    let (now, mut s) = setup(false);
    s.hardware.input = None;
    s.tick(now + CHECK, 0);
    assert!(!s.shared.lock().unwrap().connected);
    let later = now + Duration::from_secs(86400);
    s.hardware.input = Some(3);
    s.hardware.busy = true;
    s.tick(later, 0);
    assert!(s.input.is_none());
    s.hardware.busy = false;
    s.tick(later + RETRY, 0);
    assert_eq!(s.input.unwrap().0, 3);
    s.hardware.input = Some(4);
    s.tick(later + RETRY + CHECK, 0);
    assert_eq!(s.input.unwrap().0, 4);
    assert_eq!(s.hardware.opens.get(), 3);
    assert!(s.hardware.sends.lock().unwrap().is_empty());
}

#[test]
fn windows_start_failure_clears_after_port_returns_without_changing_the_mix() {
    let (now, mut s) = setup(true);
    let profile = s.shared.lock().unwrap().profile.clone();
    s.hardware.input = None;
    s.hardware.input_problem = Some("Korg USB (code 10)".into());
    s.tick(now + CHECK, 0);
    s.tick(now + CHECK + RETRY, 0);
    assert!(s.shared.lock().unwrap().warning.contains("code 10"));
    assert!(s.input.is_none() && s.output.is_none());
    s.hardware.input = Some(1);
    s.tick(now + CHECK + RETRY * 2, 0);
    let state = s.shared.lock().unwrap();
    assert!(state.connected && state.warning.is_empty());
    assert_eq!(state.profile, profile);
    assert_eq!(state.connections, 2);
    assert_eq!(state.led_count, 2);
}

#[test]
fn missing_changed_or_failing_led_output_never_interrupts_input() {
    let (now, mut s) = setup(true);
    let epoch = s.input.unwrap().1;
    s.hardware.output = None;
    s.tick(now + CHECK, 0);
    assert!(s.output.is_none());
    s.message(epoch, [176, 1, 69]);
    assert_eq!(s.shared.lock().unwrap().profile.channels[5].gain, -27.4);
    s.hardware.output = Some(7);
    s.tick(now + CHECK + RETRY, 0);
    assert_eq!(s.shared.lock().unwrap().led_count, 2);
    s.hardware.output = Some(8);
    s.tick(now + CHECK * 2 + RETRY, 0);
    assert_eq!(s.hardware.sends.lock().unwrap().len(), 6);
    s.hardware
        .broken
        .store(true, std::sync::atomic::Ordering::Relaxed);
    s.message(epoch, [176, 48, 127]);
    assert_eq!(s.shared.lock().unwrap().led_count, 0);
    s.hardware
        .broken
        .store(false, std::sync::atomic::Ordering::Relaxed);
    s.tick(now + CHECK * 3 + RETRY, 0);
    assert_eq!(s.hardware.sends.lock().unwrap().len(), 8);
    assert_eq!(s.hardware.opens.get(), 1);
    assert!(s.shared.lock().unwrap().warning.is_empty());
}
