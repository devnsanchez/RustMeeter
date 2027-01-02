use super::*;
use crate::app_audio::{self, App, Change, Destination, Snapshot};
use std::{
    collections::HashMap,
    sync::{Arc, mpsc},
};

mod strip;

const REFRESH: Duration = Duration::from_secs(4);
const COLS: usize = endpoints::SOURCES.len() + 1;
type Reply = (bool, Result<Snapshot, String>);

struct Worker {
    request: Arc<mpsc::Sender<Option<Change>>>,
    updates: mpsc::Receiver<Reply>,
}

impl Worker {
    // Keep monitoring deferred choices while the console is minimized. One
    // worker serializes all scans and writes. The audio and MIDI threads never
    // wait for windows, processes, icons or the UI.
    fn start(ctx: Context) -> std::io::Result<Self> {
        let (request, commands) = mpsc::channel::<Option<Change>>();
        let request = Arc::new(request);
        app_audio::assigned::connect(&request);
        let (replies, updates) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("RustMeeter · Applications".into())
            .spawn(move || {
                let mut cached = std::collections::HashSet::new();
                let mut command = None;
                loop {
                    let action = command.is_some();
                    let result = app_audio::inspect(command.take(), &cached);
                    if !action && result.is_err() {
                        app_audio::assigned::publish(&[]);
                    }
                    let waiting = result
                        .as_ref()
                        .is_ok_and(|s| s.apps.iter().any(|a| a.waiting && a.actual.is_empty()));
                    let paths = result
                        .as_ref()
                        .ok()
                        .map(|s| s.apps.iter().map(|a| a.path.clone()).collect());
                    let delivered = if action {
                        replies.send((true, result)).is_ok()
                    } else {
                        match replies.try_send((false, result)) {
                            Ok(()) => true,
                            Err(mpsc::TrySendError::Full(_)) => false,
                            Err(mpsc::TrySendError::Disconnected(_)) => break,
                        }
                    };
                    if delivered {
                        if let Some(paths) = paths {
                            cached = paths;
                        }
                        ctx.request_repaint();
                    }
                    let next = Instant::now() + REFRESH;
                    loop {
                        let remaining = next.saturating_duration_since(Instant::now());
                        let wait = if waiting {
                            remaining.min(Duration::from_millis(350))
                        } else {
                            remaining
                        };
                        match commands.recv_timeout(wait) {
                            Ok(change) => {
                                command = change;
                                break;
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                if Instant::now() >= next
                                    || (waiting && app_audio::ready_to_route())
                                {
                                    break;
                                }
                            }
                        }
                    }
                }
            })?;
        Ok(Self { request, updates })
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Playing,
    Waiting,
}

// Indices refer only to the current snapshot. Search the display name and
// executable, never the private parent folders. Reuse the result between paints.
#[derive(Default)]
struct Matches {
    rows: Vec<usize>,
    playing: usize,
    waiting: usize,
    total: usize,
}

impl Matches {
    fn new(snapshot: &Snapshot, search: &str, filter: Filter) -> Self {
        let query = search.trim().to_lowercase();
        let mut result = Self::default();
        for (i, app) in snapshot.apps.iter().enumerate() {
            if !query.is_empty()
                && !app.name.to_lowercase().contains(&query)
                && !std::path::Path::new(&app.path)
                    .file_name()
                    .is_some_and(|s| s.to_string_lossy().to_lowercase().contains(&query))
            {
                continue;
            }
            result.total += 1;
            result.playing += usize::from(app.active);
            result.waiting += usize::from(app.waiting);
            if match filter {
                Filter::All => true,
                Filter::Playing => app.active,
                Filter::Waiting => app.waiting,
            } {
                result.rows.push(i);
            }
        }
        result
    }
}

#[derive(Default)]
pub(super) struct Applications {
    // Opaque per-run routing keys keep private executable paths out of replies.
    ids: std::collections::hash_map::RandomState,
    snapshot: Option<Snapshot>,
    strip_rows: [Vec<usize>; endpoints::SOURCES.len()],
    icons: HashMap<String, Option<TextureHandle>>,
    worker: Option<Worker>,
    pending: Option<String>,
    notice: Option<Result<String, String>>,
    focus: Option<&'static str>,
    search: String,
    filter: Filter,
    matches: Option<Matches>,
    reset_scroll: bool,
}

impl Applications {
    // Both views refer to the same snapshot. Rebuild their indices together
    // so a refreshed list can never show the previous process on a strip.
    fn replace_snapshot(&mut self, snapshot: Snapshot) {
        for (rows, source) in self.strip_rows.iter_mut().zip(endpoints::SOURCES) {
            rows.clear();
            rows.extend(
                snapshot
                    .apps
                    .iter()
                    .enumerate()
                    .filter_map(|(i, app)| app.outputs.contains(&source).then_some(i)),
            );
        }
        self.matches = None;
        self.snapshot = Some(snapshot);
    }

    fn app_id(&self, app: &App) -> String {
        use std::hash::BuildHasher;
        format!("{:016x}", self.ids.hash_one(&app.path))
    }

    pub(super) fn pilot_state(&self) -> serde_json::Value {
        use serde_json::json;
        let Some(snapshot) = &self.snapshot else {
            return json!({"ready":false, "notice":self.notice});
        };
        let apps: Vec<_> = snapshot
            .apps
            .iter()
            .map(|app| {
                json!({
                    "id":self.app_id(app), "name":app.name, "active":app.active,
                    "selectable":app.selection.is_some(), "waiting":app.waiting,
                    "actual":app.actual, "outputs":app.outputs,
                    "selected":app.selected.map(destination_id)
                })
            })
            .collect();
        let destinations: Vec<_> = columns()
            .enumerate()
            .filter(|(i, _)| available(snapshot, *i))
            .map(|(_, dest)| destination_id(dest))
            .collect();
        json!({"ready":true, "apps":apps, "destinations":destinations,
               "pending":self.pending, "notice":self.notice})
    }

    pub(super) fn pilot_route(&mut self, id: &str, target: &str) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("Routage en cours. Relis apps.list avant une nouvelle demande.".into());
        }
        let snapshot = self.snapshot.as_ref().ok_or("Détection en cours.")?;
        let mut rows = snapshot.apps.iter().filter(|app| self.app_id(app) == id);
        let app = rows.next().ok_or("Application absente. Relis apps.list.")?;
        if rows.next().is_some() {
            return Err("Identifiant ambigu.".into());
        }
        let selection = app
            .selection
            .clone()
            .ok_or("Application protégée ou indisponible.")?;
        let (_, destination) = columns()
            .enumerate()
            .find(|(i, d)| destination_id(*d) == target && available(snapshot, *i))
            .ok_or("Destination inconnue ou indisponible.")?;
        self.worker
            .as_ref()
            .ok_or("Détection indisponible.")?
            .request
            .send(Some(Change {
                selection,
                destination,
            }))
            .map_err(|_| "Détection interrompue.")?;
        self.pending = Some(format!("{}  ·  {}", app.name, destination.label()));
        Ok(())
    }

    pub(super) fn open(&mut self, focus: Option<&'static str>) {
        self.focus = focus;
        self.search.clear();
        self.filter = Filter::All;
        self.matches = None;
        self.reset_scroll = true;
        self.refresh();
    }

    pub(super) fn open_strip(&mut self, source: &'static str, app: String) {
        self.open(Some(source));
        self.search = app;
    }

    pub(super) fn refresh(&mut self) {
        self.notice = None;
        if let Some(worker) = &self.worker {
            let _ = worker.request.send(None);
        }
    }

    pub(super) fn update(&mut self, ctx: &Context) {
        if self.worker.is_none() {
            match Worker::start(ctx.clone()) {
                Ok(worker) => self.worker = Some(worker),
                Err(e) => {
                    self.notice = Some(Err(e.to_string()));
                    return;
                }
            }
        }
        // Never move a row or change the process underneath a pointer press.
        if ctx.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
            ctx.request_repaint_after(Duration::from_millis(40));
            return;
        }
        let reply = self.worker.as_ref().unwrap().updates.try_recv();
        let (action, result) = match reply {
            Ok(reply) => reply,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                self.worker = None;
                self.notice = Some(Err(
                    "La détection des applications a été interrompue.".into()
                ));
                return;
            }
        };
        let confirmation = if action { self.pending.take() } else { None };
        match result {
            Ok(mut snapshot) => {
                self.notice = snapshot.warning.take().map(Err).or_else(|| {
                    confirmation.map(|message| Ok(format!("Choix enregistré  ·  {message}")))
                });
                let paths: std::collections::HashSet<_> =
                    snapshot.apps.iter().map(|a| a.path.as_str()).collect();
                self.icons.retain(|path, _| paths.contains(path.as_str()));
                for app in &mut snapshot.apps {
                    self.icons.entry(app.path.clone()).or_insert_with(|| {
                        let pixels = app.icon.take()?;
                        let image = ColorImage::from_rgba_unmultiplied([32, 32], &pixels);
                        Some(ctx.load_texture("icône", image, TextureOptions::LINEAR))
                    });
                }
                self.replace_snapshot(snapshot);
            }
            Err(e) => self.notice = Some(Err(e)),
        }
        ctx.request_repaint();
    }

    pub(super) fn show(&mut self, ui: &mut Ui, r: Rect, mix: &Profile) {
        let palette = settings::colors(ui);
        let top = r.top();
        left(ui, r.left(), top + 23., "Applications", 23., TEXT);
        left(
            ui,
            r.left(),
            top + 54.,
            "Choisis la sortie de chaque application, même avant le premier son.",
            14.,
            palette.soft,
        );
        let find = box_at(r.right() - 274., top + 6., 274., 36.);
        let changed = ui
            .put(
                find,
                TextEdit::singleline(&mut self.search)
                    .hint_text("Rechercher une application…")
                    .margin(vec2(12., 8.))
                    .desired_width(find.width()),
            )
            .changed();
        let area = r.with_min_y(top + 79.).with_max_y(r.bottom() - 44.);
        let mut request = None;
        if let Some(snapshot) = &self.snapshot {
            if changed {
                self.matches = None;
            }
            let counts = self
                .matches
                .get_or_insert_with(|| Matches::new(snapshot, &self.search, self.filter));
            let mut x = r.left() + 155.;
            let mut next = self.filter;
            for (index, (filter, title, count, width)) in [
                (Filter::All, "Toutes", counts.total, 104.),
                (Filter::Playing, "En lecture", counts.playing, 132.),
                (Filter::Waiting, "En attente", counts.waiting, 132.),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = box_at(x, top + 6., width, 33.);
                if button(
                    ui,
                    ("app-filter", index),
                    rect,
                    &format!("{title}  ·  {count}"),
                    ACTION,
                    self.filter == filter,
                ) {
                    next = filter;
                }
                x += width + 6.;
            }
            if next != self.filter {
                self.filter = next;
                self.matches = Some(Matches::new(snapshot, &self.search, next));
                self.reset_scroll = true;
            }
            let matches = self.matches.as_ref().unwrap();
            let layout = Layout::new(area);
            layout.header(ui, mix, snapshot, self.focus);
            let list = area.with_min_y(area.top() + 64.);
            let reset = std::mem::take(&mut self.reset_scroll) || changed;
            ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
                if matches.rows.is_empty() {
                    let hint = if snapshot.apps.is_empty() {
                        "Aucune application détectée dans cette session."
                    } else if matches.total == 0 {
                        "Aucune application ne correspond à la recherche."
                    } else if self.filter == Filter::Waiting {
                        "Aucun routage en attente."
                    } else {
                        "Aucune application en lecture."
                    };
                    center(ui, list, hint, 15., palette.soft);
                    return;
                }
                let mut scroll = ScrollArea::vertical()
                    .id_salt("app-list")
                    .auto_shrink([false, false]);
                if reset {
                    scroll = scroll.vertical_scroll_offset(0.);
                }
                scroll.show_rows(ui, 65., matches.rows.len(), |ui, range| {
                    request = self.rows(ui, &layout, snapshot, &matches.rows[range]);
                });
            });
        } else {
            center(
                ui,
                area,
                if self.worker.is_some() {
                    "Recherche des applications en cours…"
                } else {
                    "Liste indisponible. Clique sur Actualiser pour réessayer."
                },
                15.,
                palette.soft,
            );
        }
        if let Some((message, change)) = request
            && let Some(worker) = &self.worker
            && worker.request.send(Some(change)).is_ok()
        {
            self.pending = Some(message);
            ui.ctx().request_repaint();
        }
        let status = r.with_min_y(r.bottom() - 38.);
        let (text, color) = if let Some(pending) = &self.pending {
            (pending.as_str(), palette.primary)
        } else if let Some(notice) = &self.notice {
            match notice {
                Ok(text) => (text.as_str(), palette.primary),
                Err(text) => (text.as_str(), RED),
            }
        } else if self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.available.contains(&false))
        {
            (
                "Certaines sorties RustMeeter sont absentes ou en double.",
                AMBER,
            )
        } else {
            (
                "Si le son ne suit pas, choisis « Par défaut » dans l’application concernée puis relance la lecture.",
                palette.soft,
            )
        };
        label(ui, status, text, 14., color);
    }

    fn rows(
        &self,
        ui: &mut Ui,
        layout: &Layout,
        snapshot: &Snapshot,
        indices: &[usize],
    ) -> Option<(String, Change)> {
        let mut request = None;
        for &index in indices {
            let app = &snapshot.apps[index];
            let (_, band) = ui.allocate_space(vec2(ui.available_width(), 65.));
            if !ui.is_rect_visible(band) {
                continue;
            }
            let icon = self.icons.get(&app.path).and_then(Option::as_ref);
            layout.application(ui, band, app, icon);
            for (i, dest) in columns().enumerate() {
                let cell = layout.cell(band, i).shrink2(vec2(3., 9.));
                let enabled =
                    self.pending.is_none() && available(snapshot, i) && app.selection.is_some();
                if route_button(ui, cell, app, dest, enabled)
                    && let Some(selection) = &app.selection
                {
                    let message = format!("{}  ·  {}", app.name, dest.label());
                    let change = Change {
                        selection: selection.clone(),
                        destination: dest,
                    };
                    request = Some((message, change));
                }
            }
        }
        request
    }
}

fn columns() -> impl Iterator<Item = Destination> {
    std::iter::once(Destination::Default).chain(endpoints::SOURCES.map(Destination::Ondes))
}

fn destination_id(d: Destination) -> &'static str {
    if d == Destination::Default {
        "default"
    } else {
        d.label()
    }
}

fn available(snapshot: &Snapshot, col: usize) -> bool {
    col == 0 || snapshot.available[col - 1]
}

fn label(ui: &Ui, r: Rect, text: &str, size: f32, color: Color32) {
    let mut job =
        text::LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(size), color);
    job.wrap = text::TextWrapping::truncate_at_width(r.width());
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(
        pos2(r.left(), r.center().y - galley.size().y / 2.),
        galley,
        color,
    );
}

struct Layout {
    area: Rect,
    output_x: f32,
    first: f32,
    width: f32,
}

impl Layout {
    fn new(area: Rect) -> Self {
        let output_x = area.left() + (area.width() * 0.225).clamp(207., 325.);
        let first = output_x + (area.width() * 0.155).clamp(144., 245.);
        Self {
            area,
            output_x,
            first,
            width: (area.right() - 18. - first) / COLS as f32,
        }
    }
    fn cell(&self, band: Rect, i: usize) -> Rect {
        box_at(
            self.first + i as f32 * self.width,
            band.top(),
            self.width,
            band.height(),
        )
    }
    fn header(&self, ui: &Ui, profile: &Profile, snapshot: &Snapshot, focus: Option<&str>) {
        let palette = settings::colors(ui);
        let band = self.area.with_max_y(self.area.top() + 54.);
        left(
            ui,
            band.left() + 14.,
            band.center().y,
            "APPLICATION",
            12.,
            palette.soft,
        );
        left(
            ui,
            self.output_x,
            band.center().y,
            "SORTIE UTILISÉE",
            12.,
            palette.soft,
        );
        for (i, dest) in columns().enumerate() {
            let rect = self.cell(band, i).shrink2(vec2(3., 0.));
            let focused = matches!(dest, Destination::Ondes(name) if Some(name) == focus);
            if focused {
                fill(ui, rect, 8, palette.primary.gamma_multiply(0.13));
            }
            let color = if !available(snapshot, i) {
                AMBER
            } else if focused {
                palette.primary
            } else {
                TEXT
            };
            clipped(ui, rect.translate(vec2(0., -10.)), dest.label(), 14., color);
            let sub = if !available(snapshot, i) {
                "Indisponible".to_string()
            } else {
                match dest {
                    Destination::Default => "Windows".into(),
                    Destination::Ondes(name) => track_label(profile, name),
                }
            };
            clipped(ui, rect.translate(vec2(0., 10.)), &sub, 12., palette.soft);
        }
    }
    fn application(&self, ui: &mut Ui, band: Rect, app: &App, icon: Option<&TextureHandle>) {
        let palette = settings::colors(ui);
        let band = band.with_max_x(self.area.right() - 13.);
        let cy = band.center().y;
        let x = band.left() + 14.;
        fill(ui, band, 10, palette.panel);
        let badge = box_at(x, cy - 15., 30., 30.);
        if let Some(icon) = icon {
            ui.painter().image(
                icon.id(),
                badge,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        } else {
            fill(ui, badge, 7, palette.line);
            center(
                ui,
                badge,
                &app.name.chars().take(1).collect::<String>().to_uppercase(),
                16.,
                TEXT,
            );
        }
        let title = box_at(x + 42., cy - 20., self.output_x - x - 53., 21.);
        label(ui, title, &app.name, 15., TEXT);
        let (status, color) = if app.selection.is_none() {
            ("Accès indisponible", AMBER)
        } else if app.waiting && !app.actual.is_empty() {
            ("Sortie indisponible", AMBER)
        } else if app.waiting {
            ("Au premier son", palette.secondary)
        } else if app.selected.is_none() {
            ("Réglage personnalisé", AMBER)
        } else if app.active {
            ("En lecture", palette.primary)
        } else if !app.actual.is_empty() {
            ("En pause", palette.soft)
        } else if matches!(app.selected, Some(Destination::Ondes(_))) {
            ("Dernier choix", palette.soft)
        } else if app.window {
            ("Ouverte", palette.soft)
        } else {
            ("Arrière-plan", palette.soft)
        };
        label(ui, title.translate(vec2(0., 21.)), status, 12., color);
        let mismatch = needs_restart_hint(app);
        let output = box_at(
            self.output_x,
            cy - 10.,
            self.first - self.output_x - 8.,
            20.,
        );
        label(
            ui,
            output.translate(vec2(0., if mismatch { -10. } else { 0. })),
            if app.actual.is_empty() {
                "Sans audio"
            } else {
                &app.actual
            },
            14.,
            if app.active { TEXT } else { palette.soft },
        );
        if mismatch {
            label(
                ui,
                output.translate(vec2(0., 11.)),
                "Relance la lecture",
                12.,
                AMBER,
            );
        }
        ui.interact(
            band.with_max_x(self.first),
            ui.id().with(("app-info", &app.path)),
            Sense::hover(),
        )
        .on_hover_text(format!("{}\n{}\n{}", app.path, app.actual, app.detail).trim());
    }
}

fn needs_restart_hint(app: &App) -> bool {
    // One executable can own streams on several Windows endpoints. The
    // catalogue joins their labels using " + ". Match whole labels only.
    app.active
        && matches!(app.selected, Some(Destination::Ondes(name))
        if !app.actual.split(" + ").any(|output| output == name))
}

fn track_label(profile: &Profile, name: &str) -> String {
    let Some(i) = profile
        .inputs
        .iter()
        .position(|n| n.as_deref().and_then(endpoints::identify) == Some(name))
    else {
        return "Sans piste".into();
    };
    let label = profile.labels[i].trim();
    if !label.is_empty() && label != name.trim_start_matches("RustMeeter ") {
        label.into()
    } else if let Some(cc) = korg_fader(profile, i) {
        format!("Tranche {}", cc + 1)
    } else {
        format!("Entrée {:02}", i + 1)
    }
}

fn route_button(ui: &mut Ui, rect: Rect, app: &App, dest: Destination, enabled: bool) -> bool {
    let palette = settings::colors(ui);
    let checked = app.selected == Some(dest);
    let active = enabled && !checked;
    let id = ui.id().with(("app-route", &app.path, dest.label()));
    let mut response = ui.interact(
        rect,
        id,
        if active {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if active {
        response = response.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hue = if dest == Destination::Default {
        palette.secondary
    } else {
        palette.primary
    };
    fill(
        ui,
        rect,
        7,
        if checked {
            hue.gamma_multiply(0.16)
        } else if active && response.hovered() {
            palette.line
        } else {
            palette.bg
        },
    );
    let c = rect.center();
    if checked {
        ui.painter().rect_stroke(
            rect,
            7,
            Stroke::new(1_f32, hue.gamma_multiply(0.6)),
            StrokeKind::Inside,
        );
        ui.painter().add(Shape::line(
            vec![c + vec2(-7., 0.), c + vec2(-2., 5.), c + vec2(7., -5.)],
            Stroke::new(2.4_f32, hue),
        ));
    } else if active && response.hovered() {
        center(ui, rect, dest.label(), 13., TEXT);
    } else {
        ui.painter().circle_stroke(
            c,
            5.,
            Stroke::new(
                1.3_f32,
                if enabled {
                    palette.soft.gamma_multiply(0.6)
                } else {
                    palette.line
                },
            ),
        );
    }
    focus(ui, &response, rect.expand(1.));
    response.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::Checkbox,
            enabled,
            checked,
            format!("{} · {}", app.name, dest.label()),
        )
    });
    response
        .on_hover_ui(|ui| {
            ui.label(format!("{}  ·  {}", app.name, dest.label()));
        })
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example(count: usize) -> Snapshot {
        Snapshot {
            available: [true; endpoints::SOURCES.len()],
            apps: (0..count)
                .map(|i| App {
                    name: format!("Éditeur {i}"),
                    path: format!(r"C:\Demo\Player-{i}.exe"),
                    icon: None,
                    active: i % 3 == 0,
                    window: true,
                    waiting: i % 3 == 1,
                    actual: String::new(),
                    outputs: vec![],
                    selected: Some(Destination::Default),
                    detail: String::new(),
                    selection: None,
                })
                .collect(),
            warning: None,
        }
    }

    fn frame(ctx: &Context, apps: &mut Applications, mix: &Profile, screen: Rect) -> FullOutput {
        ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    apps.show(ui, ui.max_rect(), mix);
                });
            },
        )
    }

    #[test]
    fn routing_filters_keep_the_original_indices_and_match_only_the_executable() {
        let s = example(14);
        let m = Matches::new(&s, "  pLaYeR-1 ", Filter::Waiting);
        assert_eq!((m.total, m.waiting, m.playing), (5, 3, 1));
        assert_eq!(m.rows, [1, 10, 13]);
        assert_eq!(Matches::new(&s, "ÉDITEUR 1", Filter::Playing).rows, [12]);
        assert!(Matches::new(&s, "Demo", Filter::All).rows.is_empty());
        assert_eq!(Matches::new(&s, "", Filter::All).rows.len(), 14);
    }

    #[test]
    fn an_active_stream_on_the_selected_bus_needs_no_restart() {
        let mut s = example(1);
        let app = &mut s.apps[0];
        let target = endpoints::SOURCES[0];
        app.selected = Some(Destination::Ondes(target));
        app.actual = format!("Sortie HDMI + {target}");
        assert!(!needs_restart_hint(app));
        app.actual.push_str(" 2");
        assert!(needs_restart_hint(app));
        app.active = false;
        assert!(!needs_restart_hint(app));
    }

    #[test]
    fn opening_a_track_clears_the_previous_filter_and_draws_only_visible_rows() {
        let ctx = Context::default();
        settings::install(&ctx, settings::Preferences::default());
        let mut apps = Applications {
            snapshot: Some(example(600)),
            filter: Filter::Waiting,
            ..Default::default()
        };
        let screen = box_at(0., 0., 948., 520.);
        let mix = Profile::default();
        let draw = frame(&ctx, &mut apps, &mix, screen);
        let names = draw.shapes.iter().filter(|item| matches!(&item.shape, Shape::Text(text) if text.galley.text().starts_with("Éditeur "))).count();
        assert!((1..=6).contains(&names));
        assert_eq!(apps.matches.as_ref().unwrap().rows.len(), 200);
        apps.open_strip(endpoints::SOURCES[0], "Player-3.exe".into());
        let _ = frame(&ctx, &mut apps, &mix, screen);
        assert_eq!(apps.matches.as_ref().unwrap().rows, [3]);
    }

    #[test]
    fn strip_icons_keep_snapshot_order_and_drop_stale_routes() {
        let a = endpoints::SOURCES[0];
        let b = endpoints::SOURCES[1];
        let input = format!("{}{a}", endpoints::LOOPBACK);
        let mut apps = Applications::default();
        let mut first = example(4);
        first.apps[1].outputs = vec![a, b];
        first.apps[2].outputs = vec![b];
        first.apps[3].outputs = vec![a, a];
        apps.replace_snapshot(first);
        assert_eq!(apps.strip_rows[0], [1, 3]);
        assert_eq!(apps.strip_rows[1], [1, 2]);
        assert!(apps.icons_on(Some(&input)).is_some());
        assert!(apps.icons_on(Some(a)).is_none());
        apps.replace_snapshot(example(1));
        assert!(apps.icons_on(Some(&input)).is_none());
        assert!(apps.strip_rows.iter().all(Vec::is_empty));
    }

    #[test]
    #[ignore = "Mesure locale des icônes de six entrées sans fenêtre ni périphériques"]
    fn bench_strip_lookups() {
        let inputs = endpoints::SOURCES.map(|s| format!("{}{s}", endpoints::LOOPBACK));
        for count in [60, 600] {
            let mut s = example(count);
            for (i, app) in s.apps.iter_mut().enumerate() {
                app.outputs.push(endpoints::SOURCES[i % inputs.len()]);
            }
            let mut apps = Applications::default();
            apps.replace_snapshot(s);
            let mut times = Vec::new();
            for i in 0..1100 {
                let start = Instant::now();
                for _ in 0..10 {
                    for input in &inputs {
                        std::hint::black_box(apps.icons_on(Some(input)));
                    }
                }
                if i >= 100 {
                    times.push(start.elapsed().as_nanos() / 10);
                }
            }
            times.sort_unstable();
            eprintln!(
                "{count} apps, 6 sources, 1000 x 10 (ns) p50={} p95={} p99={}",
                times[499], times[949], times[989]
            );
        }
    }

    #[test]
    #[ignore = "Mesure locale de la liste sans fenêtre ni périphériques"]
    fn measure_application_list() {
        let ctx = Context::default();
        settings::install(&ctx, settings::Preferences::default());
        let mix = Profile::default();
        for count in [60, 600] {
            let mut apps = Applications {
                snapshot: Some(example(count)),
                search: "PLAYER-".into(),
                ..Default::default()
            };
            let mut samples = Vec::new();
            for i in 0..330 {
                let start = Instant::now();
                drop(frame(&ctx, &mut apps, &mix, box_at(0., 0., 1080., 540.)));
                if i >= 30 {
                    samples.push(start.elapsed().as_micros());
                }
            }
            samples.sort_unstable();
            eprintln!(
                "{count} apps, 300 frames (us) p50={} p95={} p99={}",
                samples[149], samples[284], samples[296]
            );
        }
    }
}
