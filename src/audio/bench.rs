//! Synthetic capture, mixing and playback only. No CPAL devices or B1 driver.
use super::*;
use std::hint::black_box;
use std::time::Instant;

const FRAMES: usize = 480;
const RATE: u32 = 48_000;

#[test]
#[ignore = "manual release benchmark, no audio devices"]
fn audio_graph() {
    let mut setup = Vec::new();
    for _ in 0..31 {
        let start = Instant::now();
        let mut filters = Filters::default();
        let bridges: Vec<_> = (0..10).map(|_| filters.bridge(RATE, RATE)).collect();
        setup.push(start.elapsed().as_nanos());
        black_box(bridges);
    }
    setup.sort_unstable();
    println!("setup_10_bridges median_ns={}", setup[15]);
    run("aligned", 8, false, false);
    run("silent", 0, true, false);
    run("typical", 2, true, false);
    run("dense", 8, true, true);
}

fn run(name: &str, active: usize, drift: bool, dense: bool) {
    let mut channels = [Channel::default(); 8];
    for (i, c) in channels.iter_mut().enumerate() {
        c.routes[1] = true;
        if dense {
            c.routes.fill(true);
            c.gate = -35.0;
            c.comp = 0.7;
            c.pan = (i as f32 - 4.0) / 8.0;
        }
    }
    let mut buses = [Bus::default(); 8];
    let voice = Voice {
        enabled: dense,
        amounts: [80, 0, 60, 90, 50, 80],
    };
    let (mut tx, controls) = triple_buffer::triple_buffer(&(channels, buses, voice));
    let mut sources = Vec::new();
    let mut destinations = Vec::new();
    let mut mixer = Mixer {
        inputs: Vec::new(),
        outputs: Vec::new(),
        clock: 0,
        dsp: Processor::new(RATE as f32),
        controls,
        status: Arc::new(Status::default()),
        peaks: [0.0; 8],
    };
    let mut filters = Filters::default();
    for i in 0..8 {
        let (mut source, input) = filters.bridge(RATE, RATE);
        for _ in 0..FRAMES {
            source.push([0.0; 2]).unwrap();
        }
        sources.push(source);
        mixer.inputs.push((i, input));
    }
    for i in 1..if dense { 8 } else { 3 } {
        let (output, destination) = filters.bridge(RATE, RATE);
        mixer.outputs.push((i, output));
        destinations.push(destination);
    }
    let signal: [f32; FRAMES * 2 + 2] = std::array::from_fn(|i| (i as f32 * 0.13).sin() * 0.4);
    let silence = [0.0f32; FRAMES * 2 + 2];
    let mut out = [0.0f32; FRAMES * 2];
    let mut durations = Vec::with_capacity(1000);
    for n in 0..1100 {
        if dense && n % 5 == 0 {
            buses[3].gain = -((n % 23) as f32);
            channels[2].routes[6] ^= true;
            tx.write((channels, buses, voice));
        }
        let count = FRAMES + usize::from(drift && n % 20 == 0);
        let start = Instant::now();
        for (i, source) in sources.iter_mut().enumerate() {
            let data = if i < active { &signal } else { &silence };
            black_box(capture_block(black_box(&data[..2 * count]), 2, source));
        }
        render_block(&mut out, 2, &mut mixer);
        black_box(&out);
        for destination in &mut destinations {
            render_block(&mut out, 2, destination);
            black_box(&out);
        }
        let elapsed = start.elapsed().as_nanos();
        if n >= 100 {
            durations.push(elapsed);
        }
    }
    assert!(mixer.inputs.iter().all(|(_, r)| r.running));
    assert!(destinations.iter().all(|r| r.running));
    assert_eq!(mixer.peaks[0] > 0.0, active > 0);
    durations.sort_unstable();
    println!(
        "{name} p50_ns={} p95_ns={} p99_ns={} max_ns={} over_10ms={}",
        durations[499],
        durations[949],
        durations[989],
        durations[999],
        durations.iter().filter(|&&t| t > 10_000_000).count()
    );
}
