//! Paint only. Measurements and hit targets belong to the controls.
use super::*;
use crate::ui::settings::Colors;

pub(in crate::ui) fn tint(base: Color32, ink: Color32, amount: f32) -> Color32 {
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    Color32::from_rgb(
        mix(base.r(), ink.r()),
        mix(base.g(), ink.g()),
        mix(base.b(), ink.b()),
    )
}

// One strip of triangles for all the stops. The radius is handled by the
// underlying panel, so the mesh stays inset from its corners.
fn shading(ui: &Ui, r: Rect, stops: &[(f32, Color32)], sideways: bool) {
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(stops.len() * 2);
    mesh.reserve_triangles((stops.len() - 1) * 2);
    for (i, &(t, color)) in stops.iter().enumerate() {
        for side in [0., 1.] {
            let uv = if sideways {
                vec2(t, side)
            } else {
                vec2(side, t)
            };
            mesh.colored_vertex(r.min + uv * r.size(), color);
        }
        let n = 2 * i as u32;
        if i > 0 {
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n, n - 1, n + 1);
        }
    }
    ui.painter().add(mesh);
}

pub(in crate::ui) fn strip(ui: &Ui, r: Rect, c: Colors, hue: Color32, active: bool, mute: bool) {
    let face = if active { c.panel } else { c.idle };
    let ink = if mute { RED } else { hue };
    let light = tint(
        face,
        ink,
        if mute {
            0.14
        } else if active {
            0.095
        } else {
            0.035
        },
    );
    let top = r.with_max_y(r.top() + 38.);
    fill(ui, r, 9, face);
    fill(ui, top, 9, light);
    let wash = r.with_min_y(r.top() + 10.).with_max_y(r.top() + 67.);
    shading(ui, wash, &[(0., light), (1., face)], false);
    ui.painter().rect_stroke(
        r,
        9,
        Stroke::new(1_f32, tint(face, c.line, 0.76)),
        StrokeKind::Inside,
    );
    let bevel = r.shrink2(vec2(9., 0.)).with_max_y(r.top() + 1.);
    let glint = tint(light, ink, if active || mute { 0.65 } else { 0.14 });
    shading(ui, bevel, &[(0., c.line), (0.5, glint), (1., c.line)], true);
}

pub(super) fn key(ui: &Ui, r: Rect, response: &Response, base: Color32, on: bool) {
    let down = response.is_pointer_button_down_on();
    let active = response.hovered() || response.has_focus();
    let radius = if r.height() <= 26. { 5 } else { 7 };
    let color = match (down, active) {
        (true, _) => tint(base, Color32::BLACK, 0.18),
        (_, true) => tint(base, TEXT, 0.1),
        _ => base,
    };
    fill(ui, r, radius, color);
    let shine = if down {
        0.
    } else if active {
        0.27
    } else if on {
        0.42
    } else {
        0.085
    };
    ui.painter().hline(
        r.left() + radius as f32..=r.right() - radius as f32,
        r.top() + 0.5,
        Stroke::new(1_f32, tint(color, Color32::WHITE, shine)),
    );
}

pub(super) fn thumb(ui: &Ui, center: Pos2, hue: Color32, vertical: bool, hot: bool) {
    let size = if vertical {
        vec2(32., 26.)
    } else {
        vec2(13., 18.)
    };
    let r = Rect::from_center_size(center, size);
    let edge = Color32::from_rgb(73, 83, 96);
    let shadow = r.translate(vec2(0., 2.));
    fill(ui, shadow.expand(2.), 5, Color32::from_black_alpha(54));
    fill(ui, shadow, 4, Color32::from_black_alpha(150));
    fill(ui, r, 4, if hot { hue } else { edge });
    let face = r.shrink(1.);
    fill(ui, face, 3, Color32::from_rgb(163, 175, 187));
    let silver = |value| {
        tint(
            Color32::from_gray(value),
            if hot { hue } else { ACTION },
            if hot { 0.34 } else { 0.09 },
        )
    };
    shading(
        ui,
        face.shrink2(if vertical { vec2(1., 0.) } else { vec2(0., 1.) }),
        &[
            (0., silver(251)),
            (0.07, silver(194)),
            (0.36, silver(143)),
            (0.50, silver(113)),
            (0.66, silver(185)),
            (0.91, silver(235)),
            (1., silver(139)),
        ],
        !vertical,
    );
    let slit = if vertical {
        vec2(size.x, 5.)
    } else {
        vec2(4., size.y)
    };
    let lens = if vertical {
        vec2(size.x - 6., 2.)
    } else {
        vec2(1.5, size.y - 5.)
    };
    fill(
        ui,
        Rect::from_center_size(center, slit),
        1,
        Color32::from_rgb(18, 24, 31),
    );
    fill(ui, Rect::from_center_size(center, lens), 1, hue);
}

pub(super) fn readout(ui: &Ui, r: Rect, gain: &str, ink: Color32) {
    let size = if r.height() >= 40. {
        22.
    } else if r.height() >= 30. {
        19.
    } else {
        15.
    };
    let mut job = text::LayoutJob::default();
    job.append(
        gain.trim_end_matches(" dB"),
        0.,
        TextFormat::simple(semibold(ui, size), ink),
    );
    job.append(
        "dB",
        4.,
        TextFormat::simple(semibold(ui, 11.), colors(ui).soft),
    );
    let text = ui.painter().layout_job(job);
    ui.painter()
        .galley(r.center() - text.size() * 0.5, text, ink);
}
