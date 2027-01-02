//! Intercept CCs before decoding, including the ones with no previous binding.
use super::{Action, Binding, Decoder, Event, Link, Profile, State};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Control {
    pub status: u8,
    pub cc: u8,
}

impl std::fmt::Display for Control {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Canal {} · CC{}", (self.status & 15) + 1, self.cc)
    }
}

impl Binding {
    pub fn control(&self) -> Control {
        Control {
            status: self.status,
            cc: self.cc,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stroke {
    pub target: Action,
    pub control: Control,
}

#[derive(Default)]
pub(super) struct Capture {
    target: Option<Action>,
    pending: Option<Stroke>,
    finishing: bool,
}

impl Capture {
    // Stamp the action at reception. A later repaint (or moving to a
    // confirmation button) must never retarget an earlier gesture.
    pub(super) fn receive(&mut self, [status, cc, value]: [u8; 3], toggle: bool) {
        let Some(target) = self.target else { return };
        if !(176..=191).contains(&status)
            || cc > 127
            || value > 127
            || (value == 0 && (!toggle || target.continuous()))
        {
            return;
        }
        self.pending.get_or_insert(Stroke {
            target,
            control: Control { status, cc },
        });
    }
}

impl State {
    // The marker is ordered after all CCs that were queued while editing.
    // Keep capture active until the worker reaches the marker.
    pub(super) fn resume(&mut self, decoder: &mut Decoder) {
        if self.capture.as_ref().is_some_and(|c| c.finishing) {
            self.capture = None;
            decoder.held.clear();
        }
    }
}

impl Link {
    pub fn begin_capture(&self) -> Result<(), &'static str> {
        let mut state = self.shared.lock().map_err(|_| "MIDI indisponible.")?;
        if state.capture.is_some() {
            return Err("Reprise MIDI en cours. Réessaie dans un instant.");
        }
        state.capture = Some(Capture::default());
        Ok(())
    }

    pub fn capture(&self, target: Option<Action>) -> Option<Stroke> {
        let mut state = self.shared.lock().ok()?;
        let capture = state.capture.as_mut()?;
        if capture.finishing {
            return None;
        }
        capture.target = target;
        capture.pending.take()
    }

    pub fn end_capture(
        &self,
        mix: &mut Profile,
        bindings: Option<&[Binding]>,
    ) -> Result<(), &'static str> {
        let mut state = self.shared.lock().map_err(|_| "MIDI indisponible.")?;
        // Reserve the queue entry under the lock before changing either copy.
        self.events
            .try_send(Event::Resume)
            .map_err(|_| "MIDI occupé. Réessaie dans un instant.")?;
        state.capture = Some(Capture {
            finishing: true,
            ..Default::default()
        });
        if let Some(bindings) = bindings.filter(|b| *b != mix.bindings) {
            mix.bindings = bindings.to_vec();
            mix.custom_bindings = true;
            state.profile.bindings.clone_from(&mix.bindings);
            state.profile.custom_bindings = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex, mpsc::sync_channel};

    #[test]
    fn learning_is_silent_and_stamps_the_hovered_action_before_repaint() {
        let mut p = Profile::default();
        p.bindings.push(Binding {
            id: "InMute1".into(),
            status: 176,
            cc: 48,
            on: 127,
            off: 0,
            feedback: true,
        });
        let (events, rx) = sync_channel(4);
        let link = Link {
            shared: Arc::new(Mutex::new(State::new(p.clone()))),
            events,
            worker: None,
            before: (p.channels, p.buses, p.voice),
            last: String::new(),
            warning: String::new(),
            connected: true,
            isolated: false,
            connections: 1,
            led_count: 0,
        };
        let mut decoder = Decoder::default();
        decoder.held.insert((176, 48));
        let receive = |d: &mut Decoder, msg| link.shared.lock().unwrap().receive(d, msg).is_some();
        link.begin_capture().unwrap();
        assert!(!receive(&mut decoder, [176, 48, 127]));
        let target = Action::Solo(6);
        assert!(link.capture(Some(target)).is_none());
        for msg in [[176, 48, 0], [144, 48, 110], [191, 128, 42], [176, 48, 128]] {
            assert!(!receive(&mut decoder, msg));
        }
        assert!(link.capture(Some(target)).is_none());
        for msg in [[191, 87, 127], [176, 48, 127], [191, 87, 0]] {
            assert!(!receive(&mut decoder, msg));
        }
        assert_eq!(
            link.capture(Some(Action::Mute(2))),
            Some(Stroke {
                target,
                control: Control {
                    status: 191,
                    cc: 87
                }
            })
        );
        assert_eq!(link.shared.lock().unwrap().profile, p);
        link.end_capture(&mut p, None).unwrap();
        assert!(link.begin_capture().is_err());
        assert!(!receive(&mut decoder, [176, 48, 127]));
        assert!(matches!(rx.recv().unwrap(), Event::Resume));
        link.shared.lock().unwrap().resume(&mut decoder);
        assert!(receive(&mut decoder, [176, 48, 127]));
        assert!(link.shared.lock().unwrap().profile.channels[0].mute);
        assert!(!p.custom_bindings);
        link.begin_capture().unwrap();
        let mut replacement = p.bindings.clone();
        replacement[0].id = target.id();
        link.end_capture(&mut p, Some(&replacement)).unwrap();
        assert!(matches!(rx.recv().unwrap(), Event::Resume));
        link.shared.lock().unwrap().resume(&mut decoder);
        assert!(receive(&mut decoder, [176, 48, 127]));
        let state = link.shared.lock().unwrap();
        assert!(p.custom_bindings && state.profile.channels[6].solo);
        assert!(state.profile.channels[0].mute);
        assert_eq!(state.profile.bindings, p.bindings);
    }
}
