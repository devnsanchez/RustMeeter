use super::*;

pub(super) fn modal(ctx: &Context, key: &str, body: impl FnOnce(&mut Ui)) -> bool {
    let frame = Frame::popup(&ctx.style())
        .fill(ctx.style().visuals.window_fill)
        .inner_margin(22)
        .corner_radius(12);
    Modal::new(Id::new(key))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(506.);
            body(ui);
        })
        .should_close()
}
pub(super) fn action(ui: &mut Ui, name: &str) -> bool {
    let palette = settings::colors(ui);
    ui.add(Button::new(RichText::new(name).color(palette.bg).strong()).fill(palette.primary))
        .clicked()
}

impl Console {
    pub(super) fn dialogs(&mut self, ctx: &Context) {
        let palette = self.settings.prefs.colors();
        if self.confirm_close {
            let close = modal(ctx, "quit", |ui| {
                ui.heading("Fermer RustMeeter ?");
                if let Some(error) = &self.settings.tray_error {
                    ui.colored_label(AMBER, error);
                }
                ui.label("La fermeture arrête le mix et le MIDI. Les périphériques RustMeeter seront retirés.");
                let unsaved = self.session.dirty(&self.mix) && self.session.error.is_some();
                if unsaved {
                    ui.colored_label(AMBER, self.session.error.as_deref().unwrap_or_default());
                    ui.label("Choisis Rester pour réessayer l’enregistrement.");
                } else if self.session.dirty(&self.mix) {
                    ui.label("Tes derniers réglages seront enregistrés avant la fermeture.");
                }
                ui.horizontal(|ui| {
                    if action(ui, "Rester") {
                        self.confirm_close = false;
                    }
                    if unsaved {
                        if ui.button("Quitter sans enregistrer").clicked() {
                            self.exit_now(ctx);
                        }
                    } else if ui.button("Fermer RustMeeter").clicked() {
                        self.save_and_exit(ctx);
                    }
                });
            });
            if close {
                self.confirm_close = false;
            }
            return;
        }
        if self.settings.confirm_reset {
            let close = modal(ctx, "reset-preferences", |ui| {
                ui.heading("Rétablir les paramètres d’origine ?");
                ui.label("Les préférences de RustMeeter reprendront leurs valeurs par défaut. Ton mix, tes commandes MIDI, ta grille et le démarrage avec Windows seront conservés.");
                ui.horizontal(|ui| {
                    if action(ui, "Annuler") {
                        self.settings.confirm_reset = false;
                    }
                    if ui.button("Réinitialiser les paramètres").clicked() {
                        self.settings.prefs = Default::default();
                        self.settings.confirm_reset = false;
                    }
                });
            });
            if close {
                self.settings.confirm_reset = false;
            }
            return;
        }
        if self.updates.dialog && !self.other_dialog_open() {
            self.update_dialog(ctx);
            return;
        }
        self.grid_dialog(ctx);
        if let Some((input, i)) = self.selected {
            let close = modal(ctx, "channel", |ui| {
                ui.horizontal(|ui| {
                    if input {
                        ui.heading(format!("Entrée {:02}", i + 1));
                        if let Some(cc) = korg_fader(&self.mix, i) {
                            ui.colored_label(
                                palette.soft,
                                format!("nanoKONTROL2  ·  Tranche {}  ·  Volume CC{cc}", cc + 1),
                            );
                        }
                    } else {
                        ui.heading(format!("Sortie {}", BUS[i]));
                    }
                });
                ui.add_space(6.);
                if input {
                    ui.horizontal(|ui| {
                        ui.label("Nom");
                        ui.add(
                            TextEdit::singleline(&mut self.mix.labels[i])
                                .char_limit(20)
                                .desired_width(420.),
                        );
                    });
                }
                let (d, all) = if input {
                    (&mut self.mix.inputs[i], &self.devices.inputs)
                } else {
                    (&mut self.mix.outputs[i], &self.devices.outputs)
                };
                ui.label("Périphérique Windows");
                ui.add_enabled_ui(self.engine.is_none(), |ui| {
                    ComboBox::from_id_salt(("choice", input, i))
                        .width(502.)
                        .height(260.)
                        .selected_text(d.as_deref().unwrap_or("Aucun"))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(d, None, "Aucun");
                            for name in all {
                                let id = endpoints::identify(name);
                                if (id == Some(endpoints::SEND) && (input || i != 5))
                                    || (input && id == Some(endpoints::MIC))
                                {
                                    continue;
                                }
                                ui.selectable_value(d, Some(name.clone()), name);
                            }
                        });
                });
                if self.engine.is_some() {
                    ui.colored_label(
                        palette.soft,
                        "Le périphérique de la piste reste fixe pendant le mix.",
                    );
                }
                if input {
                    if let Some(name) = d
                        .as_deref()
                        .and_then(endpoints::identify)
                        .filter(|name| endpoints::SOURCES.contains(name))
                    {
                        if ui
                            .button(format!("Affecter des applications à {name}"))
                            .clicked()
                        {
                            self.selected = None;
                            self.page = Page::Applications;
                            self.applications.open(Some(name));
                        }
                    } else {
                        ui.colored_label(palette.soft,"« Écoute PC » recopie le son d’une sortie vers cette piste. Choisis une autre sortie pour écouter le mix.");
                    }
                    ui.separator();
                    let c = &mut self.mix.channels[i];
                    ui.checkbox(&mut c.mono, "Réduire en mono");
                    ui.spacing_mut().slider_width = 245.;
                    ui.add(
                        Slider::new(&mut c.pan, -1.0..=1.0)
                            .fixed_decimals(2)
                            .text("Balance"),
                    );
                    ui.add(
                        Slider::new(&mut c.gate, -80.0..=-10.0)
                            .suffix(" dB")
                            .text("Gate · −80 = arrêt"),
                    );
                    ui.add(
                        Slider::new(&mut c.comp, 0.0..=1.0)
                            .fixed_decimals(2)
                            .text("Compression"),
                    );
                } else if i == 5 {
                    ui.colored_label(palette.soft,"Choisis RustMeeter Send B1 ici et RustMeeter Micro B1 comme microphone dans l’application destinataire.");
                }
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    if action(ui, "Terminé") {
                        self.selected = None
                    }
                    if input && ui.button("Réinitialiser les effets").clicked() {
                        let c = &mut self.mix.channels[i];
                        c.pan = 0.;
                        c.gate = -80.;
                        c.comp = 0.;
                        c.mono = false;
                    }
                });
            });
            if close {
                self.selected = None
            }
        }
        if self.confirm_start {
            let close = modal(ctx, "start", |ui| {
                ui.heading("Démarrer le mixage audio");
                let physical = !self.devices.inventory.complete();
                if physical {
                    ui.colored_label(
                        AMBER,
                        format!(
                            "Pilote incomplet · {}/{} périphériques détectés",
                            self.devices.inventory.detected(),
                            endpoints::NAMES.len()
                        ),
                    );
                    ui.label("Le mix physique ignore les entrées et sorties du pilote RustMeeter pour cette session audio. Les sources PC du pilote et le micro virtuel B1 resteront inactifs. Tes affectations seront conservées.");
                }
                ui.label("Les entrées sélectionnées seront ouvertes, y compris les micros coupés. Commence à faible volume et évite de renvoyer un micro vers des enceintes proches.");
                let plan = self.devices.plan(&self.mix.inputs, &self.mix.outputs);
                match &plan {
                    Err(e) => {
                        ui.colored_label(AMBER, e);
                    }
                    Ok(p) if !p.has_path(&self.mix.channels, &self.mix.buses) => {
                        ui.colored_label(AMBER, "Aucun trajet audible avec ces réglages. Vérifie les boutons Mute et les envois vers une sortie active dans Routage.");
                    }
                    _ => {}
                }
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    let label = if physical {
                        "Démarrer le mix physique seul"
                    } else {
                        "Démarrer"
                    };
                    if let Ok(p) = &plan
                        && action(ui, label)
                    {
                        self.confirm_start = false;
                        self.start(p)
                    }
                    if ui.button("Annuler").clicked() {
                        self.confirm_start = false
                    }
                });
            });
            if close {
                self.confirm_start = false
            }
        }
        if self.confirm_restore {
            let close = modal(ctx, "restore", |ui| {
                ui.heading("Profil de mixage");
                ui.label("Tes modifications sont enregistrées automatiquement dans Session.json. Le bouton Enregistrer force la sauvegarde immédiate. Le profil Patou reste intact.");
                ui.colored_label(palette.soft,"Les changements non enregistrés seront perdus si tu charges un autre profil. L’audio et le MIDI seront arrêtés.");
                ui.add_space(5.);
                for (file, title) in [
                    ("Patou.json", "Recharger le profil Patou"),
                    ("Session.json", "Recharger la dernière session"),
                ] {
                    if data_path(file).exists() && ui.button(title).clicked() {
                        if let Err(e) = self.reload_mix(file) {
                            self.message = e;
                        }
                        self.confirm_restore = false;
                    }
                }
                if ui.button("Fermer").clicked() {
                    self.confirm_restore = false
                }
            });
            if close {
                self.confirm_restore = false
            }
        }
    }
}

impl eframe::App for Console {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // A normal quit already flushed or explicitly discarded pending edits.
        if !self.closing {
            if let Some(link) = &mut self.link {
                link.pull(&mut self.mix);
            }
            let _ = self.session.flush(&self.mix);
        }
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        let before = self.settings.prefs;
        // Capture the last controller movement even when the next event is Quit.
        if !self.closing
            && let Some(link) = &mut self.link
        {
            link.pull(&mut self.mix);
        }
        self.window_events(ctx);
        if self.closing {
            return;
        }
        let overlay_enabled = self.mix.show_midi_volume;
        let routes_enabled = self.mix.show_midi_routes;
        let linked = self.link.is_some();
        self.start_pending(ctx);
        self.poll_startup(ctx);
        self.applications.update(ctx);
        if let Some(engine) = &self.engine {
            let (inputs, outputs) = engine.peaks();
            let decay = before.decay.factor(ctx.input(|i| i.stable_dt));
            for i in 0..8 {
                self.input_levels[i] = inputs[i].max(self.input_levels[i] * decay);
                self.output_levels[i] = outputs[i].max(self.output_levels[i] * decay);
            }
            let now = Instant::now();
            let stalled = self.login.send_stalled(now, engine.send_blocks());
            if let Some(error) = engine
                .error()
                .or_else(|| stalled.then(|| "RustMeeter Send B1 ne répond plus.".into()))
            {
                self.engine = None;
                if self.login.interrupted(now) {
                    self.message.clear();
                    ctx.request_repaint_after(Duration::from_secs(1));
                } else {
                    self.message = error;
                }
            }
        } else {
            self.input_levels = [0.; 8];
            self.output_levels = [0.; 8];
        }
        let hidden = self.desktop.hidden();
        if !hidden {
            self.invalidate_startup_status(ctx);
            CentralPanel::default()
                .frame(Frame::NONE.fill(before.colors().bg))
                .show(ctx, |ui| {
                    let r = ui.max_rect();
                    self.header(ui, box_at(r.left(), r.top(), r.width(), 67.));
                    let content = r
                        .shrink2(vec2(21., 0.))
                        .with_min_y(77.)
                        .with_max_y(r.bottom() - 58.);
                    match self.page {
                        Page::Console => self.board(ui, content),
                        Page::Applications => self.applications.show(ui, content, &self.mix),
                        Page::Matrix => self.matrix(ui, content),
                        Page::Voice => self.voice(ui, content),
                        Page::Midi => self.midi(ui, content),
                        Page::Driver => self.driver(ui, content),
                        Page::Settings => self.settings(ui, content),
                    }
                    self.footer(ui, box_at(0., r.bottom() - 45., r.width(), 45.));
                });
            self.dialogs(ctx);
            self.apply_preferences(ctx, frame, before);
        }
        // Process any cancellation in this frame before accepting a ready installer.
        if !self.closing {
            self.poll_updates(ctx);
        }
        // The same mixer publishes GUI, MIDI and RustPilot edits, also in the tray.
        if !self.closing {
            self.pilot
                .clone()
                .poll(|action, args| self.pilot_command(ctx, frame, action, args));
        }
        if let Some(link) = &mut self.link {
            link.commit(&self.mix, self.engine.as_ref().map(|e| e.controls.clone()));
        } else if let Some(engine) = &self.engine {
            engine.update(&self.mix.channels, &self.mix.buses, self.mix.voice)
        }
        if !self.closing {
            let was_dirty = self.session.dirty(&self.mix);
            if let Some(delay) = self.session.tick(&self.mix, Instant::now()) {
                ctx.request_repaint_after(delay);
            }
            if was_dirty && !self.session.dirty(&self.mix) {
                ctx.request_repaint();
            }
        }
        // Hide after the worker received the preference (or disconnected),
        // so an in-flight MIDI packet cannot bring the bar back.
        if ((overlay_enabled && !self.mix.show_midi_volume) || (linked && self.link.is_none()))
            && let Ok(overlay) = &self.overlay
        {
            overlay.hide();
        }
        if ((routes_enabled && !self.mix.show_midi_routes) || (linked && self.link.is_none()))
            && let Ok(overlay) = &self.overlay
        {
            overlay.hide_routes();
        }
        if hidden {
            ctx.request_repaint_after(Duration::from_millis(400));
        } else if self.engine.is_some() || self.link.is_some() {
            ctx.request_repaint_after(Duration::from_millis(if self.link.is_some() {
                16
            } else {
                22
            }));
        }
    }
}
