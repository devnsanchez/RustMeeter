//! One 5 ms host period for the endpoints in the SAR shared section.
//! See the SAR driver's behavior.md, sections 6, 8, 9 and A.6–A.8.
#![forbid(unsafe_code)]

use core::sync::atomic::{Ordering, fence};

pub const AUDIO_BYTES: usize = 4 * 1024 * 1024;
pub const FRAMES: usize = 240;
pub const ENDPOINTS: usize = 8;

const CELL: usize = 65_536;
const RECORD_BYTES: usize = 28;
const SEND: usize = 3;
pub(crate) const MIC: usize = 4;
const SAMPLE_BYTES: usize = 2;
pub(crate) type Period = [[i16; 2]; FRAMES];

/// Byte offsets in a live, validated mapping of AUDIO_BYTES + 65,536 bytes.
/// The host keeps the mapping alive for the whole call. Implementations must
/// perform actual aligned shared-memory accesses (atomic for register words).
pub trait Memory {
    fn read32(&self, byte: usize) -> u32;
    fn write32(&self, byte: usize, value: u32);
    fn read16(&self, byte: usize) -> i16;
    fn write16(&self, byte: usize, value: i16);
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stream {
    register: usize,
    generation: u32,
    position: usize,
    offset: usize,
    size: usize,
    notifications: u32,
    channels: usize,
}

impl Stream {
    fn snapshot(mem: &impl Memory, register: usize) -> Option<Self> {
        let generation = mem.read32(register);
        if generation & 1 == 0 {
            // A closed stream retains its old geometry. Its cells are reusable.
            return None;
        }
        fence(Ordering::Acquire);
        let stream = Self {
            register,
            generation,
            position: mem.read32(register + 4) as usize,
            // +8 is reserved.
            offset: mem.read32(register + 12) as usize,
            size: mem.read32(register + 16) as usize,
            notifications: mem.read32(register + 20),
            channels: mem.read32(register + 24) as usize,
        };
        fence(Ordering::Acquire);
        (mem.read32(register) == generation).then_some(stream)
    }

    fn valid(&self) -> bool {
        if !(1..=2).contains(&self.channels)
            || self.notifications > 2
            || !self.offset.is_multiple_of(CELL)
            || self.offset >= AUDIO_BYTES
            || self.size > AUDIO_BYTES - self.offset
        {
            return false;
        }
        let stride = self.channels * SAMPLE_BYTES;
        self.size >= FRAMES * stride
            && self.size.is_multiple_of(stride)
            && self.position < self.size
            && self.position.is_multiple_of(stride)
    }

    fn overlaps(&self, other: &Self) -> bool {
        // Even a malformed live record must not alias our input or output.
        self.register != other.register
            && other.size != 0
            && self.offset < other.offset.saturating_add(other.size)
            && other.offset < self.offset + self.size
    }

    fn unchanged(&self, mem: &impl Memory) -> bool {
        fence(Ordering::SeqCst);
        Self::snapshot(mem, self.register) == Some(*self)
    }

    fn samples(&self) -> impl Iterator<Item = usize> + '_ {
        let stride = SAMPLE_BYTES * self.channels;
        (0..FRAMES).map(move |frame| self.offset + (self.position + frame * stride) % self.size)
    }

    fn read(&self, mem: &impl Memory, period: &mut Period) {
        for (frame, at) in period.iter_mut().zip(self.samples()) {
            let left = mem.read16(at);
            let right = if self.channels == 2 {
                mem.read16(at + SAMPLE_BYTES)
            } else {
                left
            };
            *frame = [left, right];
        }
    }

    fn write(&self, mem: &impl Memory, period: &Period) {
        for (&[left, right], at) in period.iter().zip(self.samples()) {
            // A client may close while a period is in progress. Stop touching
            // its cells as soon as the driver publishes a different generation.
            if mem.read32(self.register) != self.generation {
                return;
            }
            if self.channels == 2 {
                mem.write16(at, left);
                mem.write16(at + SAMPLE_BYTES, right);
            } else {
                let mono = (i32::from(left) + i32::from(right)) / 2;
                mem.write16(at, mono as i16);
            }
        }
    }

    fn advance(&self, mem: &impl Memory) -> Option<u32> {
        if !self.unchanged(mem) {
            return None;
        }
        let end = self.position + FRAMES * self.channels * SAMPLE_BYTES;
        let crosses_midpoint = self.position < self.size / 2 && end >= self.size / 2;
        let notify = (self.notifications != 0 && end >= self.size)
            || (self.notifications == 2 && crosses_midpoint);
        fence(Ordering::Release);
        mem.write32(self.register + 4, (end % self.size) as u32);
        (notify && mem.read32(self.register) == self.generation).then_some(self.generation)
    }
}

/// Call once per period from the sole host clock thread. Returns the current
/// running generation at notification boundaries. Match event handles by the
/// 31-bit counter (generation >> 1), as they may be registered before RUN.
#[cfg(test)]
pub fn tick(mem: &impl Memory) -> [Option<u32>; ENDPOINTS] {
    tick_gated(mem, true, None)
}
pub fn tick_gated(
    mem: &impl Memory,
    forward: bool,
    private: Option<Period>,
) -> [Option<u32>; ENDPOINTS] {
    let records: [Option<Stream>; ENDPOINTS] =
        core::array::from_fn(|i| Stream::snapshot(mem, AUDIO_BYTES + i * RECORD_BYTES));
    let streams = records.map(|record| {
        record.filter(|s| s.valid() && !records.iter().flatten().any(|other| s.overlaps(other)))
    });
    let mut signals = [None; ENDPOINTS];

    // WASAPI taps every application render stream, including those after B1.
    // Only the B1 pair needs host-side copying before advancing its clocks.
    for (i, stream) in streams.iter().enumerate() {
        if !matches!(i, SEND | MIC)
            && let Some(stream) = stream
        {
            signals[i] = stream.advance(mem);
        }
    }

    // Never carry samples across periods, pauses, replacement or disconnection.
    if let Some(mic) = streams[MIC] {
        let mut period = private.unwrap_or([[0; 2]; FRAMES]);
        let source = streams[SEND].filter(|s| forward && private.is_none() && s.unchanged(mem));
        if let Some(send) = source {
            send.read(mem, &mut period);
            if !send.unchanged(mem) {
                period.fill([0; 2]);
            }
        }
        if mic.unchanged(mem) {
            mic.write(mem, &period);
            // A source can stop while the capture buffer is being filled.
            if source.is_some_and(|s| !s.unchanged(mem)) && mic.unchanged(mem) {
                period.fill([0; 2]);
                mic.write(mem, &period);
            }
            signals[MIC] = mic.advance(mem);
        }
    }
    if let Some(send) = streams[SEND] {
        signals[SEND] = send.advance(mem);
    }
    signals
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    fn notifications(active: &[usize]) -> [Option<u32>; ENDPOINTS] {
        core::array::from_fn(|i| active.contains(&i).then_some(3))
    }

    struct Mock {
        words: [Cell<u32>; ENDPOINTS * 7],
        audio: Vec<Cell<i16>>,
        // Simulate a driver transition on a particular shared memory access.
        interrupt: Cell<Option<(usize, usize, u32)>>,
    }

    impl Mock {
        fn new() -> Self {
            Self {
                words: core::array::from_fn(|_| Cell::new(0)),
                audio: vec![Cell::new(0); AUDIO_BYTES / 2],
                interrupt: Cell::new(None),
            }
        }

        fn set(&self, index: usize, field: usize, value: u32) {
            self.write32(AUDIO_BYTES + index * RECORD_BYTES + field, value);
        }

        fn position(&self, index: usize) -> u32 {
            self.read32(AUDIO_BYTES + index * RECORD_BYTES + 4)
        }

        fn start(&self, index: usize, channels: u32, count: u32, position: u32) {
            self.set(index, 4, position);
            self.set(index, 12, (index * CELL) as u32);
            self.set(index, 16, 2 * FRAMES as u32 * 2 * channels);
            self.set(index, 20, count);
            self.set(index, 24, channels);
            self.set(index, 0, 3);
        }

        fn access(&self, at: usize) {
            if let Some((address, index, generation)) = self.interrupt.get()
                && at == address
            {
                self.interrupt.set(None);
                self.set(index, 0, generation);
            }
        }
    }

    impl Memory for Mock {
        fn read32(&self, byte: usize) -> u32 {
            assert!(byte.is_multiple_of(4));
            self.access(byte);
            self.words[(byte - AUDIO_BYTES) / 4].get()
        }

        fn write32(&self, byte: usize, value: u32) {
            assert!(byte.is_multiple_of(4));
            self.words[(byte - AUDIO_BYTES) / 4].set(value);
        }

        fn read16(&self, byte: usize) -> i16 {
            assert!(byte.is_multiple_of(2));
            self.access(byte);
            self.audio[byte / 2].get()
        }

        fn write16(&self, byte: usize, value: i16) {
            assert!(byte.is_multiple_of(2));
            self.access(byte);
            self.audio[byte / 2].set(value);
        }
    }

    #[test]
    fn stereo_ramp_wraps_each_end_independently() {
        let m = Mock::new();
        m.start(SEND, 2, 1, 1800);
        m.start(MIC, 2, 2, 500);
        for i in 0..FRAMES {
            let at = SEND * CELL + (1800 + 4 * i) % 1920;
            m.write16(at, i as i16);
            m.write16(at + 2, -1 - i as i16);
        }
        assert_eq!(tick(&m), notifications(&[SEND, MIC]));
        assert_eq!(m.position(SEND), 840);
        assert_eq!(m.position(MIC), 1460);
        for i in 0..FRAMES {
            let at = MIC * CELL + 500 + i * 4;
            assert_eq!(m.read16(at), i as i16);
            assert_eq!(m.read16(at + 2), -1 - i as i16);
        }
    }

    #[test]
    fn standby_sends_zeros_and_keeps_both_clocks() {
        let m = Mock::new();
        m.start(SEND, 2, 2, 0);
        m.start(MIC, 2, 2, 0);
        for i in 0..FRAMES * 2 {
            m.write16(SEND * CELL + i * 2, 523);
            m.write16(MIC * CELL + i * 2, 23);
        }
        assert_eq!(tick_gated(&m, false, None), notifications(&[SEND, MIC]));
        for i in 0..FRAMES * 2 {
            assert_eq!(m.read16(MIC * CELL + i * 2), 0)
        }
    }

    #[test]
    fn render_clocks_and_notifications_do_not_depend_on_capture() {
        let m = Mock::new();
        m.start(0, 2, 0, 0);
        m.start(1, 1, 1, 0);
        m.start(2, 2, 2, 0);
        m.start(SEND, 2, 2, 0);
        m.set(SEND, 0, u32::MAX);
        let mut expected = notifications(&[2]);
        expected[SEND] = Some(u32::MAX);
        assert_eq!(tick(&m), expected);
        assert_eq!(
            [m.position(0), m.position(1), m.position(2)],
            [960, 480, 960]
        );
        expected[1] = Some(3);
        assert_eq!(tick(&m), expected);
        assert_eq!([m.position(0), m.position(1), m.position(2)], [0; 3]);
    }

    #[test]
    fn all_eight_clocks_wrap_without_leaking_application_audio_to_b1() {
        let m = Mock::new();
        for i in 0..ENDPOINTS {
            m.start(i, 2, 2, 0);
            for byte in (0..1920).step_by(2) {
                m.write16(i * CELL + byte, 100 + i as i16);
            }
        }
        assert_eq!(tick_gated(&m, false, None), [Some(3); 8]);
        for i in 0..ENDPOINTS {
            assert_eq!(m.position(i), 960);
        }
        let private = [[-20, 42]; FRAMES];
        assert_eq!(tick_gated(&m, false, Some(private)), [Some(3); 8]);
        for i in 0..ENDPOINTS {
            assert_eq!(m.position(i), 0);
            for byte in (0..1920).step_by(2) {
                let expected = match i {
                    MIC if byte < 960 => 0,
                    MIC => private[0][(byte / 2) % 2],
                    _ => 100 + i as i16,
                };
                assert_eq!(m.read16(i * CELL + byte), expected);
            }
        }
    }

    #[test]
    fn mono_maps_both_ways_and_wraps_at_the_real_buffer_size() {
        let m = Mock::new();
        m.start(SEND, 1, 1, 0);
        m.start(MIC, 2, 1, 1916);
        m.write16(SEND * CELL, i16::MIN);
        m.write16(SEND * CELL + 2, 6543);
        assert_eq!(tick(&m)[MIC], Some(3));
        for channel in [0, 2] {
            assert_eq!(m.read16(MIC * CELL + 1916 + channel), i16::MIN);
            assert_eq!(m.read16(MIC * CELL + channel), 6543);
        }
        m.start(SEND, 2, 1, 0);
        m.start(MIC, 1, 2, 0);
        for (i, sample) in [i16::MIN, i16::MIN, 6000, -2000].into_iter().enumerate() {
            m.write16(SEND * CELL + i * 2, sample);
        }
        assert_eq!(tick(&m)[MIC], Some(3));
        assert_eq!(m.read16(MIC * CELL), i16::MIN);
        assert_eq!(m.read16(MIC * CELL + 2), 2000);
    }

    #[test]
    fn source_stop_or_replacement_cannot_replay_a_previous_period() {
        let m = Mock::new();
        m.start(SEND, 2, 2, 0);
        m.start(MIC, 2, 2, 0);
        for n in (0..1920).step_by(2) {
            m.write16(SEND * CELL + n, 123);
            m.write16(MIC * CELL + n, 456);
        }
        tick(&m);
        assert_eq!(m.read16(MIC * CELL), 123);
        m.set(SEND, 0, 2);
        assert_eq!(tick(&m)[MIC], Some(3));
        assert_eq!(m.position(SEND), 960);
        assert!(
            (960..1920)
                .step_by(2)
                .all(|n| m.read16(MIC * CELL + n) == 0)
        );
        for at in [SEND * CELL + 1080, MIC * CELL + 1080] {
            m.set(SEND, 0, 7);
            m.interrupt.set(Some((at, SEND, 8)));
            assert_eq!(tick(&m), notifications(&[MIC]));
            assert!(m.interrupt.get().is_none());
            assert_eq!(m.position(SEND), 960);
        }
        assert!((0..1920).step_by(2).all(|n| m.read16(MIC * CELL + n) == 0));
    }

    #[test]
    fn generation_change_invalidates_the_record_and_capture_commit() {
        let m = Mock::new();
        m.start(0, 2, 2, 0);
        m.interrupt.set(Some((AUDIO_BYTES + 16, 0, 7)));
        assert_eq!(tick(&m), [None; ENDPOINTS]);
        assert_eq!(m.position(0), 0);
        m.start(MIC, 2, 2, 0);
        m.interrupt.set(Some((MIC * CELL + 8, MIC, 4)));
        m.write16(MIC * CELL + 12, 4321);
        assert_eq!(tick(&m)[MIC], None);
        assert_eq!(m.position(MIC), 0);
        assert_eq!(m.read16(MIC * CELL + 12), 4321);
    }

    #[test]
    fn last_cell_and_uneven_periods_keep_frame_alignment() {
        let m = Mock::new();
        m.start(MIC, 2, 2, 100);
        m.set(MIC, 12, (AUDIO_BYTES - CELL) as u32);
        m.set(MIC, 16, 2004);
        assert_eq!(tick(&m)[MIC], Some(3));
        assert_eq!(m.position(MIC), 1060);
        assert_eq!(tick(&m)[MIC], Some(3));
        assert_eq!(m.position(MIC), 16);
        m.set(MIC, 16, CELL as u32);
        m.set(MIC, 4, CELL as u32 - 4);
        m.write16(AUDIO_BYTES - 2, 321);
        assert_eq!(tick(&m)[MIC], Some(3));
        assert_eq!(m.position(MIC), 956);
        assert_eq!(m.read16(AUDIO_BYTES - 2), 0);
    }

    #[test]
    fn invalid_geometry_is_rejected_before_touching_audio() {
        let m = Mock::new();
        for (field, bad) in [
            (4, 2),
            (4, 1920),
            (12, 4),
            (12, AUDIO_BYTES as u32),
            (12, u32::MAX),
            (16, 0),
            (16, 956),
            (16, 1918),
            (16, u32::MAX),
            (20, 3),
            (24, 0),
            (24, 3),
            (24, u32::MAX),
        ] {
            m.start(MIC, 2, 2, 0);
            m.set(MIC, field, bad);
            m.write16(MIC * CELL, 111);
            assert_eq!(tick(&m), [None; ENDPOINTS]);
            assert_eq!(m.position(MIC), if field == 4 { bad } else { 0 });
            assert_eq!(m.read16(MIC * CELL), 111);
        }
    }

    #[test]
    fn rejects_all_overlaps_but_allows_reuse_after_close() {
        let m = Mock::new();
        m.start(1, 2, 2, 0);
        m.start(SEND, 2, 2, 0);
        m.start(MIC, 2, 2, 0);
        m.set(1, 16, (3 * CELL + 4) as u32);
        m.write16(MIC * CELL, 42);
        assert_eq!(tick(&m), [None; ENDPOINTS]);
        assert_eq!(m.read16(MIC * CELL), 42);
        m.set(1, 0, 4);
        assert_eq!(tick(&m), notifications(&[SEND, MIC]));
        assert_eq!(m.read16(MIC * CELL), 0);
    }

    #[test]
    fn last_render_cannot_alias_the_microphone_buffer() {
        let m = Mock::new();
        m.start(MIC, 2, 2, 0);
        m.start(6, 2, 2, 0);
        m.start(7, 2, 2, 0);
        m.set(7, 12, (MIC * CELL) as u32);
        m.write16(MIC * CELL, 456);
        assert_eq!(
            tick_gated(&m, false, Some([[1, 2]; FRAMES])),
            notifications(&[6])
        );
        assert_eq!(m.read16(MIC * CELL), 456);
        assert_eq!(m.position(MIC), 0);
        assert_eq!(m.position(7), 0);
    }
}
