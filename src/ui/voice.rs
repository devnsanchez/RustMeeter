use super::*;
use crate::dsp::VOICE_NAMES;
use std::f32::consts::PI;

const DESCRIPTIONS: [&str; 6] = [
    "Voix plus grave",
    "Voix plus aiguë",
    "Son métallique",
    "Radio saturée",
    "Voix ondulante",
    "Répétitions",
];

impl Console {
    pub(super) fn voice(&mut self, ui: &mut Ui, r: Rect) {
        let palette = settings::colors(ui);
        let opened = self.opened_and_sending();
        let p = &mut self.mix;
        let y = r.top();
        let x = r.right();
        let enabled = p.voice.enabled;
        if button(
            ui,
            midi::Action::VoicePower(false),
            box_at(x - 364., y + 15., 104., 38.),
            "Stop",
            palette.secondary,
            !enabled,
        ) {
            p.voice.enabled = false;
        }
        if button(
            ui,
            midi::Action::VoicePower(true),
            box_at(x - 252., y + 15., 104., 38.),
            "Play",
            palette.primary,
            enabled,
        ) {
            p.voice.enabled = true;
        }
        if button(
            ui,
            "voice-clear",
            box_at(x - 130., y + 15., 130., 38.),
            "Tout à zéro",
            TEXT,
            false,
        ) {
            p.voice = Default::default();
        }
        left(ui, r.left(), y + 23., "Effets de voix", 23., TEXT);
        let (state, color) = if !p.voice.enabled {
            ("Voix naturelle", palette.secondary)
        } else if p.voice.amounts == [0; 6] {
            ("Play actif · Tourne un potard", palette.primary)
        } else {
            ("Effets activés", palette.primary)
        };
        ui.painter()
            .circle_filled(pos2(r.left() + 170., y + 24.), 4., color);
        left(ui, r.left() + 184., y + 24., state, 15., color);
        left(
            ui,
            r.left(),
            y + 53.,
            "Stop rétablit la voix naturelle et garde tes réglages.",
            14.,
            palette.soft,
        );

        let step = (r.width() + 10.) / 6.;
        let height = (r.height() - 218.).min(step * 2.1).min(440.);
        for i in 0..6 {
            let strip = box_at(r.left() + i as f32 * step, y + 79., step - 10., height);
            effect(ui, strip, p, i, self.shortcuts.as_ref());
        }
        let hint = y + 79. + height + 24.;
        left(
            ui,
            r.left(),
            hint,
            if self.shortcuts.is_some() {
                "Survole un cadran, puis tourne un potentiomètre MIDI"
            } else {
                "Glisse pour régler · Double-clic pour remettre à zéro"
            },
            14.,
            palette.soft,
        );
        right(
            ui,
            r.right(),
            hint,
            "Ogre et Hélium ne se cumulent pas.",
            14.,
            palette.soft,
        );
        if self.shortcuts.is_some() {
            left(
                ui,
                r.left(),
                hint + 50.,
                "Play et Stop se configurent séparément. Les effets restent à leur niveau actuel.",
                14.,
                palette.soft,
            );
            return;
        }
        routing(
            ui,
            box_at(r.left(), hint + 26., r.width(), 84.),
            p,
            self.engine.as_ref().map(|engine| VoicePaths {
                input: opened.0[0],
                sending: opened.1[0],
                monitor: engine.opened_outputs()[1],
            }),
        );
    }
}

fn effect(ui: &mut Ui, r: Rect, p: &mut Profile, i: usize, editor: Option<&shortcuts::Editor>) {
    let palette = settings::colors(ui);
    let accent = if p.voice.enabled {
        palette.primary
    } else {
        palette.secondary
    };
    studio::strip(ui, r, palette, accent, true, false);
    let cx = r.center().x;
    let top = r.top();
    let center_at = |y, w, h| Rect::from_center_size(pos2(cx, y), vec2(w, h));
    let badge = center_at(top + r.height() * 0.09, 86., 22.);
    let control = editor
        .map_or(&p.bindings, |e| &e.draft)
        .iter()
        .find(|b| b.action() == Some(midi::Action::Voice(i)));
    let label = match control {
        Some(b)
            if b.status == 176
                && (16..=23).contains(&b.cc)
                && midi::matches_port(&p.midi_in, "nanoKONTROL2") =>
        {
            format!("POTARD {}", b.cc - 15)
        }
        Some(b) => format!("C{} · CC{}", b.status - 175, b.cc),
        None => "LIBRE".to_owned(),
    };
    fill(ui, badge, 5, accent.gamma_multiply(0.13));
    center(ui, badge, &label, 12., accent);
    ui.painter().text(
        pos2(cx, top + r.height() * 0.21),
        Align2::CENTER_CENTER,
        VOICE_NAMES[i],
        semibold(ui, 20.),
        TEXT,
    );
    center(
        ui,
        center_at(top + r.height() * 0.21 + 24., r.width(), 18.),
        DESCRIPTIONS[i],
        14.,
        palette.soft,
    );

    let radius = (r.width() * 0.38).min(r.height() * 0.18);
    let dial = center_at(
        top + r.height() * 0.605,
        2. * radius + 24.,
        2. * radius + 24.,
    );
    let id = ui.id().with(midi::Action::Voice(i));
    let response = ui
        .interact(dial, id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::ResizeVertical)
        .on_hover_text("Glisse verticalement pour régler l’effet. Maintiens Maj pour affiner.");
    let mut value = p.voice.amounts[i];
    if response.double_clicked() {
        value = 0;
    } else if response.dragged() {
        let speed = if ui.input(|input| input.modifiers.shift) {
            0.2
        } else {
            1.
        };
        let delta = response.drag_delta().y * speed;
        // Keep fractional movements at high DPI and during fine adjustments.
        value = ui.data_mut(|data| {
            let accumulated = data.get_temp_mut_or_insert_with(id, || f32::from(value));
            if response.drag_started() {
                *accumulated = f32::from(value);
            }
            *accumulated = (*accumulated - delta).clamp(0., 127.);
            accumulated.round() as u8
        });
    }

    let row = center_at(r.bottom() - r.height() * 0.11, 126., 28.);
    if button(
        ui,
        ("voice-down", i),
        row.with_max_x(row.left() + 28.),
        "−",
        TEXT,
        false,
    ) {
        value = value.saturating_sub(1);
    }
    if button(
        ui,
        ("voice-up", i),
        row.with_min_x(row.right() - 28.),
        "+",
        TEXT,
        false,
    ) {
        value = value.saturating_add(1).min(127);
    }
    if value != p.voice.amounts[i] {
        p.voice.set(i, value);
    }
    let amount = f32::from(value) / 127.;
    knob(
        ui,
        dial.center(),
        radius,
        amount,
        accent,
        response.hovered() || response.dragged(),
    );
    let label = match value {
        0 => "0 %".to_string(),
        127 => "100 %".to_string(),
        _ => format!("{:.1} %", amount * 100.).replace('.', ","),
    };
    center(
        ui,
        row,
        &label,
        17.,
        if value > 0 { accent } else { palette.soft },
    );
}

fn knob(ui: &Ui, c: Pos2, r: f32, amount: f32, accent: Color32, hovered: bool) {
    let palette = settings::colors(ui);
    let painter = ui.painter();
    let direction = |t: f32| Vec2::angled(PI * (0.75 + 1.5 * t));
    let arc = |end: f32, color| {
        let points = (0..=64)
            .map(|k| c + direction(end * k as f32 / 64.) * r)
            .collect();
        painter.add(Shape::line(points, Stroke::new(4_f32, color)));
    };
    arc(1., palette.line);
    if amount > 0. {
        arc(amount, accent);
    }
    for k in 0..=20 {
        let t = k as f32 / 20.;
        let major = k % 5 == 0;
        let d = direction(t);
        let col = if t <= amount {
            accent
        } else if major {
            palette.soft
        } else {
            palette.line
        };
        painter.line_segment(
            [c + d * (r + 6.), c + d * (r + if major { 12. } else { 9. })],
            Stroke::new(1.5_f32, col),
        );
    }
    painter.circle_filled(c + vec2(0., 3.), r - 6., palette.dark);
    let face = if hovered {
        palette.line
    } else {
        palette.button
    };
    // Sample one fixed light direction around the machined edge.
    let mut rim = Mesh::default();
    rim.reserve_vertices(128);
    rim.reserve_triangles(128);
    for i in 0..64 {
        let dir = Vec2::angled(PI * i as f32 / 32.);
        let light = (0.5 - dir.y * 0.42 - dir.x * 0.16).clamp(0., 1.);
        let edge = if hovered { accent } else { palette.soft };
        rim.colored_vertex(c + dir * (r - 7.), studio::tint(palette.dark, edge, light));
        rim.colored_vertex(c + dir * (r - 11.), studio::tint(face, palette.dark, light));
        let a = 2 * i;
        let b = (a + 2) % 128;
        rim.add_triangle(a, a + 1, b);
        rim.add_triangle(b, a + 1, b + 1);
    }
    painter.add(rim);
    painter.circle_filled(c, r - 10., face);
    painter.circle_stroke(c, r - 14., Stroke::new(1_f32, palette.panel));
    let d = direction(amount);
    painter.line_segment(
        [c + d * (r * 0.45), c + d * (r - 12.)],
        Stroke::new(3_f32, accent),
    );
}

#[derive(Clone, Copy)]
struct VoicePaths {
    input: bool,
    sending: bool,
    monitor: bool,
}

fn mapping(p: &Profile, action: midi::Action) -> String {
    match p
        .bindings
        .iter()
        .find(|binding| binding.action() == Some(action))
    {
        Some(b) => format!("Canal MIDI {} · CC{}", (b.status & 15) + 1, b.cc),
        None => "Aucune commande MIDI".into(),
    }
}

fn routing(ui: &Ui, r: Rect, p: &Profile, paths: Option<VoicePaths>) {
    let palette = settings::colors(ui);
    let mic = p.channels[0];
    let microphone = if p.inputs[0].is_none() {
        ("Aucun micro sélectionné", AMBER)
    } else if mic.mute {
        ("Micro coupé", RED)
    } else if mic.gain <= -60. || (!mic.solo && p.channels.iter().any(|c| c.solo)) {
        ("Micro inaudible", AMBER)
    } else if paths.is_none() {
        ("Mix en veille", palette.soft)
    } else if !paths.is_some_and(|s| s.input) {
        ("Entrée non ouverte", AMBER)
    } else {
        ("Micro ouvert", palette.primary)
    };
    let b1 = if !mic.routes[5] {
        ("Envoi vers B1 désactivé", AMBER)
    } else if p.buses[5].mute || p.buses[5].gain <= -60. {
        ("Sortie B1 coupée", AMBER)
    } else if p.outputs[5].as_deref().and_then(endpoints::identify) != Some(endpoints::SEND) {
        ("Micro B1 indisponible", AMBER)
    } else if paths.is_none() {
        ("B1 en veille", palette.soft)
    } else if !paths.is_some_and(|s| s.sending) {
        ("Aucun envoi vers B1", AMBER)
    } else {
        ("Envoi vers B1 autorisé", palette.secondary)
    };
    let monitor = if !mic.routes[1] {
        ("Retour A2 désactivé", palette.soft)
    } else if paths.is_none() {
        ("Retour A2 en veille", palette.soft)
    } else if !paths.is_some_and(|s| s.input && s.monitor)
        || mic.mute
        || mic.gain <= -60.
        || (!mic.solo && p.channels.iter().any(|c| c.solo))
        || p.buses[1].mute
        || p.buses[1].gain <= -60.
    {
        ("Retour A2 indisponible", AMBER)
    } else {
        ("Retour A2 autorisé", palette.primary)
    };
    fill(ui, r, 10, palette.panel);
    for (i, ((label, color), hint)) in [
        (microphone, mapping(p, midi::Action::Mute(0))),
        (b1, "Entrée RustMeeter Micro B1".into()),
        (monitor, mapping(p, midi::Action::Route(0, 1))),
    ]
    .into_iter()
    .enumerate()
    {
        let x = r.left() + i as f32 * r.width() / 3.;
        if i > 0 {
            ui.painter().vline(
                x,
                r.top() + 16. ..=r.bottom() - 16.,
                Stroke::new(1_f32, palette.line),
            );
        }
        ui.painter()
            .circle_filled(pos2(x + 24., r.top() + 29.), 4., color);
        left(ui, x + 38., r.top() + 29., label, 16., color);
        left(ui, x + 38., r.top() + 55., &hint, 14., palette.soft);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_status_follows_custom_controls_and_opened_paths() {
        let ctx = Context::default();
        let mut p = Profile::default();
        p.inputs[0] = Some("Micro".into());
        p.outputs[5] = Some(endpoints::SEND.into());
        p.channels[0].routes[5] = true;
        p.channels[0].routes[1] = true;
        p.bindings.push(midi::Binding {
            id: "InMute1".into(),
            status: 0xb2,
            cc: 79,
            on: 127,
            off: 0,
            feedback: false,
        });
        assert_eq!(mapping(&p, midi::Action::Mute(0)), "Canal MIDI 3 · CC79");
        let inactive = VoicePaths {
            input: true,
            sending: false,
            monitor: false,
        };
        let active = VoicePaths {
            input: true,
            sending: true,
            monitor: true,
        };
        for (paths, wanted) in [
            (None, ["B1 en veille", "Retour A2 en veille"]),
            (
                Some(inactive),
                ["Aucun envoi vers B1", "Retour A2 indisponible"],
            ),
            (
                Some(active),
                ["Envoi vers B1 autorisé", "Retour A2 autorisé"],
            ),
        ] {
            let draw = ctx.run(RawInput::default(), |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    routing(ui, box_at(0., 0., 948., 84.), &p, paths);
                });
            });
            for label in wanted {
                assert!(
                    draw.shapes
                        .iter()
                        .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == label))
                );
            }
        }
    }

    #[test]
    fn dial_drag_adjusts_the_level_across_pointer_frames_without_enabling_voice() {
        let ctx = Context::default();
        let mut p = Profile::default();
        let mut render = |events| {
            let rect = box_at(0., 0., 210., 420.);
            let raw = RawInput {
                screen_rect: Some(rect),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    effect(ui, rect, &mut p, 0, None);
                });
            });
            p.voice
        };
        let press = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        render(vec![]);
        let from = pos2(105., 250.);
        let to = pos2(105., 180.);
        render(vec![Event::PointerMoved(from), press(from, true)]);
        render(vec![Event::PointerMoved(pos2(105., 225.))]);
        render(vec![Event::PointerMoved(to)]);
        let result = render(vec![press(to, false)]);
        assert_eq!(result.amounts, [70, 0, 0, 0, 0, 0]);
        assert!(!result.enabled);
    }
}
