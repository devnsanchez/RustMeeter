//! Local UI preferences are independent of the session, the grid and the MIDI worker.
use super::*;
use crate::overlay;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

mod appearance;
mod page;
#[cfg(test)]
mod tests;
mod widgets;

use appearance::{Accent, Theme};
pub(super) use appearance::{Colors, colors, current, install};

const FILE: &str = "Preferences.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Meter {
    #[default]
    Segments,
    Solid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Precision {
    Whole,
    #[default]
    Tenth,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Decay {
    Fast,
    #[default]
    Normal,
    Slow,
}

impl Decay {
    pub(super) fn factor(self, seconds: f32) -> f32 {
        let rate = match self {
            Self::Fast => 10.,
            Self::Normal => 5.5,
            Self::Slow => 2.8,
        };
        (-seconds * rate).exp()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    theme: Theme,
    accent: Accent,
    contrast: bool,
    pub show_apps: bool,
    pub hints: bool,
    pub show_scale: bool,
    pub relative_drag: bool,
    pub meter: Meter,
    pub precision: Precision,
    pub decay: Decay,
    pub notifications: overlay::Options,
    pub home: Page,
    pub maximize: bool,
    pinned: bool,
    pub confirm_close: bool,
    pub auto_mix: bool,
    pub auto_midi: bool,
    pub start_in_tray: bool,
    pub close_to_tray: bool,
    pub auto_update_check: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            accent: Accent::default(),
            contrast: false,
            show_apps: true,
            hints: true,
            show_scale: true,
            relative_drag: false,
            meter: Meter::default(),
            precision: Precision::default(),
            decay: Decay::default(),
            notifications: overlay::Options::default(),
            home: Page::Console,
            maximize: false,
            pinned: false,
            confirm_close: false,
            auto_mix: true,
            auto_midi: true,
            start_in_tray: true,
            close_to_tray: true,
            auto_update_check: true,
        }
    }
}

impl Preferences {
    fn read(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(data) => Ok(serde_json::from_slice(&data)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    fn write(self, path: &Path) -> io::Result<()> {
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec_pretty(&self)?)?;
        fs::rename(tmp, path)
    }

    fn level(self) -> WindowLevel {
        if self.pinned {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        }
    }
}

#[derive(Default)]
pub(crate) struct Settings {
    pub(super) prefs: Preferences,
    section: page::Section,
    error: Option<FileError>,
    pub(super) confirm_reset: bool,
    undo: Option<Preferences>,
    redo: bool,
    pulse: Option<Instant>,
    // The Windows shortcut belongs to this installation, not Preferences.json.
    startup: Option<Result<bool, String>>,
    pub(super) tray_error: Option<String>,
}

enum FileError {
    Read(String),
    Write(String),
}

impl Settings {
    pub(super) fn ready_for_update(&self) -> bool {
        self.error.is_none()
    }

    pub(super) fn pilot_state(&self) -> serde_json::Value {
        serde_json::json!({
            "preferences":self.prefs,
            "undo":self.undo.is_some() && !self.redo,
            "redo":self.undo.is_some() && self.redo,
            "saved":self.error.is_none()
        })
    }

    pub(super) fn previous(&self) -> Result<Preferences, String> {
        self.undo
            .ok_or_else(|| "Aucune modification à annuler ou rétablir.".into())
    }

    pub(super) fn change_startup(&mut self, enabled: bool) -> Result<(), String> {
        crate::startup::set_enabled(enabled)?;
        self.startup = Some(Ok(enabled));
        Ok(())
    }

    pub(crate) fn load() -> Self {
        Self::load_from(&data_path(FILE))
    }

    fn load_from(path: &Path) -> Self {
        match Preferences::read(path) {
            Ok(prefs) => Self {
                prefs,
                ..Self::default()
            },
            Err(error) => Self {
                error: Some(FileError::Read(format!(
                    "Lecture de {FILE} impossible · {error}"
                ))),
                ..Self::default()
            },
        }
    }

    pub(crate) fn starts_hidden(&self, autostart: bool) -> bool {
        autostart && self.prefs.start_in_tray
    }

    pub(crate) fn viewport(&self, builder: ViewportBuilder, hidden: bool) -> ViewportBuilder {
        let builder = builder.with_window_level(self.prefs.level());
        if hidden {
            // winit maximizes via ShowWindow before the tray can be installed.
            // Defer this until the first explicit request to open the console.
            builder
                .with_visible(false)
                .with_active(false)
                .with_maximized(false)
        } else {
            builder.with_maximized(self.prefs.maximize)
        }
    }

    fn save(&mut self, path: &Path) {
        self.error = self
            .prefs
            .write(path)
            .err()
            .map(|e| FileError::Write(format!("Écriture de {FILE} impossible · {e}")));
    }

    fn restore_previous(&mut self) {
        if let Some(previous) = self.undo.take() {
            self.prefs = previous;
            self.redo = !self.redo;
        }
    }

    fn record_change(&mut self, before: Preferences, path: &Path) {
        // Only the history button consumes the previous entry. Any ordinary
        // edit replaces it, even when toggling the same control twice.
        if self.undo.replace(before).is_some() {
            self.redo = false;
        }
        // Never overwrite an unreadable file automatically. The user can
        // explicitly save the displayed preferences from the settings page.
        if !matches!(self.error, Some(FileError::Read(_))) {
            self.save(path);
        }
    }
}

impl Console {
    pub(super) fn settings(&mut self, ui: &mut Ui, r: Rect) {
        let action = self.settings.show(
            ui,
            r,
            &self.mix,
            self.overlay.as_ref().err().map(String::as_str),
            &self.updates,
        );
        if self.settings.section == page::Section::Startup && self.settings.startup.is_none() {
            self.settings.startup = Some(crate::startup::enabled());
            ui.ctx().request_repaint();
        }
        match action {
            page::Action::None => {}
            page::Action::Grid => self.editor = Some(grid::Editor::new(&self.grid)),
            page::Action::Midi => self.page = Page::Midi,
            page::Action::Preview => {
                if let Ok(overlay) = &self.overlay {
                    overlay.preview(&self.mix);
                }
            }
            page::Action::Save => self.settings.save(&data_path(FILE)),
            page::Action::Startup(enabled) => {
                self.settings.startup =
                    Some(crate::startup::set_enabled(enabled).map(|()| enabled));
                ui.ctx().request_repaint();
            }
            page::Action::RefreshStartup => {
                self.settings.startup = Some(crate::startup::enabled());
                ui.ctx().request_repaint();
            }
            page::Action::RetryTray => self.configure_tray(ui.ctx(), false),
            page::Action::Updates => self.open_updates(ui.ctx()),
            page::Action::Quit => self.quit(ui.ctx()),
        }
    }

    pub(super) fn invalidate_startup_status(&mut self, ctx: &Context) {
        if self.page != Page::Settings
            || self.settings.section != page::Section::Startup
            || ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, Event::WindowFocused(true)))
            })
        {
            self.settings.startup = None;
        }
    }

    pub(super) fn apply_preferences(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        before: Preferences,
    ) {
        let prefs = self.settings.prefs;
        if prefs == before {
            return;
        }
        self.settings.record_change(before, &data_path(FILE));
        self.refresh_preferences(ctx, frame, before);
    }

    pub(super) fn pilot_preferences(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        prefs: Preferences,
        undo: bool,
    ) -> Result<(), String> {
        let before = self.settings.prefs;
        if matches!(self.settings.error, Some(FileError::Read(_))) {
            return Err("Preferences.json illisible, fichier conservé.".into());
        }
        // A remote caller must see a failed write before any edit is applied.
        prefs.write(&data_path(FILE)).map_err(|e| e.to_string())?;
        self.settings.error = None;
        if before != prefs {
            self.settings.redo = undo && !self.settings.redo;
            self.settings.undo = Some(before);
            self.settings.prefs = prefs;
            self.refresh_preferences(ctx, frame, before);
        }
        Ok(())
    }

    fn refresh_preferences(&mut self, ctx: &Context, frame: &eframe::Frame, before: Preferences) {
        let prefs = self.settings.prefs;
        install(ctx, prefs);
        if prefs.theme != before.theme || prefs.contrast != before.contrast {
            style_title_bar(frame, prefs.colors());
        }
        if prefs.pinned != before.pinned {
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(prefs.level()));
        }
        if prefs.close_to_tray != before.close_to_tray {
            self.configure_tray(ctx, false);
        }
        if before.auto_mix && !prefs.auto_mix {
            self.login.cancel_audio();
        }
        if prefs.notifications != before.notifications
            && let Ok(overlay) = &self.overlay
        {
            overlay.configure(prefs.notifications);
        }
        ctx.request_repaint();
    }
}
