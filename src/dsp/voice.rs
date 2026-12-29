//! Microphone insert. The two sides share clocks and tap positions, never audio.
use std::f32::consts::TAU;

type Frame = [f32; 2];

fn blend(a: Frame, b: Frame, mix: f32) -> Frame {
    std::array::from_fn(|i| a[i] + mix * (b[i] - a[i]))
}

fn quiet(x: f32) -> f32 {
    if x.abs() < 1e-12 { 0.0 } else { x }
}

// Allocated once for the mixer's fixed sample rate. Resetting
// the write counter immediately invalidates all pre-mute audio in O(1).
struct Delay {
    data: Box<[Frame]>,
    written: usize,
}

impl Delay {
    fn new(longest_tap: f32) -> Self {
        // A fractional tap also reads the frame immediately before it.
        let capacity = (longest_tap as usize + 2).next_power_of_two();
        Self {
            data: vec![[0.0; 2]; capacity].into_boxed_slice(),
            written: 0,
        }
    }

    fn push(&mut self, frame: Frame) {
        self.data[self.written & (self.data.len() - 1)] = frame;
        self.written += 1;
    }

    // Called before push, so a delay of one frame returns the last input.
    fn tap(&self, delay: f32) -> Frame {
        let k = delay as usize;
        debug_assert!(k > 0 && k + 1 < self.data.len());
        let past = |age| match self.written.checked_sub(age) {
            Some(at) => self.data[at & (self.data.len() - 1)],
            None => [0.0; 2],
        };
        blend(past(k), past(k + 1), delay.fract())
    }
}

#[derive(Default)]
struct Radio {
    hp: [Frame; 2],
    lp: [Frame; 2],
}

impl Radio {
    fn process(&mut self, input: Frame, drive: f32, low: f32, high: f32) -> Frame {
        // Telephone band, soft overload, then roll off the added harmonics.
        let mut band = input;
        for pole in &mut self.hp {
            *pole = blend(*pole, band, low).map(quiet);
            band = std::array::from_fn(|i| band[i] - pole[i]);
        }
        band = band.map(|x| {
            let t = (6.0 + 14.0 * drive) * x;
            0.36 * t / (1.0 + t.abs())
        });
        for pole in &mut self.lp {
            *pole = blend(*pole, band, high).map(quiet);
            band = *pole;
        }
        blend(input, band, drive)
    }
}

pub(super) struct VoiceProcessor {
    rate: f32,
    low: f32,
    high: f32,
    levels: [f32; 5],
    pitch: Delay,
    pitch_phase: f32,
    robot_phase: f32,
    radio: Radio,
    vibrato: Delay,
    alien_phase: f32,
    echo: Delay,
}

impl VoiceProcessor {
    pub(super) fn new(rate: f32) -> Self {
        Self {
            rate,
            low: 1.0 - (-TAU * 510.0 / rate).exp(),
            high: 1.0 - (-TAU * 2950.0 / rate).exp(),
            levels: [0.0; 5],
            pitch: Delay::new(1.0 + 0.040 * rate),
            pitch_phase: 0.0,
            robot_phase: 0.0,
            radio: Radio::default(),
            vibrato: Delay::new((0.005 + 0.004) * rate),
            alien_phase: 0.0,
            echo: Delay::new(0.225 * rate),
        }
    }

    pub(super) fn reset(&mut self) {
        self.levels = [0.0; 5];
        self.pitch.written = 0;
        self.pitch_phase = 0.0;
        self.robot_phase = 0.0;
        self.radio = Radio::default();
        self.vibrato.written = 0;
        self.alien_phase = 0.0;
        self.echo.written = 0;
    }

    pub(super) fn process(&mut self, input: Frame, amounts: &[u8; 6]) -> Frame {
        if *amounts == [0; 6] {
            self.reset();
            return input;
        }
        let rate = self.rate;

        // A single signed ramp also smooths the handoff from Ogre to Helium.
        // Zero bypasses an effect and invalidates its history immediately.
        let [ogre, helium, robot, radio, alien, echo] =
            amounts.map(|value| f32::from(value.min(127)) / 127.0);
        let targets = [helium - ogre, robot, radio, alien, echo];
        let step = 1.0 / (0.015 * rate);
        for (level, target) in self.levels.iter_mut().zip(targets) {
            if target == 0.0 {
                *level = 0.0;
            } else {
                *level += (target - *level).clamp(-step, step);
            }
        }
        let [pitch, robot, radio, alien, echo] = self.levels;
        let mut x = input;
        if pitch != 0.0 {
            x = self.shift(x, pitch);
        } else {
            self.pitch.written = 0;
            self.pitch_phase = 0.0;
        }
        if robot > 0.0 {
            self.robot_phase = (self.robot_phase + (42.0 + 44.0 * robot) / rate).fract();
            let ring = 1.15 * (TAU * self.robot_phase).sin();
            x = x.map(|v| v * (1.0 + robot * (ring - 0.9)));
        }
        if radio > 0.0 {
            x = self.radio.process(x, radio, self.low, self.high);
        } else {
            self.radio = Radio::default();
        }
        if alien > 0.0 {
            self.alien_phase = (self.alien_phase + (4.0 + 9.0 * alien) / rate).fract();
            let wobble = (TAU * self.alien_phase).sin() * 0.004 * alien;
            let shifted = self.vibrato.tap((0.005 + wobble) * rate);
            self.vibrato.push(x);
            x = blend(x, shifted, alien);
        } else {
            self.vibrato.written = 0;
        }
        if echo > 0.0 {
            let repeat = self.echo.tap(0.225 * rate);
            self.echo.push(std::array::from_fn(|i| {
                quiet(x[i] + (0.12 + 0.32 * echo) * repeat[i])
            }));
            x = std::array::from_fn(|i| (1.0 - 0.2 * echo) * x[i] + 0.52 * echo * repeat[i]);
        } else {
            self.echo.written = 0;
        }
        x
    }

    // Two fractional read heads traverse a 40 ms buffer half a cycle apart.
    // Their complementary Hann windows hide each wrap. Changing read speed
    // translates up/down one octave without changing the output frame count.
    fn shift(&mut self, input: Frame, octaves: f32) -> Frame {
        let span = 0.040 * self.rate;
        let phase = self.pitch_phase;
        let a = self.pitch.tap(1.0 + span * phase);
        let b = self.pitch.tap(1.0 + span * (phase + 0.5).fract());
        let shifted = blend(b, a, 0.5 - 0.5 * (TAU * phase).cos());
        self.pitch_phase = (phase + (1.0 - octaves.exp2()) / span).rem_euclid(1.0);
        self.pitch.push(input);
        let ready = (self.pitch.written as f32 / span).min(1.0);
        blend(input, shifted, ready * (10.0 * octaves.abs()).min(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: f32 = 48_000.0;

    #[test]
    fn delays_fit_the_clock_and_wrap_without_truncating_the_echo() {
        for rate in [8_000., 44_100., HZ, 96_000., 192_000., 768_000.] {
            let mut v = VoiceProcessor::new(rate);
            if rate == HZ {
                assert_eq!(
                    v.pitch.data.len() + v.vibrato.data.len() + v.echo.data.len(),
                    18_944
                );
            }
            for (delay, max_tap) in [
                (&mut v.pitch, 1.0 + 0.040 * rate),
                (&mut v.vibrato, 0.009 * rate),
                (&mut v.echo, 0.225 * rate),
            ] {
                let size = delay.data.len();
                assert!(size.is_power_of_two() && size > max_tap as usize + 1);
                for i in 0..size + 7 {
                    delay.push([i as f32; 2]);
                }
                let expected = (size + 7) as f32 - max_tap;
                assert_eq!(delay.tap(max_tap), [expected; 2]);
            }
        }
    }

    #[test]
    fn pitch_moves_a_voice_tone_up_and_down_one_octave() {
        for (knob, frequency) in [(0, 100.0), (1, 400.0)] {
            let mut voice = VoiceProcessor::new(HZ);
            let mut levels = [0; 6];
            levels[knob] = 127;
            let mut projection = [0.0; 2];
            for n in 0..24_000 {
                let t = TAU * n as f32 / HZ;
                let x = 0.25 * (200.0 * t).sin();
                let [y, r] = voice.process([x, 0.0], &levels);
                assert_eq!(r, 0.0);
                if n >= 4_800 {
                    projection[0] += y * (frequency * t).sin();
                    projection[1] += y * (frequency * t).cos();
                }
            }
            let amplitude = projection[0].hypot(projection[1]) / 9_600.0;
            assert!((0.23..0.26).contains(&amplitude), "{knob}: {amplitude}");
        }
    }

    #[test]
    fn pitch_handoff_is_continuous() {
        let mut voice = VoiceProcessor::new(HZ);
        let mut previous = 0.0;
        for n in 0..12_000 {
            let levels = if n < 6_000 {
                [127, 0, 0, 0, 0, 0]
            } else {
                [0, 127, 0, 0, 0, 0]
            };
            let x = 0.5 * (TAU * n as f32 * 173.0 / HZ).sin();
            let y = voice.process([x; 2], &levels)[0];
            assert!((y - previous).abs() < 0.05, "{n}: {previous} to {y}");
            previous = y;
        }
    }

    #[test]
    fn each_knob_changes_speech_frequencies_and_keeps_mono_centered() {
        let mut voice = VoiceProcessor::new(HZ);
        for knob in 0..6 {
            let mut levels = [0; 6];
            levels[knob] = 110;
            voice.reset();
            let mut difference = 0.0;
            for n in 0..24_000 {
                let t = TAU * n as f32 / HZ;
                let x = 0.15 * (173.0 * t).sin() + 0.05 * (1384.0 * t).sin();
                let [l, r] = voice.process([x; 2], &levels);
                assert_eq!(l, r);
                if n >= 12_000 {
                    difference += (x - l).abs();
                }
            }
            assert!(difference / 12_000.0 > 0.02, "{knob}: {difference}");
        }
    }

    #[test]
    fn echo_repeats_at_225_ms_and_decays_without_crossfeed() {
        let mut voice = VoiceProcessor::new(HZ);
        let levels = [0, 0, 0, 0, 0, 127];
        let mut pulse = |x| voice.process([x, 0.0], &levels);
        for _ in 0..960 {
            pulse(0.0);
        }
        assert_eq!(pulse(1.0), [0.8, 0.0]);
        for expected in [0.52, 0.52 * 0.44, 0.52 * 0.44 * 0.44] {
            for _ in 1..10_800 {
                assert_eq!(pulse(0.0), [0.0; 2]);
            }
            let [l, r] = pulse(0.0);
            assert_eq!(r, 0.0);
            assert!((l - expected).abs() < 1e-5);
        }
    }

    #[test]
    fn bypass_reset_and_changing_rate_cannot_replay_old_audio() {
        let mut voice = VoiceProcessor::new(HZ);
        let levels = [100, 0, 87, 48, 113, 127];
        for mode in 0..4 {
            for _ in 0..14_000 {
                voice.process([0.3, -0.5], &levels);
            }
            match mode {
                0 => voice.reset(),
                1 => {
                    let dry = [-0.77, 0.28];
                    assert_eq!(voice.process(dry, &[0; 6]), dry);
                }
                2 => {
                    // A change of clock creates a new mixer and fresh delays.
                    voice = VoiceProcessor::new(44_100.0);
                }
                _ => {
                    // The robot stays active while the time effects are off.
                    voice.process([0.0; 2], &[0, 0, 87, 0, 0, 0]);
                }
            }
            for _ in 0..22_000 {
                assert_eq!(voice.process([0.0; 2], &levels), [0.0; 2]);
            }
        }
    }
}
