//! Windows x64, AVStream/WaveRT via the documented control interface of
//! Synchronous Audio Router 0.14. See driver/docs/behavior.md, A.1 to A.8.
//! Only the three endpoint/transport requests are used.
use crate::{
    IDS, NAMES,
    pcm::{self, AUDIO_BYTES, ENDPOINTS, FRAMES, Memory},
};
use std::{
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI16, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Devices::DeviceAndDriverInstallation::{
            CM_Get_Device_Interface_List_SizeW, CM_Get_Device_Interface_ListW,
        },
        Foundation::*,
        Storage::FileSystem::*,
        System::{IO::*, Threading::*},
    },
    core::GUID,
};

const INTERFACE: GUID = GUID::from_u128(0xc16e8d6c_c4cc_4c76_b11c_79b8414ea968);
const LAYOUT: u32 = 0x22C007;
const CREATE: u32 = 0x22C00B;
const NOTIFY: u32 = 0x22C00C;
const SECTION_BYTES: usize = AUDIO_BYTES + 65536;
const PERIOD: Duration = Duration::from_micros(FRAMES as u64 * 1_000_000 / 48_000);

fn error(what: &str) -> String {
    format!("{what} · {}", io::Error::last_os_error())
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

// The caller transfers ownership of a valid kernel HANDLE or a Win32 failure sentinel.
unsafe fn own(h: HANDLE, what: &str) -> Result<OwnedHandle, String> {
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        Err(error(what))
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }
}
fn event() -> Result<OwnedHandle, String> {
    unsafe {
        own(
            CreateEventW(null(), 1, 0, null()),
            "Création de l’événement audio",
        )
    }
}
fn control() -> Result<OwnedHandle, String> {
    let mut size = 0;
    let rc = unsafe { CM_Get_Device_Interface_List_SizeW(&mut size, &INTERFACE, null(), 0) };
    if rc != 0 || !(2..=1_048_576).contains(&size) {
        return Err("Pilote Synchronous Audio Router 0.14 absent ou inactif.".into());
    }
    let mut all = vec![0u16; size as usize];
    let rc =
        unsafe { CM_Get_Device_Interface_ListW(&INTERFACE, null(), all.as_mut_ptr(), size, 0) };
    if rc != 0 {
        return Err(format!("Énumération du pilote impossible ({rc})"));
    }
    for path in all.split(|u| *u == 0).filter(|p| !p.is_empty()) {
        let mut path = path.to_vec();
        path.push(0);
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE {
            return unsafe { own(h, "Ouverture du pilote") };
        }
        if unsafe { GetLastError() } == ERROR_ACCESS_DENIED {
            return Err("Le pilote refuse l’accès à ce compte Windows.".into());
        }
    }
    Err(error("Ouverture de Synchronous Audio Router"))
}

#[derive(Default)]
#[repr(C)]
struct Mapping {
    address: u64,
    size: u32,
    registers: u32,
}
#[repr(C)]
struct Endpoint {
    kind: u32,
    index: u32,
    channels: u32,
    id: [u16; 64],
    name: [u16; 64],
}
const _: () = {
    assert!(size_of::<Endpoint>() == 268);
    assert!(size_of::<Mapping>() == 16);
    assert!(size_of::<usize>() == 8);
};
fn label(text: &str) -> [u16; 64] {
    let mut out = [0; 64];
    for (dst, x) in out[..63].iter_mut().zip(text.encode_utf16()) {
        *dst = x;
    }
    out
}
fn endpoint(i: usize) -> Endpoint {
    Endpoint {
        kind: if i == pcm::MIC { 1 } else { 2 },
        index: i as u32,
        channels: 2,
        id: label(IDS[i]),
        name: label(NAMES[i]),
    }
}

// The stack-owned input, output and OVERLAPPED are kept alive until completion,
// including when device publication completes asynchronously.
fn issue<I, O>(
    dev: &OwnedHandle,
    op: u32,
    input: &I,
    output: Option<&mut O>,
    what: &str,
) -> Result<(), String> {
    let ev = event()?;
    let mut ov = OVERLAPPED {
        hEvent: ev.as_raw_handle(),
        ..Default::default()
    };
    let (ptr, len) = output.map_or((null_mut(), 0), |v| {
        ((v as *mut O).cast(), size_of::<O>() as u32)
    });
    let mut bytes = 0;
    let ok = unsafe {
        DeviceIoControl(
            dev.as_raw_handle(),
            op,
            (input as *const I).cast(),
            size_of::<I>() as u32,
            ptr,
            len,
            &mut bytes,
            &mut ov,
        )
    };
    if ok == 0 {
        if unsafe { GetLastError() } != ERROR_IO_PENDING {
            return Err(error(what));
        }
        if unsafe { GetOverlappedResult(dev.as_raw_handle(), &ov, &mut bytes, 1) } == 0 {
            return Err(error(what));
        }
    }
    if bytes != len {
        return Err(format!(
            "Réponse du pilote incomplète · {what} ({bytes}/{len})"
        ));
    }
    Ok(())
}

// The driver maps one fixed-length, page-aligned shared section. Do not
// construct Rust slices over bytes concurrently changed by the audio engine.
// The section remains valid until Session.dev closes on this same thread.
struct Section(*mut u8);
impl Memory for Section {
    fn read32(&self, b: usize) -> u32 {
        assert!((AUDIO_BYTES..=SECTION_BYTES - 4).contains(&b) && b.is_multiple_of(4));
        unsafe { AtomicU32::from_ptr(self.0.add(b).cast()).load(Ordering::Acquire) }
    }
    fn write32(&self, b: usize, x: u32) {
        assert!(
            (AUDIO_BYTES..AUDIO_BYTES + 28 * ENDPOINTS).contains(&b) && (b - AUDIO_BYTES) % 28 == 4
        );
        unsafe { AtomicU32::from_ptr(self.0.add(b).cast()).store(x, Ordering::Release) }
    }
    fn read16(&self, b: usize) -> i16 {
        assert!(b < AUDIO_BYTES && b.is_multiple_of(2));
        unsafe { AtomicI16::from_ptr(self.0.add(b).cast()).load(Ordering::Relaxed) }
    }
    fn write16(&self, b: usize, x: i16) {
        assert!(b < AUDIO_BYTES && b.is_multiple_of(2));
        unsafe { AtomicI16::from_ptr(self.0.add(b).cast()).store(x, Ordering::Relaxed) }
    }
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Registration {
    handle: u64,
    generation: u32,
    index: u32,
}
const _: () = assert!(size_of::<Registration>() == 16);

struct Request {
    ov: OVERLAPPED,
    output: [Registration; 32],
}
struct Inbox<'a> {
    dev: &'a OwnedHandle,
    ev: OwnedHandle,
    // Address stable during overlapped I/O, only read after GetOverlappedResult.
    request: Box<std::cell::UnsafeCell<Request>>,
    pending: bool,
    subscribers: [Option<(u32, OwnedHandle)>; ENDPOINTS],
}
impl<'a> Inbox<'a> {
    fn new(dev: &'a OwnedHandle) -> Result<Self, String> {
        let ev = event()?;
        let ov = OVERLAPPED {
            hEvent: ev.as_raw_handle(),
            ..Default::default()
        };
        Ok(Self {
            dev,
            ev,
            request: Box::new(std::cell::UnsafeCell::new(Request {
                ov,
                output: Default::default(),
            })),
            pending: false,
            subscribers: Default::default(),
        })
    }
    fn collect(&mut self, bytes: u32) -> Result<(), String> {
        if bytes > 512 || !bytes.is_multiple_of(16) {
            return Err("Réponse de notification invalide".into());
        }
        // The driver transfers ownership of each returned event to this process.
        for record in unsafe { &(*self.request.get()).output }
            .iter()
            .take(bytes as usize / 16)
        {
            let h = unsafe { own(record.handle as HANDLE, "Événement audio") };
            if let Ok(h) = h
                && let Some(slot) = self.subscribers.get_mut(record.index as usize)
            {
                *slot = Some((record.generation >> 1, h));
            }
        }
        Ok(())
    }
    fn update(&mut self) -> Result<(), String> {
        let dev = self.dev.as_raw_handle();
        let data = self.request.get();
        let mut bytes = 0;
        for _ in 0..8 {
            if self.pending {
                if unsafe { WaitForSingleObject(self.ev.as_raw_handle(), 0) } == WAIT_TIMEOUT {
                    return Ok(());
                }
                let ok = unsafe { GetOverlappedResult(dev, &raw const (*data).ov, &mut bytes, 0) };
                if ok == 0 && unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
                    return Ok(());
                }
                self.pending = false;
                if ok == 0 {
                    return Err(error("Attente des notifications"));
                }
            } else {
                unsafe {
                    ResetEvent(self.ev.as_raw_handle());
                    (*data).ov = OVERLAPPED {
                        hEvent: self.ev.as_raw_handle(),
                        ..Default::default()
                    };
                    let ok = DeviceIoControl(
                        dev,
                        NOTIFY,
                        null(),
                        0,
                        (&raw mut (*data).output).cast(),
                        size_of::<[Registration; 32]>() as u32,
                        &mut bytes,
                        &raw mut (*data).ov,
                    );
                    if ok == 0 {
                        if GetLastError() != ERROR_IO_PENDING {
                            return Err(error("Abonnement aux notifications"));
                        }
                        self.pending = true;
                        return Ok(());
                    }
                }
            }
            // Zero bytes is the documented wakeup: immediately ask again.
            self.collect(bytes)?;
        }
        Ok(())
    }
    fn signal(&self, signals: [Option<u32>; ENDPOINTS]) {
        for (msg, subscriber) in signals.into_iter().zip(&self.subscribers) {
            if let (Some(generation), Some((epoch, h))) = (msg, subscriber)
                && generation >> 1 == *epoch
            {
                unsafe {
                    SetEvent(h.as_raw_handle());
                }
            }
        }
    }
}
impl Drop for Inbox<'_> {
    fn drop(&mut self) {
        if self.pending {
            let dev = self.dev.as_raw_handle();
            let ov = unsafe { &raw const (*self.request.get()).ov };
            let mut bytes = 0;
            unsafe {
                CancelIoEx(dev, ov);
                if GetOverlappedResult(dev, ov, &mut bytes, 1) != 0 {
                    let _ = self.collect(bytes);
                }
            }
        }
    }
}

pub struct Session {
    memory: Section,
    timer: OwnedHandle,
    dev: OwnedHandle,
    _singleton: OwnedHandle,
}
impl Session {
    pub fn open() -> Result<Self, String> {
        let name = wide(r"Local\Ondes.VirtualAudio.v2");
        let mutex = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let singleton = unsafe { own(mutex, "Verrou des périphériques")? };
        if exists {
            return Err(crate::ALREADY_RUNNING.into());
        }
        let dev = control()?;
        let timer = unsafe {
            own(
                CreateWaitableTimerExW(
                    null(),
                    null(),
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS,
                ),
                "Horloge audio",
            )?
        };
        let mut mapping = Mapping::default();
        let layout = [AUDIO_BYTES as u32, FRAMES as u32 * 2, 48_000, 2, 2];
        issue(
            &dev,
            LAYOUT,
            &layout,
            Some(&mut mapping),
            "Préparation du tampon audio",
        )?;
        if mapping.size != SECTION_BYTES as u32
            || mapping.registers != AUDIO_BYTES as u32
            || mapping.address < 65536
            || !mapping.address.is_multiple_of(4096)
            || mapping.address.checked_add(SECTION_BYTES as u64).is_none()
        {
            return Err("Tampon partagé invalide".into());
        }
        for (i, name) in NAMES.iter().enumerate() {
            issue::<_, ()>(&dev, CREATE, &endpoint(i), None, name)?;
        }
        let memory = Section(mapping.address as *mut u8);
        Ok(Self {
            memory,
            timer,
            dev,
            _singleton: singleton,
        })
    }
    pub fn run(self, stop: Arc<AtomicBool>) -> Result<(), String> {
        let mut inbox = Inbox::new(&self.dev)?;
        let mut index = 0;
        let mmcss = unsafe { AvSetMmThreadCharacteristicsW(wide("Audio").as_ptr(), &mut index) };
        struct Priority(HANDLE);
        impl Drop for Priority {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    unsafe {
                        AvRevertMmThreadCharacteristics(self.0);
                    }
                }
            }
        }
        let _priority = Priority(mmcss);
        let mut deadline = Instant::now();
        while !stop.load(Ordering::Acquire) {
            inbox.update()?;
            let (diagnostic, private) = crate::b1::read();
            let notify = pcm::tick_gated(&self.memory, diagnostic, private);
            inbox.signal(notify);
            deadline += PERIOD;
            let now = Instant::now();
            if now.saturating_duration_since(deadline) > PERIOD * 3 {
                deadline = now + PERIOD;
            }
            let remaining = deadline.saturating_duration_since(now);
            if remaining.is_zero() {
                continue;
            }
            let delay = -((remaining.as_nanos() / 100).max(1) as i64);
            let timer = self.timer.as_raw_handle();
            if unsafe { SetWaitableTimer(timer, &delay, 0, None, null(), 0) } == 0 {
                return Err(error("Armement de l’horloge"));
            }
            if unsafe { WaitForSingleObject(timer, 1000) } != WAIT_OBJECT_0 {
                return Err(error("Horloge audio interrompue"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identities_are_unique_and_stable() {
        assert_eq!(
            IDS,
            [
                "OndesMaster1",
                "OndesAux1",
                "OndesExtra1",
                "OndesSendB1",
                "OndesMicroB1",
                "OndesMix1",
                "OndesMix2",
                "OndesMix3",
            ]
        );
        for n in 0..ENDPOINTS {
            let point = endpoint(n);
            assert_eq!(point.index, n as u32);
            assert_eq!(point.kind, if n == 4 { 1 } else { 2 });
            assert_eq!(point.channels, 2);
            assert!(!IDS[..n].contains(&IDS[n]));
            assert!(!NAMES[..n].contains(&NAMES[n]));
            assert_eq!(point.name[63], 0);
        }
    }
}
