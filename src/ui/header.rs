//! Paint from a snapshot so no navigation action can change the mix mid-draw.
use super::*;

pub(super) struct State<'a> {
    pub logo: &'a TextureHandle,
    pub page: Page,
    pub profile: &'a str,
    pub detected: Option<usize>,
    pub voice: bool,
    pub dirty: bool,
    pub running: bool,
    pub pending: bool,
    pub shortcuts: bool,
}

pub(super) struct Actions {
    pub page: Option<Page>,
    pub power: bool,
    pub open: bool,
    pub save: bool,
}

pub(super) fn show(ui: &mut Ui, r: Rect, state: State<'_>) -> Actions {
    let c = settings::colors(ui);
    let y = r.center().y;
    let (height, gap, profile_w, save_w, start_w) = match r.width() {
        ..1260. => (27., 8., 90., 105., 138.),
        ..1450. => (27., 8., 100., 112., 143.),
        _ => (31., 10., 110., 120., 151.),
    };
    let start = box_at(r.right() - 22. - start_w, y - 19., start_w, 38.);
    let save = box_at(start.left() - gap - save_w, y - 19., save_w, 38.);
    let profile = box_at(save.left() - gap - profile_w, y - 19., profile_w, 38.);
    fill(ui, r, 0, c.panel.gamma_multiply(0.52));
    // At the minimum width keep the symbol from logo.svg and all seven labels.
    let crop = if r.width() < 1120. { 82. / 398. } else { 1. };
    let size = state.logo.size_vec2();
    let logo = box_at(
        r.left() + 22.,
        y - height / 2.,
        height * size.x / size.y * crop,
        height,
    )
    .round_to_pixels(ui.ctx().pixels_per_point());
    ui.put(
        logo,
        Image::new(state.logo)
            .uv(box_at(0., 0., crop, 1.))
            .maintain_aspect_ratio(false)
            .fit_to_exact_size(logo.size())
            .alt_text("RustMeeter"),
    )
    .on_hover_text(concat!(
        "RustMeeter ",
        env!("CARGO_PKG_VERSION"),
        "  ·  Mixeur stéréo"
    ));

    let total = endpoints::NAMES.len();
    let driver = match state.detected {
        Some(count) => format!("Pilote {count}/{total}"),
        None => format!("Pilote –/{total}"),
    };
    let mut x = logo.right() + 2. * gap;
    let free = profile.left() - gap - x - Page::TABS.iter().map(|t| t.2).sum::<f32>();
    let count = Page::TABS.len() as f32;
    // Reveal the wordmark, then the icons, then the status in that order.
    // A compact mark must never make the next detail flash during a resize.
    let icons = crop == 1. && free >= 16. * count;
    let status = free >= 96. + 18. * count;
    let padding =
        ((free - if status { 96. } else { 0. }) / count).min(if icons { 36. } else { 18. });
    let mut selected = None;
    for (i, (page, title, width)) in Page::TABS.into_iter().enumerate() {
        let title = if page == Page::Driver { &driver } else { title };
        let hit = box_at(x, r.top(), width + padding, r.height());
        x = hit.right();
        let response = ui
            .interact(hit, ui.id().with(("page", i)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let active = state.page == page;
        response
            .widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, active, title));
        if response.clicked() {
            selected = Some(page);
        }
        let tab = Rect::from_center_size(hit.center(), vec2(hit.width() - 4., 40.));
        navigation(ui, &response, tab, active, true);
        let color = match page {
            Page::Voice if state.voice => c.secondary,
            Page::Driver if state.detected != Some(total) => AMBER,
            _ if active || response.hovered() => TEXT,
            _ => c.soft,
        };
        let font = if active {
            semibold(ui, 14.)
        } else {
            FontId::proportional(14.)
        };
        let text = ui.painter().text(
            hit.center() + vec2(if icons { 11. } else { 0. }, 0.),
            Align2::CENTER_CENTER,
            title,
            font,
            color,
        );
        if icons {
            icon(
                ui.painter(),
                page,
                pos2(text.left() - 14., y),
                if active && color == TEXT {
                    ACTION
                } else {
                    color
                },
            );
        }
    }

    if status {
        let color = if state.running {
            c.primary
        } else if state.pending {
            AMBER
        } else {
            c.soft
        };
        let label = if state.running {
            "En direct"
        } else if state.pending {
            "En attente"
        } else {
            "En veille"
        };
        let at = pos2((x + profile.left()) * 0.5 - 33., y);
        ui.painter()
            .circle_filled(at, 7., color.gamma_multiply(0.12));
        ui.painter().circle_filled(at, 3.5, color);
        ui.painter().text(
            at + vec2(12., 0.),
            Align2::LEFT_CENTER,
            label,
            semibold(ui, 13.),
            color,
        );
    }
    let power = power_button(ui, start, state.running, state.pending);
    // Starting the mix opens a confirmation dialog in this same frame.
    let shortcuts = state.shortcuts && (!power || state.running || state.pending);
    // Keep Ctrl+Shift+S ahead of Ctrl+S, even when both shortcuts are enabled.
    let open = profiles::open_button(ui, profile, state.profile)
        || (shortcuts
            && ui.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::S)));
    let title = if state.dirty {
        "Enregistrer *"
    } else {
        "Enregistrer"
    };
    let (response, ink) = button_face(ui, "save", save, title, TEXT, false);
    let glyph = save.width() >= 112.;
    let label = ui.painter().text(
        save.center() + vec2(if glyph { 10. } else { 0. }, 0.),
        Align2::CENTER_CENTER,
        title,
        semibold(ui, 13.),
        ink,
    );
    if glyph {
        let p = ui.painter();
        let at = pos2(label.left() - 13., y);
        let stroke = Stroke::new(1.4_f32, if state.dirty { AMBER } else { c.soft });
        p.rect_stroke(
            Rect::from_center_size(at, vec2(13., 13.)),
            2,
            stroke,
            StrokeKind::Middle,
        );
        p.rect_stroke(
            Rect::from_center_size(at + vec2(0., 3.75), vec2(7., 5.)),
            1,
            stroke,
            StrokeKind::Middle,
        );
        p.hline(at.x - 3. ..=at.x + 2., y - 3., stroke);
    }
    let save = response
        .on_hover_text("Enregistrer la session maintenant (Ctrl+S). L’astérisque indique une sauvegarde en attente. Pour garder une copie, ouvre Profils.")
        .clicked() || (shortcuts && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S)));
    rule(ui, r.left(), r.right(), r.bottom());
    Actions {
        page: selected,
        power,
        open,
        save,
    }
}

fn power_button(ui: &mut Ui, r: Rect, running: bool, pending: bool) -> bool {
    let (label, ink) = if running {
        ("Arrêter le mix", RED)
    } else if pending {
        ("Annuler", ON_ACTION)
    } else {
        ("Démarrer le mix", ON_ACTION)
    };
    let (response, _) = button_face(ui, "power", r, label, ACTION, !running);
    if running {
        let alpha = if response.hovered() { 0.16 } else { 0.08 };
        fill(ui, r, 6, RED.gamma_multiply(alpha));
        ui.painter().rect_stroke(
            r,
            6,
            Stroke::new(1_f32, RED.gamma_multiply(0.46)),
            StrokeKind::Inside,
        );
    }
    let p = ui.painter();
    let text = p.text(
        r.center() + vec2(9., 0.),
        Align2::CENTER_CENTER,
        label,
        semibold(ui, 14.),
        ink,
    );
    let at = pos2(text.left() - 12., r.center().y);
    if running || pending {
        p.rect_filled(Rect::from_center_size(at, vec2(10., 10.)), 2, ink);
    } else {
        p.add(Shape::convex_polygon(
            vec![at + vec2(-4., -6.), at + vec2(6., 0.), at + vec2(-4., 6.)],
            ink,
            Stroke::NONE,
        ));
    }
    response.clicked()
}

fn icon(p: &Painter, page: Page, at: Pos2, ink: Color32) {
    let stroke = Stroke::new(1.45_f32, ink);
    let point = |x, y| at + vec2(x, y);
    let line = |x1, y1, x2, y2| p.line_segment([point(x1, y1), point(x2, y2)], stroke);
    let frame = |x, y, w, h, radius| {
        p.rect_stroke(
            Rect::from_center_size(point(x, y), vec2(w, h)),
            radius,
            stroke,
            StrokeKind::Middle,
        )
    };
    match page {
        Page::Console => {
            for (x, y) in [(-5.5, -2.), (0., 3.), (5.5, -3.)] {
                line(x, -6.5, x, 6.5);
                p.rect_filled(Rect::from_center_size(point(x, y), vec2(4., 3.5)), 1, ink);
            }
        }
        Page::Applications => {
            for i in 0..4 {
                frame(
                    (i % 2) as f32 * 8. - 4.,
                    (i / 2) as f32 * 8. - 4.,
                    5.,
                    5.,
                    1,
                );
            }
        }
        Page::Matrix => {
            for y in [-5., 5.] {
                p.circle_stroke(point(5., y), 2., stroke);
                line(0., y, 3., y);
            }
            line(0., -5., 0., 5.);
            line(-3., 0., 0., 0.);
            p.circle_stroke(point(-5., 0.), 2., stroke);
        }
        Page::Voice => {
            frame(0., -2.5, 6., 9., 3);
            p.add(Shape::line(
                vec![
                    point(-6., -1.),
                    point(-6., 1.),
                    point(-4., 4.),
                    point(4., 4.),
                    point(6., 1.),
                    point(6., -1.),
                ],
                stroke,
            ));
            line(0., 4., 0., 7.);
            line(-3., 7., 3., 7.);
        }
        Page::Midi => {
            p.circle_stroke(at, 7., stroke);
            for offset in -2..=2 {
                p.circle_filled(
                    at - Vec2::angled(offset as f32 * 0.79 + std::f32::consts::FRAC_PI_2) * 4.,
                    1.,
                    ink,
                );
            }
            line(0., 4., 0., 7.);
        }
        Page::Driver => {
            frame(0., 0., 10., 10., 2);
            frame(0., 0., 4., 4., 1);
            for t in [-2., 2.] {
                for d in [-1., 1.] {
                    line(t, d * 5., t, d * 7.5);
                    line(d * 5., t, d * 7.5, t);
                }
            }
        }
        Page::Settings => {
            p.circle_stroke(at, 5.5, stroke);
            p.circle_stroke(at, 2., stroke);
            for i in 0..8 {
                let dir = Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
                p.line_segment([at + dir * 5.5, at + dir * 7.5], Stroke::new(2.5_f32, ink));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_tabs_and_actions_fit_from_the_minimum_to_the_wide_console() {
        let ctx = Context::default();
        settings::install(&ctx, settings::Preferences::default());
        let logo = ctx.load_texture(
            "mark",
            ColorImage::new([398, 64], TEXT),
            TextureOptions::LINEAR,
        );
        for width in [990., 1120., 1200., 1260., 1376., 1450., 1920.] {
            let r = box_at(0., 0., width, 67.);
            let frame = ctx.run(
                RawInput {
                    screen_rect: Some(r),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        let actions = show(
                            ui,
                            r,
                            State {
                                logo: &logo,
                                page: Page::Applications,
                                profile: "Live",
                                detected: None,
                                voice: true,
                                dirty: true,
                                running: false,
                                pending: false,
                                shortcuts: false,
                            },
                        );
                        assert_eq!(actions.page, None);
                        assert!(!actions.open && !actions.power && !actions.save);
                    });
                },
            );
            let mut labels = Vec::new();
            for item in &frame.shapes {
                if let Shape::Text(text) = &item.shape {
                    let bounds = Rect::from_min_size(text.pos, text.galley.size());
                    assert!(
                        r.contains_rect(bounds) && !text.galley.elided,
                        "{}",
                        text.galley.text()
                    );
                    if text.galley.text() != "Live" {
                        labels.push((text.galley.text(), bounds));
                    }
                }
            }
            labels.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
            for pair in labels.windows(2) {
                assert!(pair[0].1.right() < pair[1].1.left(), "{width} {pair:?}");
            }
            for (page, name, _) in Page::TABS {
                let expected = if page == Page::Driver {
                    "Pilote –/8"
                } else {
                    name
                };
                assert!(labels.iter().any(|(s, _)| *s == expected));
            }
            for title in ["Profils  ›", "Enregistrer *", "Démarrer le mix"] {
                assert!(labels.iter().any(|(s, _)| *s == title));
            }
            if width >= 1376. {
                assert!(labels.iter().any(|(s, _)| *s == "En veille"));
            }
        }
    }
}
