//! A cell only references a strip. Audio, MIDI and profile indices never move.
use super::*;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

mod editor;
pub(super) use editor::Editor;
#[cfg(test)]
mod tests;

const GAP: f32 = 9.;
const FILE: &str = "Disposition.json";
const MIN_COLUMNS: usize = 4;
const MAX_COLUMNS: usize = 8;
const MAX_ROWS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Strip {
    Input(usize),
    Output(usize),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct MixerGrid {
    columns: usize,
    cells: Vec<Option<Strip>>,
}

impl Default for MixerGrid {
    fn default() -> Self {
        Self {
            columns: 8,
            cells: (0..8)
                .map(Strip::Input)
                .chain((0..8).map(Strip::Output))
                .map(Some)
                .collect(),
        }
    }
}

impl MixerGrid {
    pub(super) fn pilot_state(&self) -> serde_json::Value {
        let cells: Vec<_> = self
            .cells
            .iter()
            .map(|strip| {
                strip.map(|s| match s {
                    Strip::Input(i) => format!("I{}", i + 1),
                    Strip::Output(i) => BUS[i].to_owned(),
                })
            })
            .collect();
        serde_json::json!({"columns":self.columns, "cells":cells})
    }

    pub(super) fn from_pilot(columns: usize, cells: &[serde_json::Value]) -> Result<Self, String> {
        if cells.len() > MAX_ROWS * MAX_COLUMNS {
            return Err("Grille limitée à 32 cases.".into());
        }
        let cells = cells
            .iter()
            .map(|value| {
                if value.is_null() {
                    return Ok(None);
                }
                let name = value.as_str().ok_or("Case invalide.")?;
                if let Some(i) = BUS.iter().position(|&b| b == name) {
                    return Ok(Some(Strip::Output(i)));
                }
                (0..8)
                    .find(|i| name == format!("I{}", i + 1))
                    .map(|i| Some(Strip::Input(i)))
                    .ok_or("Case inconnue (I1–I8, A1–A5, B1–B3 ou null).")
            })
            .collect::<Result<_, _>>()?;
        let grid = Self { columns, cells };
        if !grid.valid() {
            return Err("Grille invalide. Fournis 16 pistes distinctes sur 4 à 8 colonnes et jusqu’à 4 rangées complètes.".into());
        }
        Ok(grid)
    }

    pub(super) fn persist(&self) -> Result<(), String> {
        self.save(&data_path(FILE)).map_err(|e| e.to_string())
    }

    fn rows(&self) -> usize {
        self.cells.len() / self.columns
    }

    fn min_rows(columns: usize) -> usize {
        16_usize.div_ceil(columns)
    }

    fn valid(&self) -> bool {
        (MIN_COLUMNS..=MAX_COLUMNS).contains(&self.columns)
            && self.cells.len().is_multiple_of(self.columns)
            && self.rows() <= MAX_ROWS
            && self.cells.iter().flatten().count() == 16
            && Self::default()
                .cells
                .iter()
                .all(|cell| self.cells.contains(cell))
    }

    pub(super) fn load() -> Self {
        Self::read(&data_path(FILE)).unwrap_or_default()
    }

    fn read(path: &Path) -> io::Result<Self> {
        let grid: Self = serde_json::from_slice(&fs::read(path)?)?;
        if !grid.valid() {
            return Err(io::Error::other("Disposition incomplète ou invalide"));
        }
        Ok(grid)
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        debug_assert!(self.valid());
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, path)
    }

    fn resize(&mut self, columns: usize, rows: usize) {
        let count = columns * rows;
        // Changing the width reflows the strips in reading order. Adding or
        // removing a spare row keeps gaps unless a strip would be cut off.
        if columns != self.columns || self.cells.iter().skip(count).any(Option::is_some) {
            self.cells.retain(Option::is_some);
        }
        self.columns = columns;
        self.cells.resize(count, None);
        debug_assert!(self.valid());
    }

    pub(super) fn inputs(&self) -> impl Iterator<Item = usize> + '_ {
        self.cells.iter().filter_map(|cell| match cell {
            Some(Strip::Input(i)) => Some(*i),
            _ => None,
        })
    }

    pub(super) fn outputs(&self) -> impl Iterator<Item = usize> + '_ {
        self.cells.iter().filter_map(|cell| match cell {
            Some(Strip::Output(i)) => Some(*i),
            _ => None,
        })
    }

    fn classic(&self) -> bool {
        self.columns == 8
            && self.rows() == 2
            && self.cells[..8]
                .iter()
                .all(|s| matches!(s, Some(Strip::Input(_))))
    }

    // Reflow only the factory arrangement. A custom grid is a user choice,
    // including moving one bus inside an otherwise classic pair of rows.
    fn split_deck(&self, area: Rect) -> Option<(Rect, Rect)> {
        if area.width() < 1180.
            || area.height() < 480.
            || !self.classic()
            || !self.inputs().eq(0..8)
            || !self.outputs().eq(0..8)
        {
            return None;
        }
        let w = (area.width() * 0.22).clamp(268., 360.).round();
        Some((
            area.with_max_x(area.right() - w - 16.),
            area.with_min_x(area.right() - w),
        ))
    }

    fn row_heights(&self, height: f32) -> Vec<f32> {
        let has_input =
            |row: &[Option<Strip>]| row.iter().any(|s| matches!(s, Some(Strip::Input(_))));
        let input_rows = self
            .cells
            .chunks(self.columns)
            .filter(|row| has_input(row))
            .count();
        let gap = if self.classic() { 39. } else { GAP };
        let fixed = (self.rows() - input_rows) as f32 * 142. + (self.rows() - 1) as f32 * gap;
        let tall = ((height - fixed) / input_rows as f32).max(200.);
        self.cells
            .chunks(self.columns)
            .map(|row| if has_input(row) { tall } else { 142. })
            .collect()
    }
}

fn cell_rect(row: Rect, col: usize, columns: usize) -> Rect {
    let step = (row.width() + GAP) / columns as f32;
    box_at(
        row.left() + col as f32 * step,
        row.top(),
        step - GAP,
        row.height(),
    )
}

fn deck_strip(inputs: Rect, i: usize) -> Rect {
    let w = inputs.width() / 8.;
    let gap = (w - 108.).clamp(0., 7.);
    let stride = w + gap / 8.;
    let x = inputs.left() + stride * i as f32;
    box_at(x, inputs.top(), stride - gap, inputs.height())
}

impl Console {
    fn input_strip(&mut self, ui: &mut Ui, rect: Rect, i: usize) {
        let mut surface = self
            .shortcuts
            .as_ref()
            .map(|_| shortcuts::surface(ui, rect, ("input", i)));
        let ui = surface.as_mut().unwrap_or(ui);
        match channel(
            ui,
            rect,
            i,
            &mut self.mix,
            self.input_levels[i],
            &Connections {
                inputs: &self.devices.inputs,
                opened: self
                    .engine
                    .as_ref()
                    .map(|engine| (engine.opened_inputs(), engine.opened_outputs())),
            },
            &self.applications,
        ) {
            Some(ChannelAction::Settings) => self.selected = Some((true, i)),
            Some(ChannelAction::Applications(name, query)) => {
                self.page = Page::Applications;
                self.applications.open_strip(name, query);
            }
            None => {}
        }
        if let Some(editor) = &mut self.shortcuts {
            editor.input(ui, i);
        }
    }

    fn output_strip(&mut self, ui: &mut Ui, rect: Rect, i: usize, row: bool) {
        let mut surface = self
            .shortcuts
            .as_ref()
            .map(|_| shortcuts::surface(ui, rect, ("output", i)));
        let ui = surface.as_mut().unwrap_or(ui);
        let paint = if row { bus_row } else { master };
        if paint(
            ui,
            rect,
            i,
            &mut self.mix,
            self.output_levels[i],
            &self.devices.outputs,
        ) {
            self.selected = Some((false, i));
        }
        if let Some(editor) = &mut self.shortcuts {
            editor.output(ui, i);
        }
    }

    pub(super) fn board(&mut self, ui: &mut Ui, r: Rect) {
        let palette = settings::colors(ui);
        let classic = self.grid.classic();
        let area = r.with_min_y(r.top() + 36.);
        let split = self.grid.split_deck(area);
        if classic {
            section(ui, r.left(), r.top() + 15., "Entrées", "8", palette.soft);
        } else {
            let size = format!("{} × {}", self.grid.columns, self.grid.rows());
            section(
                ui,
                r.left(),
                r.top() + 15.,
                "Mixeur",
                &size,
                palette.primary,
            );
        }
        if self.shortcuts.is_some() {
            right(
                ui,
                split.map_or(r.right(), |(inputs, _)| inputs.right()),
                r.top() + 15.,
                "Survole une commande, puis utilise ton contrôleur MIDI",
                14.,
                ACTION,
            );
        } else {
            let end = split.map_or(r.right() - 132., |(inputs, _)| inputs.right());
            let shortcuts = box_at(end - 144., r.top(), 144., 30.);
            if self.settings.prefs.hints {
                right(
                    ui,
                    shortcuts.left() - 16.,
                    r.top() + 15.,
                    if split.is_some() {
                        "Titre pour régler la piste   ·   Double-clic sur un fader pour revenir à 0 dB"
                    } else {
                        "Clique sur le titre d’une piste pour la régler"
                    },
                    13.,
                    palette.soft,
                );
            }
            if button_response(
                ui,
                "midi-shortcuts",
                shortcuts,
                "Raccourcis MIDI",
                ACTION,
                false,
            )
            .on_hover_text(
                "Survole une commande, puis appuie sur un bouton ou déplace un curseur MIDI.",
            )
            .clicked()
            {
                self.start_shortcuts();
            }
            if editor::open_button(ui, box_at(r.right() - 124., r.top(), 124., 30.)) {
                self.editor = Some(Editor::new(&self.grid));
            }
        }
        if let Some((inputs, buses)) = split {
            ui.painter().text(
                pos2(buses.left(), r.top() + 15.),
                Align2::LEFT_CENTER,
                "Bus de sortie",
                semibold(ui, 16.),
                TEXT,
            );
            fill(ui, buses, 10, palette.panel);
            ui.painter().rect_stroke(
                buses,
                10,
                Stroke::new(1_f32, palette.line),
                StrokeKind::Inside,
            );
            let h = buses.height() / 8.;
            for i in 0..8 {
                self.input_strip(ui, deck_strip(inputs, i), i);
            }
            for i in 0..8 {
                let row = box_at(buses.left(), buses.top() + h * i as f32, buses.width(), h);
                self.output_strip(ui, row, i, true);
            }
            return;
        }
        let heights = self.grid.row_heights(area.height());
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            ScrollArea::vertical()
                .id_salt(("strips", self.grid.columns, self.grid.rows()))
                .auto_shrink([false, false])
                .drag_to_scroll(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = GAP;
                    for (row_index, height) in heights.into_iter().enumerate() {
                        if classic && row_index == 1 {
                            let y = ui.cursor().top() + 12.;
                            section(ui, area.left(), y, "Sorties", "8", palette.soft);
                            if self.settings.prefs.hints && self.shortcuts.is_none() {
                                right(
                                    ui,
                                    area.right(),
                                    y,
                                    "Double-clic sur un fader pour revenir à 0 dB",
                                    13.,
                                    palette.soft,
                                );
                            }
                            ui.add_space(39. - GAP);
                        }
                        let (_, band) = ui.allocate_space(vec2(ui.available_width(), height));
                        for col in 0..self.grid.columns {
                            let rect = cell_rect(band, col, self.grid.columns);
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            match self.grid.cells[row_index * self.grid.columns + col] {
                                Some(Strip::Input(i)) => self.input_strip(ui, rect, i),
                                Some(Strip::Output(i)) => {
                                    self.output_strip(ui, rect, i, false);
                                }
                                None => {
                                    ui.painter().rect_stroke(
                                        rect,
                                        10,
                                        Stroke::new(1_f32, palette.line),
                                        StrokeKind::Inside,
                                    );
                                }
                            }
                        }
                    }
                });
        });
    }
}
