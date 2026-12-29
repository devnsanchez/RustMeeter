//! Private clocked feed. Only samples produced by this process can reach the
//! microphone, independently of other WASAPI clients on the render endpoint.
use crate::pcm::{FRAMES, Period};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Mutex,
    atomic::{AtomicU8, Ordering},
};

const OFF: u8 = 0;
const DIAGNOSTIC: u8 = 1;
const MIXER: u8 = 2;
static MODE: AtomicU8 = AtomicU8::new(OFF);
static RECEIVER: Mutex<Option<Reader>> = Mutex::new(None);

pub struct B1Writer(Producer<[i16; 2]>);
struct Reader {
    fifo: Consumer<[i16; 2]>,
    primed: bool,
}

impl B1Writer {
    // Called during setup, before starting the audio callbacks. Replacing the
    // consumer discards all frames from a previous session, including on error.
    pub fn open() -> Result<Self, String> {
        let (writer, reader) = RingBuffer::new(FRAMES * 16);
        let mut slot = RECEIVER
            .lock()
            .map_err(|_| "File B1 indisponible".to_string())?;
        *slot = Some(Reader {
            fifo: reader,
            primed: false,
        });
        Ok(Self(writer))
    }

    pub fn push(&mut self, frame: [f32; 2]) {
        let pcm = frame.map(|v| (v * 32768.).round() as i16);
        let _ = self.0.push(pcm);
    }
}

impl Reader {
    fn period(&mut self) -> Option<Period> {
        // Windows delivers variable-sized blocks on the same SAR clock. Keep
        // a short reserve and re-prime on underrun, never repeat stale data.
        let n = self.fifo.slots();
        if n < FRAMES || (!self.primed && n < 3 * FRAMES) {
            self.primed = false;
            return None;
        }
        if n > 8 * FRAMES {
            self.fifo.read_chunk(n - 3 * FRAMES).ok()?.commit_all();
        }
        let mut block = [[0; 2]; FRAMES];
        self.fifo.pop_entire_slice(&mut block).ok()?;
        self.primed = true;
        Some(block)
    }
}

pub fn enable_mix(enabled: bool) {
    MODE.store(if enabled { MIXER } else { OFF }, Ordering::Release);
}
/// Only for the standalone test tools. The mixer never selects this mode.
pub fn diagnostic_loopback(enabled: bool) {
    MODE.store(if enabled { DIAGNOSTIC } else { OFF }, Ordering::Release);
}
pub(crate) fn read() -> (bool, Option<Period>) {
    match MODE.load(Ordering::Acquire) {
        MIXER => {
            // The producer never needs this mutex. Never wait for setup and
            // never substitute the shared Windows mix upon contention.
            let block = RECEIVER
                .try_lock()
                .ok()
                .and_then(|mut slot| slot.as_mut()?.period());
            (false, block)
        }
        DIAGNOSTIC => (true, None),
        _ => (false, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backlog_is_trimmed_only_above_eight_periods_and_wraps_in_order() {
        let (mut tx, fifo) = RingBuffer::new(16 * FRAMES);
        let mut reader = Reader {
            fifo,
            primed: false,
        };
        let sample = |i: usize| [i as i16, -(i as i16)];
        let expected = |start| Some(std::array::from_fn(|i| sample(start + i)));

        for i in 0..8 * FRAMES {
            tx.push(sample(i)).unwrap();
        }
        for i in 0..8 {
            assert_eq!(reader.period(), expected(i * FRAMES));
        }
        assert_eq!(reader.period(), None);
        for i in 8 * FRAMES..10 * FRAMES {
            tx.push(sample(i)).unwrap();
        }
        assert_eq!(reader.period(), None);
        // The last frame wraps to the beginning of the ring.
        for i in 10 * FRAMES..=16 * FRAMES {
            tx.push(sample(i)).unwrap();
        }
        for i in 13..16 {
            assert_eq!(reader.period(), expected(i * FRAMES + 1));
        }
        assert_eq!(reader.period(), None);
    }

    #[test]
    #[ignore = "Mesure locale de la file B1 sans périphérique audio"]
    fn benchmark_private_period() {
        use std::{hint::black_box, time::Instant};

        const BATCH: u128 = 128;
        for periods in [1, 14] {
            let (mut tx, fifo) = RingBuffer::new(16 * FRAMES);
            let mut reader = Reader {
                fifo,
                primed: false,
            };
            let samples = vec![[321, -123]; periods * FRAMES];
            tx.push_entire_slice(&[[0; 2]; 2 * FRAMES]).unwrap();
            let mut batch = || {
                for _ in 0..BATCH {
                    tx.push_entire_slice(black_box(&samples)).unwrap();
                    black_box(reader.period().unwrap());
                }
            };
            for _ in 0..32 {
                batch();
            }
            let mut ns = [0; 600];
            for sample in &mut ns {
                let start = Instant::now();
                batch();
                *sample = start.elapsed().as_nanos() / BATCH;
            }
            ns.sort_unstable();
            println!(
                "B1 +{periods} · ns/cycle p50={} p95={} p99={} max={}",
                ns[299], ns[569], ns[593], ns[599]
            );
        }
    }

    #[test]
    fn private_path_is_silent_on_shortage_and_forgets_the_previous_session() {
        let mut tx = B1Writer::open().unwrap();
        enable_mix(true);
        assert_eq!(read(), (false, None));
        for _ in 0..FRAMES * 2 {
            tx.push([0.75, -1.0]);
        }
        assert_eq!(read(), (false, None));
        for _ in 0..FRAMES {
            tx.push([1.0, 0.0]);
        }
        assert_eq!(read(), (false, Some([[24576, -32768]; FRAMES])));
        enable_mix(false);
        assert_eq!(read(), (false, None));
        let _fresh = B1Writer::open().unwrap();
        enable_mix(true);
        assert_eq!(read(), (false, None));
        enable_mix(false);
    }
}
