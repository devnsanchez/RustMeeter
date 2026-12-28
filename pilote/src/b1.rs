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
        let mut n = self.fifo.slots();
        if n < FRAMES || (!self.primed && n < 3 * FRAMES) {
            self.primed = false;
            return None;
        }
        if n > 8 * FRAMES {
            while n > 3 * FRAMES {
                self.fifo.pop().ok()?;
                n -= 1;
            }
        }
        self.primed = true;
        let mut block = [[0; 2]; FRAMES];
        for frame in &mut block {
            *frame = self.fifo.pop().ok()?;
        }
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
