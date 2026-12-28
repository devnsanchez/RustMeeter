//! cargo run --release --example boucle_virtuelle
//! Ajouter « -- --profil Patou.json » pour simuler les CC
//! et contrôler les trames de retour LED en mémoire, sans ouvrir de port MIDI.
//! Fermer RustMeeter. Cet essai crée son propre hôte et réserve ses huit flux.
//! Uniquement des sinusoïdes de mesure à faible niveau, aucune écriture audio.
//! Les noms fournis par WASAPI identifient les périphériques, sans attester
//! l'identité du pilote. Le test ne mesure ni latence ni sortie analogique.

#[allow(dead_code)]
#[path = "../src/audio.rs"]
mod audio;
#[path = "../src/dsp.rs"]
mod dsp;
#[allow(dead_code)]
#[path = "../src/endpoints.rs"]
mod endpoints;
#[allow(dead_code)]
#[path = "../src/midi.rs"]
mod midi;
#[allow(dead_code)]
#[path = "../src/profile.rs"]
mod profile;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream, StreamConfig};
use dsp::{Bus, Channel};
use endpoints::{EXTRA, LOOPBACK, MASTER, MIC, NAMES, SEND, SOURCE_STRIPS, SOURCES};
use profile::Profile;
use rtrb::{Consumer, RingBuffer};
use std::f64::consts::TAU;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

const RATE: usize = 48_000;
const BLOCK: usize = RATE / 20; // 50 ms, résolution de 20 Hz
const BLOCKS: usize = 12;
const SETTLE: usize = RATE * 3 / 10;
const B1: usize = 5;
const DIRECT: usize = SOURCES.len();
// Chaque fenêtre contient un nombre entier de cycles de chaque fréquence.
// Deux marqueurs par source. La dernière paire sert au test direct.
const HZ: [[usize; 2]; DIRECT + 1] = [
    [460, 620],
    [860, 1060],
    [1220, 1420],
    [120, 360],
    [740, 960],
    [1140, 1540],
    [260, 1660],
];
type Stereo = [f32; 2];

#[cfg(windows)]
fn ports() -> Result<Vec<(Device, StreamConfig)>, String> {
    let host = cpal::host_from_id(cpal::HostId::Wasapi).map_err(|e| e.to_string())?;
    let mut found = [const { None }; NAMES.len()];
    for device in host.devices().map_err(|e| e.to_string())? {
        let Ok(name) = device.name() else { continue };
        let Some(id) = endpoints::identify(&name) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if endpoints::legacy(&name) || lower.contains("vb-audio") || lower.contains("vb audio") {
            return Err(format!("Nom incompatible avec le test · {id}"));
        }
        let slot = NAMES.iter().position(|&s| s == id).unwrap();
        if found[slot].is_some() {
            return Err(format!("Plusieurs périphériques pour {id}"));
        }
        // Format de CE périphérique nommé. Aucun périphérique de secours.
        let cfg = if id == MIC {
            device.default_input_config()
        } else {
            device.default_output_config()
        }
        .map_err(|e| format!("Sens ou format de {name} · {e}"))?;
        if cfg.sample_format() != SampleFormat::F32
            || cfg.channels() != 2
            || cfg.sample_rate().0 != RATE as u32
        {
            return Err(format!(
                "{name} · mix WASAPI stéréo f32 48 kHz requis, lu {cfg:?}"
            ));
        }
        println!("  {id} · {name}");
        found[slot] = Some((device, cfg.config()));
    }
    found
        .into_iter()
        .zip(NAMES)
        .map(|(port, name)| port.ok_or_else(|| format!("{name} absent · vérifier l'hôte virtuel")))
        .collect()
}

#[cfg(not(windows))]
fn ports() -> Result<Vec<(Device, StreamConfig)>, String> {
    Err("Cet essai nécessite Windows et WASAPI.".into())
}

fn stream_error(
    tx: &Sender<String>,
    name: &'static str,
) -> impl FnMut(cpal::StreamError) + Send + 'static {
    let tx = tx.clone();
    move |err| {
        let _ = tx.send(format!("{name} · {err}"));
    }
}

// Les indices du pilote restent stables, même pour les sources ajoutées après B1.
fn port<'a>(ports: &'a [(Device, StreamConfig)], name: &str) -> &'a (Device, StreamConfig) {
    &ports[NAMES.iter().position(|&n| n == name).unwrap()]
}

fn tone(
    ports: &[(Device, StreamConfig)],
    index: usize,
    tx: &Sender<String>,
) -> Result<Stream, String> {
    let name = if index == DIRECT {
        SEND
    } else {
        SOURCES[index]
    };
    let port = port(ports, name);
    // Motif périodique précalculé, amplitude crête d'environ −32 dBFS.
    let wave: Vec<Stereo> = (0..BLOCK)
        .map(|t| HZ[index].map(|f| (0.025 * (TAU * (t * f) as f64 / RATE as f64).sin()) as f32))
        .collect();
    let mut pos = 0;
    let stream = port
        .0
        .build_output_stream(
            &port.1,
            move |out: &mut [f32], _| {
                for frame in out.as_chunks_mut::<2>().0 {
                    *frame = wave[pos];
                    pos = (pos + 1) % BLOCK;
                }
            },
            stream_error(tx, name),
            None,
        )
        .map_err(|e| format!("{name} · {e}"))?;
    stream.play().map_err(|e| format!("{name} · {e}"))?;
    Ok(stream)
}

struct Probe {
    _capture: Stream,
    frames: Consumer<Stereo>,
    errors: Receiver<String>,
}

impl Probe {
    fn open(
        port: &(Device, StreamConfig),
        tx: &Sender<String>,
        errors: Receiver<String>,
    ) -> Result<Self, String> {
        let (mut writer, frames) = RingBuffer::new(RATE * 2);
        let overflow = tx.clone();
        let mut warned = false;
        let stream = port
            .0
            .build_input_stream(
                &port.1,
                move |data: &[f32], _| {
                    for &frame in data.as_chunks::<2>().0 {
                        if writer.push(frame).is_err() && !warned {
                            warned = true;
                            let _ = overflow.send("Tampon de mesure saturé".into());
                        }
                    }
                },
                stream_error(tx, MIC),
                None,
            )
            .map_err(|e| format!("{MIC} · {e}"))?;
        stream.play().map_err(|e| format!("{MIC} · {e}"))?;
        Ok(Self {
            _capture: stream,
            frames,
            errors,
        })
    }

    fn check(&self, engine: Option<&audio::Engine>) -> Result<(), String> {
        if let Ok(error) = self.errors.try_recv() {
            return Err(error);
        }
        if let Some(error) = engine.and_then(audio::Engine::error) {
            return Err(error);
        }
        Ok(())
    }

    fn measure(
        &mut self,
        label: &str,
        engine: Option<&audio::Engine>,
        expected: Option<usize>,
    ) -> Result<f64, String> {
        println!("\n[{label}]");
        // Purger les trames antérieures au changement de routage. Attendre
        // ensuite 300 ms de vraie capture pour les files et les fondus du DSP.
        for _ in 0..self.frames.slots() {
            let _ = self.frames.pop();
        }
        let mut window = Vec::with_capacity(BLOCKS * BLOCK);
        let start = Instant::now();
        let mut count = 0;
        while window.len() < BLOCKS * BLOCK {
            self.check(engine)?;
            if start.elapsed() > Duration::from_secs(3) {
                return Err(format!(
                    "{label} · capture incomplète sur {MIC} ({count} trames)"
                ));
            }
            let available = self.frames.slots();
            if available == 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
            for _ in 0..available.min(SETTLE + BLOCKS * BLOCK - count) {
                let frame = self.frames.pop().map_err(|e| e.to_string())?;
                count += 1;
                if count == SETTLE
                    && let Some(e) = engine
                {
                    e.peaks();
                }
                if count > SETTLE {
                    if !frame.iter().all(|v| v.is_finite()) {
                        return Err(format!("{label} · échantillon non fini"));
                    }
                    window.push(frame);
                }
            }
        }
        self.check(engine)?;
        let mut failed = Vec::new();
        if let Some(e) = engine {
            let (inputs, outputs) = e.peaks();
            println!(
                "  Crêtes internes · entrées {:?}, B1 {:.5}",
                SOURCE_STRIPS.map(|strip| inputs[strip]),
                outputs[B1]
            );
            for (source, strip) in SOURCES.into_iter().zip(SOURCE_STRIPS) {
                if inputs[strip] < 0.001 {
                    failed.push(format!("aucune excitation sur {source}"));
                }
            }
            if (outputs[B1] > 0.0001) != expected.is_some() {
                failed.push("niveau interne B1 incohérent".to_string());
            }
        }
        let mut levels = [0.0; 2];
        for (lane, side) in ["G", "D"].into_iter().enumerate() {
            let power =
                window.iter().map(|x| (x[lane] as f64).powi(2)).sum::<f64>() / window.len() as f64;
            let level = db(power);
            levels[lane] = level;
            let Some(source) = expected else {
                println!("  {side} · silence {level:.1} dBFS RMS");
                if level > -72.0 {
                    failed.push(format!("{side} au-dessus de −72 dBFS en sourdine"));
                }
                continue;
            };
            let wanted = HZ[source][lane];
            let signal = band(&window, lane, wanted);
            let leak = HZ
                .into_iter()
                .flatten()
                .filter(|&hz| hz != wanted)
                .map(|hz| band(&window, lane, hz))
                .fold(0.0, f64::max);
            let purity = signal / power.max(1e-20);
            let leakage = db(leak) - db(signal);
            println!(
                "  {side} · {wanted} Hz · {level:.1} dBFS RMS · cible {:.2} % · pire fuite {leakage:.1} dBc",
                100.0 * purity
            );
            if !(-58.0..=-24.0).contains(&level) || purity < 0.95 || leakage > -30.0 {
                failed.push(format!(
                    "{side} · niveau, fréquence ou isolement hors tolérance"
                ));
            }
        }
        if expected.is_some() && (levels[0] - levels[1]).abs() > 2.0 {
            failed.push("déséquilibre gauche/droite supérieur à 2 dB".into());
        }
        if !failed.is_empty() {
            return Err(format!("{label} · {}", failed.join(", ")));
        }
        Ok((levels[0] + levels[1]) * 0.5)
    }
}

fn db(power: f64) -> f64 {
    10.0 * power.max(1e-20).log10()
}

// Projection en quadrature sur des fenêtres de 50 ms. La puissance moyenne
// reste mesurable même si le retard ou la phase évolue entre les fenêtres.
fn band(window: &[Stereo], lane: usize, hz: usize) -> f64 {
    let step = TAU * hz as f64 / RATE as f64;
    let mut sum = 0.0;
    for block in window.as_chunks::<BLOCK>().0 {
        let (mut a, mut b) = (0.0, 0.0);
        for (i, x) in block.iter().enumerate() {
            let (sin, cos) = (step * i as f64).sin_cos();
            a += x[lane] as f64 * sin;
            b += x[lane] as f64 * cos;
        }
        sum += a * a + b * b;
    }
    2.0 * sum / (BLOCK * window.len()) as f64
}

fn test_profile() -> Result<Option<Profile>, String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let path = match args.as_slice() {
        [] => return Ok(None),
        [arg, path] if arg == "--profil" => path,
        _ => return Err("Usage · boucle_virtuelle [--profil chemin/Patou.json]".into()),
    };
    let mut p = Profile::load(path.as_ref()).map_err(|e| format!("Lecture du profil · {e}"))?;
    if p.toggle_hardware || !p.led_feedback || p.labels[6] != "AUX" {
        return Err("Essai Patou · AUX en tranche 7, boutons momentanés et LED requis".into());
    }
    // Aucune affectation du profil ne sert à ouvrir un périphérique. Les
    // commandes ne changent que cette copie, jamais enregistrée sur disque.
    p.inputs.fill(None);
    p.outputs.fill(None);
    p.midi_in.clear();
    p.midi_out.clear();
    for (cc, id) in [(32, "Strip7B1"), (50, "VInMute2")] {
        let mut matches = p.bindings.iter().filter(|b| b.status == 0xb0 && b.cc == cc);
        if !matches
            .next()
            .is_some_and(|b| b.id == id && b.feedback && b.on == 127 && b.off == 0)
            || matches.next().is_some()
        {
            return Err(format!(
                "Profil · affectation unique {id} et retour LED requis pour CC{cc}"
            ));
        }
    }
    Ok(Some(p))
}

fn midi_loop(mut p: Profile, engine: &audio::Engine, probe: &mut Probe) -> Result<(), String> {
    println!("\n[MIDI simulé · {} · aucun port MIDI ouvert]", p.name);
    let mut decoder = midi::Decoder::default();
    decoder.limit = p.limit_midi;
    decoder.toggle_hardware = p.toggle_hardware;
    // Isoler AUX et conserver un signal mesurable au-dessus du bruit du PCM16.
    for channel in &mut p.channels {
        channel.routes.fill(false);
        channel.solo = false;
    }
    p.channels[6].mute = false;
    p.channels[6].gain = 0.0;
    p.buses[B1] = Bus {
        gain: 0.0,
        ..Bus::default()
    };
    engine.update(&p.channels, &p.buses, p.voice);
    probe.measure("MIDI · AUX sans envoi B1", Some(engine), None)?;
    let binding = |cc| {
        p.bindings
            .iter()
            .position(|b| b.status == 0xb0 && b.cc == cc)
            .ok_or_else(|| format!("CC{cc} absent"))
    };
    let route = binding(32)?;
    let mute = binding(50)?;
    let mut expected = p.channels;
    let buses = p.buses;
    // Le second appui sur chaque bouton doit fonctionner après le relâchement.
    for (cc, send, muted) in [
        (32, true, false),
        (50, true, true),
        (50, true, false),
        (32, false, false),
    ] {
        expected[6].routes[B1] = send;
        expected[6].mute = muted;
        let index = if cc == 32 { route } else { mute };
        for (value, event) in [(127, "appui"), (0, "relâchement")] {
            let label = format!("CC{cc} · {event}");
            let decoded = decoder.apply(&mut p, [0xb0, cc, value]);
            if decoded != (value != 0).then_some(index)
                || p.channels != expected
                || p.buses != buses
            {
                return Err(format!(
                    "{label} · commande ignorée ou état de mixage incorrect"
                ));
            }
            if decoded.is_some() {
                engine.update(&p.channels, &p.buses, p.voice);
            }
            let mut leds = [0; 2];
            for (slot, (i, key, on)) in [(route, 32, send), (mute, 50, muted)]
                .into_iter()
                .enumerate()
            {
                let expected_led = [0xb0, key, if on { 127 } else { 0 }];
                let led = p.bindings[i].led(&p);
                if led != Some(expected_led) {
                    return Err(format!(
                        "{label} · LED CC{key} reçue {led:?}, attendue {expected_led:?}"
                    ));
                }
                leds[slot] = expected_led[2];
            }
            let label = format!("{label} · LED simulées CC32={} CC50={}", leds[0], leds[1]);
            probe.measure(&label, Some(engine), (send && !muted).then_some(1))?;
        }
    }
    // A1 et A2 restent sans périphérique. Le micro virtuel mesure la piste
    // isolée pendant que les quatre commandes de chaque tranche sont simulées.
    for (source, fader) in (3..SOURCES.len()).zip([4_u8, 5, 6]) {
        let name = SOURCES[source];
        let slot = SOURCE_STRIPS[source];
        p.channels[slot] = Channel {
            gain: -60.,
            routes: [false; 8],
            ..Channel::default()
        };
        p.channels[slot].routes[B1] = true;
        let mut expected = p.channels;
        let value = if p.limit_midi { 127 } else { 106 };
        for (cc, value) in [
            (fader, value),
            (fader + 32, 127),
            (fader + 64, 127),
            (fader + 48, 127),
        ] {
            let label = format!("{name} · CC{cc}");
            let led = (cc != fader).then_some([0xb0, cc, 127]);
            match cc - fader {
                0 => expected[slot].gain = midi::gain(value, p.limit_midi),
                32 => expected[slot].routes[0] = true,
                64 => expected[slot].routes[1] = true,
                48 => expected[slot].mute = true,
                _ => unreachable!(),
            }
            let i = decoder
                .apply(&mut p, [0xb0, cc, value])
                .ok_or_else(|| format!("{label} absent"))?;
            if (led.is_some() && decoder.apply(&mut p, [0xb0, cc, 0]).is_some())
                || p.channels != expected
                || p.buses != buses
                || p.bindings[i].led(&p) != led
            {
                return Err(format!("{label} · affectation ou retour LED incorrect"));
            }
            if cc == fader || cc == fader + 48 {
                engine.update(&p.channels, &p.buses, p.voice);
                probe.measure(
                    &label,
                    Some(engine),
                    (!expected[slot].mute).then_some(source),
                )?;
            }
        }
        p.channels[slot].routes.fill(false);
    }
    Ok(())
}

// Exercise the same secondary-clock path as the real Patou setup without
// opening the physical mic or the loudspeakers. Only replace their endpoints.
fn simulated_mic(mut p: Profile, probe: &mut Probe) -> Result<(), String> {
    p.inputs[0] = Some(format!("{LOOPBACK}{MASTER}"));
    p.outputs[0] = Some(EXTRA.into());
    p.outputs[B1] = Some(SEND.into());
    if !p.channels[0].mute || !p.channels[0].routes[B1] {
        return Err("Patou · micro initialement coupé et routé vers B1 requis".into());
    }
    let engine = audio::Engine::start(&p.inputs, &p.outputs, &p.channels, &p.buses, p.voice)?;
    let mut decoder = midi::Decoder::default();
    probe.measure(
        "Micro simulé · A1 actif et B1 secondaire · micro coupé au départ",
        None,
        None,
    )?;
    for muted in [false, true] {
        let i = decoder
            .apply(&mut p, [0xb0, 48, 127])
            .ok_or("CC48 absent")?;
        if decoder.apply(&mut p, [0xb0, 48, 0]).is_some()
            || p.channels[0].mute != muted
            || p.bindings[i].led(&p) != Some([0xb0, 48, if muted { 127 } else { 0 }])
        {
            return Err("Coupure ou retour LED simulé incorrect sur CC48".into());
        }
        engine.update(&p.channels, &p.buses, p.voice);
        let label = if muted {
            "CC48 · micro simulé coupé · LED 127"
        } else {
            "CC48 · micro simulé ouvert · LED 0"
        };
        probe.measure(label, None, (!muted).then_some(0))?;
        probe.check(Some(&engine))?;
    }
    Ok(())
}

fn main() -> Result<(), String> {
    let profile = test_profile()?;
    let _driver = ondes_pilote::Driver::start()?;
    let start = Instant::now();
    while !audio::devices()?.inventory.complete() && start.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("[Inventaire des {} flux virtuels WASAPI]", NAMES.len());
    let ports = ports()?;
    let (tx, rx) = mpsc::channel();
    let mut probe = Probe::open(port(&ports, MIC), &tx, rx)?;
    let _direct = tone(&ports, DIRECT, &tx)?;
    probe.measure("Veille · signal sur Send B1, micro silencieux", None, None)?;
    ondes_pilote::diagnostic_loopback(true);
    probe.measure("Send B1 → Micro B1 en direct", None, Some(DIRECT))?;
    ondes_pilote::diagnostic_loopback(false);
    println!("\n[Test d’isolation · un autre client joue sur Send B1 pendant toutes les mesures]");

    println!(
        "\n[Ouverture des {} sources et du moteur RustMeeter]",
        SOURCES.len()
    );
    let _tones: Vec<_> = (0..SOURCES.len())
        .map(|i| tone(&ports, i, &tx))
        .collect::<Result<_, _>>()?;
    let mut inputs: [Option<String>; 8] = Default::default();
    let mut outputs: [Option<String>; 8] = Default::default();
    let mut strips = [Channel {
        routes: [false; 8],
        ..Channel::default()
    }; 8];
    let mut buses = [Bus {
        gain: 0.0,
        ..Bus::default()
    }; 8];
    for (name, strip) in SOURCES.into_iter().zip(SOURCE_STRIPS) {
        inputs[strip] = Some(format!("{LOOPBACK}{name}"));
    }
    outputs[B1] = Some(SEND.into());
    let engine = audio::Engine::start(&inputs, &outputs, &strips, &buses, dsp::Voice::default())?;
    probe.measure("Aucune route ouverte", Some(&engine), None)?;
    for (i, (name, slot)) in SOURCES.into_iter().zip(SOURCE_STRIPS).enumerate() {
        for strip in &mut strips {
            strip.routes[B1] = false;
        }
        strips[slot].routes[B1] = true;
        engine.update(&strips, &buses, dsp::Voice::default());
        let label = format!("{name} seul → B1");
        let reference = probe.measure(&label, Some(&engine), Some(i))?;
        strips[slot].mute = true;
        engine.update(&strips, &buses, dsp::Voice::default());
        probe.measure(&format!("{name} coupé"), Some(&engine), None)?;
        strips[slot].mute = false;
        strips[slot].gain = -6.0;
        engine.update(&strips, &buses, dsp::Voice::default());
        let attenuated = probe.measure(&format!("{name} à −6 dB"), Some(&engine), Some(i))?;
        let change = attenuated - reference;
        println!("  Variation mesurée {change:.2} dB");
        if (change + 6.0).abs() > 0.75 {
            return Err(format!(
                "{name} · gain mesuré {change:.2} dB, attendu −6 ± 0,75 dB"
            ));
        }
        strips[slot].gain = 0.0;
    }
    buses[B1].mute = true;
    engine.update(&strips, &buses, dsp::Voice::default());
    probe.measure("Bus B1 coupé", Some(&engine), None)?;
    if let Some(profile) = &profile {
        midi_loop(profile.clone(), &engine, &mut probe)?;
    }
    drop(engine);
    if let Some(profile) = profile {
        simulated_mic(profile, &mut probe)?;
    }
    probe.measure(
        "Mix arrêté · signal sur Send B1, micro silencieux",
        None,
        None,
    )?;
    println!("\nBoucle virtuelle validée · aucun périphérique physique testé.");
    Ok(())
}
