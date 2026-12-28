//! Hôte Windows des périphériques RustMeeter. Protocole public SAR 0.14, MIT.
//! L'unique propriétaire garde les points audio pendant la vie du mixeur.
//! Le pilote signé est inchangé. Aucun filtre de registre ni hôte ASIO.
mod b1;
pub use b1::{B1Writer, diagnostic_loopback, enable_mix};
mod pcm;
mod windows;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};

// Keep existing SAR indices and identifiers stable across Windows sessions.
pub const NAMES: [&str; pcm::ENDPOINTS] = [
    "RustMeeter MASTER",
    "RustMeeter AUX",
    "RustMeeter EXTRA",
    "RustMeeter Send B1",
    "RustMeeter Micro B1",
    "RustMeeter MIX 1",
    "RustMeeter MIX 2",
    "RustMeeter MIX 3",
];
pub const ALREADY_RUNNING: &str =
    "Les périphériques sont déjà gérés par une autre instance du mixeur.";
pub const IDS: [&str; pcm::ENDPOINTS] = [
    "OndesMaster1",
    "OndesAux1",
    "OndesExtra1",
    "OndesSendB1",
    "OndesMicroB1",
    "OndesMix1",
    "OndesMix2",
    "OndesMix3",
];

pub struct Driver {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<(), String>>>,
}

impl Driver {
    pub fn start() -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("RustMeeter · WaveRT".into())
            .spawn(move || {
                let session = match windows::Session::open() {
                    Ok(session) => session,
                    Err(e) => {
                        let _ = tx.send(Err(e.clone()));
                        return Err(e);
                    }
                };
                if tx.send(Ok(())).is_err() {
                    return Ok(());
                }
                session.run(flag)
            })
            .map_err(|e| e.to_string())?;
        let instance = Self {
            stop,
            worker: Some(worker),
        };
        rx.recv()
            .map_err(|_| "Le service de périphériques s’est interrompu.".to_owned())??;
        Ok(instance)
    }

    pub fn active(&self) -> bool {
        self.worker.as_ref().is_some_and(|h| !h.is_finished())
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        if self.active() {
            enable_mix(false);
        }
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
