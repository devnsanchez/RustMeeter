use super::*;

// Store one copy per egui context so painting a strip never needs a borrow of
// the console, a global variable, or access to the settings file.
pub(in crate::ui) fn current(ui: &Ui) -> Preferences {
    ui.data(|d| d.get_temp(Id::new("rustmeeter.preferences")))
        .unwrap_or_default()
}

pub(in crate::ui) fn colors(ui: &Ui) -> Colors {
    current(ui).colors()
}

pub(in crate::ui) fn install(ctx: &Context, prefs: Preferences) {
    // Load these once per context, never during audio processing or on each frame.
    let heading = FontFamily::Name("console-semibold".into());
    if ctx
        .data(|d| d.get_temp::<Preferences>(Id::new("rustmeeter.preferences")))
        .is_none()
    {
        let dir = std::env::var_os("WINDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "C:\\Windows".into())
            .join("Fonts");
        let mut fonts = FontDefinitions::default();
        for (family, filename) in [
            (FontFamily::Proportional, "segoeui.ttf"),
            (heading.clone(), "seguisb.ttf"),
        ] {
            let mut list = fonts.families[&FontFamily::Proportional].clone();
            if let Ok(bytes) = fs::read(dir.join(filename)) {
                fonts
                    .font_data
                    .insert(filename.into(), FontData::from_owned(bytes).into());
                list.insert(0, filename.into());
            }
            fonts.families.insert(family, list);
        }
        ctx.set_fonts(fonts);
    }
    ctx.data_mut(|d| d.insert_temp(Id::new("rustmeeter.preferences"), prefs));
    let c = prefs.colors();
    ctx.all_styles_mut(|style| {
        style.visuals = Visuals::dark();
        style.visuals.window_fill = c.panel;
        style.visuals.panel_fill = c.bg;
        style.visuals.window_stroke = Stroke::new(1_f32, c.line);
        style.visuals.extreme_bg_color = c.bg;
        style.visuals.widgets.active.bg_fill = selection_color(c.panel);
        style.visuals.widgets.active.weak_bg_fill = selection_color(c.panel);
        style.visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, ACTION);
        style.visuals.widgets.inactive.bg_fill = c.button;
        style.visuals.widgets.hovered.bg_fill = c.line;
        style.visuals.widgets.inactive.weak_bg_fill = c.button;
        style.visuals.widgets.hovered.weak_bg_fill = c.line;
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.hyperlink_color = ACTION;
        style.visuals.text_cursor.stroke.color = FOCUS;
        style.visuals.selection.bg_fill = selection_color(c.panel);
        style.visuals.selection.stroke = Stroke::new(1_f32, ACTION);
        style.visuals.window_corner_radius = CornerRadius::same(10);
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1_f32, BORDER);
        style.spacing.item_spacing = vec2(8., 8.);
        style.spacing.button_padding = vec2(13., 8.);
        style.spacing.interact_size.y = 28.;
        for role in [TextStyle::Body, TextStyle::Button] {
            style.text_styles.insert(role, FontId::proportional(14.));
        }
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::new(24., heading.clone()));
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct Colors {
    pub bg: Color32,
    pub panel: Color32,
    pub idle: Color32,
    pub button: Color32,
    pub dark: Color32,
    pub line: Color32,
    pub soft: Color32,
    pub primary: Color32,
    pub secondary: Color32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Theme {
    #[default]
    Studio,
    Midnight,
    Graphite,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Accent {
    #[default]
    Mint,
    Sky,
    Iris,
    Peach,
    Lime,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Accent {
    pub(super) fn pair(self) -> (Color32, Color32) {
        match self {
            Self::Mint => (rgb(0x60e7bf), rgb(0xb3a4ff)),
            Self::Sky => (rgb(0x71cbff), rgb(0xffacd4)),
            Self::Iris => (rgb(0xd0a6ff), rgb(0x6be5ed)),
            Self::Peach => (rgb(0xffae80), rgb(0x91c5ff)),
            Self::Lime => (rgb(0xc0e87e), rgb(0x92adff)),
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Mint => "Menthe et lilas",
            Self::Sky => "Azur et rose",
            Self::Iris => "Iris et cyan",
            Self::Peach => "Pêche et ciel",
            Self::Lime => "Citron vert et pervenche",
        }
    }
}

impl Preferences {
    pub(in crate::ui) fn colors(self) -> Colors {
        let (primary, secondary) = self.accent.pair();
        let [bg, panel, idle, button, dark, line, soft] = match self.theme {
            Theme::Studio => [
                0x111419, 0x191d23, 0x15191e, 0x242a32, 0x0d1014, 0x303740, 0xaab5c2,
            ]
            .map(rgb),
            Theme::Midnight => [12, 24, 19, 34, 6, 48, 183].map(Color32::from_gray),
            Theme::Graphite => [25, 40, 33, 58, 17, 77, 185].map(Color32::from_gray),
        };
        Colors {
            bg,
            panel,
            idle,
            button,
            dark,
            primary,
            secondary,
            line: if self.contrast {
                Color32::from_gray(113)
            } else {
                line
            },
            soft: if self.contrast {
                Color32::from_gray(229)
            } else {
                soft
            },
        }
    }
}

impl Preferences {
    pub(super) fn appearance(&mut self, ui: &mut Ui, r: Rect) {
        use super::widgets::*;
        let c = colors(ui);
        let gap = 14.;
        let stride = (r.width() + gap) / 3.;
        let h = r.height() * 0.53;
        for (i, (theme, name)) in [
            (Theme::Studio, "Studio"),
            (Theme::Midnight, "Minuit"),
            (Theme::Graphite, "Graphite"),
        ]
        .into_iter()
        .enumerate()
        {
            let frame = box_at(r.left() + stride * i as f32, r.top(), stride - gap, h);
            let response = hit(ui, ("theme", i), frame, name);
            if response.clicked() {
                self.theme = theme;
            }
            let active = theme == self.theme;
            let sample = Self { theme, ..*self }.colors();
            fill(ui, frame, 12, c.panel);
            mixer(
                ui,
                frame.shrink(8.).with_max_y(frame.bottom() - 52.),
                sample,
            );
            left(
                ui,
                frame.left() + 18.,
                frame.bottom() - 26.,
                name,
                16.,
                TEXT,
            );
            let mark = pos2(frame.right() - 26., frame.bottom() - 26.);
            if active {
                ui.painter().circle_filled(mark, 10., ACTION);
                check(ui, mark, ON_ACTION);
            } else {
                ui.painter()
                    .circle_stroke(mark, 9., Stroke::new(1.5_f32, c.soft));
            }
            let stroke = if active {
                Stroke::new(2_f32, ACTION)
            } else {
                Stroke::new(1_f32, if response.hovered() { c.soft } else { c.line })
            };
            ui.painter()
                .rect_stroke(frame, 12, stroke, StrokeKind::Inside);
        }

        let [accents, contrast] = rows(ui, r.with_min_y(r.top() + h + 18.));
        row(ui, accents, "Couleurs des pistes", self.accent.name());
        for (i, accent) in [
            Accent::Mint,
            Accent::Sky,
            Accent::Iris,
            Accent::Peach,
            Accent::Lime,
        ]
        .into_iter()
        .enumerate()
        {
            let at = pos2(
                accents.right() - 46. - 62. * (4 - i) as f32,
                accents.center().y,
            );
            let bounds = Rect::from_center_size(at, vec2(52., 40.));
            let hit = hit(ui, ("accent", i), bounds, accent.name()).on_hover_text(accent.name());
            if hit.clicked() {
                self.accent = accent;
            }
            let (a, b) = accent.pair();
            if self.accent == accent || hit.hovered() {
                let ink = if self.accent == accent { TEXT } else { c.soft };
                ui.painter()
                    .rect_stroke(bounds, 20, Stroke::new(1.5_f32, ink), StrokeKind::Inside);
            }
            ui.painter().circle_filled(at + vec2(7., 0.), 11., b);
            ui.painter()
                .circle(at - vec2(7., 0.), 12., a, Stroke::new(2_f32, c.panel));
        }
        toggle(
            ui,
            contrast,
            "Contraste renforcé",
            "Rend les textes secondaires et les séparations plus visibles.",
            &mut self.contrast,
        );
    }
}

// Render the same four strips in each candidate theme, using the chosen accent pair.
fn mixer(ui: &Ui, r: Rect, c: Colors) {
    fill(ui, r, 8, c.bg);
    let area = r.shrink2(vec2(r.width() * 0.065, r.height() * 0.12));
    let stride = (area.width() + 5.) / 4.;
    for (i, level) in [0.78, 0.46, 0.64, 0.29].into_iter().enumerate() {
        let strip = box_at(
            area.left() + i as f32 * stride,
            area.top(),
            stride - 5.,
            area.height(),
        );
        let hue = if i < 2 { c.primary } else { c.secondary };
        studio::strip(ui, strip, c, hue, true, false);
        let x = strip.center().x - 3.;
        let height = strip.height() - 37.;
        let bottom = strip.bottom() - 21.;
        let thumb = bottom - height * level;
        fill(
            ui,
            box_at(strip.center().x - 7., strip.top() + 7., 14., 3.),
            1,
            hue,
        );
        fill(ui, box_at(x - 1.5, bottom - height, 3., height), 1, c.dark);
        fill(ui, box_at(x - 1., thumb, 2., bottom - thumb), 1, hue);
        fill(ui, box_at(x - 6., thumb - 3., 12., 6.), 2, TEXT);
        fill(ui, box_at(x - 6., thumb - 1., 12., 2.), 0, c.dark);
        fill(ui, box_at(x - 4., thumb - 0.5, 8., 1.), 0, hue);
        for k in 0..(height / 4.) as i32 {
            let y = bottom - (k + 1) as f32 * 4.;
            fill(
                ui,
                box_at(x + 9., y, 3., 3.),
                0,
                if y >= thumb { hue } else { c.line },
            );
        }
        for j in 0..2 {
            let w = (strip.width() - 13.) / 2.;
            let color = if j == i % 2 { hue } else { c.button };
            fill(
                ui,
                box_at(
                    strip.left() + 5. + j as f32 * (w + 3.),
                    strip.bottom() - 13.,
                    w,
                    7.,
                ),
                2,
                color,
            );
        }
    }
}
