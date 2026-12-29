//! Resume a saved mix independently from MIDI. Only the Windows sign-in
//! shortcut may restore Windows defaults or hide the initial window.
use super::{Console, Context, Duration, Instant, Profile, settings::Preferences};
use crate::{audio, windows_audio};

const AUDIO_TIMEOUT: Duration = Duration::from_secs(120);
const DEVICE_SETTLE: Duration = Duration::from_secs(1);
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq)]
enum AutoAudio {
    Off,
    Waiting,
    Settling(Instant),
    Started,
}

pub(super) struct Login {
    audio: AutoAudio,
    attempts: u32,
    starts: u32,
    send_progress: Option<(usize, Instant)>,
    sign_in: bool,
    midi: bool,
    since: Instant,
    next: Instant,
    sound_error: Option<String>,
    midi_error: Option<String>,
    windows_error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Session,
    Initial,
    Invalid,
}

impl Login {
    // Patou's first strip is the headset microphone (CC48). Apply this before
    // starting both the MIDI worker and the audio graph, even if the last
    // saved session left the mic live. Keep the route to B1 intact.
    pub(super) fn prepare(profile: &mut Profile) {
        profile.channels[0].mute = true;
        profile.voice.enabled = false;
    }

    pub(super) fn for_launch(
        sign_in: bool,
        source: Source,
        prefs: Preferences,
        profile: &mut Profile,
    ) -> Self {
        // The portable starter profile has no listening device selected.
        // Keep it editable until the user has configured and saved a mix.
        let resume = prefs.auto_mix && source == Source::Session;
        if sign_in || resume {
            Self::prepare(profile);
        }
        let mut login = Self::new(
            resume,
            prefs.auto_midi && source != Source::Invalid,
            profile,
        );
        login.sign_in = sign_in;
        login
    }

    fn new(audio: bool, auto_midi: bool, profile: &Profile) -> Self {
        let now = Instant::now();
        Self {
            audio: if audio {
                AutoAudio::Waiting
            } else {
                AutoAudio::Off
            },
            attempts: 0,
            starts: 0,
            send_progress: None,
            sign_in: false,
            midi: auto_midi && !profile.midi_in.trim().is_empty() && !profile.bindings.is_empty(),
            since: now,
            next: now,
            sound_error: None,
            midi_error: None,
            windows_error: None,
        }
    }

    pub(super) fn cancel_audio(&mut self) {
        self.audio = AutoAudio::Off;
        self.send_progress = None;
        self.sound_error = None;
        self.windows_error = None;
    }

    pub(super) fn cancel_midi(&mut self) {
        self.midi = false;
        self.midi_error = None;
    }

    pub(super) fn midi_pending(&self) -> bool {
        self.midi
    }

    pub(super) fn audio_pending(&self) -> bool {
        matches!(self.audio, AutoAudio::Waiting | AutoAudio::Settling(_))
    }

    pub(super) fn audio_starts(&self) -> u32 {
        self.starts
    }

    pub(super) fn audio_attempts(&self) -> u32 {
        self.attempts
    }

    // At sign-in, a complete inventory can still refer to disappearing WASAPI
    // endpoints. Require a second complete, validated plan on a later tick.
    fn ready(&mut self, now: Instant) -> bool {
        if self.sign_in && self.audio == AutoAudio::Waiting {
            let deadline = now + DEVICE_SETTLE;
            self.audio = AutoAudio::Settling(deadline);
            self.sound_error = None;
            self.next = self.next.max(deadline);
        }
        match self.audio {
            AutoAudio::Settling(deadline) => now >= deadline,
            AutoAudio::Waiting => true,
            _ => false,
        }
    }

    fn begin_attempt(&mut self, now: Instant, profile: &mut Profile) -> bool {
        if !self.ready(now) {
            return false;
        }
        // MIDI may have changed the mic since the initial load or a failed stream.
        Self::prepare(profile);
        self.attempts += 1;
        true
    }

    fn opened(&mut self) {
        self.audio = AutoAudio::Started;
        self.starts += 1;
        self.sound_error = None;
        self.send_progress = None;
    }

    fn monitoring(&self, now: Instant) -> bool {
        self.audio == AutoAudio::Started
            && now.saturating_duration_since(self.since) < AUDIO_TIMEOUT
    }

    // Check actual render callbacks, independent of the volume of the signal.
    pub(super) fn send_stalled(&mut self, now: Instant, blocks: Option<usize>) -> bool {
        let Some(count) = blocks.filter(|_| self.monitoring(now)) else {
            self.send_progress = None;
            return false;
        };
        if let Some((previous, since)) = self.send_progress
            && previous == count
        {
            return now.saturating_duration_since(since) >= SEND_TIMEOUT;
        }
        self.send_progress = Some((count, now));
        false
    }

    pub(super) fn interrupted(&mut self, now: Instant) -> bool {
        if !self.monitoring(now) {
            return false;
        }
        self.audio = AutoAudio::Waiting;
        self.send_progress = None;
        self.next = now + self.delay(now);
        self.sound_error = Some("Flux interrompu · nouvelle tentative automatique…".into());
        true
    }

    fn delay(&self, now: Instant) -> Duration {
        match now.saturating_duration_since(self.since).as_secs() {
            0..=7 => Duration::from_secs(1),
            8..=29 => Duration::from_secs(2),
            _ => Duration::from_secs(5),
        }
    }

    fn due(&mut self, now: Instant) -> bool {
        if self.audio_pending() && now.saturating_duration_since(self.since) >= AUDIO_TIMEOUT {
            self.audio = AutoAudio::Off;
            self.sound_error = Some(
                "Mix en veille · vérifie les périphériques puis clique sur Démarrer le mix.".into(),
            );
        }
        if !(self.audio_pending() || self.midi) || now < self.next {
            return false;
        }
        self.next = now + self.delay(now);
        true
    }

    pub(super) fn status(&self) -> Option<String> {
        self.sound_error
            .as_ref()
            .or(self.windows_error.as_ref())
            .or(self.midi_error.as_ref())
            .cloned()
    }
}

impl Console {
    pub(super) fn start_pending(&mut self, ctx: &Context) {
        if !(self.login.audio_pending() || self.login.midi) {
            return;
        }
        // Never start streams while a device picker or confirmation is open.
        if self.confirm_start
            || self.profiles.is_some()
            || self.selected.is_some()
            || self.confirm_close
            || self.settings.confirm_reset
        {
            ctx.request_repaint_after(Duration::from_millis(500));
            return;
        }
        let now = Instant::now();
        if self.login.due(now) {
            if self.login.midi {
                match self.connect_midi() {
                    Ok(()) => self.login.cancel_midi(),
                    Err(e) => self.login.midi_error = Some(e),
                }
            }
            if self.login.audio_pending() {
                match self.resume_mix() {
                    Ok(Some(engine)) => {
                        self.engine = Some(engine);
                        self.physical_only = false;
                        self.message.clear();
                        self.login.opened();
                        if self.login.sign_in
                            && self.login.starts == 1
                            && let Err(e) = windows_audio::restore_ondes_defaults()
                        {
                            self.login.windows_error =
                                Some(format!("Sorties Windows à vérifier · {e}"));
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        self.login.audio = AutoAudio::Waiting;
                        self.login.sound_error = Some(format!("Démarrage en attente · {e}"));
                    }
                }
            }
        }
        if self.login.audio_pending() || self.login.midi {
            ctx.request_repaint_after(self.login.next.saturating_duration_since(Instant::now()));
        }
    }

    fn resume_mix(&mut self) -> Result<Option<audio::Engine>, String> {
        if self.engine.is_some() {
            self.login.cancel_audio();
            return Ok(None);
        }
        if self.driver.as_ref().is_some_and(|d| !d.active()) {
            self.driver = None;
        }
        if self.driver.is_none() {
            self.login.audio = AutoAudio::Waiting;
            let driver = ondes_pilote::Driver::start()?;
            self.driver = Some(driver);
            self.driver_error = None;
            self.message.clear();
        }
        self.refresh();
        if let Some(e) = &self.enumeration_error {
            return Err(e.clone());
        }
        // No physical-only fallback and no substitution by the Windows default
        // microphone or speakers while devices are still appearing.
        if !self.devices.inventory.complete() {
            return Err(format!(
                "Pilote {}/{}",
                self.devices.inventory.detected(),
                crate::endpoints::NAMES.len()
            ));
        }
        let plan = self.devices.plan(&self.mix.inputs, &self.mix.outputs)?;
        if plan.physical_only {
            return Err("Pilote incomplet".into());
        }
        if self.login.sign_in && self.login.starts == 0 && audio::send_is_default() {
            windows_audio::restore_ondes_defaults()?;
        }
        if !self.login.begin_attempt(Instant::now(), &mut self.mix) {
            return Ok(None);
        }
        audio::Engine::start(
            &plan.inputs,
            &plan.outputs,
            &self.mix.channels,
            &self.mix.buses,
            self.mix.voice,
        )
        .map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::{self, Binding};

    fn profile() -> Profile {
        Profile {
            midi_in: "nanoKONTROL2".into(),
            bindings: vec![Binding {
                id: "InMute1".into(),
                status: 176,
                cc: 48,
                on: 127,
                off: 0,
                feedback: true,
            }],
            ..Profile::default()
        }
    }

    #[test]
    fn mute_is_set_before_sign_in_and_cc48_can_release_it() {
        let mut p = profile();
        p.channels[0].routes[5] = true;
        p.channels[0].gain = -2.8;
        let saved = p.clone();
        Login::prepare(&mut p);
        assert!(p.channels[0].mute);
        assert_eq!(p.bindings[0].led(&p), Some([176, 48, 127]));
        let mut decoder = midi::Decoder::default();
        assert_eq!(decoder.apply(&mut p, [176, 48, 127]), Some(0));
        decoder.apply(&mut p, [176, 48, 0]);
        assert_eq!(p, saved);
        assert_eq!(p.bindings[0].led(&p), Some([176, 48, 0]));
    }

    #[test]
    fn first_manual_launch_connects_only_midi_until_disconnected() {
        let mut p = profile();
        let mut login = Login::for_launch(false, Source::Initial, Preferences::default(), &mut p);
        assert!(login.due(login.since) && login.midi_pending() && !login.audio_pending());
        assert!(!p.channels[0].mute);
        login.cancel_midi();
        assert!(!login.due(login.since + AUDIO_TIMEOUT));
        assert!(login.status().is_none());
    }

    #[test]
    fn manual_and_windows_launch_resume_a_saved_mix_safely_once() {
        for sign_in in [false, true] {
            let mut p = profile();
            p.voice.enabled = true;
            p.channels[0].mute = false;
            p.channels[0].routes[5] = true;
            p.channels[1].gain = -28.;
            let mut expected = p.clone();
            expected.channels[0].mute = true;
            expected.voice.enabled = false;
            let mut login =
                Login::for_launch(sign_in, Source::Session, Preferences::default(), &mut p);
            assert_eq!(p, expected);
            assert_eq!(login.sign_in, sign_in);
            assert!(login.due(login.since) && login.audio_pending() && login.midi_pending());
            login.cancel_audio();
            assert!(login.due(login.since + Duration::from_secs(3)));
            assert!(!login.audio_pending());
        }
    }

    #[test]
    fn auto_mix_and_auto_midi_are_independent_and_invalid_profiles_do_not_start() {
        for sign_in in [false, true] {
            let mut p = profile();
            let mut prefs = Preferences::default();
            let invalid = Login::for_launch(sign_in, Source::Invalid, prefs, &mut p);
            assert!(!invalid.audio_pending() && !invalid.midi_pending());
            prefs.auto_mix = false;
            let standby = Login::for_launch(sign_in, Source::Session, prefs, &mut p);
            assert!(!standby.audio_pending() && standby.midi_pending());
            prefs.auto_mix = true;
            prefs.auto_midi = false;
            let audio = Login::for_launch(sign_in, Source::Session, prefs, &mut p);
            assert!(audio.audio_pending() && !audio.midi_pending());
        }
    }

    #[test]
    fn disabled_and_unconfigured_controllers_are_left_alone() {
        let mut manual = Login::new(false, false, &profile());
        assert!(!manual.due(manual.since));
        let login = Login::new(true, false, &profile());
        assert!(login.audio_pending() && !login.midi_pending());
        let p = Login::new(true, true, &Profile::default());
        assert!(p.audio_pending() && !p.midi);
        let mut no_port = profile();
        no_port.midi_in.clear();
        assert!(!Login::new(false, true, &no_port).midi_pending());
    }
    #[test]
    fn failed_midi_worker_start_retries_without_restarting_audio() {
        let mut l = Login::new(true, true, &profile());
        assert!(l.due(l.since));
        l.cancel_audio();
        assert!(!l.due(l.since + Duration::from_millis(300)));
        assert!(l.due(l.since + Duration::from_secs(180)));
        assert!(l.midi && !l.audio_pending());
        l.cancel_midi();
        assert!(!l.due(l.since + Duration::from_secs(300)));
    }
    #[test]
    fn a_manual_disconnect_is_final_even_while_waiting_for_audio() {
        let mut l = Login::new(true, true, &profile());
        l.cancel_midi();
        assert!(l.due(l.since + Duration::from_secs(20)));
        assert!(l.audio_pending() && !l.midi);
        assert!(!l.due(l.since + AUDIO_TIMEOUT));
        assert!(l.status().is_some());
        assert!(!l.audio_pending() && !l.midi);
    }

    #[test]
    fn windows_checks_a_second_plan_and_recovers_after_an_async_stream_error() {
        let mut mix = profile();
        let mut login = Login::for_launch(true, Source::Session, Preferences::default(), &mut mix);
        let start = login.since;
        assert!(login.due(start) && login.midi_pending());
        login.cancel_midi(); // MIDI connected independently.
        assert!(!login.ready(start));
        assert!(!login.due(start + Duration::from_millis(500)));
        let open = start + DEVICE_SETTLE;
        assert!(login.due(open) && login.begin_attempt(open, &mut mix));
        login.opened();
        mix.voice.enabled = true;
        mix.channels[0].mute = false;
        mix.channels[0].routes[5] = true;
        mix.channels[1].gain = -14.;
        let mut expected = mix.clone();
        expected.channels[0].mute = true;
        expected.voice.enabled = false;
        assert!(!login.audio_pending());
        let failure = open + Duration::from_secs(2);
        assert!(login.interrupted(failure));
        assert!(login.audio_pending() && !login.midi_pending());
        assert!(!login.due(failure));
        let retry = login.next;
        assert!(login.due(retry) && !login.begin_attempt(retry, &mut mix));
        assert!(
            login.due(retry + DEVICE_SETTLE)
                && login.begin_attempt(retry + DEVICE_SETTLE, &mut mix)
        );
        assert_eq!(mix, expected);
        assert_eq!(login.audio_attempts(), 2);
        login.opened();
        assert_eq!(login.audio_starts(), 2);
        assert!(login.status().is_none());
        assert!(!login.interrupted(start + AUDIO_TIMEOUT));
        assert!(!login.audio_pending());
    }

    #[test]
    fn stalled_b1_is_detected_even_in_silence_and_a_manual_stop_is_final() {
        let mut login = Login::new(true, false, &profile());
        let t = login.since;
        assert!(login.ready(t)); // no extra delay on a manual launch
        login.opened();
        assert!(!login.send_stalled(t, Some(0)));
        assert!(!login.send_stalled(t + SEND_TIMEOUT, Some(50)));
        assert!(login.send_stalled(t + SEND_TIMEOUT * 2, Some(50)));
        assert!(login.interrupted(t + SEND_TIMEOUT * 2));
        login.cancel_audio();
        assert!(!login.due(t + SEND_TIMEOUT * 3));
        assert!(!login.interrupted(t + SEND_TIMEOUT * 3));
        assert!(!login.audio_pending());
        assert!(login.status().is_none());
    }

    #[test]
    fn no_b1_or_automatic_resume_never_creates_a_spurious_retry() {
        let mut login = Login::new(true, false, &profile());
        let t = login.since;
        login.opened();
        assert!(!login.send_stalled(t, None));
        assert!(!login.send_stalled(t + SEND_TIMEOUT, None));
        login.cancel_audio();
        assert!(!login.interrupted(t + SEND_TIMEOUT));
        assert!(!login.send_stalled(t + SEND_TIMEOUT, Some(0)));
        assert!(!login.send_stalled(t + SEND_TIMEOUT * 2, Some(0)));
        assert!(!login.audio_pending());
    }

    #[test]
    fn late_error_does_not_extend_original_deadline() {
        let mut login = Login::new(true, false, &profile());
        let deadline = login.since + AUDIO_TIMEOUT;
        login.opened();
        assert!(login.interrupted(deadline - Duration::from_secs(1)));
        assert!(!login.due(deadline));
        assert!(!login.audio_pending());
        assert!(login.status().unwrap().contains("veille"));
    }
}
