//! Named copies can be edited while playing. Only a confirmed load stops the mix.
use super::*;
use crate::profile::library::{self, Edit, Library};

pub(super) fn open_button(ui: &mut Ui, r: Rect, name: &str) -> bool {
    let (response, color) = button_face(ui, "profile", r, "Profils", TEXT, false);
    ui.painter().text(
        r.center() - vec2(0., 8.),
        Align2::CENTER_CENTER,
        "Profils  ›",
        semibold(ui, 13.),
        color,
    );
    clipped(
        ui,
        r.with_min_y(r.center().y - 1.),
        name,
        12.,
        settings::colors(ui).soft,
    );
    response
        .on_hover_text(format!(
            "Mix actuel · {name}\nCréer ou charger un profil (Ctrl+Maj+S)"
        ))
        .clicked()
}

enum Operation {
    Load(String),
    Replace(String),
    Delete(String),
}

#[derive(Default)]
enum Action {
    #[default]
    None,
    Create,
    Confirm,
    Close,
}

pub(super) struct Dialog {
    library: Result<Library, String>,
    pub(super) session_available: bool,
    patou: bool,
    name: String,
    pending: Option<Operation>,
    notice: Option<Result<String, String>>,
}

impl Dialog {
    pub(super) fn open() -> Self {
        Self {
            library: Library::read(&library::path()),
            session_available: data_path("Session.json").is_file(),
            patou: data_path("Patou.json").is_file(),
            name: String::new(),
            pending: None,
            notice: None,
        }
    }

    fn show(&mut self, ui: &mut Ui, mix: &Profile, dirty: bool) -> Action {
        let c = settings::colors(ui);
        if let Some(op) = &self.pending {
            let (verb, name, detail) = match op {
                Operation::Load(name) => (
                    "Charger",
                    name,
                    "Le mix et le MIDI s’arrêteront. Vérifie les pistes avant de les relancer.",
                ),
                Operation::Replace(name) => (
                    "Remplacer",
                    name,
                    "Le mix actuel remplacera la copie enregistrée. Le son et le MIDI ne seront pas interrompus.",
                ),
                Operation::Delete(name) => (
                    "Supprimer",
                    name,
                    "Seule cette copie sera supprimée. Le mix actuel et la session seront conservés.",
                ),
            };
            ui.heading(format!("{verb} « {name} » ?"));
            ui.label(detail);
            if matches!(op, Operation::Load(_)) {
                if dirty {
                    ui.colored_label(AMBER, "Les changements en attente seront perdus. Annule pour les enregistrer d’abord.");
                }
                ui.colored_label(
                    c.soft,
                    "La session sera mise à jour au prochain réglage ou avec Enregistrer.",
                );
            }
            return ui
                .horizontal(|ui| {
                    if ui.button("Annuler").clicked() {
                        self.pending = None;
                    }
                    if dialog::action(ui, verb) {
                        return Action::Confirm;
                    }
                    Action::None
                })
                .inner;
        }

        let mut action = Action::None;
        ui.heading("Profils de mixage");
        ui.add(Label::new(format!("Mix actuel · {}", mix.name)).truncate())
            .on_hover_text(&mix.name);
        match &self.library {
            Ok(library) => {
                ui.colored_label(c.soft, "Garde une copie du mix sans couper le son. La sauvegarde automatique de la session ne modifie jamais tes profils.");
                ui.horizontal(|ui| {
                    let field = ui.add_sized(
                        [324., 34.],
                        TextEdit::singleline(&mut self.name)
                            .char_limit(library::NAME_LIMIT)
                            .hint_text("Nom du profil, par exemple Jeu ou Appel")
                            .vertical_align(Align::Center),
                    );
                    if field.changed() {
                        self.notice = None;
                    }
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let create = ui.add_enabled(
                        library.new_name(&self.name).is_ok(),
                        Button::new(RichText::new("Créer le profil").strong().color(ON_ACTION))
                            .fill(ACTION)
                            .min_size(vec2(174., 34.)),
                    );
                    if create.clicked() || (enter && create.enabled()) {
                        action = Action::Create;
                    }
                });
                if !self.name.is_empty()
                    && let Err(e) = library.new_name(&self.name)
                {
                    ui.colored_label(AMBER, e);
                }
                ui.separator();
                let count = library.names().len();
                ui.strong(format!("Mes profils  ·  {count}"));
                if count == 0 {
                    ui.colored_label(c.soft, "Ton premier profil apparaîtra ici.");
                } else {
                    ScrollArea::vertical()
                        .max_height(172.)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for name in library.names() {
                                ui.push_id(name, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().button_padding.x = 9.;
                                        ui.add_sized(
                                            [ui.available_width() - 284., 32.],
                                            Label::new(name).truncate().halign(Align::LEFT),
                                        )
                                        .on_hover_text(name);
                                        if ui.button("Charger").clicked() {
                                            self.pending = Some(Operation::Load(name.into()));
                                        }
                                        if ui
                                            .button("Remplacer")
                                            .on_hover_text(
                                                "Mettre à jour ce profil avec le mix actuel",
                                            )
                                            .clicked()
                                        {
                                            self.pending = Some(Operation::Replace(name.into()));
                                        }
                                        if ui
                                            .button(RichText::new("Supprimer").color(RED))
                                            .clicked()
                                        {
                                            self.pending = Some(Operation::Delete(name.into()));
                                        }
                                    });
                                });
                            }
                        });
                }
            }
            Err(error) => {
                ui.colored_label(AMBER, error);
                ui.label(
                    "Tes profils restent intacts. Vérifie Profils.json puis rouvre cette fenêtre.",
                );
            }
        }
        if let Some(result) = &self.notice {
            match result {
                Ok(message) => ui.colored_label(c.primary, message),
                Err(error) => ui.colored_label(AMBER, error),
            };
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.session_available, Button::new("Dernière session"))
                .on_disabled_hover_text("Aucune session enregistrée.")
                .clicked()
            {
                self.pending = Some(Operation::Load("Session".into()));
            }
            if ui
                .add_enabled(self.patou, Button::new("Profil Patou"))
                .on_disabled_hover_text("Patou.json est introuvable.")
                .clicked()
            {
                self.pending = Some(Operation::Load("Patou".into()));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Fermer").clicked() {
                    action = Action::Close;
                }
            });
        });
        action
    }

    fn edit(&mut self, edit: Edit<'_>, message: String) {
        if let Ok(library) = &mut self.library {
            let creating = matches!(edit, Edit::Create(..));
            let result = library.apply(&library::path(), edit);
            if creating && result.is_ok() {
                self.name.clear();
            }
            self.notice = Some(result.map(|()| message));
        }
    }
}

impl Console {
    pub(super) fn profiles_dialog(&mut self, ctx: &Context) {
        let Some(mut profiles) = self.profiles.take() else {
            return;
        };
        let mut action = Action::None;
        let close = dialog::modal(ctx, "profiles", |ui| {
            action = profiles.show(ui, &self.mix, self.session.dirty(&self.mix));
        });
        if close || matches!(action, Action::Close) {
            return;
        }
        match action {
            Action::Create => {
                let name = profiles.name.trim().to_owned();
                profiles.edit(
                    Edit::Create(&name, &self.mix),
                    format!("Profil « {name} » enregistré."),
                );
            }
            Action::Confirm => match profiles.pending.take() {
                Some(Operation::Load(name)) => match self.reload_mix(&name) {
                    Ok(()) => return,
                    Err(e) => profiles.notice = Some(Err(format!("Chargement impossible · {e}"))),
                },
                Some(Operation::Replace(name)) => {
                    profiles.edit(
                        Edit::Replace(&name, &self.mix),
                        format!("Profil « {name} » mis à jour."),
                    );
                }
                Some(Operation::Delete(name)) => {
                    profiles.edit(Edit::Delete(&name), format!("Profil « {name} » supprimé."));
                }
                None => {}
            },
            _ => {}
        }
        self.profiles = Some(profiles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_controls_fit_the_minimum_window_with_long_names_and_a_full_list() {
        let ctx = Context::default();
        settings::install(&ctx, settings::Preferences::default());
        let screen = box_at(0., 0., 990., 655.);
        let mix = Profile {
            name: "W".repeat(library::NAME_LIMIT),
            ..Profile::default()
        };
        let rows: Vec<_> = (0..20)
            .map(|i| Profile {
                name: format!("{i:02}{}", "W".repeat(library::NAME_LIMIT - 2)),
                ..mix.clone()
            })
            .collect();
        let mut dialog = Dialog {
            library: serde_json::from_value(serde_json::json!({"profiles":rows}))
                .map_err(|e| e.to_string()),
            session_available: true,
            patou: true,
            name: "Session".into(),
            pending: None,
            notice: Some(Ok(format!("Profil « {} » enregistré.", mix.name))),
        };
        for op in [
            None,
            Some(Operation::Load(mix.name.clone())),
            Some(Operation::Delete(mix.name.clone())),
            Some(Operation::Replace(mix.name.clone())),
        ] {
            dialog.pending = op;
            let mut labels = Vec::new();
            for _ in 0..3 {
                let draw = ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        dialog::modal(ctx, "profiles", |ui| {
                            assert!(matches!(dialog.show(ui, &mix, true), Action::None));
                            let size = ui.min_size();
                            assert!(size.x <= 507. && size.y < screen.height() - 50., "{size:?}");
                        });
                    },
                );
                labels.clear();
                for item in draw.shapes {
                    if let Shape::Text(text) = item.shape
                        && !text.galley.elided
                    {
                        labels.push(text.galley.text().to_owned());
                    }
                }
            }
            if dialog.pending.is_none() {
                for label in [
                    "Créer le profil",
                    "Charger",
                    "Remplacer",
                    "Supprimer",
                    "Dernière session",
                    "Profil Patou",
                    "Fermer",
                ] {
                    assert!(labels.iter().any(|s| s == label), "{label} · {labels:?}");
                }
            } else {
                assert!(labels.iter().any(|s| s == "Annuler"));
            }
        }
    }
}
