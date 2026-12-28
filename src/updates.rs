//! The console owns the decision to install. The worker only checks, downloads
//! and stages files. A dismissed offer cannot turn into an installation.
pub(crate) mod github;
pub(crate) mod install;

use eframe::egui::Context;
use github::Release;
use install::Staged;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES: &str = "https://github.com/devnsanchez/RustMeeter/releases/latest";

enum Event {
    Checked(Result<(String, Option<Release>), String>),
    Progress(u64),
    Prepared(Result<Staged, String>),
}

struct Job {
    receiver: Receiver<Event>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub struct Updates {
    job: Option<Job>,
    retry: Option<Instant>,
    pub offer: Option<Release>,
    pub latest: Option<String>,
    pub received: Option<u64>,
    pub error: Option<String>,
    pub report: Option<String>,
    pub installed: bool,
    pub dialog: bool,
    pub notify_until: Option<Instant>,
}

impl Updates {
    pub fn new(ctx: &Context, automatic: bool) -> Self {
        let installed = install::installed();
        let report = install::take_report();
        let mut updates = Self {
            installed,
            dialog: report.is_some(),
            report,
            ..Self::default()
        };
        if automatic {
            updates.check(ctx, true);
        }
        updates
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn status(&self) -> &'static str {
        if self.received.is_some() {
            "downloading"
        } else if self.busy() {
            "checking"
        } else if self.error.is_some() {
            "error"
        } else if self.offer.is_some() {
            "available"
        } else if self.latest.is_some() {
            "current"
        } else {
            "idle"
        }
    }

    pub fn check(&mut self, ctx: &Context, automatic: bool) {
        if self.busy() {
            return;
        }
        self.retry = automatic.then(|| Instant::now() + Duration::from_secs(30));
        self.error = None;
        self.offer = None;
        self.latest = None;
        self.notify_until = None;
        self.spawn(ctx, |_, _| Event::Checked(github::latest(VERSION)));
    }

    pub fn download(&mut self, ctx: &Context) {
        if !self.dialog || !self.installed || self.busy() {
            return;
        }
        let Some(release) = self.offer.clone() else {
            return;
        };
        self.error = None;
        self.received = Some(0);
        self.spawn(ctx, move |tx, cancelled| {
            let mut last = 0;
            let result = github::download(&release, |read| {
                if read == release.size || read.saturating_sub(last) >= 64 * 1024 {
                    let _ = tx.send(Event::Progress(read));
                    last = read;
                }
                !cancelled.load(Ordering::Acquire)
            })
            .and_then(|bytes| {
                if cancelled.load(Ordering::Acquire) {
                    return Err("Téléchargement annulé.".into());
                }
                install::stage(&release, &bytes)
            });
            Event::Prepared(result)
        });
    }

    fn spawn(
        &mut self,
        ctx: &Context,
        work: impl FnOnce(&mpsc::Sender<Event>, &AtomicBool) -> Event + Send + 'static,
    ) {
        let (tx, receiver) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        let wake = ctx.clone();
        match thread::Builder::new()
            .name("RustMeeter · Mises à jour".into())
            .spawn(move || {
                let event = work(&tx, &flag);
                if tx.send(event).is_ok() {
                    wake.request_repaint();
                }
            }) {
            Ok(_) => {
                self.job = Some(Job {
                    receiver,
                    cancelled,
                })
            }
            Err(_) => self.fail("Impossible de lancer la vérification en arrière-plan.".into()),
        }
        ctx.request_repaint();
    }

    pub fn dismiss(&mut self) {
        self.dialog = false;
        self.notify_until = None;
        self.report = None;
        // A late completion must neither re-open the dialog nor exit the app.
        self.received = None;
        self.retry = None;
        self.job = None;
    }

    pub fn fail(&mut self, reason: String) {
        self.job = None;
        self.received = None;
        self.error = Some(reason);
    }

    fn checked(&mut self, result: Result<(String, Option<Release>), String>) {
        match result {
            Ok((version, offer)) => {
                self.retry = None;
                self.latest = Some(version);
                self.offer = offer;
                if self.offer.is_some() {
                    self.dialog = true;
                    self.notify_until = Some(Instant::now() + Duration::from_secs(20));
                }
            }
            Err(reason) => self.fail(reason),
        }
    }

    pub fn poll(&mut self, ctx: &Context, automatic: bool) -> Option<Staged> {
        if !automatic {
            self.retry = None;
        }
        if self.job.is_none()
            && let Some(retry) = self.retry
        {
            if Instant::now() >= retry {
                // At sign-in Windows may not have network access yet. Retry once.
                self.check(ctx, false);
            } else {
                ctx.request_repaint_after(retry.saturating_duration_since(Instant::now()));
            }
        }
        while let Some(job) = &self.job {
            match job.receiver.try_recv() {
                Ok(Event::Progress(bytes)) => self.received = Some(bytes),
                Ok(Event::Checked(result)) => {
                    self.job = None;
                    self.checked(result);
                    ctx.request_repaint();
                }
                Ok(Event::Prepared(result)) => {
                    self.job = None;
                    self.received = None;
                    match result {
                        Ok(staged) if self.dialog => return Some(staged),
                        Ok(_) => {}
                        Err(reason) => self.fail(reason),
                    }
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(150));
                    break;
                }
                Err(TryRecvError::Disconnected) => {
                    self.fail("La vérification a été interrompue.".into())
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn available() -> Updates {
        let mut updates = Updates::default();
        let version = "1.0.0".to_owned();
        updates.checked(Ok((
            version.clone(),
            Some(Release {
                version,
                notes: String::new(),
                size: 12,
                sha256: "ab".repeat(32),
            }),
        )));
        updates
    }

    #[test]
    fn current_version_is_silent_except_on_manual_check() {
        for manual in [false, true] {
            let mut updates = Updates {
                dialog: manual,
                ..Updates::default()
            };
            updates.checked(Ok((VERSION.into(), None)));
            assert_eq!(updates.dialog, manual);
            assert_eq!(updates.status(), "current");
            assert!(updates.notify_until.is_none());
            assert!(updates.offer.is_none());
        }
    }

    #[test]
    fn checking_does_not_download_and_later_keeps_the_offer() {
        let mut updates = available();
        assert!(updates.dialog && updates.notify_until.is_some());
        assert!(!updates.busy());
        updates.dismiss();
        updates.installed = true;
        updates.download(&Context::default());
        assert_eq!(updates.status(), "available");
        assert!(!updates.busy() && updates.notify_until.is_none());
    }

    #[test]
    fn portable_build_and_failed_network_never_start_an_installation() {
        let mut updates = available();
        updates.download(&Context::default());
        assert!(!updates.busy());
        let mut offline = Updates::default();
        offline.checked(Err("hors connexion".into()));
        assert!(!offline.dialog && !offline.busy());
        assert_eq!(offline.status(), "error");
    }

    #[test]
    fn closing_a_check_suppresses_late_notifications() {
        let mut updates = Updates::default();
        let (tx, receiver) = mpsc::channel();
        updates.job = Some(Job {
            receiver,
            cancelled: Arc::new(AtomicBool::new(false)),
        });
        updates.retry = Some(Instant::now());
        updates.dialog = true;
        tx.send(Event::Checked(Ok(("1.0.0".into(), available().offer))))
            .unwrap();
        updates.dismiss();
        assert!(updates.poll(&Context::default(), true).is_none());
        assert!(!updates.dialog && updates.notify_until.is_none() && !updates.busy());
    }

    #[test]
    fn cancelling_discards_late_download_results() {
        let mut updates = available();
        let (tx, receiver) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        updates.job = Some(Job {
            receiver,
            cancelled: cancelled.clone(),
        });
        updates.received = Some(0);
        updates.dismiss();
        assert!(cancelled.load(Ordering::Acquire));
        assert!(tx.send(Event::Progress(12)).is_err());
        assert!(updates.poll(&Context::default(), true).is_none());
        assert_eq!(updates.status(), "available");
    }
}
