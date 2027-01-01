//! The actual mixer controls supply the hit rectangles, even after reordering
//! or scrolling. Only the draft is edited until the user applies it.
use super::*;
use midi::{
    Action, Binding,
    learn::{Control, Stroke as Assignment},
};

#[cfg(test)]
mod tests;

pub(super) struct Editor {
    pub(super) draft: Vec<Binding>,
    hover: Option<Action>,
    conflict: Option<Assignment>,
    message: String,
    temporary_link: bool,
}

pub(super) fn surface(parent: &mut Ui, r: Rect, key: impl std::hash::Hash) -> Ui {
    parent.new_child(UiBuilder::new().id_salt(key).max_rect(r).disabled())
}

impl Editor {
    fn new(mix: &Profile, temporary_link: bool) -> Self {
        Self {
            draft: mix.bindings.clone(),
            hover: None,
            conflict: None,
            message: String::new(),
            temporary_link,
        }
    }

    fn binding(&self, action: Action) -> Option<&Binding> {
        self.draft.iter().find(|b| b.action() == Some(action))
    }

    fn owner(&self, key: Control) -> Option<Action> {
        self.draft.iter().find(|b| b.control() == key)?.action()
    }

    fn ambiguous(&self, action: Action) -> bool {
        let Some(binding) = self.binding(action) else {
            return false;
        };
        self.draft
            .iter()
            .filter(|b| b.control() == binding.control() || b.action() == Some(action))
            .nth(1)
            .is_some()
    }

    fn remove(&mut self, action: Action, mix: &Profile) {
        if self.ambiguous(action) {
            self.message = "Plusieurs raccourcis pour cette commande. Profil conservé.".into();
        } else if let Some(i) = self.draft.iter().position(|b| b.action() == Some(action)) {
            let removed = self.draft.remove(i);
            self.message = format!("{} · {} retiré", action.description(mix), removed.control());
        }
    }

    fn propose(&mut self, edit: Assignment, mix: &Profile) {
        let Assignment { target, control } = edit;
        let owner = self.owner(control);
        if self.ambiguous(target) || owner.is_some_and(|a| self.ambiguous(a)) {
            self.message = "Affectation ambiguë dans le profil. Raccourcis conservés.".into();
            return;
        }
        if owner == Some(target) {
            self.message = format!("{control} · Déjà associé à {}", target.description(mix));
        } else if owner.is_some() || self.binding(target).is_some() {
            self.conflict = Some(edit);
        } else {
            self.assign(edit, false, mix);
        }
    }

    fn assign(&mut self, edit: Assignment, swap: bool, mix: &Profile) {
        let Assignment { target, control } = edit;
        let old = self.binding(target).map(Binding::control);
        if let Some(index) = self.draft.iter().position(|b| b.control() == control) {
            if let Some(previous) = old.filter(|_| swap) {
                self.draft[index].status = previous.status;
                self.draft[index].cc = previous.cc;
            } else {
                self.draft.remove(index);
            }
        }
        if let Some(existing) = self.draft.iter_mut().find(|b| b.action() == Some(target)) {
            existing.status = control.status;
            existing.cc = control.cc;
        } else {
            self.draft.push(Binding {
                id: target.id(),
                status: control.status,
                cc: control.cc,
                feedback: !target.continuous(),
                on: 127,
                off: 0,
            });
        }
        self.message = format!("{control} → {}", target.description(mix));
    }

    fn target(&mut self, ui: &Ui, action: Action) {
        let Some(response) = ui.ctx().read_response(ui.id().with(action)) else {
            return;
        };
        let r = response.rect;
        if !ui.is_rect_visible(r) {
            return;
        }
        let over = self.conflict.is_none() && ui.rect_contains_pointer(response.interact_rect);
        let bound = self.binding(action).is_some();
        let palette = settings::colors(ui);
        // Keep the original label visible, even for the narrow A/B sends.
        let paint = ui
            .ctx()
            .layer_painter(ui.layer_id())
            .with_clip_rect(ui.clip_rect());
        let color = if over {
            AMBER
        } else if bound {
            ACTION
        } else {
            palette.soft
        };
        paint.rect_stroke(
            r,
            5,
            Stroke::new(if over { 2_f32 } else { 1_f32 }, color),
            StrokeKind::Inside,
        );
        if bound {
            let dot = r.right_top() + vec2(-3., 3.);
            paint.circle_filled(dot, 3.6, palette.dark);
            paint.circle_filled(dot, 2.4, color);
        }
        if over {
            self.hover = Some(action);
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
    }

    pub(super) fn input(&mut self, ui: &Ui, i: usize) {
        for a in [Action::Gain(i), Action::Mute(i), Action::Solo(i)] {
            self.target(ui, a);
        }
        for j in 0..BUS.len() {
            self.target(ui, Action::Route(i, j));
        }
    }

    pub(super) fn output(&mut self, ui: &Ui, i: usize) {
        for a in [Action::Master(i), Action::BusMute(i), Action::BusMono(i)] {
            self.target(ui, a);
        }
    }

    fn confirm(&mut self, ctx: &Context, mix: &Profile) {
        let Some(edit) = self.conflict else { return };
        let Assignment { target, control } = edit;
        let owner = self.owner(control);
        let old = self.binding(target).map(Binding::control);
        let mut choice = None;
        let mut cancel = false;
        let outside = dialog::modal(ctx, "replace-midi", |ui| {
            ui.heading("Modifier ce raccourci MIDI ?");
            ui.add_space(10.);
            ui.colored_label(ACTION, format!("{control} → {}", target.description(mix)));
            if let Some(source) = owner {
                ui.label(format!(
                    "Ce contrôle est déjà associé à « {} ».",
                    source.description(mix)
                ));
                if source.continuous() != target.continuous() {
                    ui.colored_label(AMBER, if target.continuous() {
                        "Un bouton peut faire passer le réglage du minimum au maximum. Utilise de préférence un curseur ou un potentiomètre."
                    } else {
                        "Un curseur peut déclencher cette commande en bougeant. Utilise de préférence un bouton."
                    });
                }
            }
            if let Some(key) = old {
                ui.label(format!("« Remplacer » libère le raccourci actuel ({key})."));
            }
            ui.add_space(12.);
            ui.horizontal(|ui| {
                cancel = ui.button("Annuler").clicked();
                if let (Some(source), Some(key)) = (owner, old)
                    && source.continuous() == target.continuous()
                    && ui
                        .button("Échanger")
                        .on_hover_text(format!("{key} → {}", source.description(mix)))
                        .clicked()
                {
                    choice = Some(true);
                }
                if dialog::action(ui, "Remplacer") {
                    choice = Some(false);
                }
            });
        });
        if let Some(swap) = choice {
            self.assign(edit, swap, mix);
            self.conflict = None;
        } else if cancel || outside {
            self.conflict = None;
        }
    }

    fn footer(&self, ui: &Ui, r: Rect, mix: &Profile) {
        let palette = settings::colors(ui);
        fill(ui, r, 0, palette.panel);
        let (hint, ink) = if self.hover.is_some_and(|a| self.ambiguous(a)) {
            (
                "Plusieurs affectations pour ce raccourci. Profil conservé.".into(),
                AMBER,
            )
        } else if let Some(a) = self.hover {
            let cc = self
                .binding(a)
                .map_or_else(|| "Libre".to_owned(), |b| b.control().to_string());
            let gesture = if a.continuous() {
                "Déplace un curseur ou tourne un potentiomètre"
            } else {
                "Appuie sur un bouton MIDI"
            };
            (
                format!("{}   ·   {cc}   ·   {gesture}", a.description(mix)),
                AMBER,
            )
        } else if !self.message.is_empty() {
            (self.message.clone(), ACTION)
        } else {
            (
                "Le point bleu indique une commande déjà associée.".into(),
                TEXT,
            )
        };
        clipped(ui, r.with_max_x(r.right() - 318.), &hint, 14., ink);
        right(
            ui,
            r.right() - 22.,
            r.center().y,
            "Clic droit ou Suppr pour retirer  ·  Échap pour annuler",
            12.,
            palette.soft,
        );
    }
}

impl Console {
    pub(super) fn start_shortcuts(&mut self) {
        if self.other_dialog_open() || self.updates.dialog {
            return;
        }
        let temporary = self.link.is_none();
        if let Err(e) = self.connect_midi() {
            self.message = e;
            return;
        }
        if let Some(link) = &self.link {
            if let Err(e) = link.begin_capture() {
                self.message = e.into();
                return;
            }
            self.shortcuts = Some(Editor::new(&self.mix, temporary));
            self.message.clear();
        }
    }

    pub(super) fn finish_shortcuts(&mut self, apply: bool) {
        let Some(editor) = &mut self.shortcuts else {
            return;
        };
        let changed = apply && editor.draft != self.mix.bindings;
        if editor.temporary_link && !apply {
            self.link = None;
        } else if let Some(link) = &self.link
            && let Err(e) = link.end_capture(&mut self.mix, changed.then_some(&editor.draft))
        {
            editor.message = e.into();
            return;
        }
        self.shortcuts = None;
        self.page = Page::Console;
        self.message = if changed {
            "Raccourcis MIDI appliqués.".into()
        } else {
            "Raccourcis MIDI inchangés.".into()
        };
    }

    pub(super) fn shortcut_page(&mut self, ui: &mut Ui, content: Rect) {
        let palette = settings::colors(ui);
        let r = ui.max_rect();
        let header = r.with_max_y(r.top() + 67.);
        let cy = header.center().y;
        fill(ui, header, 0, palette.panel);
        left(ui, 22., cy - 9., "Raccourcis MIDI", 18., ACTION);
        let connected = self.link.as_ref().is_some_and(|l| l.connected);
        left(
            ui,
            22.,
            cy + 12.,
            if connected {
                "MIDI connecté"
            } else {
                "En attente du MIDI"
            },
            12.,
            if connected { palette.soft } else { AMBER },
        );
        let mut x = 200.;
        for (page, name, w) in [
            (Page::Console, "Console", 90.),
            (Page::Matrix, "Routage", 90.),
            (Page::Voice, "Voix", 66.),
        ] {
            if button(
                ui,
                ("learn", name),
                box_at(x, cy - 17., w, 34.),
                name,
                ACTION,
                self.page == page,
            ) {
                self.page = page;
            }
            x += w + 6.;
        }
        let end = r.right() - 22.;
        let cancel = button(
            ui,
            "cancel-midi",
            box_at(end - 214., cy - 18., 98., 36.),
            "Annuler",
            TEXT,
            false,
        );
        let apply = button(
            ui,
            "apply-midi",
            box_at(end - 108., cy - 18., 108., 36.),
            "Appliquer",
            ACTION,
            true,
        );
        let Some(editor) = &mut self.shortcuts else {
            return;
        };
        editor.hover = None;
        let dirty = editor.draft != self.mix.bindings;
        let count = format!(
            "{} raccourcis{}",
            editor.draft.len(),
            if dirty { " · Modifiés" } else { "" }
        );
        clipped(
            ui,
            box_at(x, cy - 16., end - 228. - x, 32.),
            &count,
            14.,
            if dirty { AMBER } else { palette.soft },
        );
        match self.page {
            Page::Voice => {
                let mut view = surface(ui, content, "learn-voice");
                self.voice(&mut view, content);
                if let Some(editor) = &mut self.shortcuts {
                    for i in 0..crate::dsp::VOICE_NAMES.len() {
                        editor.target(&view, Action::Voice(i));
                    }
                    for on in [true, false] {
                        editor.target(&view, Action::VoicePower(on));
                    }
                }
            }
            Page::Matrix => {
                let mut view = surface(ui, content, "learn-matrix");
                self.matrix(&mut view, content);
                if let Some(editor) = &mut self.shortcuts {
                    for i in 0..8 {
                        for j in 0..BUS.len() {
                            editor.target(&view, Action::Route(i, j));
                        }
                    }
                }
            }
            _ => self.board(ui, content),
        }
        let Some(editor) = &mut self.shortcuts else {
            return;
        };
        let focused = ui.input(|i| i.focused) && !self.confirm_close;
        let ready = focused && editor.conflict.is_none();
        let target = editor.hover.filter(|_| ready && connected);
        let stroke = self.link.as_ref().and_then(|l| l.capture(target));
        if ready && (cancel || apply || ui.input(|i| i.key_pressed(Key::Escape))) {
            self.finish_shortcuts(apply);
            return;
        }
        if ready
            && let Some(a) = editor.hover
            && ui.input(|i| i.key_pressed(Key::Delete) || i.pointer.secondary_clicked())
        {
            editor.remove(a, &self.mix);
        } else if ready
            && connected
            && let Some(edit) = stroke
        {
            editor.propose(edit, &self.mix);
        }
        editor.footer(ui, r.with_min_y(r.bottom() - 45.), &self.mix);
        if !self.confirm_close {
            editor.confirm(ui.ctx(), &self.mix);
        }
    }
}
