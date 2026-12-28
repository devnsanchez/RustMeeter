use super::*;
use std::hash::Hash;

pub(super) fn hit(ui: &mut Ui, key: impl Hash, rect: Rect, label: &str) -> Response {
    let response = interact(ui, key, rect);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    response
}

fn interact(ui: &mut Ui, key: impl Hash, rect: Rect) -> Response {
    let response = ui
        .interact(rect, ui.id().with(key), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if response.has_focus() && !ui.input(|i| i.pointer.any_down()) {
        ui.painter().rect_stroke(
            rect.expand(2.),
            7,
            Stroke::new(1.5_f32, TEXT),
            StrokeKind::Outside,
        );
    }
    response
}

pub(super) fn check(ui: &Ui, at: Pos2, color: Color32) {
    ui.painter().add(Shape::line(
        vec![at + vec2(-5., 0.), at + vec2(-1.5, 3.5), at + vec2(5., -4.)],
        Stroke::new(1.9_f32, color),
    ));
}

pub(super) fn row(ui: &Ui, r: Rect, title: &str, description: &str) {
    let c = colors(ui);
    let x = r.left() + 21.;
    let y = r.center().y;
    left(ui, x, y - 10., title, 16., TEXT);
    left(ui, x, y + 12., description, 13.5, c.soft);
}

pub(super) fn toggle(ui: &mut Ui, r: Rect, title: &str, description: &str, value: &mut bool) {
    let c = colors(ui);
    let response = interact(ui, title, r.shrink(3.));
    if response.clicked() {
        *value = !*value;
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, *value, title));
    row(ui, r, title, description);
    let track = box_at(r.right() - 63., r.center().y - 12., 42., 24.);
    fill(ui, track, 12, if *value { ACTION } else { c.line });
    if response.hovered() {
        ui.painter().rect_stroke(
            track.expand(2.),
            14,
            Stroke::new(1_f32, c.soft),
            StrokeKind::Outside,
        );
    }
    let at = track.center() + vec2(if *value { 9. } else { -9. }, 0.);
    ui.painter()
        .circle_filled(at, 8.5, if *value { ON_ACTION } else { TEXT });
}

pub(super) fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    r: Rect,
    title: &str,
    description: &str,
    value: &mut T,
    choices: &[(T, &str)],
) {
    let c = colors(ui);
    row(ui, r, title, description);
    let w = 92.;
    let total = w * choices.len() as f32;
    let group = box_at(r.right() - 21. - total, r.center().y - 19., total, 38.);
    fill(ui, group, 8, c.dark);
    for (i, &(candidate, label)) in choices.iter().enumerate() {
        let rect = box_at(group.left() + i as f32 * w, group.top(), w, 38.).shrink(3.);
        let response = hit(ui, (title, i), rect, label);
        if response.clicked() {
            *value = candidate;
        }
        let selected = candidate == *value;
        if selected || response.hovered() {
            fill(ui, rect, 6, if selected { ACTION } else { c.button });
        }
        center(
            ui,
            rect,
            label,
            14.,
            if selected { ON_ACTION } else { TEXT },
        );
    }
}

/// One group of divided rows. All controls stay visible at the minimum window size.
pub(super) fn rows<const N: usize>(ui: &Ui, r: Rect) -> [Rect; N] {
    fill(ui, r, 12, colors(ui).panel);
    let h = r.height() / N as f32;
    std::array::from_fn(|i| {
        let y = r.top() + i as f32 * h;
        if i > 0 {
            rule(ui, r.left() + 21., r.right() - 21., y);
        }
        box_at(r.left(), y, r.width(), h)
    })
}

pub(super) fn end_button(ui: &mut Ui, r: Rect, title: &str) -> bool {
    button(
        ui,
        ("prefs", title),
        box_at(r.right() - 191., r.center().y - 18., 170., 36.),
        title,
        TEXT,
        false,
    )
}
