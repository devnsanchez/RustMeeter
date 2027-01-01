use crate::{
    audio, endpoints, midi,
    overlay::Overlay,
    profile::{BUS, Profile, data_path},
};
use eframe::egui::*;
use eframe::emath::GuiRounding;
use std::time::{Duration, Instant};

mod applications;
mod controls;
mod desktop;
mod dialog;
mod first_mix;
mod grid;
mod header;
mod login;
mod pilot;
mod profiles;
mod session;
mod settings;
mod shortcuts;
mod updates;
mod voice;
use controls::*;
pub(crate) use settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Page {
    Console,
    Applications,
    Matrix,
    Voice,
    Midi,
    Driver,
    Settings,
}

impl Page {
    // Both navigation and the startup selector follow this order.
    const TABS: [(Self, &'static str, f32); 7] = [
        (Self::Console, "Console", 74.),
        (Self::Applications, "Applications", 103.),
        (Self::Matrix, "Routage", 73.),
        (Self::Voice, "Voix", 48.),
        (Self::Midi, "MIDI", 50.),
        (Self::Driver, "Pilote", 86.),
        (Self::Settings, "Paramètres", 104.),
    ];
}

fn korg_fader(profile: &Profile, input: usize) -> Option<u8> {
    if !midi::matches_port(&profile.midi_in, "nanoKONTROL2") {
        return None;
    }
    profile
        .bindings
        .iter()
        .find(|b| b.status == 0xb0 && b.cc < 8 && b.action() == Some(midi::Action::Gain(input)))
        .map(|b| b.cc)
}

fn footer_version(ui: &Ui, refresh: Rect, color: Color32) -> Rect {
    ui.painter().text(
        pos2(refresh.left() - 20., refresh.center().y),
        Align2::RIGHT_CENTER,
        crate::APP_VERSION,
        FontId::proportional(13.),
        color,
    )
}

fn midi_details(label: &str, leds: Option<(usize, usize)>, connections: u32) -> String {
    let mut status = label.to_owned();
    if let Some((sent, total)) = leds {
        status.push_str(&format!("  ·  LED {sent}/{total}"));
    }
    let count = connections.saturating_sub(1);
    if count > 0 {
        let suffix = if count > 1 { "s" } else { "" };
        status.push_str(&format!("  ·  {count} reconnexion{suffix}"));
    }
    status
}

fn midi_table(ui: &mut Ui, area: Rect, p: &Profile) -> scroll_area::ScrollAreaOutput<()> {
    let palette = settings::colors(ui);
    let rows = p.bindings.len().div_ceil(2).max(1);
    let w = (area.width() - 14.) / 2.;
    let h = (area.height() / (rows + 1) as f32).clamp(22., 46.);
    let x = |col: usize| area.left() + (w + 14.) * col as f32;
    let height = area.height().min(h * (rows + 1) as f32);
    for col in 0..2 {
        fill(ui, box_at(x(col), area.top(), w, height), 9, palette.panel);
        for (dx, label) in [
            (16., "CANAL"),
            (100., "CC"),
            (174., "ACTION"),
            (w - 58., "LED"),
        ] {
            left(
                ui,
                x(col) + dx,
                area.top() + h / 2.,
                label,
                12.,
                palette.soft,
            );
        }
    }

    // Both columns move together, leaving the headers and MIDI status fixed.
    let body = box_at(area.left(), area.top() + h, area.width(), height - h);
    let mut list = ui.new_child(UiBuilder::new().max_rect(body));
    list.shrink_clip_rect(body);
    list.spacing_mut().item_spacing.y = 0.;
    ScrollArea::vertical()
        .id_salt("midi-bindings")
        .auto_shrink([false, false])
        .show_rows(&mut list, h, rows, |ui, visible| {
            let y = ui.max_rect().top();
            for (i, row) in visible.enumerate() {
                let top = y + i as f32 * h;
                let cy = top + h / 2.;
                for col in 0..2 {
                    let index = col * rows + row;
                    let Some(b) = p.bindings.get(index) else {
                        continue;
                    };
                    let x = x(col);
                    rule(ui, x + 12., x + w - 12., top);
                    left(
                        ui,
                        x + 16.,
                        cy,
                        &format!("{:02}", (b.status & 15) + 1),
                        14.,
                        palette.soft,
                    );
                    left(
                        ui,
                        x + 100.,
                        cy,
                        &format!("{:02}", b.cc),
                        15.,
                        palette.primary,
                    );
                    let cell = box_at(x + 174., top, w - 174. - 64., h);
                    let mut job = text::LayoutJob::simple_singleline(
                        b.description(p),
                        FontId::proportional(14.),
                        TEXT,
                    );
                    job.wrap = text::TextWrapping::truncate_at_width(cell.width());
                    let line = ui.painter().layout_job(job);
                    if line.elided {
                        ui.interact(cell, ui.id().with(index), Sense::hover())
                            .on_hover_text(line.text());
                    }
                    ui.painter()
                        .galley(pos2(cell.left(), cy - line.size().y / 2.), line, TEXT);
                    ui.painter().circle_filled(
                        pos2(x + w - 46., cy),
                        4.,
                        if b.feedback {
                            palette.secondary
                        } else {
                            palette.line
                        },
                    );
                }
            }
        })
}

fn midi_link(ui: &Ui, hit: Rect, port: &str, label: &str, color: Color32) -> bool {
    let status = if port.trim().is_empty() {
        label.to_owned()
    } else {
        format!("{label}  ·  {port}")
    };
    let link = ui
        .interact(hit, ui.id().with("midi_link"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(format!("{status}\nOuvrir les réglages MIDI"));
    link.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &status));
    focus(ui, &link, hit);
    ui.painter()
        .circle_filled(hit.left_center() + vec2(8., 0.), 3.5, color);
    let mut job = text::LayoutJob::simple_singleline(status, FontId::proportional(13.), color);
    job.wrap = text::TextWrapping::truncate_at_width(hit.width() - 20.);
    let line = ui.painter().layout_job(job);
    let pos = hit.left_center() + vec2(20., -line.size().y * 0.5);
    ui.painter().galley(pos, line, color);
    link.clicked()
}

pub struct Console {
    pilot: crate::rustpilot::Server,
    logo: TextureHandle,
    mix: Profile,
    session: session::Session,
    grid: grid::MixerGrid,
    editor: Option<grid::Editor>,
    shortcuts: Option<shortcuts::Editor>,
    devices: audio::Devices,
    engine: Option<audio::Engine>,
    link: Option<midi::Link>,
    overlay: Result<Overlay, String>,
    // Drop after all streams, including when the window is closed mid-mix.
    driver: Option<ondes_pilote::Driver>,
    input_levels: [f32; 8],
    output_levels: [f32; 8],
    selected: Option<(bool, usize)>,
    page: Page,
    settings: Settings,
    updates: crate::updates::Updates,
    desktop: desktop::Desktop,
    confirm_close: bool,
    closing: bool,
    applications: applications::Applications,
    message: String,
    midi_found: bool,
    profiles: Option<profiles::Dialog>,
    confirm_start: bool,
    driver_error: Option<String>,
    name_migration: Option<Result<usize, String>>,
    enumeration_error: Option<String>,
    next_refresh: Instant,
    refresh_until: Instant,
    physical_only: bool,
    guide: first_mix::Guide,
    login: login::Login,
}

fn style_title_bar(cc: &impl raw_window_handle::HasWindowHandle, palette: settings::Colors) {
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute,
    };

    let Ok(handle) = cc.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win) = handle.as_raw() else {
        return;
    };
    for (attribute, color) in [
        (DWMWA_CAPTION_COLOR, palette.bg),
        (DWMWA_TEXT_COLOR, TEXT),
        (DWMWA_BORDER_COLOR, palette.line),
    ] {
        let rgb = u32::from_le_bytes([color.r(), color.g(), color.b(), 0]);
        // The borrowed HWND and COLORREF are valid for this synchronous call.
        // Older Windows versions keep their native colors if unsupported.
        unsafe {
            DwmSetWindowAttribute(
                win.hwnd.get() as _,
                attribute as u32,
                std::ptr::from_ref(&rgb).cast(),
                size_of_val(&rgb) as u32,
            );
        }
    }
}

impl Console {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        driver: Result<ondes_pilote::Driver, String>,
        autostart: bool,
        hidden: bool,
        settings: Settings,
    ) -> Self {
        let ctx = &cc.egui_ctx;
        settings::install(ctx, settings.prefs);
        style_title_bar(cc, settings.prefs.colors());
        let overlay = Overlay::new();
        if let Ok(overlay) = &overlay {
            overlay.configure(settings.prefs.notifications);
        }
        let saved = data_path("Session.json");
        let initial = data_path("Patou.json");
        let mut message = String::new();
        let mut mix = Profile::default();
        let mut source = login::Source::Invalid;
        let mut protect_session = false;
        for file in [&saved, &initial] {
            if file.try_exists().unwrap_or(true) {
                match Profile::load(file) {
                    Ok(profile) => {
                        mix = profile;
                        if message.is_empty() {
                            source = if file == &saved {
                                login::Source::Session
                            } else {
                                login::Source::Initial
                            };
                        }
                        break;
                    }
                    Err(e) => {
                        protect_session |= file == &saved;
                        message = format!("Erreur de profil · {e}");
                    }
                }
            }
        }
        let login = login::Login::for_launch(autostart, source, settings.prefs, &mut mix);
        if autostart && source == login::Source::Invalid {
            message = "Démarrage suspendu · vérifie Session.json et Patou.json.".into();
        }
        let (driver, driver_error) = match driver {
            Ok(driver) => (Some(driver), None),
            Err(error) => {
                message = format!("Pilote · {error}");
                (None, Some(error))
            }
        };
        let logo = eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo.png"))
            .expect("Logo RustMeeter");
        let wake = ctx.clone();
        let mut console = Self {
            pilot: crate::rustpilot::start("rustmeeter", move || wake.request_repaint()),
            logo: ctx.load_texture(
                "RustMeeter",
                ColorImage::from_rgba_unmultiplied(
                    [logo.width as usize, logo.height as usize],
                    &logo.rgba,
                ),
                TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Nearest)),
            ),
            session: session::Session::new(saved, &mix, protect_session),
            mix,
            grid: grid::MixerGrid::load(),
            editor: None,
            shortcuts: None,
            devices: audio::Devices::default(),
            page: settings.prefs.home,
            desktop: desktop::Desktop::new(cc),
            updates: crate::updates::Updates::new(ctx, settings.prefs.auto_update_check),
            settings,
            confirm_close: false,
            closing: false,
            applications: applications::Applications::default(),
            engine: None,
            link: None,
            overlay,
            message,
            midi_found: false,
            input_levels: [0.; 8],
            output_levels: [0.; 8],
            selected: None,
            profiles: None,
            confirm_start: false,
            driver,
            driver_error,
            name_migration: None,
            enumeration_error: None,
            next_refresh: Instant::now() + Duration::from_secs(1),
            refresh_until: Instant::now() + Duration::from_secs(11),
            physical_only: false,
            guide: first_mix::Guide::default(),
            login,
        };
        console.configure_tray(ctx, hidden);
        console.refresh();
        console.session.loaded(&console.mix, false);
        if source == login::Source::Initial
            && !autostart
            && !hidden
            && !cfg!(feature = "screenshots")
            && matches!(data_path("Preferences.json").try_exists(), Ok(false))
        {
            console.page = Page::Driver;
            console.guide.visible = true;
        }
        #[cfg(feature = "screenshots")]
        if let Ok(screen) = std::env::var("ONDES_TEST_PAGE") {
            console.page = match screen.as_str() {
                "grid" => {
                    console.editor = Some(grid::Editor::new(&console.grid));
                    Page::Console
                }
                "midi" => Page::Midi,
                "voice" => Page::Voice,
                "apps" => Page::Applications,
                "matrix" => Page::Matrix,
                "driver" => Page::Driver,
                "settings" => Page::Settings,
                _ => Page::Console,
            };
        }
        console
    }

    fn poll_startup(&mut self, ctx: &Context) {
        let Some(driver) = &self.driver else { return };
        if !driver.active() {
            self.engine = None;
            self.driver = None;
            self.confirm_start = false;
            self.message = if self.login.interrupted(Instant::now()) || self.login.audio_pending() {
                ctx.request_repaint_after(Duration::from_secs(1));
                "Pilote interrompu · reconnexion automatique en cours…".into()
            } else {
                "Pilote interrompu · relance RustMeeter pour rétablir les périphériques.".into()
            };
            self.driver_error = Some(self.message.clone());
            self.refresh();
            return;
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        let now = Instant::now();
        if self.confirm_start
            || self.engine.is_some()
            || now >= self.refresh_until
            || self.devices.inventory.complete()
        {
            return;
        }
        if now >= self.next_refresh {
            self.refresh();
            self.next_refresh = Instant::now() + Duration::from_secs(1);
        }
        ctx.request_repaint_after(self.next_refresh.saturating_duration_since(Instant::now()));
    }

    fn refresh(&mut self) {
        match audio::devices() {
            Ok(mut devices) => {
                if self.driver.is_none() {
                    // Devices owned by another instance have a separate B1 gate.
                    devices.inventory = endpoints::Inventory::default();
                    devices.inputs.retain(|d| endpoints::identify(d).is_none());
                    devices.outputs.retain(|d| endpoints::identify(d).is_none());
                } else if self.name_migration.is_none()
                    && devices.inventory.complete()
                    && self.engine.is_none()
                {
                    // Best effort, before opening streams. A Windows property error
                    // never blocks audio: the inventory also knows the old names.
                    self.name_migration = Some(crate::windows_audio::migrate_endpoint_names());
                }
                let clean = !self.session.dirty(&self.mix);
                self.mix.reconcile(&devices.inputs, &devices.outputs);
                if clean {
                    // Passive device-name resolution is not an edit.
                    self.session.loaded(&self.mix, false);
                }
                self.devices = devices;
                self.enumeration_error = None;
            }
            Err(e) => {
                self.enumeration_error = Some(e);
                self.devices = audio::Devices::default();
            }
        }
        // Only probe for a detection hint when no MIDI worker is requested.
        if self.link.is_none() && !self.login.midi_pending() {
            self.midi_found = midi::ports()
                .is_ok_and(|(ins, _)| ins.iter().any(|s| midi::matches_port(s, &self.mix.midi_in)));
        }
    }

    fn start(&mut self, plan: &audio::Plan) {
        match audio::Engine::start(
            &plan.inputs,
            &plan.outputs,
            &self.mix.channels,
            &self.mix.buses,
            self.mix.voice,
        ) {
            Ok(engine) => {
                self.engine = Some(engine);
                self.physical_only = plan.physical_only;
                self.message.clear()
            }
            Err(e) => self.message = e,
        }
    }

    fn connect_midi(&mut self) -> Result<(), String> {
        if self.link.is_none() {
            let listener = self.overlay.as_ref().ok().map(Overlay::listener);
            self.link = Some(midi::Link::connect(
                &self.mix,
                self.mix.led_feedback,
                listener,
                self.overlay.as_ref().ok().map(Overlay::route_listener),
            )?);
        }
        Ok(())
    }

    fn toggle_link(&mut self) {
        self.login.cancel_midi();
        self.message.clear();
        if let Some(link) = self.link.take() {
            self.midi_found = link.connected;
        } else if let Err(e) = self.connect_midi() {
            self.message = e;
        }
    }

    fn midi_status(&self) -> (&'static str, Color32) {
        let palette = self.settings.prefs.colors();
        match &self.link {
            Some(link) if link.connected => ("MIDI connecté", palette.primary),
            Some(_) => ("MIDI en attente", AMBER),
            None if self.midi_found => ("MIDI détecté", palette.soft),
            None => ("MIDI hors ligne", palette.soft),
        }
    }

    fn header(&mut self, ui: &mut Ui, r: Rect) {
        let running = self.engine.is_some();
        let pending = self.login.audio_pending();
        let actions = header::show(
            ui,
            r,
            header::State {
                logo: &self.logo,
                page: self.page,
                profile: &self.mix.name,
                detected: self
                    .enumeration_error
                    .is_none()
                    .then(|| self.devices.inventory.detected()),
                voice: self.mix.voice.enabled,
                dirty: self.session.dirty(&self.mix),
                running,
                pending,
                shortcuts: !self.other_dialog_open() && !self.updates.dialog,
            },
        );
        if let Some(page) = actions.page {
            self.page = page;
            if page == Page::Applications {
                self.applications.open(None);
            }
            if page == Page::Driver && !running {
                self.refresh();
            }
            self.message.clear();
        }
        if actions.power {
            self.login.cancel_audio();
            if running {
                self.engine = None;
                self.message.clear();
            } else if !pending {
                self.refresh();
                self.confirm_start = true;
            }
        }
        if actions.open {
            self.profiles = Some(profiles::Dialog::open());
        } else if actions.save {
            self.message = match self.session.save(&self.mix) {
                Ok(()) => "Session enregistrée.".into(),
                Err(e) => e,
            };
        }
    }

    fn driver(&mut self, ui: &mut Ui, r: Rect) {
        let palette = settings::colors(ui);
        let inventory = &self.devices.inventory;
        let x = r.left();
        let top = r.top();
        left(
            ui,
            x,
            top + 26.,
            if self.guide.visible {
                "Premier mix"
            } else {
                "Périphériques RustMeeter"
            },
            23.,
            TEXT,
        );
        if button(
            ui,
            "first_mix",
            box_at(r.right() - 182., top + 9., 182., 34.),
            if self.guide.visible {
                "Voir les périphériques"
            } else {
                "Premier mix et retour"
            },
            palette.primary,
            self.guide.visible,
        ) {
            self.guide.visible = !self.guide.visible;
        }
        if self.guide.visible {
            self.guide_body(ui, r.with_min_y(top + 57.));
            return;
        }
        let info = if self.engine.is_some() {
            "État relevé au démarrage du mix"
        } else {
            "Détection Windows  ·  Mixage en veille"
        };
        if r.width() > 855. {
            right(ui, r.right() - 202., top + 26., info, 14., palette.soft);
        }
        let head = top + 60.;
        let count = endpoints::NAMES.len() as f32;
        let h = ((r.height() - 204.) / count).clamp(36., 76.);
        let role_x = x + r.width() * 0.30;
        let state_x = x + r.width() * 0.78;
        for (cx, name) in [
            (x + 20., "PÉRIPHÉRIQUE"),
            (role_x, "UTILISATION"),
            (state_x, "ÉTAT"),
        ] {
            left(ui, cx, head + 15., name, 12., palette.soft);
        }
        let usage: [&str; endpoints::NAMES.len()] = [
            "Lecture Windows  ·  Son principal du PC",
            "Lecture Windows  ·  Deuxième groupe d’applications",
            "Lecture Windows  ·  Troisième groupe d’applications",
            "Lecture Windows  ·  Tranche MIDI 5",
            "Lecture Windows  ·  Tranche MIDI 6",
            "Lecture Windows  ·  Tranche MIDI 7",
            "Réservé au bus B1  ·  Ne pas choisir comme sortie Windows",
            "Enregistrement Windows  ·  Micro à choisir dans Dorion",
        ];
        let start = head + 34.;
        let devices = endpoints::SOURCES
            .into_iter()
            .chain([endpoints::SEND, endpoints::MIC]);
        for (i, name) in devices.enumerate() {
            let y = start + i as f32 * h;
            let cy = y + (h - 5.) / 2.;
            fill(ui, box_at(x, y, r.width(), h - 5.), 8, palette.panel);
            left(
                ui,
                x + 20.,
                cy,
                name,
                16.,
                if i < endpoints::SOURCES.len() {
                    palette.primary
                } else {
                    palette.secondary
                },
            );
            left(ui, role_x, cy, usage[i], 14., TEXT);
            let index = endpoints::NAMES.iter().position(|&n| n == name).unwrap();
            let (label, color) = match inventory.counts[index] {
                _ if self.enumeration_error.is_some() => ("Inconnu", AMBER),
                0 => ("Absent", AMBER),
                1 => ("Détecté", palette.primary),
                _ => ("Nom en double", RED),
            };
            ui.painter()
                .circle_filled(pos2(state_x + 4., cy), 4., color);
            left(ui, state_x + 20., cy, label, 15., color);
        }
        let bottom = start + count * h + 14.;
        let area = box_at(x, bottom, r.width(), r.bottom() - bottom);
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            if let Some(e) = self.enumeration_error.as_ref().or(self.driver_error.as_ref()) {
                ui.add(Label::new(RichText::new(e).color(AMBER)).truncate()).on_hover_text(e);
            }
            if !inventory.complete() {
                ui.colored_label(AMBER, "Pilote incomplet. Seul le mixage sans les périphériques RustMeeter est proposé. Les affectations restent mémorisées.");
            } else {
                ui.label("Dans l’onglet Applications, choisis MASTER, AUX, EXTRA ou MIX 1 à 3 pour chaque application.");
            }
            ui.colored_label(palette.soft, "La détection ne vérifie pas le passage du son. Pour relire la liste des périphériques, arrête le mix puis clique sur Actualiser.");
        });
    }

    fn matrix(&mut self, ui: &mut Ui, r: Rect) {
        let palette = settings::colors(ui);
        section(
            ui,
            r.left(),
            r.top() + 19.,
            "MATRICE",
            "8 × 8",
            palette.primary,
        );
        right(
            ui,
            r.right(),
            r.top() + 19.,
            if self.shortcuts.is_some() {
                "Survole une case et appuie sur un bouton MIDI"
            } else {
                "Clique sur une case pour ouvrir ou fermer l’envoi"
            },
            14.,
            palette.soft,
        );
        let y = r.top() + 46.;
        let h = (r.bottom() - y) / 9.;
        let step = (r.width() - 192.) / 8.;
        left(
            ui,
            r.left() + 12.,
            y + h / 2.,
            "Source  /  Destination",
            14.,
            palette.soft,
        );
        for (col, j) in self.grid.outputs().enumerate() {
            let cell = box_at(r.left() + 192. + step * col as f32, y, step - 7., h - 6.);
            let hue = if j < 5 {
                palette.primary
            } else {
                palette.secondary
            };
            if panel_button(ui, cell, ("dest", j)) {
                self.selected = Some((false, j));
            }
            center(ui, cell.translate(vec2(0., -9.)), BUS[j], 15., hue);
            clipped(
                ui,
                cell.translate(vec2(0., 10.)),
                &device(&self.mix.outputs[j], true),
                12.,
                palette.soft,
            );
        }
        for (row, i) in self.grid.inputs().enumerate() {
            let ry = y + (row + 1) as f32 * h;
            let label = box_at(r.left(), ry, 184., h - 6.);
            if panel_button(ui, label, ("src", i)) {
                self.selected = Some((true, i))
            }
            left(
                ui,
                r.left() + 12.,
                label.center().y,
                &format!("{:02}", i + 1),
                14.,
                if self.mix.inputs[i]
                    .as_deref()
                    .is_some_and(|s| s.starts_with(endpoints::LOOPBACK))
                {
                    palette.secondary
                } else {
                    palette.primary
                },
            );
            clipped(
                ui,
                box_at(r.left() + 34., ry, 144., h - 6.),
                &self.mix.labels[i],
                15.,
                TEXT,
            );
            for (col, j) in self.grid.outputs().enumerate() {
                let route = &mut self.mix.channels[i].routes[j];
                let cell = box_at(r.left() + 192. + step * col as f32, ry, step - 7., h - 6.);
                let hue = if j < 5 {
                    palette.primary
                } else {
                    palette.secondary
                };
                if button(
                    ui,
                    midi::Action::Route(i, j),
                    cell,
                    if *route { "ON" } else { "–" },
                    if *route { hue } else { palette.soft },
                    *route,
                ) {
                    *route = !*route
                }
            }
        }
    }

    fn midi(&mut self, ui: &mut Ui, r: Rect) {
        let palette = settings::colors(ui);
        let requested = self.link.is_some();
        let (label, color) = self.midi_status();
        let p = &mut self.mix;
        let title = if p.midi_in.is_empty() {
            "Aucun profil MIDI"
        } else {
            &p.midi_in
        };
        let top = r.top();
        left(ui, r.left(), top + 28., title, 24., TEXT);
        let status = if let Some(link) = &self.link {
            let leds = (p.led_feedback && !p.midi_out.trim().is_empty()).then(|| {
                let total = p.bindings.iter().filter(|b| b.led(p).is_some()).count();
                (link.led_count, total)
            });
            if button(
                ui,
                "reconnect",
                box_at(r.right() - 320., top + 9., 154., 38.),
                "Relancer le MIDI",
                palette.primary,
                false,
            ) {
                link.reconnect();
            }
            midi_details(label, leds, link.connections)
        } else {
            label.to_owned()
        };
        left(ui, r.left() + 208., top + 28., &status, 14., color);
        let mut toggle = false;
        if requested || !p.midi_in.trim().is_empty() {
            toggle = button(
                ui,
                "connect",
                box_at(r.right() - 156., top + 9., 156., 38.),
                if requested {
                    "Déconnecter"
                } else {
                    "Connecter le MIDI"
                },
                palette.primary,
                true,
            );
        }
        let area = box_at(r.left(), top + 59., r.width(), 42.);
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_enabled_ui(!requested, |ui| {
                    ui.checkbox(&mut p.led_feedback, "Retour LED");
                    ui.add_space(12.);
                    ui.checkbox(&mut p.limit_midi, "Plafond MIDI à 0 dB");
                    ui.add_space(12.);
                    ui.checkbox(&mut p.toggle_hardware, "Boutons à verrouillage matériel")
                        .on_hover_text("Pour les boutons configurés en mode Toggle sur le Korg. Laisser décoché en mode Momentary.");
                });
                ui.add_space(12.);
                match &self.overlay {
                    Ok(overlay) => {
                        ui.checkbox(&mut p.show_midi_volume, "Barre de volume à l’écran")
                            .on_hover_text("Affiche le volume, les coupures et les effets de voix du Korg, même quand RustMeeter est réduit. Ce choix est enregistré automatiquement.");
                        if ui.add_enabled(p.show_midi_volume, Button::new("Aperçu"))
                            .on_hover_text("Afficher la barre sans changer le son")
                            .clicked()
                        {
                            overlay.preview(p);
                        }
                        ui.add_space(6.);
                        ui.checkbox(&mut p.show_midi_routes, "Notifier les envois")
                            .on_hover_text("Indique la piste et la sortie quand le Korg active ou désactive un envoi. Ce choix est enregistré automatiquement.");
                    }
                    Err(error) => {
                        ui.colored_label(AMBER, "Barre de volume indisponible").on_hover_text(error);
                    }
                }
            });
        });
        midi_table(ui, r.with_min_y(top + 113.).with_max_y(r.bottom() - 32.), p);
        let hint = match &self.link {
            Some(link) if !link.connected => {
                "RustMeeter se reconnecte automatiquement dès que le port MIDI est disponible."
            }
            Some(link) if !link.last.is_empty() => &link.last,
            Some(_) => "Déplace un curseur pour voir sa commande MIDI ici.",
            None => {
                "Pour tester le contrôleur, connecte le MIDI puis déplace un curseur. L’audio peut rester en veille."
            }
        };
        left(ui, r.left(), r.bottom() - 8., hint, 14., palette.soft);
        if toggle {
            self.toggle_link()
        }
    }

    fn footer(&mut self, ui: &mut Ui, r: Rect) {
        let palette = settings::colors(ui);
        rule(ui, r.left(), r.right(), r.top());
        let cy = r.center().y;
        let (label, color) = self.midi_status();
        let hit = box_at(16., r.top() + 4., 232., r.height() - 8.);
        if midi_link(ui, hit, &self.mix.midi_in, label, color) {
            self.page = Page::Midi
        }
        let warning = self
            .link
            .as_ref()
            .map(|l| l.warning.as_str())
            .unwrap_or_default();
        let missing = self
            .mix
            .missing(&self.devices.inputs, &self.devices.outputs);
        let unassigned = BUS
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                self.mix.outputs[*i].is_none() && self.mix.channels.iter().any(|c| c.routes[*i])
            })
            .map(|(_, b)| *b)
            .collect::<Vec<_>>();
        let (msg, color) = if let Some(error) = &self.session.error {
            (error.clone(), AMBER)
        } else if !self.message.is_empty() {
            (self.message.clone(), TEXT)
        } else if !warning.is_empty() {
            (warning.into(), AMBER)
        } else if let Some(info) = self.login.status() {
            (info, AMBER)
        } else if let Some(e) = &self.enumeration_error {
            (e.clone(), AMBER)
        } else if self.engine.is_some() && self.physical_only {
            (
                "Mix physique seul  ·  Périphériques RustMeeter inactifs".into(),
                AMBER,
            )
        } else if !self.devices.inventory.complete() {
            (
                "Pilote incomplet  ·  Voir l’onglet Pilote pour les détails".into(),
                AMBER,
            )
        } else if missing > 0 {
            (
                format!("{missing} périphérique(s) absent(s) · Vérifie les pistes"),
                AMBER,
            )
        } else if !unassigned.is_empty() {
            (
                format!("{}  ·  Destination à choisir", unassigned.join(", ")),
                AMBER,
            )
        } else {
            ("WASAPI partagé   ·   Stéréo".into(), palette.soft)
        };
        let refresh = box_at(r.right() - 139., cy - 14., 117., 28.);
        let offered = self.updates.offer.is_some();
        let version = footer_version(
            ui,
            refresh,
            if offered {
                palette.primary
            } else {
                palette.soft
            },
        );
        if offered {
            ui.painter()
                .circle_filled(pos2(version.left() - 9., cy), 3., palette.primary);
        }
        let hint = if offered {
            "Voir la mise à jour disponible"
        } else {
            "Vérifier les mises à jour"
        };
        let version_button = ui
            .interact(version.expand(5.), ui.id().with("updates"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hint);
        version_button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
        if version_button.clicked() {
            self.open_updates(ui.ctx());
        }
        let rect = r
            .with_min_x(hit.right() + 10.)
            .with_max_x(version.left() - 16.);
        clipped(ui, rect, &msg, 13., color);
        if !self.message.is_empty() && self.session.error.is_none() {
            if ui
                .interact(rect, ui.id().with("msg"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{msg}\nCliquer pour masquer ce message"))
                .clicked()
            {
                self.message.clear()
            }
        } else if color == AMBER {
            ui.interact(rect, ui.id().with("warning"), Sense::hover())
                .on_hover_text(&msg);
        }
        let hint = if self.page == Page::Applications {
            "Rechercher les applications ouvertes"
        } else if self.engine.is_some() {
            "Arrête le mix pour actualiser les périphériques audio."
        } else {
            "Actualiser les périphériques audio"
        };
        if button_response(ui, "refresh", refresh, "Actualiser", palette.soft, false)
            .on_hover_text(hint)
            .clicked()
        {
            if self.page == Page::Applications {
                self.applications.refresh();
            } else if self.engine.is_none() {
                self.message.clear();
                self.refresh()
            } else {
                self.message = "Arrête le mix avant d’actualiser les périphériques.".into()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_profile_and_port_names_stay_in_their_buttons() {
        let ctx = Context::default();
        settings::install(&ctx, settings::Preferences::default());
        let top = box_at(30., 10., 90., 38.);
        let bottom = box_at(16., 610., 232., 37.);
        let draw = ctx.run(
            RawInput {
                screen_rect: Some(box_at(0., 0., 990., 655.)),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let name = "M".repeat(40);
                    profiles::open_button(ui, top, &name);
                    midi_link(ui, bottom, &name, "MIDI connecté", TEXT);
                });
            },
        );
        let mut texts = 0;
        for item in draw.shapes {
            if let Shape::Text(text) = item.shape {
                texts += 1;
                let r = if text.pos.y < 100. { top } else { bottom };
                assert!(
                    r.expand(1.)
                        .contains_rect(Rect::from_min_size(text.pos, text.galley.size()))
                );
                if text.galley.text() == "Profils  ›" {
                    assert!(!text.galley.elided);
                } else {
                    assert!(text.galley.elided);
                }
            }
        }
        assert_eq!(texts, 3);
    }

    #[test]
    fn version_is_visible_without_hover_even_at_minimum_width() {
        let ctx = Context::default();
        let screen = box_at(0., 0., 990., 655.);
        let draw = ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let refresh = box_at(screen.right() - 139., screen.bottom() - 43., 117., 28.);
                    let version = footer_version(ui, refresh, TEXT);
                    assert!(screen.contains_rect(version));
                    assert!(version.right() < refresh.left());
                    assert!(version.left() - 16. - 258. > 400.);
                });
            },
        );
        assert!(draw.shapes.iter().any(|item| matches!(&item.shape, Shape::Text(t)
            if !t.galley.elided && t.galley.text() == format!("RustMeeter {}", env!("CARGO_PKG_VERSION")))));
    }

    #[test]
    fn midi_table_keeps_headers_and_scrolls_to_all_120_controls_at_minimum_size() {
        use midi::Action;
        let mut p = Profile::default();
        p.labels[0] = "W".repeat(20);
        let mut add = |a: Action| {
            p.bindings.push(midi::Binding {
                id: a.id(),
                cc: p.bindings.len() as u8,
                status: 176,
                feedback: !a.continuous(),
                on: 127,
                off: 0,
            })
        };
        for i in 0..8 {
            add(Action::Gain(i));
            add(Action::Mute(i));
            add(Action::Solo(i));
            add(Action::Master(i));
            add(Action::BusMute(i));
            add(Action::BusMono(i));
            for j in 0..8 {
                add(Action::Route(i, j));
            }
        }
        for i in 0..6 {
            add(Action::Voice(i));
        }
        add(Action::VoicePower(true));
        add(Action::VoicePower(false));
        assert_eq!(p.bindings.len(), 120);

        let ctx = Context::default();
        settings::install(&ctx, settings::Preferences::default());
        let screen = box_at(0., 0., 990., 655.);
        let area = box_at(21., 190., 948., 375.);
        for bottom in [false, true] {
            let draw = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        let mut view = midi_table(ui, area, &p);
                        assert!(view.content_size.y >= 60. * 22.);
                        assert!(area.contains_rect(view.inner_rect));
                        if !bottom {
                            view.state.offset.y = view.content_size.y - view.inner_rect.height();
                            view.state.store(ctx, view.id);
                        }
                    });
                },
            );
            let mut headers = 0;
            let mut last = false;
            let mut clipped = false;
            for shape in draw.shapes {
                let Shape::Text(line) = shape.shape else {
                    continue;
                };
                let text = line.galley.text();
                if text == "ACTION" {
                    assert!(line.pos.y < area.top() + 22.);
                    headers += 1;
                }
                if text == "119" {
                    assert!(area.contains_rect(Rect::from_min_size(line.pos, line.galley.size())));
                    last = true;
                }
                if text.starts_with(&p.labels[0]) {
                    clipped |= line.galley.elided;
                    assert!(line.pos.x + line.galley.size().x < area.left() + 467. - 50.);
                }
            }
            assert_eq!(headers, 2);
            assert_eq!(last, bottom);
            if !bottom {
                assert!(clipped);
            }
        }
    }

    #[test]
    fn midi_counts_only_successful_reconnections_and_fits_the_minimum_window() {
        assert_eq!(midi_details("MIDI en attente", None, 0), "MIDI en attente");
        let leds = Some((24, 24));
        assert_eq!(
            midi_details("MIDI connecté", leds, 1),
            "MIDI connecté  ·  LED 24/24"
        );
        assert!(midi_details("MIDI connecté", leds, 2).ends_with("1 reconnexion"));
        let status = midi_details("MIDI en attente", leds, u32::MAX);
        assert!(status.ends_with("reconnexions"));
        let ctx = Context::default();
        let _ = ctx.run(RawInput::default(), |ctx| {
            ctx.fonts(|fonts| {
                for (text, size, maximum) in [
                    ("nanoKONTROL2", 24., 208.),
                    (status.as_str(), 14., 990. - 2. * 21. - 208. - 320.),
                    ("Relancer le MIDI", 15., 154. - 6.),
                    ("Connecter le MIDI", 15., 156. - 6.),
                ] {
                    let width = fonts
                        .layout_no_wrap(text.into(), FontId::proportional(size), TEXT)
                        .size()
                        .x;
                    assert!(width < maximum, "{text}: {width} >= {maximum}");
                }
            });
        });
    }
}
