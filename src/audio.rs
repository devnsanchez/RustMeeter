//! The first selected output is the clock. It runs the mixer once per frame.
//! Other devices have their own clocks and exchange stereo frames over SPSC
//! queues. No device opens until Engine::start, even for WASAPI loopback.

use crate::dsp::{Bus, Channel, Processor, Voice};
use crate::endpoints::{self, Inventory, LOOPBACK, MIC, SEND};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, Stream, SupportedStreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

type Stereo = [f32; 2];
type Choices = [Option<String>; 8];
pub type Controls = ([Channel; 8], [Bus; 8], Voice);

// Only UI and MIDI publishers ever take this lock. The sound thread reads
// the other end of the triple buffer directly, without blocking.
#[derive(Clone)]
pub struct Publisher(Arc<Mutex<triple_buffer::Input<Controls>>>);
impl Publisher {
    pub fn write(&self, value: Controls) {
        if let Ok(mut tx) = self.0.lock() {
            tx.write(value);
        }
    }
}

#[derive(Default)]
pub struct Devices {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub inventory: Inventory,
}

// Ephemeral start plan. A physical-only start never erases a user's virtual
// assignments and does not touch the gain, mute, MIDI or routing state.
pub struct Plan {
    pub inputs: Choices,
    pub outputs: Choices,
    pub physical_only: bool,
}

impl Plan {
    pub fn has_path(&self, channels: &[Channel; 8], buses: &[Bus; 8]) -> bool {
        let solo = channels.iter().any(|c| c.solo);
        channels.iter().zip(&self.inputs).any(|(c, input)| {
            input.is_some()
                && !c.mute
                && c.gain > -60.
                && (!solo || c.solo)
                && c.routes
                    .iter()
                    .zip(buses)
                    .zip(&self.outputs)
                    .any(|((&on, bus), output)| {
                        on && output.is_some() && !bus.mute && bus.gain > -60.
                    })
        })
    }
}

impl Devices {
    pub fn plan(&self, inputs: &Choices, outputs: &Choices) -> Result<Plan, String> {
        let physical_only = !self.inventory.complete();
        let resolve = |selected: &Choices, available: &[String]| -> Result<Choices, String> {
            let mut active = selected.clone();
            for slot in &mut active {
                let Some(name) = slot else { continue };
                if physical_only && endpoints::identify(name).is_some() {
                    *slot = None;
                } else if !available.contains(name) {
                    return Err(format!("Périphérique absent · {name}"));
                }
            }
            Ok(active)
        };
        let inputs = resolve(inputs, &self.inputs)?;
        let outputs = resolve(outputs, &self.outputs)?;
        validate(&inputs, &outputs)?;
        Ok(Plan {
            inputs,
            outputs,
            physical_only,
        })
    }
}

struct Port {
    name: String,
    device: Device,
    format: SupportedStreamConfig,
}

impl Port {
    fn rate(&self) -> u32 {
        self.format.sample_rate().0
    }

    fn channels(&self) -> usize {
        usize::from(self.format.channels())
    }
}

struct Ports {
    capture: Vec<Port>,
    render: Vec<Port>,
    inventory: Inventory,
}

fn enumerate() -> Result<Ports, String> {
    let mut capture = Vec::<Port>::new();
    let mut render = Vec::<Port>::new();
    let devices = cpal::default_host()
        .devices()
        .map_err(|e| format!("Périphériques audio indisponibles · {e}"))?;
    for device in devices {
        let Ok(mut name) = device.name() else {
            continue;
        };
        if endpoints::legacy(&name) {
            continue;
        }
        let (ports, format) = if let Ok(format) = device.default_input_config() {
            if name.starts_with(LOOPBACK) {
                name.insert_str(0, "Entrée · ");
            }
            (&mut capture, format)
        } else if let Ok(format) = device.default_output_config() {
            (&mut render, format)
        } else {
            continue;
        };
        if format.channels() == 0 || !(8000..=384000).contains(&format.sample_rate().0) {
            continue;
        }
        let base = name.clone();
        let mut n = 1;
        while ports.iter().any(|other| other.name == name) {
            n += 1;
            name = format!("{base} ({n})");
        }
        ports.push(Port {
            name,
            device,
            format,
        });
    }
    let inventory = Inventory::from_names(
        render.iter().map(|p| p.name.as_str()),
        capture.iter().map(|p| p.name.as_str()),
    );
    for (ports, is_capture) in [(&mut capture, true), (&mut render, false)] {
        ports.retain_mut(|p| {
            let Some(label) = inventory.unique_name(&p.name, is_capture) else {
                return false;
            };
            p.name = label;
            true
        });
    }
    capture.sort_by_key(|port| port.name.to_lowercase());
    render.sort_by_key(|port| port.name.to_lowercase());
    Ok(Ports {
        capture,
        render,
        inventory,
    })
}

pub fn devices() -> Result<Devices, String> {
    let ports = enumerate()?;
    let outputs: Vec<_> = ports.render.into_iter().map(|p| p.name).collect();
    let mut inputs: Vec<_> = ports.capture.into_iter().map(|p| p.name).collect();
    inputs.extend(outputs.iter().map(|name| format!("{LOOPBACK}{name}")));
    Ok(Devices {
        inputs,
        outputs,
        inventory: ports.inventory,
    })
}

fn validate(inputs: &Choices, outputs: &Choices) -> Result<(), String> {
    if inputs.iter().all(Option::is_none) || outputs.iter().all(Option::is_none) {
        return Err("Choisis au moins une entrée et une sortie.".into());
    }
    for list in [inputs, outputs] {
        for (i, choice) in list.iter().enumerate() {
            if choice.as_ref().is_some_and(|s| endpoints::legacy(s)) {
                return Err("Ancienne affectation incompatible. Recharge le profil.".into());
            }
            if let Some(name) = choice
                && list[..i].contains(choice)
            {
                return Err(format!("Périphérique utilisé deux fois · {name}"));
            }
        }
    }
    if inputs
        .iter()
        .flatten()
        .any(|d| endpoints::identify(d) == Some(MIC))
        && outputs
            .iter()
            .flatten()
            .any(|d| endpoints::identify(d) == Some(SEND))
    {
        return Err(
            "Boucle B1 bloquée · réserve RustMeeter Micro B1 aux applications externes.".into(),
        );
    }
    if outputs
        .iter()
        .enumerate()
        .any(|(i, name)| i != 5 && name.as_deref().and_then(endpoints::identify) == Some(SEND))
    {
        return Err("RustMeeter Send B1 est réservé au bus B1.".into());
    }
    for input in inputs.iter().flatten() {
        if let Some(source) = input.strip_prefix(LOOPBACK)
            && outputs.iter().flatten().any(|out| source == out)
        {
            return Err(format!(
                "Boucle audio bloquée · choisis une sortie différente de {source}."
            ));
        }
    }
    Ok(())
}

fn select<'a>(
    ports: &'a Ports,
    list: &'a Choices,
    input: bool,
) -> Result<Vec<(usize, &'a Port)>, String> {
    let mut selected = Vec::new();
    for (i, name) in list.iter().enumerate() {
        let Some(name) = name else { continue };
        // A loopback stream must use the *render* endpoint's mix format.
        // CPAL's WASAPI backend sets AUDCLNT_STREAMFLAGS_LOOPBACK for it.
        let (devices, key) = if input {
            match name.strip_prefix(LOOPBACK) {
                Some(key) => (&ports.render, key),
                None => (&ports.capture, name.as_str()),
            }
        } else {
            (&ports.render, name.as_str())
        };
        let port = devices
            .iter()
            .find(|p| p.name == key)
            .ok_or_else(|| format!("Périphérique absent · {name}"))?;
        selected.push((i, port));
    }
    Ok(selected)
}

#[derive(Default)]
struct Meters([AtomicU32; 8]);

impl Meters {
    fn report(&self, index: usize, peak: f32) {
        // The bit pattern of a finite, nonnegative f32 is monotonically ordered.
        self.0[index].fetch_max(peak.to_bits(), Relaxed);
    }

    fn take(&self) -> [f32; 8] {
        std::array::from_fn(|i| f32::from_bits(self.0[i].swap(0, Relaxed)))
    }
}

#[derive(Default)]
struct Status {
    inputs: Meters,
    outputs: Meters,
    send_blocks: AtomicUsize,
    // 0 = operational, 1..=16 = first failed stream, 17 = closing.
    failed: AtomicUsize,
}

impl Status {
    fn on_error(self: &Arc<Self>, id: usize) -> impl FnMut(cpal::StreamError) + Send + 'static {
        let status = self.clone();
        move |_| {
            ondes_pilote::enable_mix(false);
            let _ = status.failed.compare_exchange(0, id, Relaxed, Relaxed);
        }
    }
}

pub struct Engine {
    _streams: Vec<Stream>,
    pub controls: Publisher,
    status: Arc<Status>,
    labels: [Option<String>; 16],
}

pub fn send_is_default() -> bool {
    cpal::default_host()
        .default_output_device()
        .and_then(|d| d.name().ok())
        .and_then(|d| endpoints::identify(&d))
        == Some(endpoints::SEND)
}

impl Engine {
    pub fn start(
        inputs: &Choices,
        outputs: &Choices,
        channels: &[Channel; 8],
        buses: &[Bus; 8],
        voice: Voice,
    ) -> Result<Self, String> {
        validate(inputs, outputs)?;
        let ports = enumerate()?;
        if !ports.inventory.complete()
            && inputs
                .iter()
                .chain(outputs)
                .flatten()
                .any(|d| endpoints::identify(d).is_some())
        {
            return Err(
                "Le pilote a changé. Actualise les périphériques avant de démarrer.".into(),
            );
        }
        let capture = select(&ports, inputs, true)?;
        let render = select(&ports, outputs, false)?;
        let has_send = outputs.iter().flatten().any(|d| d == endpoints::SEND);
        if has_send && send_is_default() {
            return Err("Choisis RustMeeter MASTER comme sortie Windows avant de démarrer. RustMeeter Send B1 est réservé au micro virtuel.".into());
        }
        let (master, clock) = render[0];
        let (tx, rx) = triple_buffer::triple_buffer(&(*channels, *buses, voice));
        let status = Arc::new(Status::default());
        let mut streams = Vec::new();
        let mut mixer = Mixer {
            inputs: Vec::new(),
            outputs: Vec::new(),
            clock: master,
            dsp: Processor::new(clock.rate() as f32),
            controls: rx,
            status: status.clone(),
            peaks: [0.0; 8],
        };
        let mut filters = Filters::default();
        for (i, port) in capture {
            let (writer, reader) = filters.bridge(port.rate(), clock.rate());
            streams.push(record(port, i, writer, status.clone())?);
            mixer.inputs.push((i, reader));
        }
        for &(i, port) in &render[1..] {
            let (writer, reader) = filters.bridge(clock.rate(), port.rate());
            streams.push(playback(port, i, reader, status.clone())?);
            mixer.outputs.push((i, writer));
        }
        // Open everything before activating anything. Start the driver of the
        // graph last, so a failed start cannot leave a partial mix running.
        streams.push(playback(clock, master, mixer, status.clone())?);
        for stream in &streams {
            stream
                .play()
                .map_err(|e| format!("Démarrage audio impossible · {e}"))?;
        }
        ondes_pilote::enable_mix(has_send && status.failed.load(Relaxed) == 0);
        Ok(Self {
            _streams: streams,
            controls: Publisher(Arc::new(Mutex::new(tx))),
            status,
            labels: std::array::from_fn(|i| {
                if i < 8 {
                    inputs[i].clone()
                } else {
                    outputs[i - 8].clone()
                }
            }),
        })
    }

    pub fn update(&self, channels: &[Channel; 8], buses: &[Bus; 8], voice: Voice) {
        self.controls.write((*channels, *buses, voice));
    }

    pub fn peaks(&self) -> ([f32; 8], [f32; 8]) {
        (self.status.inputs.take(), self.status.outputs.take())
    }

    pub fn send_blocks(&self) -> Option<usize> {
        (self.labels[8 + 5].as_deref() == Some(SEND)).then(|| self.status.send_blocks.load(Relaxed))
    }

    pub fn opened_inputs(&self) -> [bool; 8] {
        std::array::from_fn(|i| self.labels[i].is_some())
    }

    pub fn opened_outputs(&self) -> [bool; 8] {
        std::array::from_fn(|i| self.labels[i + 8].is_some())
    }

    pub fn error(&self) -> Option<String> {
        let id = self.status.failed.load(Relaxed).checked_sub(1)?;
        let name = self.labels.get(id)?.as_deref()?;
        Some(format!(
            "Flux interrompu · vérifie {name} puis redémarre le mixage."
        ))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        ondes_pilote::enable_mix(false);
        // Silence immediately while CPAL terminates and joins each stream.
        self.status.failed.store(17, Relaxed);
    }
}

fn device_error(port: &Port, err: cpal::BuildStreamError) -> String {
    if err.to_string().to_uppercase().contains("8889000A") {
        return format!(
            "Périphérique occupé · {} · Ferme l’application qui le réserve puis réessaie.",
            port.name
        );
    }
    format!("Ouverture impossible · {} · {err}", port.name)
}

fn record(
    port: &Port,
    i: usize,
    mut writer: Producer<Stereo>,
    status: Arc<Status>,
) -> Result<Stream, String> {
    let lanes = port.channels();
    let error = status.on_error(i + 1);
    macro_rules! build {
        ($ty:ty) => {
            port.device.build_input_stream(
                &port.format.config(),
                move |data: &[$ty], _| {
                    let peak = capture_block(data, lanes, &mut writer);
                    status.inputs.report(i, peak);
                },
                error,
                None,
            )
        };
    }
    match port.format.sample_format() {
        SampleFormat::F32 => build!(f32),
        SampleFormat::I16 => build!(i16),
        SampleFormat::I32 => build!(i32),
        SampleFormat::I64 => build!(i64),
        SampleFormat::U8 => build!(u8),
        _ => return Err(format!("Format d’entrée incompatible · {}", port.name)),
    }
    .map_err(|e| device_error(port, e))
}

fn capture_block<T: Sample>(data: &[T], lanes: usize, writer: &mut Producer<Stereo>) -> f32
where
    f32: FromSample<T>,
{
    let mut peak = 0.0f32;
    for frame in data.chunks_exact(lanes) {
        let l = frame[0].to_sample::<f32>();
        let r = frame.get(1).copied().unwrap_or(frame[0]).to_sample::<f32>();
        let clean = [l, r].map(|v| {
            if v.is_finite() {
                v.clamp(-32.0, 32.0)
            } else {
                0.0
            }
        });
        peak = peak.max(clean[0].abs()).max(clean[1].abs());
        let _ = writer.push(clean);
    }
    peak
}

fn playback(
    port: &Port,
    i: usize,
    renderer: impl Render + Send + 'static,
    status: Arc<Status>,
) -> Result<Stream, String> {
    let is_send = port.name == SEND;
    let b1 = if is_send {
        if port.rate() != 48_000 || port.channels() != 2 {
            return Err("Sélectionne 48 kHz stéréo pour RustMeeter Send B1.".into());
        }
        Some(ondes_pilote::B1Writer::open()?)
    } else {
        None
    };
    let mut renderer = Destination { renderer, b1 };
    let lanes = port.channels();
    let error = status.on_error(i + 9);
    macro_rules! build {
        ($ty:ty) => {
            port.device.build_output_stream(
                &port.format.config(),
                move |data: &mut [$ty], _| {
                    if status.failed.load(Relaxed) == 0 {
                        render_block(data, lanes, &mut renderer);
                        if is_send {
                            status.send_blocks.fetch_add(1, Relaxed);
                        }
                    } else {
                        data.fill(<$ty>::EQUILIBRIUM);
                    }
                },
                error,
                None,
            )
        };
    }
    match port.format.sample_format() {
        SampleFormat::F32 => build!(f32),
        SampleFormat::I16 => build!(i16),
        SampleFormat::I32 => build!(i32),
        SampleFormat::I64 => build!(i64),
        SampleFormat::U8 => build!(u8),
        _ => return Err(format!("Format de sortie incompatible · {}", port.name)),
    }
    .map_err(|e| device_error(port, e))
}

trait Render {
    fn begin(&mut self, frames: usize);
    fn next(&mut self) -> Stereo;
    fn finish(&mut self) {}
}

// Use Send B1 as the 48 kHz clock, but keep the mix private. Other processes
// playing to this Windows output must never become part of the virtual mic.
struct Destination<R> {
    renderer: R,
    b1: Option<ondes_pilote::B1Writer>,
}
impl<R: Render> Render for Destination<R> {
    fn begin(&mut self, frames: usize) {
        self.renderer.begin(frames)
    }
    fn next(&mut self) -> Stereo {
        let frame = self.renderer.next();
        if let Some(writer) = &mut self.b1 {
            writer.push(frame);
            [0.; 2]
        } else {
            frame
        }
    }
    fn finish(&mut self) {
        self.renderer.finish();
    }
}

fn render_block<T: Sample + FromSample<f32>>(
    data: &mut [T],
    lanes: usize,
    renderer: &mut impl Render,
) {
    renderer.begin(data.len() / lanes);
    for frame in data.chunks_exact_mut(lanes) {
        let [l, r] = renderer.next().map(|x| x.clamp(-1.0, 1.0 - f32::EPSILON));
        if lanes == 1 {
            frame[0] = T::from_sample((l + r) * 0.5);
        } else {
            frame[0] = T::from_sample(l);
            frame[1] = T::from_sample(r);
            frame[2..].fill(T::EQUILIBRIUM);
        }
    }
    renderer.finish();
}

struct Mixer {
    inputs: Vec<(usize, Reader)>,
    outputs: Vec<(usize, Producer<Stereo>)>,
    clock: usize,
    dsp: Processor,
    controls: triple_buffer::Output<Controls>,
    status: Arc<Status>,
    peaks: [f32; 8],
}

impl Render for Mixer {
    fn begin(&mut self, frames: usize) {
        self.controls.update();
        let (channels, buses, voice) = self.controls.peek_output_buffer();
        self.dsp.prepare(channels, buses, voice);
        for (_, input) in &mut self.inputs {
            input.begin(frames);
        }
        self.peaks.fill(0.0);
    }

    fn next(&mut self) -> Stereo {
        let mut frame = [[0.0; 2]; 8];
        for (i, input) in &mut self.inputs {
            frame[*i] = input.next();
        }
        let mixed = self.dsp.mix(frame);
        // A saved route can point to an unopened device (physical-only
        // mode). Meter only the streams in this mix, not those spare buses.
        let clock = mixed[self.clock];
        self.peaks[self.clock] = self.peaks[self.clock]
            .max(clock[0].abs())
            .max(clock[1].abs());
        for (i, output) in &mut self.outputs {
            let frame = mixed[*i];
            if output.push(frame).is_ok() {
                self.peaks[*i] = self.peaks[*i].max(frame[0].abs()).max(frame[1].abs());
            }
        }
        clock
    }

    fn finish(&mut self) {
        for (i, &peak) in self.peaks.iter().enumerate() {
            if peak > 0. {
                self.status.outputs.report(i, peak);
            }
        }
    }
}

// Precompute a bank of normalized windowed-sinc filters outside the callbacks.
// Filtering before decimation also removes frequencies above the new Nyquist.
const TAPS: usize = 32;
const PHASES: usize = 256;

type Kernel = Arc<[[f32; TAPS]]>;

fn kernel(cutoff: f64) -> Kernel {
    use std::f64::consts::PI;
    (0..=PHASES)
        .map(|phase| {
            let center = (TAPS / 2) as f64 - phase as f64 / PHASES as f64;
            let weights: [f64; TAPS] = std::array::from_fn(|i| {
                let x = i as f64 - center;
                let w = 2.0 * PI * x / TAPS as f64;
                let window = 0.42 + 0.5 * w.cos() + 0.08 * (2.0 * w).cos();
                if x == 0.0 {
                    cutoff
                } else {
                    window * (PI * x * cutoff).sin() / (PI * x)
                }
            });
            let sum: f64 = weights.iter().sum();
            weights.map(|w| (w / sum) as f32)
        })
        .collect()
}

// Each bridge is in source frames. Buffer one callback and about 10 ms of
// jitter. Correct slow drift by smoothly changing the fractional read rate;
// real discontinuities re-prime the bridge instead of repeating stale audio.
struct Reader {
    queue: Consumer<Stereo>,
    rate: f64,
    ratio: f64,
    step: f64,
    phase: f64,
    kernel: Kernel,
    history: [Stereo; TAPS * 2],
    signal_left: usize,
    head: usize,
    tail: usize,
    running: bool,
    waiting: f64,
}

// Only needed during stream setup. Equal cutoffs share immutable coefficients,
// never a clock, history or queue. The last reader releases the table.
#[derive(Default)]
struct Filters(Vec<(f64, Kernel)>);

impl Filters {
    fn bridge(&mut self, from: u32, to: u32) -> (Producer<Stereo>, Reader) {
        let (writer, queue) = RingBuffer::new(from as usize / 8);
        let ratio = f64::from(from) / f64::from(to);
        let cutoff = if ratio <= 1.0 { 1.0 } else { 0.92 / ratio };
        let kernel = match self.0.iter().find(|(key, _)| *key == cutoff) {
            Some((_, table)) => table.clone(),
            None => {
                let table = kernel(cutoff);
                self.0.push((cutoff, table.clone()));
                table
            }
        };
        (
            writer,
            Reader {
                queue,
                rate: f64::from(from),
                ratio,
                step: ratio,
                phase: 0.0,
                kernel,
                history: [[0.0; 2]; TAPS * 2],
                signal_left: 0,
                head: 0,
                tail: 0,
                running: false,
                waiting: 0.0,
            },
        )
    }
}

impl Render for Reader {
    fn begin(&mut self, frames: usize) {
        let available = self.queue.slots();
        let needed = frames as f64 * self.ratio;
        let target = (needed + self.rate * 0.010).min(self.rate * 0.090);
        let lag = (available as f64 - target) / self.rate;
        if lag > 0.035 {
            if let Ok(stale) = self.queue.read_chunk(available - target as usize) {
                stale.commit_all();
            }
            self.running = false;
        }
        if !self.running {
            if available == 0 {
                self.waiting = 0.0;
                return;
            }
            // Some WASAPI loopback endpoints stop sending packets when silent.
            // A short final packet must still be heard even below the threshold.
            if (available as f64) < target && self.waiting < target {
                self.waiting += needed;
                return;
            }
            self.running = true;
            self.waiting = 0.0;
            self.step = self.ratio;
            self.phase = 1.0;
            self.history.fill([0.0; 2]);
            self.signal_left = 0;
            self.tail = 0;
        } else {
            let desired = self.ratio * (1.0 + (lag * 0.1).clamp(-0.002, 0.002));
            let smoothing = (needed / (self.rate * 0.5)).min(1.0);
            self.step += (desired - self.step) * smoothing;
        }
    }

    fn next(&mut self) -> Stereo {
        if !self.running {
            return [0.0; 2];
        }
        while self.phase >= 1.0 {
            let sample = match self.queue.pop() {
                Ok(frame) => {
                    self.tail = TAPS;
                    frame
                }
                Err(_) if self.tail != 0 => {
                    self.tail -= 1;
                    [0.0; 2]
                }
                Err(_) => {
                    self.running = false;
                    return [0.0; 2];
                }
            };
            // Mirroring keeps the read window contiguous across wraparound.
            self.head = (self.head + TAPS - 1) % TAPS;
            self.history[self.head] = sample;
            self.history[self.head + TAPS] = sample;
            // Count source frames, including padding. A silent packet must
            // never cut off a previous impulse or skip drift correction.
            self.signal_left = if sample == [0.0; 2] {
                self.signal_left.saturating_sub(1)
            } else {
                TAPS
            };
            self.phase -= 1.0;
        }
        // Defer the table index conversion until we actually need the filter.
        let phase = self.phase * PHASES as f64 + 0.5;
        self.phase += self.step;
        if self.ratio == 1.0 && phase < 1.0 {
            return self.history[self.head + TAPS / 2];
        }
        if self.signal_left == 0 {
            return [0.0; 2];
        }
        let mut sample = [0.0; 2];
        let window = &self.history[self.head..self.head + TAPS];
        for (&weight, &[l, r]) in self.kernel[phase as usize].iter().zip(window) {
            sample[0] += weight * l;
            sample[1] += weight * r;
        }
        sample
    }
}

#[cfg(test)]
#[path = "audio/bench.rs"]
mod bench;

#[cfg(test)]
mod tests {
    use super::*;

    fn bridge(from: u32, to: u32) -> (Producer<Stereo>, Reader) {
        Filters::default().bridge(from, to)
    }

    #[test]
    fn bridges_share_only_equal_filters_and_keep_independent_history() {
        let mut filters = Filters::default();
        let (_, mut a) = filters.bridge(48_000, 48_000);
        let (_, b) = filters.bridge(44_100, 48_000);
        let (_, c) = filters.bridge(96_000, 48_000);
        let (_, d) = filters.bridge(88_200, 44_100);
        assert!(Arc::ptr_eq(&a.kernel, &b.kernel));
        assert!(Arc::ptr_eq(&c.kernel, &d.kernel));
        assert!(!Arc::ptr_eq(&a.kernel, &c.kernel));
        a.history[0] = [1.0; 2];
        assert_eq!(b.history[0], [0.0; 2]);
    }

    #[test]
    fn aligned_clock_rounds_to_the_same_filter_at_phase_boundaries() {
        let (_, mut reader) = bridge(48_000, 48_000);
        reader.running = true;
        reader.signal_left = TAPS;
        for i in 0..TAPS {
            reader.history[i] = [i as f32 * 0.02, (i as f32).sin()];
            reader.history[i + TAPS] = reader.history[i];
        }
        let midpoint = 0.5 / PHASES as f64;
        for head in [0, TAPS - 1] {
            reader.head = head;
            for phase in [0.0, midpoint / 2.0, midpoint, 0.5, 1.0 - midpoint] {
                reader.phase = phase;
                let index = (phase * PHASES as f64 + 0.5) as usize;
                let expected = if index == 0 {
                    reader.history[head + TAPS / 2]
                } else {
                    let mut sum = [0.0; 2];
                    for (i, &weight) in reader.kernel[index].iter().enumerate() {
                        sum[0] += weight * reader.history[head + i][0];
                        sum[1] += weight * reader.history[head + i][1];
                    }
                    sum
                };
                assert_eq!(reader.next(), expected);
            }
        }
    }

    #[test]
    fn silence_keeps_the_entire_filter_tail_and_next_impulse() {
        for rate in [44_100, 96_000] {
            let (mut tx, mut reader) = bridge(rate, 48_000);
            for n in 0..2048 {
                let sample = match n {
                    2 => [1.0, 0.0],
                    180 => [0.0, -0.5],
                    _ => [0.0; 2],
                };
                tx.push(sample).unwrap();
            }
            reader.begin(480);
            let mut heard = [false; 2];
            for _ in 0..480 {
                let phase = (reader.phase.fract() * PHASES as f64 + 0.5) as usize;
                let frame = reader.next();
                let mut reference = [0.0; 2];
                for (&w, &[l, r]) in reader.kernel[phase]
                    .iter()
                    .zip(&reader.history[reader.head..])
                {
                    reference[0] += w * l;
                    reference[1] += w * r;
                }
                assert_eq!(frame, reference);
                heard[0] |= frame[0].abs() > 0.1;
                heard[1] |= frame[1].abs() > 0.1;
            }
            assert_eq!(heard, [true; 2]);
            assert_eq!(reader.signal_left, 0);
            assert!(reader.running);
        }
    }

    #[test]
    fn excessive_lag_discards_only_stale_frames() {
        let (mut tx, mut reader) = bridge(48_000, 48_000);
        for i in 0..3000 {
            tx.push([i as f32; 2]).unwrap();
        }
        reader.begin(480);
        assert_eq!(reader.queue.slots(), 960);
        for _ in 0..TAPS / 2 {
            assert_eq!(reader.next(), [0.0; 2]);
        }
        assert_eq!(reader.next(), [2040.0; 2]);
    }

    #[test]
    fn virtual_microphone_cannot_be_fed_back_to_its_driver() {
        let mut inputs = Choices::default();
        let mut outputs = Choices::default();
        inputs[3] = Some("Enregistrement (2- Ondes MICRO B1)".into());
        outputs[1] = Some("Haut-parleurs (RustMeeter Send B1)".into());
        assert!(validate(&inputs, &outputs).unwrap_err().contains("B1"));
        outputs[1] = Some("Enceintes".into());
        assert!(validate(&inputs, &outputs).is_ok());
        inputs[0] = Some("voicemeeter Out A1".into());
        assert!(validate(&inputs, &outputs).is_err());
    }

    #[test]
    fn b1_clock_cannot_route_other_buses_into_the_microphone() {
        let mut inputs = Choices::default();
        let mut outputs = Choices::default();
        inputs[0] = Some("Micro".into());
        outputs[0] = Some(SEND.into());
        assert!(validate(&inputs, &outputs).unwrap_err().contains("B1"));
        outputs.swap(0, 5);
        assert!(validate(&inputs, &outputs).is_ok());
    }

    #[test]
    fn partial_start_is_transient_and_does_not_substitute_missing_hardware() {
        let mut dev = Devices {
            inputs: vec!["Micro".into(), "Écoute PC · RustMeeter MASTER".into()],
            outputs: vec!["Casque".into(), SEND.into()],
            inventory: Inventory {
                counts: [1; endpoints::NAMES.len()],
            },
        };
        dev.inventory.counts[7] = 0;
        let mut inputs = Choices::default();
        let mut outputs = Choices::default();
        inputs[0] = Some("Micro".into());
        inputs[5] = Some("Écoute PC · RustMeeter MASTER".into());
        outputs[0] = Some("Casque".into());
        outputs[5] = Some(SEND.into());
        let plan = dev.plan(&inputs, &outputs).unwrap();
        assert!(plan.physical_only);
        let mut channels = [Channel::default(); 8];
        let buses = [Bus::default(); 8];
        channels[0].mute = true;
        assert!(!plan.has_path(&channels, &buses));
        assert!(plan.inputs[5].is_none() && plan.outputs[5].is_none());
        assert_eq!(plan.inputs[0], inputs[0]);
        assert_eq!(plan.outputs[0], outputs[0]);
        assert!(inputs[5].is_some() && outputs[5].is_some());
        dev.inventory.counts[7] = 1;
        let full = dev.plan(&inputs, &outputs).unwrap();
        assert!(!full.physical_only);
        assert!(full.has_path(&channels, &buses));
        assert_eq!(full.inputs, inputs);
        assert_eq!(full.outputs, outputs);
        dev.inputs.remove(0);
        assert!(dev.plan(&inputs, &outputs).is_err());
    }

    #[test]
    fn synthetic_pc_inputs_and_b1_keep_distinct_routes() {
        let names = endpoints::SOURCES
            .iter()
            .map(|n| format!("{LOOPBACK}{n}"))
            .collect::<Vec<_>>();
        let devices = Devices {
            inputs: names.clone(),
            outputs: vec!["Casque".into(), SEND.into()],
            inventory: Inventory {
                counts: [1; endpoints::NAMES.len()],
            },
        };
        let mut inputs = Choices::default();
        let mut outputs = Choices::default();
        for (strip, name) in endpoints::SOURCE_STRIPS.into_iter().zip(names) {
            inputs[strip] = Some(name);
        }
        outputs[0] = Some("Casque".into());
        outputs[5] = Some(SEND.into());
        let plan = devices.plan(&inputs, &outputs).unwrap();
        let mut channels = [Channel::default(); 8];
        channels[6].routes[5] = true;
        channels[7].routes[0] = false;
        let buses = [Bus {
            gain: 0.0,
            ..Bus::default()
        }; 8];
        assert!(plan.has_path(&channels, &buses));
        let mut dsp = Processor::default();
        let mut frame = [[0.0; 2]; 8];
        frame[5] = [0.125, -0.125];
        frame[6] = [0.25, 0.125];
        frame[7] = [1.0; 2];
        frame[2] = [0.0625, 0.125];
        frame[3] = [0.125, -0.25];
        frame[4] = [-0.0625, -0.125];
        dsp.prepare(&channels, &buses, &Voice::default());
        for _ in 0..512 {
            dsp.mix(frame);
        }
        let mut expected = [[0.0; 2]; 8];
        expected[0] = [0.5, -0.25];
        expected[5] = [0.25, 0.125];
        assert_eq!(dsp.mix(frame), expected);
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "Matériel Patou requis, ouvre uniquement deux sorties WASAPI en silence"]
    fn wasapi_patou_silent_outputs() {
        silent_probe([
            "Haut-parleurs (Realtek(R) Audio)",
            "Haut-parleurs (7- Logitech PRO X Wireless Gaming Headset)",
        ]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "Matériel Patou requis, ouvre uniquement la sortie A1 en silence"]
    fn wasapi_patou_silent_a1() {
        silent_probe(["Haut-parleurs (Realtek(R) Audio)"]);
    }

    #[cfg(target_os = "windows")]
    fn silent_probe<const N: usize>(names: [&str; N]) {
        use std::time::{Duration, Instant};

        struct Silence(Arc<AtomicUsize>);
        impl Render for Silence {
            fn begin(&mut self, _: usize) {}
            fn next(&mut self) -> Stereo {
                self.0.fetch_add(1, Relaxed);
                [0.0, 0.0]
            }
        }

        let host = cpal::host_from_id(cpal::HostId::Wasapi).unwrap();
        let available: Vec<_> = host.output_devices().unwrap().collect();
        let status = Arc::new(Status::default());
        let counts = names.map(|_| Arc::new(AtomicUsize::new(0)));
        let mut streams = Vec::new();
        for (i, name) in names.iter().copied().enumerate() {
            let mut matching = available
                .iter()
                .filter(|d| d.name().ok().as_deref() == Some(name));
            let device = matching
                .next()
                .unwrap_or_else(|| panic!("Sortie absente · {name}"));
            assert!(matching.next().is_none(), "Sortie ambiguë · {name}");
            let port = Port {
                name: name.into(),
                device: device.clone(),
                format: device.default_output_config().unwrap(),
            };
            streams.push(playback(&port, i, Silence(counts[i].clone()), status.clone()).unwrap());
        }

        let deadline = Instant::now() + Duration::from_millis(800);
        for stream in &streams {
            stream.play().unwrap();
        }
        while Instant::now() < deadline
            && status.failed.load(Relaxed) == 0
            && counts.iter().any(|n| n.load(Relaxed) < 2048)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(streams);
        assert_eq!(status.failed.load(Relaxed), 0);
        for (name, count) in names.into_iter().zip(counts) {
            let frames = count.load(Relaxed);
            println!("{name} · {frames} trames silencieuses");
            assert!(frames > 0, "Aucune trame · {name}");
        }
    }

    #[test]
    fn refuses_empty_duplicate_and_feedback_routes_before_opening_streams() {
        let mut inputs = Choices::default();
        let mut outputs = Choices::default();
        assert!(validate(&inputs, &outputs).is_err());
        inputs[3] = Some(format!("{LOOPBACK}Casque"));
        outputs[1] = Some("Enceintes".into());
        assert!(validate(&inputs, &outputs).is_ok());
        outputs[7] = Some("Casque".into());
        assert!(validate(&inputs, &outputs).is_err());
        outputs[7] = outputs[1].clone();
        assert!(validate(&inputs, &outputs).is_err());
    }

    #[test]
    fn capture_duplicates_mono_and_sanitizes_invalid_samples() {
        let (mut tx, mut rx) = RingBuffer::new(4);
        assert_eq!(capture_block(&[i16::MIN, 16384], 1, &mut tx), 1.0);
        assert_eq!(rx.pop().unwrap(), [-1.0; 2]);
        assert_eq!(rx.pop().unwrap(), [0.5; 2]);
        assert_eq!(capture_block(&[f32::NAN, -0.75, 1.0], 3, &mut tx), 0.75);
        assert_eq!(rx.pop().unwrap(), [0.0, -0.75]);
    }

    #[test]
    fn render_handles_mono_and_explicitly_silences_unused_speakers() {
        struct Test;
        impl Render for Test {
            fn begin(&mut self, _: usize) {}
            fn next(&mut self) -> Stereo {
                [-0.5, 0.25]
            }
        }
        let mut surround = [1.0f32; 8];
        render_block(&mut surround, 8, &mut Test);
        assert_eq!(surround[..2], [-0.5, 0.25]);
        assert_eq!(surround[2..], [0.0; 6]);
        let mut mono = [0i16; 1];
        render_block(&mut mono, 1, &mut Test);
        assert_eq!(mono[0], -4096);
    }

    #[test]
    fn independent_clocks_drift_and_silence_recovery() {
        let (mut tx, mut rx) = bridge(44100, 48000);
        let mut block = [0.0f32; 960];
        for n in 0..250 {
            let count = if n % 5 == 0 { 442 } else { 441 };
            for _ in 0..count {
                tx.push([0.25, -0.25]).unwrap();
            }
            render_block(&mut block, 2, &mut rx);
            if n > 1 {
                assert!(
                    block
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .all(|&[l, r]| (l - 0.25).abs() < 1e-6 && r == -l)
                );
            }
        }
        assert!(rx.step > rx.ratio);
        for _ in 0..5 {
            render_block(&mut block, 2, &mut rx);
        }
        assert_eq!(block, [0.0; 960]);
        tx.push([0.5, 0.5]).unwrap();
        for _ in 0..3 {
            render_block(&mut block, 2, &mut rx);
        }
        assert!(block.iter().any(|&v| v > 0.3));
    }

    #[test]
    fn downsampling_rejects_high_frequencies_instead_of_folding_them_into_voice() {
        let (mut tx, mut rx) = bridge(96000, 48000);
        for i in 0..1920 {
            // 36 kHz at 96 kHz would alias into a 12 kHz tone.
            let sample = (std::f32::consts::PI * 0.75 * i as f32).sin();
            tx.push([sample, 0.5]).unwrap();
        }
        let mut block = [0.0f32; 960];
        render_block(&mut block, 2, &mut rx);
        for &[l, r] in &block.as_chunks::<2>().0[32..] {
            assert!(l.abs() < 0.001);
            assert!((r - 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn mixer_distributes_to_two_clocks_and_applies_latest_controls() {
        let mut channels = [Channel::default(); 8];
        channels[4].routes[5] = true; // B1 assigned but not opened
        channels[4].routes[7] = true;
        let buses = [Bus::default(); 8];
        let (mut controls, rx) = triple_buffer::triple_buffer(&(channels, buses, Voice::default()));
        let (mut source, input) = bridge(48000, 48000);
        let (send, mut secondary) = bridge(48000, 48000);
        let status = Arc::new(Status::default());
        let mut master = Mixer {
            inputs: vec![(4, input)],
            outputs: vec![(7, send)],
            clock: 0,
            dsp: Processor::default(),
            controls: rx,
            status: status.clone(),
            peaks: [0.0; 8],
        };
        let mut first = [0.0f32; 960];
        let mut second = first;
        for n in 0..12 {
            if n == 6 {
                channels[4].mute = true;
                controls.write((channels, buses, Voice::default()));
            }
            capture_block(&[0.25f32; 480], 1, &mut source);
            render_block(&mut first, 2, &mut master);
            render_block(&mut second, 2, &mut secondary);
            if n == 5 {
                assert!(first[0] > 0.0);
                assert_eq!(first, second);
                let peaks = status.outputs.take();
                assert_eq!(peaks[0], first[0]);
                assert_eq!(peaks[5], 0.);
                assert_eq!(peaks[7], second[0]);
                assert_eq!(status.outputs.take(), [0.0; 8]);
            }
        }
        assert_eq!(first, [0.0; 960]);
        assert_eq!(second, [0.0; 960]);
    }
}
