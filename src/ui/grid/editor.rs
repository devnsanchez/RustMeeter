use super::*;

pub(in crate::ui) struct Editor {
    draft: MixerGrid,
    selected: Option<usize>,
    error: Option<String>,
}

struct Drag(usize);

#[derive(Debug, PartialEq)]
enum Action {
    Editing,
    Cancel,
    Apply,
}

pub(super) fn open_button(ui: &mut Ui, r: Rect) -> bool {
    let palette = settings::colors(ui);
    let response = ui
        .interact(r, ui.id().with("edit_grid"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    fill(
        ui,
        r,
        6,
        if response.hovered() {
            palette.line
        } else {
            palette.panel
        },
    );
    for i in 0..4 {
        let x = r.left() + 13. + (i % 2) as f32 * 7.;
        let y = r.center().y - 6. + (i / 2) as f32 * 7.;
        fill(ui, box_at(x, y, 5., 5.), 1, palette.primary);
    }
    left(ui, r.left() + 34., r.center().y, "Disposition", 14., TEXT);
    response.clicked()
}

impl Console {
    pub(in crate::ui) fn grid_dialog(&mut self, ctx: &Context) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let frame = Frame::popup(&ctx.style())
            .fill(self.settings.prefs.colors().bg)
            .inner_margin(18)
            .corner_radius(14);
        let size = (ctx.screen_rect().size() - vec2(78., 130.)).min(vec2(1400., 660.));
        let response = Modal::new(Id::new("grid_editor"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(185))
            .show(ctx, |ui| {
                let (_, r) = ui.allocate_space(size);
                editor.show(ui, r, &self.mix)
            });
        if response.should_close() || response.inner == Action::Cancel {
            self.editor = None;
        } else if response.inner == Action::Apply {
            match editor.draft.save(&data_path(FILE)) {
                Ok(()) => {
                    self.grid = editor.draft.clone();
                    self.editor = None;
                    self.message = "Disposition enregistrée".into();
                }
                Err(e) => editor.error = Some(format!("Enregistrement impossible · {e}")),
            }
        }
    }
}

impl Editor {
    pub(in crate::ui) fn new(grid: &MixerGrid) -> Self {
        Self {
            draft: grid.clone(),
            selected: None,
            error: None,
        }
    }

    fn dimensions(&mut self, ui: &mut Ui, r: Rect) {
        let palette = settings::colors(ui);
        let y = r.center().y;
        left(ui, r.left(), y, "Disposition de la console", 22., TEXT);
        let x = r.right() - 398.;
        right(ui, x - 12., y, "Colonnes", 14., palette.soft);
        for n in MIN_COLUMNS..=MAX_COLUMNS {
            let rect = box_at(x + 38. * (n - MIN_COLUMNS) as f32, y - 15., 33., 30.);
            if button(
                ui,
                ("cols", n),
                rect,
                &n.to_string(),
                palette.primary,
                self.draft.columns == n,
            ) && n != self.draft.columns
            {
                self.draft.resize(n, MixerGrid::min_rows(n));
                self.selected = None;
            }
        }
        right(ui, r.right() - 121., y, "Rangées", 14., palette.soft);
        let columns = self.draft.columns;
        for n in 2..=MAX_ROWS {
            let rect = box_at(
                r.right() - 33. - 38. * (MAX_ROWS - n) as f32,
                y - 15.,
                33.,
                30.,
            );
            if n < MixerGrid::min_rows(columns) {
                center(
                    ui,
                    rect,
                    &n.to_string(),
                    13.,
                    palette.soft.gamma_multiply(0.45),
                );
            } else if button(
                ui,
                ("rows", n),
                rect,
                &n.to_string(),
                palette.primary,
                self.draft.rows() == n,
            ) {
                self.draft.resize(columns, n);
                self.selected = None;
            }
        }
    }

    fn show(&mut self, ui: &mut Ui, r: Rect, mix: &Profile) -> Action {
        let palette = settings::colors(ui);
        self.dimensions(ui, r.with_max_y(r.top() + 36.));
        let hint = if self.selected.is_some() {
            "Clique sur la destination. Pour désélectionner la piste, clique de nouveau dessus."
        } else {
            "Glisse une piste ou clique sur deux cases. Si la destination est occupée, les pistes échangent leur place."
        };
        left(
            ui,
            r.left(),
            r.top() + 57.,
            hint,
            14.,
            if self.selected.is_some() {
                palette.primary
            } else {
                palette.soft
            },
        );
        self.cells(
            ui,
            r.with_min_y(r.top() + 82.).with_max_y(r.bottom() - 54.),
            mix,
        );

        let y = r.bottom() - 36.;
        if button(
            ui,
            "reset_grid",
            box_at(r.left(), y, 160., 36.),
            "Grille d’origine",
            TEXT,
            false,
        ) {
            *self = Self::new(&MixerGrid::default());
        }
        let status = box_at(r.left() + 170., y, r.width() - 426., 36.);
        if let Some(error) = &self.error {
            clipped(ui, status, error, 13., RED);
            ui.interact(status, ui.id().with("grid_error"), Sense::hover())
                .on_hover_text(error);
        } else {
            clipped(
                ui,
                status,
                "La disposition est enregistrée séparément du mix.",
                13.,
                palette.soft,
            );
        }
        if button(
            ui,
            "cancel_grid",
            box_at(r.right() - 236., y, 106., 36.),
            "Annuler",
            TEXT,
            false,
        ) {
            return Action::Cancel;
        }
        if button(
            ui,
            "apply_grid",
            box_at(r.right() - 120., y, 120., 36.),
            "Appliquer",
            palette.primary,
            true,
        ) {
            return Action::Apply;
        }
        Action::Editing
    }

    fn cells(&mut self, ui: &mut Ui, r: Rect, mix: &Profile) {
        let palette = settings::colors(ui);
        let step = (r.height() + GAP) / self.draft.rows() as f32;
        let mut swap = None;
        for (index, &cell) in self.draft.cells.iter().enumerate() {
            let row = index / self.draft.columns;
            let band = box_at(r.left(), r.top() + step * row as f32, r.width(), step - GAP);
            let rect = cell_rect(band, index % self.draft.columns, self.draft.columns);
            let sense = if cell.is_some() {
                Sense::click_and_drag()
            } else {
                Sense::click()
            };
            let hit = ui.interact(rect, ui.id().with(("slot", index)), sense);
            if hit.drag_started_by(PointerButton::Primary) {
                self.selected = None;
                hit.dnd_set_drag_payload(Drag(index));
            }
            let drag = DragAndDrop::payload::<Drag>(ui.ctx());
            let source = drag.as_ref().map(|d| d.0).or(self.selected);
            let selected = source == Some(index);
            let target = hit.contains_pointer() && source.is_some() && !selected;
            if hit.hovered() && (cell.is_some() || target) {
                ui.ctx().set_cursor_icon(if source.is_some() {
                    CursorIcon::PointingHand
                } else {
                    CursorIcon::Grab
                });
            }
            let hover = hit.hovered() && cell.is_some();
            if let Some(strip) = cell {
                tile(ui, rect, strip, mix, hover || target);
            } else {
                ui.painter().rect_stroke(
                    rect,
                    9,
                    Stroke::new(1_f32, palette.line),
                    StrokeKind::Inside,
                );
                center(ui, rect, "Libre", 14., palette.soft);
            }
            if selected || target || (hit.has_focus() && !ui.input(|s| s.pointer.has_pointer())) {
                let stroke = Stroke::new(2_f32, if target { AMBER } else { palette.primary });
                ui.painter()
                    .rect_stroke(rect, 9, stroke, StrokeKind::Inside);
            }
            if let Some(from) = hit.dnd_release_payload::<Drag>() {
                swap = Some((from.0, index));
            } else if hit.clicked() {
                if let Some(from) = self.selected.take() {
                    swap = Some((from, index));
                } else if cell.is_some() {
                    self.selected = Some(index);
                }
            }
        }
        if let Some((from, to)) = swap
            && from < self.draft.cells.len()
        {
            self.draft.cells.swap(from, to);
            self.selected = None;
        } else if let Some(drag) = DragAndDrop::payload::<Drag>(ui.ctx())
            && let Some(&Some(strip)) = self.draft.cells.get(drag.0)
            && let Some(pos) = ui.ctx().pointer_hover_pos()
        {
            let label = match strip {
                Strip::Input(i) => &mix.labels[i],
                Strip::Output(i) => BUS[i],
            };
            let tag = box_at(pos.x - 70., pos.y - 42., 140., 32.);
            fill(ui, tag, 6, palette.primary);
            clipped(ui, tag, label, 15., palette.bg);
        }
    }
}

fn tile(ui: &Ui, r: Rect, strip: Strip, mix: &Profile, hover: bool) {
    let palette = settings::colors(ui);
    let (kind, title, source, color) = match strip {
        Strip::Input(i) => (
            format!("Entrée {:02}", i + 1),
            mix.labels[i].as_str(),
            mix.inputs[i]
                .as_ref()
                .map(|_| device(&mix.inputs[i], false)),
            palette.primary,
        ),
        Strip::Output(i) => (
            "Sortie".into(),
            BUS[i],
            mix.outputs[i]
                .as_ref()
                .map(|_| device(&mix.outputs[i], true)),
            palette.secondary,
        ),
    };
    fill(ui, r, 9, if hover { palette.line } else { palette.panel });
    let y = r.top() + 17.;
    left(ui, r.left() + 11., y, &kind, 13., color);
    for dx in [0., 5.] {
        for dy in [-5., 0., 5.] {
            ui.painter()
                .circle_filled(pos2(r.right() - 16. + dx, y + dy), 1.4, palette.soft);
        }
    }
    let middle = r.center().y + 10.;
    let compact = r.width() < 140. || r.height() < 110.;
    clipped(
        ui,
        box_at(r.left() + 5., middle - 20., r.width() - 10., 24.),
        title,
        if compact { 16. } else { 20. },
        TEXT,
    );
    clipped(
        ui,
        box_at(r.left() + 2., middle + 6., r.width() - 4., 18.),
        source.as_deref().unwrap_or("Non affectée"),
        if compact { 11. } else { 13. },
        palette.soft,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_with_clicks_drag_drop_and_reset() {
        let ctx = Context::default();
        let mix = Profile::default();
        let mut editor = Editor::new(&MixerGrid::default());
        let frame = |editor: &mut Editor, events| {
            let mut action = Action::Editing;
            let r = box_at(0., 0., 912., 525.);
            let input = RawInput {
                screen_rect: Some(r),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    action = editor.show(ui, r, &mix);
                });
            });
            action
        };
        let gesture = |editor: &mut Editor, from, to| {
            let press = |pos, pressed| Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            };
            frame(editor, vec![Event::PointerMoved(from), press(from, true)]);
            frame(editor, vec![Event::PointerMoved(to)]);
            frame(editor, vec![press(to, false)])
        };
        let click = |editor: &mut Editor, p| gesture(editor, p, p);
        frame(&mut editor, vec![]);
        let first = pos2(53., 125.);
        let last = pos2(860., 400.);
        gesture(&mut editor, last, first);
        assert_eq!(editor.draft.cells[0], Some(Strip::Output(7)));
        assert_eq!(editor.draft.cells[15], Some(Strip::Input(0)));
        click(&mut editor, pos2(605., 18.)); // six columns
        assert_eq!((editor.draft.columns, editor.draft.rows()), (6, 3));
        click(&mut editor, first);
        click(&mut editor, last);
        assert_eq!(editor.draft.cells[0], None);
        assert_eq!(editor.draft.cells[17], Some(Strip::Output(7)));
        let before = editor.draft.clone();
        gesture(&mut editor, last, pos2(200., 55.)); // outside the grid
        assert_eq!(editor.draft, before);
        gesture(&mut editor, last, first);
        assert_eq!(editor.draft.cells[17], None);
        assert!(editor.draft.valid());
        assert_eq!(click(&mut editor, pos2(850., 500.)), Action::Apply);
        click(&mut editor, pos2(80., 500.));
        assert_eq!(editor.draft, MixerGrid::default());
        assert_eq!(click(&mut editor, pos2(730., 500.)), Action::Cancel);
    }
}
