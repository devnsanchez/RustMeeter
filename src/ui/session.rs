//! Save a stable mix on the control thread, including when the window is hidden.
//! Neither the audio callback nor the MIDI worker accesses the file.
use super::{Console, Duration, Instant, Profile, data_path};
use crate::profile::library;
use std::path::PathBuf;

const QUIET: Duration = Duration::from_millis(650);
const MAX_WAIT: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(10);

struct Pending {
    latest: Profile,
    first: Instant,
    last: Instant,
}

pub(super) struct Session {
    path: PathBuf,
    saved: Profile,
    pending: Option<Pending>,
    retry: Option<Instant>,
    protected: bool,
    pub(super) error: Option<String>,
}

// Play/Stop is deliberately transient (Voice::enabled is skipped by serde).
fn same_mix(a: &Profile, b: &Profile) -> bool {
    if a.voice.enabled == b.voice.enabled {
        return a == b;
    }
    let mut normalized = a.clone();
    normalized.voice.enabled = b.voice.enabled;
    &normalized == b
}

impl Session {
    pub(super) fn new(path: PathBuf, mix: &Profile, protected: bool) -> Self {
        Self {
            path,
            saved: mix.clone(),
            pending: None,
            retry: None,
            protected,
            error: None,
        }
    }

    pub(super) fn dirty(&self, mix: &Profile) -> bool {
        !same_mix(&self.saved, mix)
    }

    // Loading a profile (including Patou) is not itself an edit.
    pub(super) fn loaded(&mut self, mix: &Profile, from_session: bool) {
        self.saved.clone_from(mix);
        self.pending = None;
        self.retry = None;
        self.error = None;
        if from_session {
            self.protected = false;
        }
    }

    pub(super) fn save(&mut self, mix: &Profile) -> Result<(), String> {
        match mix.save(&self.path) {
            Ok(()) => {
                self.loaded(mix, true);
                Ok(())
            }
            Err(e) => {
                let message = format!("Mix non enregistré · {e}");
                self.error = Some(message.clone());
                Err(message)
            }
        }
    }

    pub(super) fn flush(&mut self, mix: &Profile) -> Result<(), String> {
        if !self.dirty(mix) {
            return Ok(());
        }
        if self.protected {
            let message =
                "Session illisible · Clique sur Enregistrer pour la remplacer.".to_owned();
            self.error = Some(message.clone());
            return Err(message);
        }
        self.save(mix)
    }

    pub(super) fn tick(&mut self, mix: &Profile, now: Instant) -> Option<Duration> {
        self.saved.voice.enabled = mix.voice.enabled;
        if !self.dirty(mix) {
            self.pending = None;
            self.retry = None;
            self.error = None;
            return None;
        }
        if self.protected {
            if self.error.is_none() {
                let _ = self.flush(mix);
            }
            return None;
        }
        let pending = self.pending.get_or_insert_with(|| Pending {
            latest: mix.clone(),
            first: now,
            last: now,
        });
        if !same_mix(&pending.latest, mix) {
            pending.latest.clone_from(mix);
            pending.last = now;
        }
        let mut due = (pending.last + QUIET).min(pending.first + MAX_WAIT);
        if let Some(retry) = self.retry {
            due = due.max(retry);
        }
        if now < due {
            return Some(due - now);
        }
        if self.flush(mix).is_err() {
            self.retry = Some(now + RETRY);
            return Some(RETRY);
        }
        None
    }
}

impl Console {
    pub(super) fn reload_mix(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        let from_session = name.eq_ignore_ascii_case("session");
        // Resolve and validate the entire profile before interrupting either worker.
        let profile = if from_session {
            Profile::load(&data_path("Session.json"))?
        } else if name.eq_ignore_ascii_case("patou") {
            Profile::load(&data_path("Patou.json"))?
        } else {
            library::Library::read(&library::path())?.load(name)?
        };
        self.login.cancel_audio();
        self.login.cancel_midi();
        self.link = None;
        self.engine = None;
        self.mix = profile;
        self.refresh();
        self.session.loaded(&self.mix, from_session);
        self.message = format!("Profil « {} » chargé · Mix en veille", self.mix.name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    fn location(test: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rm-session-{test}-{}.json", std::process::id()))
    }

    #[test]
    fn restart_recovers_the_last_fader_position_routes_and_preset() {
        let path = location("midi");
        let mut p = Profile::load(Path::new("Patou.json")).unwrap();
        let mut session = Session::new(path.clone(), &p, false);
        let now = Instant::now();
        p.voice.enabled = true;
        assert_eq!(session.tick(&p, now), None);
        assert!(!path.exists());
        p.channels[3].gain = -28.;
        assert_eq!(session.tick(&p, now), Some(QUIET));
        p.channels[3].gain = -31.5;
        p.channels[3].routes[1] = true;
        p.buses[5].gain = -5.;
        p.labels[3] = "Appel".into();
        p.voice.set(2, 67);
        p.show_midi_routes = !p.show_midi_routes;
        p.bindings[0].status = 177;
        let last = now + Duration::from_millis(450);
        assert_eq!(session.tick(&p, last), Some(QUIET));
        assert!(session.tick(&p, now + QUIET).is_some());
        assert!(!path.exists());
        assert_eq!(session.tick(&p, last + QUIET), None);
        assert!(!session.dirty(&p));
        p.voice.enabled = false;
        assert_eq!(Profile::load(&path).unwrap(), p);
        assert!(!session.dirty(&p));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn closing_during_a_change_saves_immediately_and_reloading_cancels_pending_edits() {
        let path = location("exit");
        let mut p = Profile::default();
        let mut session = Session::new(path.clone(), &p, false);
        let now = Instant::now();
        p.channels[0].mute = true;
        session.tick(&p, now);
        p.channels[1].gain = -17.;
        session.flush(&p).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), p);
        let stored = p.clone();
        p.channels[1].gain = -33.;
        session.tick(&p, now);
        let patou = Profile::load(Path::new("Patou.json")).unwrap();
        session.loaded(&patou, false);
        session.tick(&patou, now + MAX_WAIT);
        session.flush(&patou).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), stored);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn unreadable_session_requires_an_explicit_save() {
        let path = location("protected");
        fs::write(&path, "broken").unwrap();
        let mut p = Profile::default();
        let mut session = Session::new(path.clone(), &p, true);
        p.channels[0].gain = -32.;
        assert_eq!(session.tick(&p, Instant::now()), None);
        assert!(session.flush(&p).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "broken");
        assert!(session.dirty(&p) && session.error.is_some());
        session.save(&p).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), p);
        assert!(session.error.is_none());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn continuous_edits_checkpoint_and_failed_writes_retry() {
        let dir = location("retry");
        let path = dir.join("Session.json");
        let mut p = Profile::default();
        let mut session = Session::new(path.clone(), &p, false);
        let now = Instant::now();
        for i in 0..10 {
            p.channels[1].gain = -50. + i as f32;
            session.tick(&p, now + Duration::from_millis(500 * i));
        }
        p.channels[1].gain = -23.;
        assert_eq!(session.tick(&p, now + MAX_WAIT), Some(RETRY));
        assert!(session.dirty(&p) && session.error.is_some());
        fs::create_dir(&dir).unwrap();
        assert!(session.tick(&p, now + MAX_WAIT + QUIET).is_some());
        assert!(!path.exists());
        assert_eq!(session.tick(&p, now + MAX_WAIT + RETRY), None);
        assert!(session.error.is_none());
        assert_eq!(Profile::load(&path).unwrap(), p);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
