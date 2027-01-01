use super::{
    dialog::{action, modal},
    *,
};
use crate::updates::{RELEASES, install};

impl Console {
    pub(super) fn other_dialog_open(&self) -> bool {
        self.confirm_close
            || self.confirm_start
            || self.profiles.is_some()
            || self.editor.is_some()
            || self.shortcuts.is_some()
            || self.selected.is_some()
            || self.settings.confirm_reset
    }

    pub(super) fn open_updates(&mut self, ctx: &Context) {
        self.updates.dialog = true;
        if self.updates.offer.is_none() && !self.updates.busy() {
            self.updates.check(ctx, false);
        }
        ctx.request_repaint();
    }

    pub(super) fn poll_updates(&mut self, ctx: &Context) {
        let hidden = self.desktop.hidden();
        let staged = self
            .updates
            .poll(ctx, self.settings.prefs.auto_update_check);
        if let Some(deadline) = self.updates.notify_until
            && let Some(release) = self.updates.offer.as_ref()
        {
            if !hidden || Instant::now() >= deadline || self.desktop.notify_update(&release.version)
            {
                self.updates.notify_until = None;
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
        if let Some(staged) = staged {
            // This frame has already pulled pending MIDI edits. Do not exit if the
            // mix cannot be saved, or if the user started another operation.
            let result = if self.other_dialog_open() {
                Err("Termine l’opération en cours puis réessaie l’installation.".into())
            } else if !self.settings.ready_for_update() {
                Err(
                    "Enregistre tes préférences dans Paramètres avant d’installer la mise à jour."
                        .into(),
                )
            } else {
                self.session
                    .flush(&self.mix)
                    .and_then(|()| install::launch(&staged, hidden))
            };
            match result {
                Ok(()) => self.exit_now(ctx),
                Err(error) => self.updates.fail(error),
            }
        }
    }

    pub(super) fn update_dialog(&mut self, ctx: &Context) {
        let mut close = false;
        let mut download = false;
        let mut retry = false;
        let updates = &self.updates;
        let palette = self.settings.prefs.colors();
        let outside = modal(ctx, "updates", |ui| {
            ui.horizontal(|ui| {
                ui.heading("Mises à jour");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.colored_label(palette.soft, crate::APP_VERSION);
                });
            });
            ui.add_space(10.);
            if let Some(report) = &updates.report {
                ui.label(report);
                ui.add_space(8.);
            }
            if let Some(reason) = &updates.error {
                ui.colored_label(AMBER, reason);
                ui.add_space(8.);
            }
            if let Some(offer) = &updates.offer {
                let size = mebibytes(offer.size);
                ui.colored_label(
                    ACTION,
                    RichText::new(format!("RustMeeter {} est disponible", offer.version))
                        .size(18.)
                        .strong(),
                );
                ui.add_space(6.);
                if let Some(received) = updates.received {
                    let (fraction, label) = download_progress(received, offer.size);
                    // Keep the text readable even as the fill passes its position.
                    ui.label(RichText::new(label).strong());
                    ui.add(
                        ProgressBar::new(fraction)
                            .desired_width(ui.available_width())
                            .desired_height(5.)
                            .fill(ACTION),
                    );
                    ui.colored_label(
                        palette.soft,
                        format!("{} sur {size} Mio", mebibytes(received)),
                    );
                } else {
                    if !offer.notes.trim().is_empty() {
                        ScrollArea::vertical()
                            .id_salt(("release", &offer.version))
                            .max_height(168.)
                            .show(ui, |ui| {
                                ui.add(
                                    Label::new(release_summary(&offer.notes))
                                        .wrap()
                                        .selectable(true),
                                );
                            });
                    }
                    ui.add_space(8.);
                    ui.hyperlink_to(
                        "Voir la publication sur GitHub",
                        format!(
                            "https://github.com/devnsanchez/RustMeeter/releases/tag/v{}",
                            offer.version
                        ),
                    );
                    ui.separator();
                    if updates.installed {
                        ui.label(format!(
                            "Windows x64  ·  {size} Mio  ·  Vérification SHA-256"
                        ));
                        ui.label("Tes réglages et tes profils seront sauvegardés avant l’installation. Le son sera brièvement interrompu pendant la relance.");
                    } else {
                        ui.label("Installation Windows non reconnue. Sauvegarde tes profils et tes réglages, puis utilise l’installateur de la publication GitHub.");
                    }
                }
            } else if updates.busy() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Recherche d’une version stable sur GitHub…");
                });
            } else if updates.error.is_none()
                && updates.report.is_none()
                && updates.latest.is_some()
            {
                ui.colored_label(ACTION, "RustMeeter est à jour.");
            }
            ui.add_space(14.);
            ui.horizontal(|ui| {
                if updates.received.is_some() {
                    close = ui.button("Annuler l’installation").clicked();
                } else if updates.offer.is_some() {
                    if updates.installed {
                        download = action(ui, "Installer et relancer");
                    }
                    close = ui.button("Plus tard").clicked();
                    if updates.error.is_some() {
                        retry = ui.button("Revérifier").clicked();
                    }
                } else {
                    if updates.error.is_some() {
                        retry = action(ui, "Réessayer");
                    }
                    close = ui.button("Fermer").clicked();
                    ui.hyperlink_to("Versions sur GitHub", RELEASES);
                }
            });
        });
        if close || outside {
            self.updates.dismiss();
        } else if retry {
            self.updates.check(ctx, false);
        } else if download {
            self.updates.download(ctx);
        }
    }
}

fn mebibytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_048_576.).replace('.', ",")
}

fn download_progress(received: u64, total: u64) -> (f32, String) {
    // GitHub only accepts a positive size. Never round up to 100% before EOF.
    if total == 0 {
        return (0., "Téléchargement en cours…".into());
    }
    if received >= total {
        return (1., "Vérification de l’installateur…".into());
    }
    let percent = u128::from(received) * 100 / u128::from(total);
    (
        received as f32 / total as f32,
        format!("Téléchargement · {percent} %"),
    )
}

// Keep the changelog readable without rendering arbitrary remote Markdown or
// making any URL supplied by a release clickable inside the app.
fn release_summary(notes: &str) -> String {
    notes
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("]("))
        .map(|s| {
            s.trim_start_matches('#')
                .trim()
                .replace("**", "")
                .replace('`', "")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_distinguishes_download_from_verification() {
        assert_eq!(download_progress(0, 0).0, 0.);
        assert_eq!(download_progress(0, 10).0, 0.);
        assert_eq!(download_progress(5, 10).0, 0.5);
        assert!(download_progress(9999, 10000).1.contains("99 %"));
        assert!(download_progress(10, 10).1.contains("Vérification"));
        assert_eq!(download_progress(11, 10).0, 1.);
        assert_eq!(mebibytes(1_572_864), "1,5");
    }

    #[test]
    fn notes_are_plain_text_and_do_not_create_download_links() {
        assert_eq!(
            release_summary("## Correctifs\n- **MIDI** et `B1`\n[fichier](https://example.com)"),
            "Correctifs\n- MIDI et B1"
        );
    }
}
