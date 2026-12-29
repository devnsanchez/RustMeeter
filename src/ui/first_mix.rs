//! Advice and signal routing come from the mix, without opening test streams.
use super::*;
use crate::windows_audio;

#[derive(Default)]
pub(super) struct Guide {
    pub visible: bool,
    review: Option<windows_audio::Restore>,
    message: String,
}

fn sending(profile: &Profile, opened: [bool; 8], send_active: bool) -> [bool; 8] {
    let b1 = profile.buses[5];
    let enabled = send_active && !b1.mute && b1.gain > -60.;
    let solo = profile.channels.iter().any(|c| c.solo);
    std::array::from_fn(|i| {
        let c = profile.channels[i];
        enabled && opened[i] && c.routes[5] && !c.mute && c.gain > -60. && (!solo || c.solo)
    })
}
fn names(profile: &Profile, selected: [bool; 8]) -> String {
    let list = selected
        .into_iter()
        .enumerate()
        .filter(|(_, on)| *on)
        .map(|(i, _)| format!("{} · {}", i + 1, profile.labels[i]))
        .collect::<Vec<_>>();
    if list.is_empty() {
        "Aucune".to_string()
    } else {
        list.join(", ")
    }
}

impl Console {
    pub(super) fn opened_and_sending(&self) -> ([bool; 8], [bool; 8]) {
        let Some(engine) = &self.engine else {
            return ([false; 8], [false; 8]);
        };
        let opened = engine.opened_inputs();
        let sending = sending(
            &self.mix,
            opened,
            engine.send_blocks().is_some() && engine.error().is_none(),
        );
        (opened, sending)
    }
    pub(super) fn before_mix(&self, ui: &mut Ui, plan: &audio::Plan) {
        let inputs = std::array::from_fn(|i| plan.inputs[i].is_some());
        let target = plan.outputs[5].as_deref() == Some(endpoints::SEND);
        ui.label(format!("Entrées à ouvrir · {}", names(&self.mix, inputs)));
        ui.colored_label(
            AMBER,
            format!(
                "Envois autorisés vers Micro B1 · {}",
                names(&self.mix, sending(&self.mix, inputs, target))
            ),
        );
    }

    pub(super) fn guide_body(&mut self, ui: &mut Ui, r: Rect) {
        ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
            ScrollArea::vertical()
                .id_salt("first-mix")
                .auto_shrink([false, false])
                .show(ui, |ui| self.guide_content(ui));
        });
    }

    fn guide_content(&mut self, ui: &mut Ui) {
        let palette = settings::colors(ui);
        ui.set_width(ui.available_width() - 12.);
        ui.spacing_mut().item_spacing.y = 7.;
        let complete = self.devices.inventory.complete() && self.enumeration_error.is_none();
        ui.heading("1. Choisir le mode de mixage");
        let detected = self.devices.inventory.detected();
        ui.colored_label(
            if complete { palette.primary } else { AMBER },
            format!(
                "Périphériques virtuels détectés · {detected}/{}",
                endpoints::NAMES.len()
            ),
        );
        if !complete {
            ui.label("Mix physique seul disponible si tes entrées et sorties sont présentes. Pour les six groupes PC et Micro B1, installe séparément Synchronous Audio Router 0.14.0 x64, puis relance RustMeeter.");
            ui.hyperlink_to(
                "Téléchargement de SAR x64 chez l’éditeur",
                "https://github.com/eiz/SynchronousAudioRouter/releases/tag/v0.14.0",
            );
        } else {
            ui.label("Le pilote est détecté. Vérifie le passage du son après le démarrage du mix.");
        }
        ui.label("Choisis un casque sur A1 et une source dans Console. Pour un groupe PC, affecte une application à MASTER dans Applications. Réserve Send B1 au bus B1.");
        let plan = self.devices.plan(&self.mix.inputs, &self.mix.outputs);
        match &plan {
            Ok(p) if p.has_path(&self.mix.channels, &self.mix.buses) => {
                ui.colored_label(palette.primary, "Le plan comporte un trajet audio actif.");
            }
            Ok(_) => {
                ui.colored_label(
                    AMBER,
                    "Vérifie les sorties, envois et coupures dans Routage.",
                );
            }
            Err(e) => {
                ui.colored_label(AMBER, e);
            }
        }
        ui.separator();
        ui.heading("2. Vérifier ce qui peut partir en appel");
        if self.engine.is_some() {
            let (opened, sent) = self.opened_and_sending();
            ui.label(format!("Entrées ouvertes · {}", names(&self.mix, opened)));
            ui.colored_label(
                AMBER,
                format!(
                    "Envois autorisés vers Micro B1 · {}",
                    names(&self.mix, sent)
                ),
            );
        } else if let Ok(p) = &plan {
            self.before_mix(ui, p);
        }
        ui.label("Couper une piste laisse son entrée ouverte. Pour fermer un micro, arrête le mix et choisis Aucun. Les envois indiquent les trajets autorisés, même lorsque la source est silencieuse. Vérifie aussi le micro choisi dans ton application d’appel.");
        ui.separator();
        ui.heading("3. Préserver les choix Windows");
        ui.label("Avant de modifier Windows, sauvegarde tes six périphériques par défaut. La restauration ne concerne que les rôles encore confiés à RustMeeter. Elle conserve les choix par application.");
        let idle = self.engine.is_none() && !self.login.audio_pending();
        if !idle {
            self.guide.review = None;
            ui.colored_label(
                AMBER,
                "Arrête le mix et attends la fin du démarrage pour sauvegarder ou restaurer.",
            );
        }
        ui.add_enabled_ui(idle, |ui| self.restore_choices(ui));
        if !self.guide.message.is_empty() {
            ui.label(&self.guide.message);
        }
    }
    fn restore_choices(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Sauvegarder les choix actuels").clicked() {
                self.guide.review = None;
                self.guide.message = windows_audio::save_first_defaults().map_or_else(
                    |e| e,
                    |()| "Sauvegarde locale créée. Conserve ce fichier sur ton PC.".into(),
                );
            }
            if ui.button("Préparer la restauration").clicked() {
                self.guide.review = None;
                self.guide.message.clear();
                match windows_audio::preview_restore() {
                    Ok(plan) if plan.changes.is_empty() => {
                        self.guide.message = "Aucun choix Windows à restaurer.".into()
                    }
                    Ok(plan) => self.guide.review = Some(plan),
                    Err(e) => self.guide.message = e,
                }
            }
        });
        if let Some(review) = &self.guide.review {
            ui.colored_label(
                AMBER,
                "Ces changements s’appliqueront à Windows, y compris aux appels en cours.",
            );
            for row in &review.changes {
                ui.label(row);
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Annuler").clicked() {
                    self.guide.review = None;
                }
                if ui.button("Confirmer la restauration").clicked()
                    && let Some(review) = self.guide.review.take()
                {
                    self.guide.message = windows_audio::confirm_restore(review)
                        .map_or_else(|e| e, |()| "Windows a confirmé les choix restaurés.".into());
                }
            });
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opened_inputs_are_not_necessarily_sent() {
        let mut p = Profile::default();
        for c in &mut p.channels {
            c.routes[5] = true;
        }
        let open = [true, true, false, true, true, true, true, true];
        assert_eq!(sending(&p, open, true), open);
        assert_eq!(sending(&p, open, false), [false; 8]);
        p.channels[0].mute = true;
        p.channels[3].gain = -60.;
        p.channels[4].routes[5] = false;
        assert_eq!(
            sending(&p, open, true),
            [false, true, false, false, false, true, true, true]
        );
        p.channels[1].solo = true;
        assert_eq!(
            sending(&p, open, true),
            [false, true, false, false, false, false, false, false]
        );
        p.buses[5].mute = true;
        assert_eq!(sending(&p, open, true), [false; 8]);
    }
}
