//! Stereo, sample-by-sample mixer. Only the audio thread owns a Processor.
//! Inputs and outputs are linear, while the faders and gate thresholds use dB.

#[path = "dsp/voice.rs"]
mod voice;

pub const VOICE_NAMES: [&str; 6] = ["Ogre", "Hélium", "Robot", "Talkie-walkie", "Alien", "Écho"];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Voice {
    // Recall the knobs but never put a caller back on air with effects.
    #[serde(skip)]
    pub enabled: bool,
    pub amounts: [u8; 6],
}

impl Voice {
    pub fn set(&mut self, i: usize, value: u8) {
        self.amounts[i] = value.min(127);
        // The last non-zero pitch knob wins. Returning the other knob
        // to its physical zero must not erase the selected voice.
        if i < 2 && value > 0 {
            self.amounts[1 - i] = 0;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Channel {
    pub gain: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub mono: bool,
    pub routes: [bool; 8],
    pub gate: f32,
    pub comp: f32,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            gain: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            mono: false,
            routes: [true, false, false, false, false, false, false, false],
            gate: -80.0,
            comp: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Bus {
    pub gain: f32,
    pub mute: bool,
    pub mono: bool,
}

impl Default for Bus {
    fn default() -> Self {
        Self {
            gain: -12.0,
            mute: false,
            mono: false,
        }
    }
}

#[derive(Default)]
pub struct Processor {
    timing: Timing,
    strips: [Strip; 8],
    masters: [Master; 8],
    voice: voice::VoiceProcessor,
    voice_routes: u8,
}

impl Processor {
    pub fn mix(
        &mut self,
        frame: [[f32; 2]; 8],
        channels: &[Channel; 8],
        buses: &[Bus; 8],
        voice: &Voice,
        rate: f32,
    ) -> [[f32; 2]; 8] {
        let rate = if (8_000.0..=768_000.0).contains(&rate) {
            rate
        } else {
            48_000.0
        };
        if self.timing.rate != rate {
            self.timing = Timing::new(rate);
            self.voice.reset();
        }
        // Keep the dry path bit-identical. Never write muted speech into
        // the delay line or replay an old tail when a destination opens.
        let solo = channels.iter().any(|c| c.solo);
        let mic = &channels[0];
        let mut routes = 0u8;
        if voice.enabled
            && voice.amounts != [0; 6]
            && !mic.mute
            && mic.gain > -60.
            && (!solo || mic.solo)
        {
            for (i, bus) in buses.iter().enumerate() {
                if mic.routes[i] && !bus.mute && bus.gain > -60. {
                    routes |= 1 << i;
                }
            }
        }
        if routes != self.voice_routes {
            self.voice.reset();
            self.voice_routes = routes;
        }
        let t = &self.timing;
        let mut sums = [[0.0; 2]; 8];
        for (i, ((strip, ctrl), samples)) in
            self.strips.iter_mut().zip(channels).zip(frame).enumerate()
        {
            let dry = strip.process(samples, ctrl, solo, t);
            let [l, r] = if i == 0 && routes != 0 {
                self.voice.process(dry, &voice.amounts, rate)
            } else {
                dry
            };
            for ((send, &on), sum) in strip.routes.iter_mut().zip(&ctrl.routes).zip(&mut sums) {
                let amount = slew(send, flag(on), t.fade);
                sum[0] += amount * l;
                sum[1] += amount * r;
            }
        }
        for ((master, ctrl), sum) in self.masters.iter_mut().zip(buses).zip(&mut sums) {
            *sum = master.process(*sum, ctrl, t);
        }
        sums
    }
}

#[derive(Default)]
struct Timing {
    rate: f32,
    fade: f32,
    detector_decay: f32,
    attack: f32,
    release: f32,
}

impl Timing {
    fn new(hz: f32) -> Self {
        let decay = |seconds: f32| (-1.0 / (hz * seconds)).exp();
        Self {
            rate: hz,
            fade: 1.0 / (hz * 0.005),
            detector_decay: decay(0.030),
            attack: 1.0 - decay(0.003),
            release: 1.0 - decay(0.100),
        }
    }
}

fn flag(on: bool) -> f32 {
    if on { 1.0 } else { 0.0 }
}

// Linear ramps land exactly on silence after a finite number of samples.
fn slew(value: &mut f32, target: f32, step: f32) -> f32 {
    *value += (target - *value).clamp(-step, step);
    *value
}

fn mono([l, r]: [f32; 2], amount: f32) -> [f32; 2] {
    let d = (r - l) * 0.5 * amount;
    [l + d, r - d]
}

fn clean(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

// Exponentiation is only needed when the control changes.
struct Gain {
    db: f32,
    linear: f32,
}

impl Default for Gain {
    fn default() -> Self {
        Self {
            db: 0.0,
            linear: 1.0,
        }
    }
}

impl Gain {
    fn amplitude(&mut self, db: f32) -> f32 {
        if db != self.db {
            self.db = db;
            self.linear = 10.0_f32.powf(db / 20.0);
        }
        self.linear
    }

    fn fader(&mut self, db: f32, muted: bool) -> f32 {
        if muted || !db.is_finite() || db <= -60.0 {
            0.0
        } else {
            self.amplitude(db.min(12.0))
        }
    }
}

#[derive(Default)]
struct Strip {
    gain: Gain,
    gate: Gain,
    threshold: Gain,
    peak: f32,
    gate_open: bool,
    gate_level: f32,
    reduction: f32,
    left: f32,
    right: f32,
    mono: f32,
    routes: [f32; 8],
}

impl Strip {
    fn process(&mut self, samples: [f32; 2], c: &Channel, solo: bool, t: &Timing) -> [f32; 2] {
        // Keep malformed input samples from contaminating the other seven strips.
        let input = samples.map(|v| clean(v).clamp(-32.0, 32.0));
        let peak = input[0].abs().max(input[1].abs());
        self.peak = peak.max(self.peak * t.detector_decay);
        if self.peak < 1e-12 {
            self.peak = 0.0;
        }

        // Linked detector, 3 dB of hysteresis. Open in 1 ms, close in 15 ms.
        let db = clean(c.gate).clamp(-80.0, -10.0);
        let gate = self.gate.amplitude(db);
        self.gate_open =
            db <= -80.0 || self.peak >= gate * if self.gate_open { 0.708 } else { 1.0 };
        let step = if self.gate_open {
            t.fade * 5.0
        } else {
            t.fade / 3.0
        };
        let gate_level = slew(&mut self.gate_level, flag(self.gate_open), step);

        // 2:1 in dB above a variable threshold. Link L/R to preserve the stereo image.
        let comp = clean(c.comp).clamp(0.0, 1.0);
        let threshold = self.threshold.amplitude(-24.0 * comp);
        let reduction = if comp > 0.0 && self.peak > threshold {
            1.0 - (threshold / self.peak).sqrt()
        } else {
            0.0
        };
        let speed = if reduction > self.reduction {
            t.attack
        } else {
            t.release
        };
        self.reduction += speed * (reduction - self.reduction);
        if self.reduction < 1e-8 {
            self.reduction = 0.0;
        }
        let level = gate_level * (1.0 - self.reduction);
        let gain = self.gain.fader(c.gain, c.mute || (solo && !c.solo));
        let pan = clean(c.pan).clamp(-1.0, 1.0);
        let left = slew(&mut self.left, gain * (1.0 - pan.max(0.0)), t.fade);
        let right = slew(&mut self.right, gain * (1.0 + pan.min(0.0)), t.fade);
        let [l, r] = mono(input, slew(&mut self.mono, flag(c.mono), t.fade));
        [l * left * level, r * right * level]
    }
}

#[derive(Default)]
struct Master {
    gain: Gain,
    volume: f32,
    mono: f32,
    reduction: f32,
}

impl Master {
    fn process(&mut self, sum: [f32; 2], b: &Bus, t: &Timing) -> [f32; 2] {
        let volume = slew(&mut self.volume, self.gain.fader(b.gain, b.mute), t.fade);
        let [l, r] = mono(sum, slew(&mut self.mono, flag(b.mono), t.fade));
        // Independent, stereo-linked sample peak limiter with immediate attack.
        let peak = l.abs().max(r.abs()) * volume;
        let required = if peak > 1.0 { 1.0 - peak.recip() } else { 0.0 };
        self.reduction = required.max(self.reduction * (1.0 - t.release));
        if self.reduction < 1e-8 {
            self.reduction = 0.0;
        }
        let scale = volume * (1.0 - self.reduction);
        [(l * scale).clamp(-1.0, 1.0), (r * scale).clamp(-1.0, 1.0)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Rig {
        dsp: Processor,
        voice: Voice,
        strips: [Channel; 8],
        buses: [Bus; 8],
        input: [[f32; 2]; 8],
    }

    impl Rig {
        fn run(&mut self, n: usize) -> [[f32; 2]; 8] {
            let mut out = [[0.0; 2]; 8];
            for _ in 0..n {
                out = self
                    .dsp
                    .mix(self.input, &self.strips, &self.buses, &self.voice, 48_000.0);
            }
            out
        }
    }

    #[test]
    fn echo_cannot_cross_a_mic_mute_b1_cut_or_stop() {
        for mode in 0..5 {
            let mut r = Rig::default();
            r.buses[5].gain = 0.;
            r.strips[0].routes[5] = true;
            r.voice.enabled = true;
            r.voice.set(5, 127);
            r.input[0] = [0.25; 2];
            r.run(14000);
            match mode {
                0 => r.strips[0].mute = true,
                1 => r.buses[5].mute = true,
                2 => r.strips[0].routes[5] = false,
                3 => r.strips[2].solo = true,
                _ => r.voice.enabled = false,
            }
            r.run(1000);
            r.input[0] = [0.; 2];
            r.strips[0].mute = false;
            r.buses[5].mute = false;
            r.strips[0].routes[5] = true;
            r.strips[2].solo = false;
            r.voice.enabled = true;
            for _ in 0..12000 {
                assert_eq!(r.run(1)[5], [0.; 2], "cut {mode}");
            }
        }
    }

    #[test]
    fn defaults_send_only_to_a1_at_minus_twelve_db() {
        let mut rig = Rig::default();
        rig.input[3] = [1.0, -0.5];
        let out = rig.run(1024);
        assert!((out[0][0] - 0.25118864).abs() < 1e-6);
        assert!((out[0][1] + 0.12559432).abs() < 1e-6);
        assert_eq!(out[1..], [[0.0; 2]; 7]);
    }

    #[test]
    fn routing_mono_pan_solo_and_mutes_are_independent() {
        let mut rig = Rig::default();
        rig.buses[0].gain = 0.0;
        rig.buses[7].gain = 0.0;
        rig.buses[7].mono = true;
        rig.input[7] = [0.75, 0.25];
        rig.strips[7].routes[7] = true;
        rig.strips[7].mono = true;
        rig.strips[7].pan = -1.0;
        rig.input[2] = [-0.25, 0.25];
        let out = rig.run(1024);
        assert_eq!(out[0], [0.25, 0.25]);
        assert_eq!(out[7], [0.25, 0.25]);
        rig.strips[7].solo = true;
        rig.buses[7].mute = true;
        let out = rig.run(1024);
        assert_eq!(out[0], [0.5, 0.0]);
        assert_eq!(out[7], [0.0; 2]);
        rig.strips[7].mute = true;
        assert_eq!(rig.run(1024), [[0.0; 2]; 8]);
    }

    #[test]
    fn limiter_preserves_stereo_ratio_and_invalid_inputs_do_not_leak() {
        let mut rig = Rig {
            input: [[1.0, -0.5]; 8],
            ..Rig::default()
        };
        rig.input[0] = [f32::NAN, f32::INFINITY];
        rig.buses[0].gain = 12.0;
        rig.strips[4].gain = 12.0;
        let [l, r] = rig.run(1024)[0];
        assert!((0.999..=1.0).contains(&l));
        assert!((r + 0.5).abs() < 1e-5);
    }

    #[test]
    fn every_input_can_reach_every_output_without_crosstalk() {
        let mut rig = Rig::default();
        for i in 0..8 {
            rig.buses[i].gain = 0.0;
            rig.input[i] = [(i as f32 + 1.0) / 32.0, -(i as f32) / 16.0];
        }
        for offset in 0..8 {
            for (i, strip) in rig.strips.iter_mut().enumerate() {
                strip.routes = [false; 8];
                strip.routes[(i + offset) % 8] = true;
            }
            let out = rig.run(512);
            for (i, input) in rig.input.iter().enumerate() {
                assert_eq!(out[(i + offset) % 8], *input);
            }
        }
    }

    #[test]
    fn dynamics_gate_silence_and_compress_peaks() {
        let mut rig = Rig::default();
        rig.input[0] = [0.01; 2];
        rig.buses[0].gain = 0.0;
        rig.strips[0].gate = -30.0;
        assert_eq!(rig.run(1024)[0], [0.0; 2]);
        rig.input[0] = [1.0, -0.25];
        rig.strips[0].comp = 1.0;
        let [l, r] = rig.run(2048)[0];
        assert!((l - 0.25118864).abs() < 1e-4);
        assert!((r + l / 4.0).abs() < 1e-6);
    }

    #[test]
    fn route_and_fader_changes_fade_to_exact_silence() {
        let mut rig = Rig::default();
        rig.input[1] = [0.5; 2];
        rig.buses[0].gain = 0.0;
        assert_eq!(rig.run(512)[0], [0.5; 2]);
        rig.strips[1].routes[0] = false;
        assert!(rig.run(1)[0][0] > 0.49);
        assert_eq!(rig.run(512)[0], [0.0; 2]);
        rig.strips[1].routes[0] = true;
        rig.strips[1].gain = -60.0;
        assert_eq!(rig.run(512)[0], [0.0; 2]);
    }
}
