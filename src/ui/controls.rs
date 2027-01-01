use super::{
    BUS, Profile,
    settings::{Meter, Precision, colors, current},
};
use crate::midi::Action;
use eframe::egui::*;
use std::hash::Hash;
mod history;
pub(super) mod studio;
pub const TEXT: Color32 = Color32::from_rgb(242, 245, 248);
pub const AMBER: Color32 = Color32::from_rgb(255, 209, 128);
pub const RED: Color32 = Color32::from_rgb(255, 157, 159);
pub const FOCUS: Color32 = Color32::from_rgb(200, 229, 255);
pub const BORDER: Color32 = Color32::from_rgb(135, 149, 165);
pub const ACTION: Color32 = Color32::from_rgb(146, 200, 246);
pub const ON_ACTION: Color32 = Color32::from_rgb(16, 27, 37);

pub fn semibold(ui: &Ui, size: f32) -> FontId {
    let mut font = TextStyle::Heading.resolve(ui.style());
    font.size = size;
    font
}

pub fn focus(ui: &Ui, response: &Response, rect: Rect) {
    if response.has_focus() && !ui.input(|i| i.pointer.any_down()) {
        ui.painter()
            .rect_stroke(rect, 6, Stroke::new(2_f32, FOCUS), StrokeKind::Inside);
    }
}

pub fn selection_color(panel: Color32) -> Color32 {
    let tint = |a: u8, b: u8| (a as f32 * 0.12 + b as f32 * 0.88).round() as u8;
    Color32::from_rgb(
        tint(ACTION.r(), panel.r()),
        tint(ACTION.g(), panel.g()),
        tint(ACTION.b(), panel.b()),
    )
}

// Keep navigation independent of the user's two track and meter colors.
pub fn navigation(ui: &Ui, response: &Response, rect: Rect, active: bool, horizontal: bool) {
    let c = colors(ui);
    if active {
        fill(ui, rect, 8, selection_color(c.panel));
        let mark = if horizontal {
            Rect::from_center_size(
                rect.center_bottom() - vec2(0., 1.),
                vec2(rect.width() * 0.53, 2.),
            )
        } else {
            Rect::from_center_size(rect.left_center() + vec2(1., 0.), vec2(2., 21.))
        };
        fill(ui, mark, 1, ACTION);
    } else if response.hovered() {
        fill(ui, rect, 8, c.button);
    }
    focus(ui, response, rect.expand(1.));
}
pub fn box_at(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
pub fn fill(ui: &Ui, r: Rect, radius: u8, c: Color32) {
    ui.painter().rect_filled(r, radius, c);
}
pub fn rule(ui: &Ui, x: f32, x2: f32, y: f32) {
    ui.painter()
        .hline(x..=x2, y, Stroke::new(1_f32, colors(ui).line));
}
pub fn center(ui: &Ui, r: Rect, s: &str, size: f32, c: Color32) {
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        s,
        FontId::proportional(size),
        c,
    );
}
pub fn left(ui: &Ui, x: f32, y: f32, s: &str, size: f32, c: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        s,
        FontId::proportional(size),
        c,
    );
}
pub fn right(ui: &Ui, x: f32, y: f32, s: &str, size: f32, c: Color32) {
    ui.painter().text(
        pos2(x, y),
        Align2::RIGHT_CENTER,
        s,
        FontId::proportional(size),
        c,
    );
}
pub fn clipped(ui: &Ui, r: Rect, s: &str, size: f32, c: Color32) {
    label_in(ui, r, s, FontId::proportional(size), c);
}
fn label_in(ui: &Ui, r: Rect, s: &str, font: FontId, c: Color32) {
    let mut job = text::LayoutJob::simple_singleline(s.into(), font, c);
    job.wrap = text::TextWrapping::truncate_at_width(r.width() - 6.);
    let galley = ui.painter().layout_job(job);
    ui.painter()
        .galley(r.center() - galley.size() * 0.5, galley, c);
}
pub fn section(ui: &Ui, x: f32, y: f32, title: &str, count: &str, color: Color32) {
    let caption = ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        title,
        semibold(ui, 16.),
        TEXT,
    );
    let at = box_at(
        caption.right() + 9.,
        y - 10.,
        if count.len() > 2 { 46. } else { 23. },
        20.,
    );
    fill(ui, at, 5, colors(ui).button);
    ui.painter().text(
        at.center(),
        Align2::CENTER_CENTER,
        count,
        semibold(ui, 12.),
        color,
    );
}
pub fn button(ui: &mut Ui, id: impl Hash, r: Rect, title: &str, c: Color32, on: bool) -> bool {
    button_response(ui, id, r, title, c, on).clicked()
}

pub fn button_response(
    ui: &mut Ui,
    id: impl Hash,
    r: Rect,
    title: &str,
    c: Color32,
    on: bool,
) -> Response {
    let (response, fg) = button_face(ui, id, r, title, c, on);
    let size = if r.height() > 33. {
        14.
    } else if r.width() < 40. {
        12.
    } else {
        13.
    };
    let font = if on && r.width() >= 26. {
        semibold(ui, size)
    } else {
        FontId::proportional(size)
    };
    label_in(ui, r, title, font, fg);
    response
}

pub fn button_face(
    ui: &mut Ui,
    id: impl Hash,
    r: Rect,
    title: &str,
    c: Color32,
    on: bool,
) -> (Response, Color32) {
    let palette = colors(ui);
    let response = ui
        .interact(r, ui.id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let bg = if on {
        c
    } else if response.hovered() {
        palette.line
    } else {
        palette.button
    };
    let fg = if on {
        palette.dark
    } else if response.hovered() {
        TEXT
    } else {
        c
    };
    studio::key(ui, r, &response, bg, on);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title));
    focus(ui, &response, r.expand(1.));
    (response, fg)
}
pub fn panel_button(ui: &mut Ui, r: Rect, id: impl Hash) -> bool {
    let palette = colors(ui);
    let response = ui
        .interact(r, ui.id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    fill(
        ui,
        r,
        8,
        if response.hovered() {
            palette.line
        } else {
            palette.panel
        },
    );
    focus(ui, &response, r);
    response.clicked()
}

fn mute_button(ui: &mut Ui, id: impl Hash, r: Rect, muted: bool, label: &str) -> bool {
    let c = colors(ui);
    let action = if muted {
        "Rétablir le son"
    } else {
        "Couper le son"
    };
    let response = ui
        .interact(r, ui.id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(format!("{action} · {label}"));
    response.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::Checkbox,
            true,
            muted,
            format!("Son coupé · {label}"),
        )
    });
    studio::key(ui, r, &response, if muted { RED } else { c.button }, muted);
    let center = r.center();
    let point = |x, y| center + vec2(x, y);
    let ink = if muted { c.dark } else { TEXT };
    let stroke = Stroke::new(1.7_f32, ink);
    let speaker = [
        (-8., -3.),
        (-5., -3.),
        (-1., -6.),
        (-1., 6.),
        (-5., 3.),
        (-8., 3.),
    ];
    ui.painter().add(Shape::closed_line(
        speaker.map(|(x, y)| point(x, y)).to_vec(),
        stroke,
    ));
    if muted {
        for dir in [1., -1.] {
            ui.painter()
                .line_segment([point(3., -2.5 * dir), point(8., 2.5 * dir)], stroke);
        }
    } else {
        for radius in [4., 8.] {
            let arc = (0..=8)
                .map(|k| point(-1., 0.) + Vec2::angled((k as f32 - 4.) * 0.19) * radius)
                .collect();
            ui.painter().add(Shape::line(arc, stroke));
        }
    }
    focus(ui, &response, r.expand(1.));
    response.clicked()
}
pub fn device(d: &Option<String>, output: bool) -> String {
    let Some(s) = d else {
        return if output {
            "Choisir la sortie"
        } else {
            "Choisir la source"
        }
        .into();
    };
    let loopback = s.strip_prefix(crate::endpoints::LOOPBACK);
    if s.contains("Logitech PRO X") {
        return if loopback.is_some() {
            "PC · Logitech"
        } else {
            "Logitech PRO X"
        }
        .into();
    }
    if s.contains("Realtek(R)") {
        return if loopback.is_some() {
            "PC · Realtek"
        } else {
            "Realtek Audio"
        }
        .into();
    }
    if let Some(name) = loopback {
        return format!("PC · {}", name.strip_prefix("RustMeeter ").unwrap_or(name));
    }
    s.clone()
}
pub(super) fn db(g: f32, precision: Precision) -> String {
    if g <= -60. {
        return "−∞ dB".into();
    }
    let (value, digits) = match precision {
        Precision::Whole => (g.round(), 0),
        Precision::Tenth => ((g * 10.).round() / 10., 1),
    };
    let sign = if value > 0. {
        "+"
    } else if value < 0. {
        "-"
    } else {
        ""
    };
    format!("{sign}{:.*} dB", digits, value.abs())
}
fn volume_pos(g: f32) -> f32 {
    if g < -12. {
        (g + 60.) / 96.
    } else {
        (g + 12.) / 48. + 0.5
    }
}
fn volume_at(v: f32) -> f32 {
    let f = v.clamp(0., 1.);
    let g = if f < 0.5 {
        f * 96. - 60.
    } else {
        (f - 0.5) * 48. - 12.
    };
    (g * 10.).round() / 10.
}
// Cache small groups so a moving peak only retessellates the segments that
// change color. FrameCache evicts unused geometry after the next frame.
#[derive(Default)]
struct MeterPainter;

#[derive(Clone, Copy)]
struct Segments<'a> {
    scale: f32,
    rects: &'a [(Rect, Color32)],
}

impl Hash for Segments<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.scale.to_bits().hash(state);
        for (r, color) in self.rects {
            [r.min.x, r.min.y, r.max.x, r.max.y]
                .map(f32::to_bits)
                .hash(state);
            color.hash(state);
        }
    }
}

impl cache::ComputerMut<Segments<'_>, Shape> for MeterPainter {
    fn compute(&mut self, segments: Segments<'_>) -> Shape {
        // Plain filled rectangles need neither glyphs nor a disc atlas.
        let mut painter =
            epaint::Tessellator::new(segments.scale, Default::default(), [1, 1], vec![]);
        let mut mesh = Mesh::default();
        for &(rect, color) in segments.rects {
            painter.tessellate_rect(&epaint::RectShape::filled(rect, 1, color), &mut mesh);
        }
        Shape::Mesh(mesh.into())
    }
}

pub(super) fn meter(ui: &Ui, r: Rect, level: f32, vertical: bool) {
    let prefs = current(ui);
    let palette = prefs.colors();
    let fraction = if level > 0. {
        (1. + level.log10() / 3.).clamp(0., 1.)
    } else {
        0.
    };
    if prefs.meter == Meter::Solid {
        fill(ui, r, 1, palette.line);
        for (start, end, color) in [
            (0., 0.8, palette.primary),
            (0.8, 0.95, AMBER),
            (0.95, 1., RED),
        ] {
            if fraction <= start {
                break;
            }
            let end = fraction.min(end);
            let band = if vertical {
                r.with_min_y(r.bottom() - end * r.height())
                    .with_max_y(r.bottom() - start * r.height())
            } else {
                r.with_min_x(r.left() + start * r.width())
                    .with_max_x(r.left() + end * r.width())
            };
            fill(ui, band, 0, color);
        }
        return;
    }
    let n = if vertical {
        (r.height() / 5.) as usize
    } else {
        (r.width() / 5.) as usize
    };
    let segments = (0..n).map(|k| {
        let at = k as f32 / n as f32;
        let color = if at >= fraction {
            palette.line
        } else if at > 0.95 {
            RED
        } else if at > 0.8 {
            AMBER
        } else {
            palette.primary
        };
        let rect = if vertical {
            let h = r.height() / n as f32;
            box_at(r.left(), r.bottom() - h * (k + 1) as f32, r.width(), h - 1.)
        } else {
            let w = r.width() / n as f32;
            box_at(r.left() + w * k as f32, r.top(), w - 1., r.height())
        };
        (rect, color)
    });
    if !ui.clip_rect().contains_rect(r)
        || ui.painter().opacity() != 1.0
        || !ui.ctx().tessellation_options(|o| *o == Default::default())
    {
        ui.painter()
            .extend(segments.map(|(rect, color)| Shape::rect_filled(rect, 1, color)));
        return;
    }
    let scale = ui.ctx().pixels_per_point();
    let rects: Vec<_> = segments.collect();
    let shapes: Vec<_> = ui.memory_mut(|memory| {
        let cache = memory
            .caches
            .cache::<cache::FrameCache<Shape, MeterPainter>>();
        rects
            .chunks(8)
            .map(|rects| cache.get(Segments { scale, rects }))
            .collect()
    });
    ui.painter().extend(shapes);
}
fn fader(ui: &mut Ui, r: Rect, id: impl Hash, gain: &mut f32, hue: Color32, vertical: bool) {
    let prefs = current(ui);
    let palette = colors(ui);
    // The cap extends beyond the end stops. Keep the original gain mapping.
    let hit = if vertical { r.expand2(vec2(0., 3.)) } else { r };
    let resp = ui
        .interact(hit, ui.id().with(id), Sense::click_and_drag())
        .on_hover_cursor(if vertical {
            CursorIcon::ResizeVertical
        } else {
            CursorIcon::ResizeHorizontal
        });
    let radius = if vertical { 10. } else { 6. };
    let len = if vertical { r.height() } else { r.width() } - 2. * radius;
    if resp.double_clicked() {
        *gain = 0.
    } else if prefs.relative_drag {
        if resp.dragged()
            && let Some(origin) = ui.input(|input| input.pointer.press_origin())
            && let Some(p) = resp.interact_pointer_pos()
        {
            // Measure from the press, not the rounded value of the previous frame.
            let start = ui.data_mut(|data| {
                let position = data.get_temp_mut_or_insert_with(resp.id, || volume_pos(*gain));
                if resp.drag_started() {
                    *position = volume_pos(*gain);
                }
                *position
            });
            let delta = if vertical {
                origin.y - p.y
            } else {
                p.x - origin.x
            };
            *gain = volume_at(start + delta / len);
        }
    } else if (resp.dragged() || resp.clicked())
        && let Some(p) = resp.interact_pointer_pos()
    {
        let d = if vertical {
            r.bottom() - p.y
        } else {
            p.x - r.left()
        };
        *gain = volume_at((d - radius) / len);
    }
    resp.widget_info(|| WidgetInfo::slider(ui.is_enabled(), f64::from(*gain), "Volume en dB"));
    let fraction = volume_pos(*gain);
    let v = len * fraction;
    let x = r.center().x;
    let y = r.center().y;
    let hot = resp.hovered() || resp.dragged();
    if vertical {
        let base = r.bottom() - radius;
        let rail = box_at(x - 4., r.top() + radius, 8., len);
        fill(ui, rail.expand(1.), 5, palette.line);
        fill(ui, rail, 4, palette.dark);
        if v > 1. {
            fill(
                ui,
                box_at(x - 1.5, base - v, 3., v - 1.),
                2,
                hue.gamma_multiply(0.77),
            );
        }
        if prefs.show_scale {
            graduations(ui, x, base, len, hue);
        }
        studio::thumb(ui, pos2(x, base - v), hue, true, hot);
    } else {
        fill(
            ui,
            box_at(r.left() + radius, y - 2., len, 4.),
            2,
            palette.dark,
        );
        fill(ui, box_at(r.left() + radius, y - 2., v, 4.), 2, hue);
        studio::thumb(ui, pos2(r.left() + radius + v, y), hue, false, hot);
    }
    focus(ui, &resp, r);
}

fn graduations(ui: &Ui, x: f32, base: f32, len: f32, hue: Color32) {
    let palette = colors(ui);
    if len >= 240. {
        let tick = Stroke::new(1_f32, studio::tint(palette.line, palette.soft, 0.3));
        for i in (1..32).filter(|i| i % 4 != 0) {
            let y = base - len * i as f32 / 32.;
            ui.painter().extend([
                Shape::hline(x - 14. ..=x - 10., y, tick),
                Shape::hline(x + 10. ..=x + 14., y, tick),
            ]);
        }
    }
    for (stop, label) in [
        (12., "+12"),
        (6., "+6"),
        (0., "0"),
        (-6., "-6"),
        (-12., "-12"),
        (-24., "-24"),
        (-36., "-36"),
        (-48., "-48"),
        (-60., "−∞"),
    ] {
        let ty = base - len * volume_pos(stop);
        let major = stop == 0.;
        let color = if major { hue } else { palette.soft };
        if len >= 154. || (![6., -6., -36., -48.].contains(&stop) && (len >= 104. || stop != -24.))
        {
            right(ui, x - 26., ty, label, 11., color);
        }
        let tick = Stroke::new(
            if major { 2_f32 } else { 1_f32 },
            if major { hue } else { BORDER },
        );
        ui.painter().extend([
            Shape::hline(x - 17. ..=x - 9., ty, tick),
            Shape::hline(x + 9. ..=x + 17., ty, tick),
        ]);
    }
}

// A row of outputs is 142 points high. Mixed rows start at 200 points.
#[derive(Clone, Copy, PartialEq)]
enum StripSize {
    BusOnly,
    Compact,
    Medium,
    Tall,
}

impl StripSize {
    fn new(r: Rect) -> Self {
        match r.height() {
            ..180. => Self::BusOnly,
            ..232. => Self::Compact,
            ..300. => Self::Medium,
            _ => Self::Tall,
        }
    }

    fn header(self) -> f32 {
        match self {
            Self::BusOnly => 57.,
            Self::Compact => 44.,
            _ => 63.,
        }
    }
}

struct Level<'a> {
    gain: &'a mut f32,
    mute: bool,
    peak: f32,
    hue: Color32,
    history_height: f32,
}

impl Level<'_> {
    fn show(self, ui: &mut Ui, r: Rect, id: impl Hash, buttons_y: f32) {
        let x = r.left();
        let size = StripSize::new(r);
        let head = r.top() + size.header();
        let vertical = size == StripSize::Tall;
        let gain_text = db(*self.gain, current(ui).precision);
        let y = if size == StripSize::BusOnly {
            right(
                ui,
                r.right() - 10.,
                r.top() + 18.,
                &gain_text,
                14.,
                if self.mute { RED } else { TEXT },
            );
            head + (r.height() - 142.) * 0.5
        } else {
            let head = if self.history_height > 0. {
                head + self.history_height
            } else {
                rule(ui, x + 10., r.right() - 10., head);
                head
            };
            let y = if vertical {
                head + if r.height() >= 410. { 44. } else { 35. }
            } else {
                // Allow 20 points for the gain and 35 for the fader and meter.
                head + 20. + (buttons_y - head - 55.) * 0.6
            };
            studio::readout(
                ui,
                box_at(x, head, r.width(), y - head),
                &gain_text,
                if self.mute { RED } else { self.hue },
            );
            y
        };
        let (slider, scale) = if vertical {
            let cx = r.center().x;
            let h = buttons_y - 8. - y;
            (
                box_at(cx - 25., y, 50., h),
                box_at(cx + 31., y + 10., 9., h - 20.),
            )
        } else {
            (
                box_at(x + 10., y, r.width() - 20., 23.),
                box_at(x + 11., y + 29., r.width() - 22., 6.),
            )
        };
        fader(ui, slider, id, self.gain, self.hue, vertical);
        if vertical {
            fill(ui, scale.expand(3.), 4, colors(ui).dark);
        }
        meter(ui, scale, self.peak, vertical);
    }
}

pub(super) enum ChannelAction {
    Settings,
    Applications(&'static str, String),
}

#[derive(Default)]
pub(super) struct Connections<'a> {
    pub inputs: &'a [String],
    pub opened: Option<([bool; 8], [bool; 8])>,
}

fn activity(ui: &Ui, r: Rect, hue: Color32) {
    let mid = r.center();
    for (x, height) in [(-4., 7.), (0., 14.), (4., 10.)] {
        fill(
            ui,
            Rect::from_center_size(mid + vec2(x, 0.), vec2(2., height)),
            1,
            hue,
        );
    }
}

fn route_block(
    ports: &Connections<'_>,
    i: usize,
    j: usize,
    configured: bool,
    input_enabled: bool,
    output_enabled: bool,
) -> Option<&'static str> {
    if !configured {
        Some("Choisir une sortie")
    } else if let Some((inputs, outputs)) = &ports.opened {
        if !inputs[i] {
            Some("Entrée non ouverte")
        } else if !outputs[j] {
            Some("Sortie non ouverte")
        } else if !input_enabled {
            Some("Entrée coupée ou hors solo")
        } else if !output_enabled {
            Some("Sortie coupée")
        } else {
            None
        }
    } else {
        Some("Mix en veille")
    }
}

pub(super) fn channel(
    ui: &mut Ui,
    r: Rect,
    i: usize,
    p: &mut Profile,
    peak: f32,
    ports: &Connections<'_>,
    applications: &super::applications::Applications,
) -> Option<ChannelAction> {
    let palette = colors(ui);
    let solo = p.channels.iter().any(|c| c.solo);
    let ch = &mut p.channels[i];
    let x = r.left();
    let w = r.width();
    let top = r.top();
    let bottom = r.bottom();
    let active = p.inputs[i].is_some();
    let linked = active && ports.inputs.contains(p.inputs[i].as_ref().unwrap());
    let signal = peak > 0.001 && ports.opened.as_ref().is_some_and(|(inputs, _)| inputs[i]);
    let hue = if !active {
        palette.soft
    } else if p.inputs[i]
        .as_deref()
        .is_some_and(|s| s.starts_with(crate::endpoints::LOOPBACK))
    {
        palette.secondary
    } else {
        palette.primary
    };
    let narrow = w < 137.;
    studio::strip(ui, r, palette, hue, active, ch.mute);
    let size = StripSize::new(r);
    let short = size == StripSize::Compact;
    let title_y = top + if short { 14. } else { 20. };
    let icons = if current(ui).show_apps {
        applications.icons_on(p.inputs[i].as_deref())
    } else {
        None
    };
    let split = top + if short { 24. } else { 31. };
    let mut rtop = box_at(x + 2., top + 2., w - 4., size.header() - 3.);
    if icons.is_some() {
        rtop.max.y = split;
    }
    let choose = ui
        .interact(rtop, ui.id().with(("settings", i)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(
            p.inputs[i]
                .as_deref()
                .unwrap_or("Choisir un périphérique et régler les effets"),
        );
    if choose.hovered() {
        fill(ui, rtop, 6, palette.line)
    }
    focus(ui, &choose, rtop);
    let tight = w < 125.;
    let number = if tight {
        box_at(x + 5., title_y - 10., 20., 21.)
    } else {
        box_at(x + 8., title_y - 10., 23., 21.)
    };
    fill(
        ui,
        number,
        5,
        if signal {
            hue
        } else {
            hue.gamma_multiply(0.13)
        },
    );
    center(
        ui,
        number,
        &format!("{:02}", i + 1),
        12.,
        if signal { palette.dark } else { hue },
    );
    let title = box_at(
        number.right(),
        title_y - 14.,
        r.right() - number.right() - 16.,
        28.,
    );
    label_in(
        ui,
        title,
        &p.labels[i],
        semibold(
            ui,
            if tight {
                12.
            } else if narrow {
                13.
            } else {
                15.
            },
        ),
        if active { TEXT } else { palette.soft },
    );
    if signal {
        activity(ui, box_at(r.right() - 19., title_y - 9., 16., 18.), hue);
    } else {
        right(ui, r.right() - 10., title_y, "›", 19., palette.soft);
    }
    choose.widget_info(|| {
        WidgetInfo::labeled(
            WidgetType::Button,
            ui.is_enabled(),
            format!(
                "Réglages · {}{}",
                p.labels[i],
                if signal { " · Signal en entrée" } else { "" }
            ),
        )
    });
    let mut action = choose.clicked().then_some(ChannelAction::Settings);
    if let Some(icons) = icons {
        let row = box_at(x + 4., split, w - 8., top + size.header() - split - 1.);
        if let Some(clicked) = icons.show(ui, row, i) {
            action = Some(clicked);
        }
    } else {
        let mut detail = device(&p.inputs[i], false);
        let mut ink = if active && !linked {
            AMBER
        } else {
            palette.soft
        };
        // Keep a distinct device name visible. If the two names coincide,
        // use the spare line to explain what the saved sends currently do.
        if active && linked && detail == p.labels[i] && ports.opened.is_none() {
            detail = if ch.mute { "Son coupé" } else { "En veille" }.into();
            if ch.mute {
                ink = RED;
            }
        } else if active
            && detail == p.labels[i]
            && let Some((inputs, outputs)) = &ports.opened
        {
            detail.clear();
            if !inputs[i] {
                detail.push_str("Entrée non ouverte");
                ink = AMBER;
            } else if ch.mute || ch.gain <= -60. || (solo && !ch.solo) {
                detail.push_str("Son coupé");
                ink = RED;
            } else {
                for (j, name) in BUS.iter().enumerate() {
                    if ch.routes[j] && outputs[j] && !p.buses[j].mute && p.buses[j].gain > -60. {
                        detail.push_str(if detail.is_empty() { "→ " } else { " · " });
                        detail.push_str(name);
                    }
                }
                if detail.is_empty() {
                    detail.push_str("Aucune sortie");
                    ink = AMBER;
                }
            }
        }
        clipped(
            ui,
            box_at(x + 2., top + if short { 21. } else { 33. }, w - 4., 24.),
            &detail,
            if narrow { 11. } else { 13. },
            ink,
        );
    }
    let buttons_y = bottom - if short { 96. } else { 110. };
    let button_h = if short { 24. } else { 29. };
    let history_height = history::height(r);
    if history_height > 0. {
        let scope = box_at(x + 9., top + size.header(), w - 18., history_height);
        let source = p.inputs[i]
            .as_deref()
            .filter(|_| ports.opened.is_some_and(|(inputs, _)| inputs[i]));
        history::show(ui, scope, i, source, peak, if ch.mute { RED } else { hue });
        ui.interact(scope, ui.id().with(("history", i)), Sense::hover())
            .on_hover_text("Niveau d’entrée sur 2,4 s · avant le volume et la coupure");
    }
    Level {
        gain: &mut ch.gain,
        mute: ch.mute,
        peak,
        hue,
        history_height,
    }
    .show(ui, r, Action::Gain(i), buttons_y);
    let pad = if w < 115. { 6. } else { 8. };
    let bw = (w - 2. * pad - 5.) / 2.;
    if mute_button(
        ui,
        Action::Mute(i),
        box_at(x + pad, buttons_y, bw, button_h),
        ch.mute,
        &p.labels[i],
    ) {
        ch.mute ^= true
    }
    if button(
        ui,
        Action::Solo(i),
        box_at(x + pad + bw + 5., buttons_y, bw, button_h),
        "Solo",
        if ch.solo { AMBER } else { TEXT },
        ch.solo,
    ) {
        ch.solo ^= true
    }
    let routes_y = bottom - if short { 62. } else { 65. };
    rule(
        ui,
        x + pad,
        r.right() - pad,
        (buttons_y + button_h + routes_y) * 0.5,
    );
    let step = (w - 2. * pad + 3.) / 4.;
    for (j, name) in BUS.iter().enumerate() {
        let on = ch.routes[j];
        let c = if j < 5 {
            palette.primary
        } else {
            palette.secondary
        };
        let rt = box_at(
            x + pad + step * (j % 4) as f32,
            routes_y + (j / 4) as f32 * 29.,
            step - 3.,
            25.,
        );
        let output = &p.outputs[j];
        let bus = p.buses[j];
        let blocked = route_block(
            ports,
            i,
            j,
            output.is_some(),
            !ch.mute && ch.gain > -60. && (!solo || ch.solo),
            !bus.mute && bus.gain > -60.,
        );
        let paused = on && blocked.is_some() && ports.opened.is_some();
        let route = button_response(
            ui,
            Action::Route(i, j),
            rt,
            name,
            if paused {
                AMBER
            } else if on {
                c
            } else {
                palette.soft
            },
            on && !paused,
        );
        if paused {
            ui.painter()
                .rect_stroke(rt, 6, Stroke::new(1_f32, AMBER), StrokeKind::Inside);
        }
        let state = if !on {
            "Envoi désactivé"
        } else {
            blocked.unwrap_or("Envoi autorisé")
        };
        let description = || {
            format!(
                "{} → {name} · {}\n{state}",
                p.labels[i],
                device(output, true)
            )
        };
        route.widget_info(|| {
            WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), on, description())
        });
        if route
            .on_hover_ui(|ui| {
                ui.label(description());
            })
            .clicked()
        {
            ch.routes[j] ^= true;
        }
    }
    action
}

// A bus row uses the same gain, meter, mute and mono controls as a grid cell.
// The title is the only settings target, including when a device is missing.
pub(super) fn bus_row(
    ui: &mut Ui,
    r: Rect,
    i: usize,
    p: &mut Profile,
    peak: f32,
    available: &[String],
) -> bool {
    let palette = colors(ui);
    let output = &p.outputs[i];
    let connected = output.as_ref().is_some_and(|s| available.contains(s));
    let hue = if i < 5 {
        palette.primary
    } else {
        palette.secondary
    };
    let bus = &mut p.buses[i];
    let header = box_at(r.left() + 6., r.top() + 1., r.width() - 12., 24.);
    let hit = ui
        .interact(header, ui.id().with(("outs", i)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(
            output
                .as_deref()
                .unwrap_or("Affecter un périphérique à cette sortie"),
        );
    if hit.hovered() {
        fill(ui, header, 6, palette.button)
    }
    focus(ui, &hit, header);
    let active = connected && peak > 0.001;
    let ink = if output.is_some() { hue } else { palette.soft };
    let badge = Rect::from_center_size(header.left_center() + vec2(16., 1.), vec2(25., 19.));
    fill(
        ui,
        badge,
        5,
        if active {
            ink
        } else {
            ink.gamma_multiply(0.12)
        },
    );
    ui.painter().text(
        badge.center(),
        Align2::CENTER_CENTER,
        BUS[i],
        semibold(ui, 12.),
        if active { palette.dark } else { ink },
    );
    let name = header
        .shrink2(vec2(0., 1.))
        .with_min_x(header.left() + 32.)
        .with_max_x(header.right() - 78.);
    clipped(
        ui,
        name,
        &device(output, true),
        13.,
        match (output.is_some(), connected) {
            (true, false) => AMBER,
            (true, true) => TEXT,
            _ => palette.soft,
        },
    );
    ui.painter().text(
        header.right_center() - vec2(6., 0.),
        Align2::RIGHT_CENTER,
        db(bus.gain, current(ui).precision),
        semibold(ui, 13.),
        if bus.mute { RED } else { ink },
    );
    let cy = (header.bottom() + r.bottom()) * 0.5;
    let slider = box_at(header.left() + 6., cy - 15., header.width() - 100., 21.);
    fader(
        ui,
        slider,
        Action::Master(i),
        &mut bus.gain,
        if connected { hue } else { palette.soft },
        false,
    );
    meter(
        ui,
        box_at(slider.left(), cy + 8., slider.width(), 5.),
        peak,
        false,
    );
    if mute_button(
        ui,
        Action::BusMute(i),
        box_at(header.right() - 86., cy - 14., 32., 28.),
        bus.mute,
        BUS[i],
    ) {
        bus.mute ^= true;
    }
    if button(
        ui,
        Action::BusMono(i),
        box_at(header.right() - 49., cy - 14., 46., 28.),
        "Mono",
        if bus.mono { hue } else { palette.soft },
        bus.mono,
    ) {
        bus.mono ^= true;
    }
    rule(ui, r.left() + 12., r.right() - 12., r.bottom() - 0.5);
    hit.clicked()
}

pub fn master(
    ui: &mut Ui,
    r: Rect,
    i: usize,
    p: &mut Profile,
    peak: f32,
    available: &[String],
) -> bool {
    let palette = colors(ui);
    let x = r.left();
    let y = r.top();
    let w = r.width();
    let bus = &mut p.buses[i];
    let hue = if i < 5 {
        palette.primary
    } else {
        palette.secondary
    };
    let set = p.outputs[i].is_some();
    let active = set && available.contains(p.outputs[i].as_ref().unwrap());
    studio::strip(ui, r, palette, hue, set, bus.mute);
    let size = StripSize::new(r);
    let hit = ui
        .interact(
            box_at(x, y, w, size.header()),
            ui.id().with(("outs", i)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(
            p.outputs[i]
                .as_deref()
                .unwrap_or("Affecter un périphérique à cette sortie"),
        );
    if hit.hovered() {
        fill(ui, hit.rect, 9, palette.line)
    }
    focus(ui, &hit, hit.rect);
    let short = size == StripSize::Compact;
    let title_y = y + if short { 14. } else { 18. };
    if active && peak > 0.001 {
        fill(ui, box_at(x + 2., title_y - 7., 2., 14.), 1, hue);
    }
    if size == StripSize::BusOnly {
        ui.painter().text(
            pos2(x + 11., title_y),
            Align2::LEFT_CENTER,
            BUS[i],
            semibold(ui, 16.),
            hue,
        );
    } else {
        left(
            ui,
            x + 11.,
            title_y,
            &format!("Sortie {}", BUS[i]),
            15.,
            hue,
        );
        right(ui, r.right() - 10., title_y, "›", 19., palette.soft);
    }
    clipped(
        ui,
        box_at(x + 2., y + if short { 21. } else { 31. }, w - 4., 23.),
        &device(&p.outputs[i], true),
        if w < 137. { 11. } else { 13. },
        if set && !active { AMBER } else { palette.soft },
    );
    let buttons_y = r.bottom() - 38.;
    Level {
        gain: &mut bus.gain,
        mute: bus.mute,
        peak,
        hue: if set { hue } else { palette.soft },
        history_height: 0.,
    }
    .show(ui, r, Action::Master(i), buttons_y);
    let bw = (w - 21.) / 2.;
    if mute_button(
        ui,
        Action::BusMute(i),
        box_at(x + 8., buttons_y, bw, 28.),
        bus.mute,
        BUS[i],
    ) {
        bus.mute ^= true
    }
    if button(
        ui,
        Action::BusMono(i),
        box_at(x + 13. + bw, buttons_y, bw, 28.),
        "Mono",
        if bus.mono { hue } else { palette.soft },
        bus.mono,
    ) {
        bus.mono ^= true
    }
    hit.clicked()
}

#[cfg(test)]
mod tests {
    use super::super::settings::{Preferences, install};
    use super::*;

    #[test]
    #[ignore = "Mesure locale du rendu egui sans fenêtre ni périphériques"]
    fn bench_meters_and_scales() {
        use std::{hint::black_box, time::Instant};

        const WARMUP: usize = 100;
        const SAMPLES: usize = 2000;
        let ctx = Context::default();
        install(&ctx, Preferences::default());
        let mut paint = Vec::with_capacity(SAMPLES);
        let mut total = Vec::with_capacity(SAMPLES);
        for frame in 0..WARMUP + SAMPLES {
            let start = Instant::now();
            let output = ctx.run(RawInput::default(), |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    for i in 0..16 {
                        let x = 70. + (i % 8) as f32 * 145.;
                        let y = 30. + (i / 8) as f32 * 240.;
                        let peak = ((frame + i * 7) % 101) as f32 / 100.;
                        meter(ui, box_at(x + 24., y, 5., 200.), peak, true);
                        graduations(ui, x, y + 200., 200., ACTION);
                    }
                });
            });
            let elapsed = start.elapsed();
            black_box(ctx.tessellate(output.shapes, output.pixels_per_point));
            if frame >= WARMUP {
                paint.push(elapsed.as_nanos());
                total.push(start.elapsed().as_nanos());
            }
        }
        for (stage, mut times) in [("paint", paint), ("paint+tessellation", total)] {
            times.sort_unstable();
            let percentile = |p: usize| times[(SAMPLES * p / 100) - 1];
            eprintln!(
                "16 meters {stage} n={SAMPLES} ns p50={} p95={} p99={} max={} >16ms={}",
                percentile(50),
                percentile(95),
                percentile(99),
                times[SAMPLES - 1],
                times.iter().filter(|&&ns| ns > 16_000_000).count()
            );
        }
    }

    #[test]
    fn segmented_meters_preserve_order_geometry_and_peak_colors() {
        let ctx = Context::default();
        let prefs = Preferences::default();
        install(&ctx, prefs);
        let palette = prefs.colors();
        for vertical in [true, false] {
            let bounds = if vertical {
                box_at(20., 20., 5., 200.)
            } else {
                box_at(20., 20., 200., 5.)
            };
            for (scale, level) in [(1., 0.), (1., 1.), (1.25, 1.), (1.25, 0.), (1.25, 0.)] {
                ctx.set_pixels_per_point(scale);
                let output = ctx.run(RawInput::default(), |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        meter(ui, bounds, level, vertical);
                    });
                });
                let mut expected_mesh = Mesh::default();
                let mut painter = epaint::Tessellator::new(
                    output.pixels_per_point,
                    Default::default(),
                    [1, 1],
                    vec![],
                );
                for k in 0..40 {
                    let offset = k as f32 * 5.;
                    let expected = if vertical {
                        box_at(20., 215. - offset, 5., 4.)
                    } else {
                        box_at(20. + offset, 20., 4., 5.)
                    };
                    let color = match k {
                        _ if level == 0. => palette.line,
                        0..=32 => palette.primary,
                        33..=38 => AMBER,
                        _ => RED,
                    };
                    painter.tessellate_rect(
                        &epaint::RectShape::filled(expected, 1, color),
                        &mut expected_mesh,
                    );
                }
                let meshes = ctx.tessellate(output.shapes, output.pixels_per_point);
                assert_eq!(meshes.len(), 1);
                let epaint::Primitive::Mesh(actual) = &meshes[0].primitive else {
                    panic!("missing meter mesh")
                };
                assert_eq!(actual, &expected_mesh);
            }
        }
    }

    #[test]
    fn gain_readout_fits_the_smallest_and_largest_strips() {
        let ctx = Context::default();
        install(&ctx, Preferences::default());
        for height in [23., 35., 44.] {
            let rect = box_at(16., 16., 108., height);
            for value in [-60., -59.9, 0., 12.] {
                let output = ctx.run(RawInput::default(), |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        studio::readout(ui, rect, &db(value, Precision::Tenth), RED);
                    });
                });
                let text = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        Shape::Text(t) => Some(t),
                        _ => None,
                    })
                    .unwrap();
                assert!(text.galley.text().ends_with("dB"));
                assert!(!text.galley.elided);
                assert!(rect.contains_rect(Rect::from_min_size(text.pos, text.galley.size())));
            }
        }
    }

    #[test]
    fn full_scale_keeps_all_gain_labels() {
        let ctx = Context::default();
        let output = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                graduations(ui, 70., 230., 200., ACTION);
            });
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        assert_eq!(
            labels,
            ["+12", "+6", "0", "-6", "-12", "-24", "-36", "-48", "−∞"]
        );
    }

    fn pointer(input: Rect, output: Rect, p: &mut Profile) -> impl FnMut(f32, f32) -> (bool, bool) {
        let ctx = Context::default();
        let mut frame = move |events: Vec<Event>| {
            let mut selected = (false, false);
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(box_at(0., 0., 1000., 700.)),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        selected.0 = channel(
                            ui,
                            input,
                            0,
                            p,
                            0.,
                            &Connections::default(),
                            &Default::default(),
                        )
                        .is_some();
                        selected.1 = master(ui, output, 0, p, 0., &[]);
                    });
                },
            );
            selected
        };
        frame(vec![]);
        move |x, y| {
            let pos = pos2(x, y);
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos), button(true)]);
            frame(vec![button(false)])
        }
    }

    #[test]
    fn wide_bus_title_mute_and_mono_targets_are_independent() {
        let ctx = Context::default();
        let mut p = Profile::default();
        let original = p.buses[0].gain;
        {
            let mut frame = |events| {
                let mut selected = false;
                let _ = ctx.run(
                    RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            selected = bus_row(ui, box_at(20., 20., 268., 60.), 0, &mut p, 0., &[]);
                        });
                    },
                );
                selected
            };
            frame(vec![]);
            let mut press = |x, y| {
                let pos = pos2(x, y);
                let key = |pressed| Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                };
                frame(vec![Event::PointerMoved(pos), key(true)]);
                frame(vec![key(false)])
            };
            assert!(press(75., 30.));
            assert!(!press(211., 62.));
            assert!(!press(253., 62.));
        }
        assert_eq!(p.buses[0].gain, original);
        assert!(p.buses[0].mute && p.buses[0].mono);
        assert!(p.buses[1..].iter().all(|b| !b.mute && !b.mono));
    }

    #[test]
    fn pointer_settings_mute_route_and_output() {
        let mut p = Profile::default();
        {
            let mut click = pointer(
                box_at(20., 20., 150., 410.),
                box_at(20., 455., 150., 142.),
                &mut p,
            );
            assert_eq!(click(53., 46.), (true, false));
            click(45., 332.);
            click(45., 377.);
            click(50., 571.);
        }
        assert!(p.channels[0].mute);
        assert!(!p.channels[0].routes[0]);
        assert!(p.buses[0].mute);
    }

    #[test]
    fn compact_input_and_tall_bus_keep_separate_targets() {
        let mut p = Profile::default();
        {
            let mut click = pointer(
                box_at(20., 20., 108., 200.),
                box_at(140., 20., 108., 300.),
                &mut p,
            );
            assert_eq!(click(45., 35.), (true, false));
            assert_eq!(click(194., 35.), (false, true));
            assert_eq!(click(74., 98.), (false, false));
            click(48., 136.);
            click(100., 136.);
            for y in [170., 199.] {
                for x in [37., 62., 86., 111.] {
                    click(x, y);
                }
            }
            assert_eq!(click(194., 128.), (false, false));
            click(170., 296.);
            click(218., 296.);
        }
        assert_eq!(p.channels[0].gain, -12.);
        assert!(p.channels[0].mute && p.channels[0].solo);
        assert_eq!(
            p.channels[0].routes,
            [false, true, true, true, true, true, true, true]
        );
        assert_eq!(p.buses[0].gain, 12.);
        assert!(p.buses[0].mute && p.buses[0].mono);
    }

    #[test]
    fn a_saved_send_does_not_imply_an_open_audio_path() {
        let mut ports = Connections::default();
        assert_eq!(
            route_block(&ports, 0, 5, true, true, true),
            Some("Mix en veille")
        );
        let mut outputs = [true; 8];
        outputs[5] = false;
        ports.opened = Some(([true; 8], outputs));
        assert_eq!(
            route_block(&ports, 0, 5, true, true, true),
            Some("Sortie non ouverte")
        );
        assert_eq!(
            route_block(&ports, 1, 0, false, true, true),
            Some("Choisir une sortie")
        );
        assert_eq!(
            route_block(&ports, 1, 0, true, false, true),
            Some("Entrée coupée ou hors solo")
        );
        assert_eq!(
            route_block(&ports, 1, 0, true, true, false),
            Some("Sortie coupée")
        );
        assert_eq!(route_block(&ports, 1, 0, true, true, true), None);
    }

    #[test]
    fn narrow_strip_keeps_every_send_label_legible() {
        let ctx = Context::default();
        let mut p = Profile::default();
        let output = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                channel(
                    ui,
                    box_at(20., 20., 108., 200.),
                    0,
                    &mut p,
                    0.,
                    &Connections::default(),
                    &Default::default(),
                );
            });
        });
        let mut labels = Vec::new();
        for item in output.shapes {
            if let Shape::Text(text) = item.shape
                && BUS.contains(&text.galley.text())
            {
                assert!(!text.galley.elided, "{}", text.galley.text());
                labels.push(text.galley.text().to_owned());
            }
        }
        assert_eq!(labels, BUS);
    }

    #[test]
    fn fader_scale_roundtrip() {
        for n in -600..=120 {
            let g = n as f32 / 10.;
            assert_eq!(super::volume_at(super::volume_pos(g)), g);
        }
    }

    #[test]
    fn gain_labels_keep_silence_and_never_show_signed_zero() {
        assert_eq!(db(-60., Precision::Whole), "−∞ dB");
        assert_eq!(db(-0.4, Precision::Whole), "0 dB");
        assert_eq!(db(0.1, Precision::Whole), "0 dB");
        assert_eq!(db(-0.4, Precision::Tenth), "-0.4 dB");
        assert_eq!(db(1.7, Precision::Whole), "+2 dB");
        assert_eq!(db(1.7, Precision::Tenth), "+1.7 dB");
    }

    #[test]
    fn relative_faders_ignore_single_click_and_drag_from_the_current_level() {
        for vertical in [false, true] {
            let ctx = Context::default();
            let mut prefs = Preferences::default();
            assert!(!prefs.relative_drag);
            prefs.relative_drag = true;
            install(&ctx, prefs);
            let mut gain = -12.;
            let mut frame = |events| {
                let _ = ctx.run(
                    RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            // 96 points of travel on either axis after thumb margins.
                            fader(
                                ui,
                                box_at(20., 20., 108., 116.),
                                "test",
                                &mut gain,
                                TEXT,
                                vertical,
                            );
                        });
                    },
                );
                gain
            };
            let press = |pos, pressed| Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            };
            let origin = pos2(42., 100.);
            let step = if vertical {
                vec2(0., -12.)
            } else {
                vec2(12., 0.)
            };
            frame(vec![]);
            frame(vec![Event::PointerMoved(origin), press(origin, true)]);
            assert_eq!(frame(vec![press(origin, false)]), -12.);
            frame(vec![press(origin, true)]);
            assert_eq!(frame(vec![Event::PointerMoved(origin + step)]), -6.);
            assert_eq!(frame(vec![Event::PointerMoved(origin - step)]), -24.);
            assert_eq!(frame(vec![press(origin - step, false)]), -24.);
        }
    }
}
