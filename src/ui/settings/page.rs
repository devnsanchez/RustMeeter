use super::{widgets::*, *};
use overlay::{Lifetime, Position};

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(super) enum Section {
    #[default]
    Appearance,
    Console,
    Levels,
    Notifications,
    Window,
    Startup,
    Updates,
}

impl Section {
    const ALL: [Self; 7] = [
        Self::Appearance,
        Self::Console,
        Self::Levels,
        Self::Notifications,
        Self::Window,
        Self::Startup,
        Self::Updates,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Apparence",
            Self::Console => "Console",
            Self::Levels => "Niveaux",
            Self::Notifications => "Notifications",
            Self::Window => "Fenêtre",
            Self::Startup => "Démarrage",
            Self::Updates => "Mises à jour",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Appearance => "Choisis le thème et les couleurs de ta console.",
            Self::Console => "Organise les pistes et règle le comportement des faders.",
            Self::Levels => "Ces réglages changent uniquement l’affichage du signal.",
            Self::Notifications => {
                "Personnalise les alertes du contrôleur MIDI sur ton écran principal."
            }
            Self::Window => "Choisis la page d’accueil et la disposition de ta fenêtre.",
            Self::Startup => "Choisis ce qui démarre avec la console et ce que fait la croix.",
            Self::Updates => "Vérifie les versions stables de RustMeeter publiées sur GitHub.",
        }
    }

    fn icon(self, ui: &Ui, at: Pos2, color: Color32) {
        let p = ui.painter();
        let stroke = Stroke::new(1.65_f32, color);
        let point = |x, y| at + vec2(x, y);
        match self {
            Self::Appearance => {
                p.circle_stroke(at, 8.5, stroke);
                let mut half = Vec::new();
                for i in 0..=14 {
                    half.push(
                        at + Vec2::angled(std::f32::consts::PI * (i as f32 / 14. + 0.5)) * 8.5,
                    );
                }
                p.add(Shape::convex_polygon(half, color, Stroke::NONE));
            }
            Self::Console => {
                for (x, y) in [(-7., -3.), (0., 4.), (7., -1.)] {
                    p.line_segment([point(x, -8.), point(x, 8.)], stroke);
                    p.rect_filled(Rect::from_center_size(point(x, y), vec2(5., 4.)), 1, color);
                }
            }
            Self::Levels => {
                for (x, h) in [(-8., 4.), (-4., 7.), (0., 17.), (4., 11.), (8., 5.)] {
                    p.line_segment([point(x, -h / 2.), point(x, h / 2.)], stroke);
                }
            }
            Self::Notifications => {
                let bell = [
                    (0., -8.),
                    (-4., -6.),
                    (-6., -3.),
                    (-6., 1.),
                    (-8., 5.),
                    (8., 5.),
                    (6., 1.),
                    (6., -3.),
                    (4., -6.),
                ];
                p.add(Shape::closed_line(
                    bell.map(|(x, y)| point(x, y)).to_vec(),
                    stroke,
                ));
                p.circle_filled(point(0., 8.), 1.5, color);
            }
            Self::Window => {
                p.rect_stroke(
                    Rect::from_center_size(at, vec2(18., 15.)),
                    3,
                    stroke,
                    StrokeKind::Middle,
                );
                p.line_segment([point(-9., -3.), point(9., -3.)], stroke);
            }
            Self::Startup => {
                let arc = (0..=32)
                    .map(|n| {
                        at + Vec2::angled(std::f32::consts::PI * (-0.3 + n as f32 * 0.05)) * 8.
                    })
                    .collect();
                p.add(Shape::line(arc, stroke));
                p.line_segment([point(0., -10.), point(0., 0.)], stroke);
            }
            Self::Updates => {
                p.line_segment([point(0., -9.), point(0., 4.)], stroke);
                p.add(Shape::line(
                    vec![point(-5., -1.), point(0., 4.), point(5., -1.)],
                    stroke,
                ));
                p.add(Shape::line(
                    vec![point(-8., 4.), point(-8., 9.), point(8., 9.), point(8., 4.)],
                    stroke,
                ));
            }
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    None,
    Grid,
    Midi,
    Preview,
    Save,
    Startup(bool),
    RefreshStartup,
    RetryTray,
    Updates,
    Quit,
}

impl Settings {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        mix: &Profile,
        overlay_error: Option<&str>,
        updates: &crate::updates::Updates,
    ) -> Action {
        let c = colors(ui);
        let width = r.width().min(1200.);
        let r = Rect::from_center_size(r.center(), vec2(width, r.height().min(700.)));
        let gap = (width * 0.034).round();
        let side = r.with_max_x(r.left() + (width * 0.2).round());
        let divider = side.right() + gap / 2.;
        ui.painter().vline(
            divider,
            r.top() + 16. ..=r.bottom() - 16.,
            Stroke::new(1_f32, c.line),
        );
        self.sidebar(ui, side);
        let x = side.right() + gap;
        let y = r.top() + 34.;
        ui.painter().text(
            pos2(x, y),
            Align2::LEFT_CENTER,
            self.section.title(),
            semibold(ui, 24.),
            TEXT,
        );
        left(ui, x, y + 31., self.section.detail(), 14., c.soft);
        if let Some(error) = &self.error {
            let retry = box_at(r.right() - 200., y - 15., 200., 30.);
            let label = match error {
                FileError::Read(_) => "Remplacer le fichier illisible",
                FileError::Write(_) => "Réessayer l’enregistrement",
            };
            if button(ui, "retry_prefs", retry, label, AMBER, false) {
                return Action::Save;
            }
        } else if self.undo.is_some() {
            let back = box_at(r.right() - 178., y - 15., 178., 30.);
            if button(
                ui,
                "undo_prefs",
                back,
                if self.redo {
                    "Rétablir la modification"
                } else {
                    "Annuler la modification"
                },
                c.soft,
                false,
            ) {
                self.restore_previous();
            }
        }
        let body = r
            .with_min_x(x)
            .with_min_y(y + 60.)
            .with_max_y(r.bottom() - 18.);
        let mut action = Action::None;
        match self.section {
            Section::Appearance => self.prefs.appearance(ui, body),
            Section::Console => {
                if self.prefs.console(ui, body) {
                    action = Action::Grid;
                }
            }
            Section::Levels => self.levels(ui, body),
            Section::Notifications => {
                action = self.prefs.notifications(ui, body, mix, overlay_error)
            }
            Section::Window => self.prefs.window(ui, body),
            Section::Startup => action = self.startup_options(ui, body),
            Section::Updates => action = self.update_options(ui, body, updates),
        }
        action
    }

    fn sidebar(&mut self, ui: &mut Ui, r: Rect) {
        let c = colors(ui);
        let x = r.left();
        left(ui, x + 12., r.top() + 34., "Paramètres", 24., TEXT);
        let step = ((r.height() - 184.) / Section::ALL.len() as f32).min(54.);
        for (i, section) in Section::ALL.into_iter().enumerate() {
            let rect = box_at(x, r.top() + 85. + step * i as f32, r.width(), step - 8.);
            let hit = hit(ui, ("settings", section), rect, section.title());
            if hit.clicked() {
                self.section = section;
            }
            let active = section == self.section;
            navigation(ui, &hit, rect, active, false);
            let ink = if active {
                ACTION
            } else if hit.hovered() {
                TEXT
            } else {
                c.soft
            };
            section.icon(ui, pos2(x + 24., rect.center().y), ink);
            ui.painter().text(
                pos2(x + 48., rect.center().y),
                Align2::LEFT_CENTER,
                section.title(),
                if active {
                    semibold(ui, 14.)
                } else {
                    FontId::proportional(14.)
                },
                if active { TEXT } else { ink },
            );
        }
        let status = box_at(x, r.bottom() - 96., r.width(), 26.);
        if let Some(e) = &self.error {
            let (label, detail) = match e {
                FileError::Read(detail) => ("Fichier illisible · en mémoire", detail),
                FileError::Write(detail) => ("Échec de l’enregistrement", detail),
            };
            clipped(ui, status, label, 13., AMBER);
            ui.interact(status, ui.id().with("prefs_error"), Sense::hover())
                .on_hover_text(detail);
        } else {
            check(ui, pos2(x + 13., status.center().y), c.primary);
            left(
                ui,
                x + 27.,
                status.center().y,
                if self.undo.is_some() {
                    "Paramètres enregistrés"
                } else {
                    "Enregistrement auto."
                },
                13.,
                c.soft,
            );
        }
        if button(
            ui,
            "reset_prefs",
            box_at(x, r.bottom() - 58., r.width(), 38.),
            "Réinitialiser…",
            c.soft,
            false,
        ) {
            self.confirm_reset = true;
        }
    }

    fn update_options(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        updates: &crate::updates::Updates,
    ) -> Action {
        let [version, check, auto, backup] = rows(ui, r);
        let c = colors(ui);
        row(ui, version, "Version installée", crate::APP_VERSION);
        right(
            ui,
            version.right() - 21.,
            version.center().y,
            "Windows x64",
            14.,
            c.soft,
        );
        let status = match updates.status() {
            "checking" => "Vérification en cours…",
            "downloading" => "Téléchargement en cours…",
            "available" => "Une mise à jour est disponible",
            "current" => "Aucune mise à jour disponible",
            "error" => "La mise à jour n’a pas abouti",
            _ => "Recherche manuelle",
        };
        let detail = match &updates.latest {
            Some(v) if !v.is_empty() => format!("Dernière version stable sur GitHub · {v}"),
            _ => "Source · devnsanchez/RustMeeter sur GitHub".into(),
        };
        row(ui, check, status, &detail);
        let title = "Mettre à jour";
        let clicked = end_button(ui, check, title);
        toggle(
            ui,
            auto,
            "Vérifier automatiquement",
            "Au lancement puis toutes les six heures, même en arrière-plan.",
            &mut self.prefs.auto_update_check,
        );
        if updates.installed {
            row(
                ui,
                backup,
                "Conserver mes réglages",
                "L’installation sauvegarde ta session, tes profils et tes préférences avant la relance.",
            );
        } else {
            row(
                ui,
                backup,
                "Version portable",
                "Installe RustMeeter avec le programme Windows pour activer la mise à jour intégrée.",
            );
        }
        if clicked {
            Action::Updates
        } else {
            Action::None
        }
    }

    fn startup_options(&mut self, ui: &mut Ui, r: Rect) -> Action {
        let [windows, start_in_tray, mix, midi, tray, exit] = rows(ui, r);
        let mut action = Action::None;
        let title = "Démarrer avec Windows";
        match &self.startup {
            Some(Ok(enabled)) => {
                let mut selected = *enabled;
                toggle(
                    ui,
                    windows,
                    title,
                    "Lance RustMeeter à l’ouverture de ta session Windows.",
                    &mut selected,
                );
                if selected != *enabled {
                    action = Action::Startup(selected);
                }
            }
            Some(Err(error)) => {
                row(
                    ui,
                    windows,
                    title,
                    "Raccourci indisponible. Survole ce message pour les détails.",
                );
                ui.interact(
                    windows.with_max_x(windows.right() - 208.),
                    ui.id().with("startup_error"),
                    Sense::hover(),
                )
                .on_hover_text(error);
                if end_button(ui, windows, "Vérifier le raccourci") {
                    action = Action::RefreshStartup;
                }
            }
            None => row(ui, windows, title, "Vérification du raccourci Windows…"),
        }
        toggle(
            ui,
            start_in_tray,
            "Démarrer dans la zone de notification",
            if matches!(self.startup, Some(Ok(false))) {
                "Ce choix prendra effet si tu actives « Démarrer avec Windows »."
            } else {
                "Masque la fenêtre à l’ouverture de session. Le lancement manuel l’affiche toujours."
            },
            &mut self.prefs.start_in_tray,
        );
        toggle(
            ui,
            mix,
            "Démarrer le mix automatiquement",
            "Reprend le mix enregistré à chaque ouverture, première piste coupée et effets désactivés.",
            &mut self.prefs.auto_mix,
        );
        toggle(
            ui,
            midi,
            "Connexion MIDI automatique",
            "Connecte le contrôleur du profil à chaque lancement, même si tu le branches plus tard.",
            &mut self.prefs.auto_midi,
        );
        let tray_title = "Fermer dans la zone de notification";
        if let Some(error) = &self.tray_error {
            row(
                ui,
                tray,
                tray_title,
                "Icône indisponible. La croix réduit la fenêtre et garde le mix actif.",
            );
            ui.interact(
                tray.with_max_x(tray.right() - 208.),
                ui.id().with("tray_error"),
                Sense::hover(),
            )
            .on_hover_text(error);
            if end_button(ui, tray, "Réessayer") {
                action = Action::RetryTray;
            }
        } else {
            toggle(
                ui,
                tray,
                tray_title,
                "La croix masque la fenêtre et garde le mix actif. Clique sur l’icône près de l’horloge pour revenir.",
                &mut self.prefs.close_to_tray,
            );
        }
        row(
            ui,
            exit,
            "Quitter complètement",
            "Arrête le mix, le MIDI et les périphériques RustMeeter.",
        );
        if end_button(ui, exit, "Quitter RustMeeter") {
            action = Action::Quit;
        }
        action
    }

    fn levels(&mut self, ui: &mut Ui, r: Rect) {
        let c = colors(ui);
        let p = &mut self.prefs;
        let view = r.with_max_y(r.top() + r.height() * 0.29);
        fill(ui, view, 12, c.panel);
        let cy = view.center().y;
        let x = view.left() + 21.;
        left(ui, x, cy - 23., "Aperçu du niveau", 16., TEXT);
        let mut level = 0.46;
        if let Some(start) = self.pulse {
            let preview = p
                .decay
                .factor((start.elapsed().as_secs_f32() - 0.18).max(0.));
            if preview <= 0.001 {
                self.pulse = None;
            } else {
                level = preview;
                ui.ctx().request_repaint_after(Duration::from_millis(16));
            }
        }
        let scale = box_at(x, cy + 6., r.width() - 245., 14.);
        let db = db(20. * level.log10(), p.precision);
        right(ui, scale.right(), cy - 23., &db, 16., c.primary);
        meter(ui, scale, level, false);
        if end_button(ui, view, "Simuler un pic") {
            self.pulse = Some(Instant::now());
            ui.ctx().request_repaint();
        }
        let [style, decay, precision] = rows(ui, r.with_min_y(view.bottom() + 16.));
        choice(
            ui,
            style,
            "Vumètres",
            "Style des barres de niveau des pistes et des sorties.",
            &mut p.meter,
            &[(Meter::Segments, "Segments"), (Meter::Solid, "Continu")],
        );
        choice(
            ui,
            decay,
            "Retour au silence",
            "Vitesse de descente après un pic de volume.",
            &mut p.decay,
            &[
                (Decay::Fast, "Rapide"),
                (Decay::Normal, "Normal"),
                (Decay::Slow, "Lent"),
            ],
        );
        choice(
            ui,
            precision,
            "Précision du gain",
            "Arrondi des valeurs affichées en décibels.",
            &mut p.precision,
            &[(Precision::Whole, "1 dB"), (Precision::Tenth, "0,1 dB")],
        );
    }
}

impl Preferences {
    fn console(&mut self, ui: &mut Ui, r: Rect) -> bool {
        let [grid, apps, hints, scale, drag] = rows(ui, r);
        row(
            ui,
            grid,
            "Disposition des pistes",
            "Déplace les entrées et les sorties dans la grille.",
        );
        let edit = end_button(ui, grid, "Modifier la grille");
        toggle(
            ui,
            apps,
            "Applications sur les pistes",
            "Affiche les applications affectées à la place du nom de la source.",
            &mut self.show_apps,
        );
        toggle(
            ui,
            hints,
            "Conseils dans la console",
            "Affiche les rappels au-dessus des rangées de pistes.",
            &mut self.hints,
        );
        toggle(
            ui,
            scale,
            "Graduations des faders",
            "Affiche les repères en décibels sur les curseurs verticaux.",
            &mut self.show_scale,
        );
        toggle(
            ui,
            drag,
            "Glissement relatif",
            "Un clic simple ne déplace plus le fader. Le double-clic le remet à 0 dB.",
            &mut self.relative_drag,
        );
        edit
    }

    fn window(&mut self, ui: &mut Ui, r: Rect) {
        let [home, maximize, pin, close] = rows(ui, r);
        row(
            ui,
            home,
            "Onglet au lancement",
            "Choisis la page à afficher au prochain démarrage.",
        );
        let target = box_at(r.right() - 214., home.center().y - 17., 193., 34.);
        ui.scope_builder(UiBuilder::new().max_rect(target), |ui| {
            let name = Page::TABS
                .iter()
                .find(|(page, ..)| *page == self.home)
                .unwrap()
                .1;
            ComboBox::from_id_salt("home")
                .selected_text(name)
                .width(target.width())
                .height(300.)
                .show_ui(ui, |ui| {
                    for (page, name, _) in Page::TABS {
                        ui.selectable_value(&mut self.home, page, name);
                    }
                });
        });
        toggle(
            ui,
            maximize,
            "Ouvrir en grand",
            "Agrandit la fenêtre au prochain lancement.",
            &mut self.maximize,
        );
        toggle(
            ui,
            pin,
            "Toujours au premier plan",
            "Garde la console visible au-dessus des autres fenêtres.",
            &mut self.pinned,
        );
        toggle(
            ui,
            close,
            "Confirmer avant de quitter",
            "Demande confirmation pour arrêter RustMeeter, même depuis l’icône Windows.",
            &mut self.confirm_close,
        );
    }

    fn notifications(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        mix: &Profile,
        overlay_error: Option<&str>,
    ) -> Action {
        let c = colors(ui);
        let mut action = Action::None;
        let view = r.with_max_y(r.top() + r.height() * 0.32);
        fill(ui, view, 12, c.panel);
        let p = &mut self.notifications;
        let cy = view.center().y;
        let screen = box_at(view.left() + 21., cy - 48., 180., 96.);
        fill(ui, screen, 8, c.bg);
        ui.painter()
            .rect_stroke(screen, 8, Stroke::new(1.5_f32, c.line), StrokeKind::Inside);
        let mut name = "";
        for (i, (pos, title)) in [
            (Position::TopLeft, "En haut à gauche"),
            (Position::Top, "En haut au centre"),
            (Position::TopRight, "En haut à droite"),
            (Position::BottomLeft, "En bas à gauche"),
            (Position::Bottom, "En bas au centre"),
            (Position::BottomRight, "En bas à droite"),
        ]
        .into_iter()
        .enumerate()
        {
            let cell = box_at(
                screen.left() + 60. * (i % 3) as f32,
                screen.top() + 48. * (i / 3) as f32,
                60.,
                48.,
            );
            let response = hit(ui, ("position", i), cell.shrink(2.), title).on_hover_text(title);
            if response.clicked() {
                p.position = pos;
            }
            let active = p.position == pos;
            if active {
                name = title;
            }
            let bar = Rect::from_center_size(
                cell.center() + vec2(0., if i < 3 { -4. } else { 4. }),
                vec2(38., 14.),
            );
            fill(
                ui,
                bar,
                4,
                if active {
                    c.primary
                } else if response.hovered() {
                    c.soft
                } else {
                    c.line
                },
            );
            if active {
                check(ui, bar.center(), c.dark);
            }
        }
        left(
            ui,
            screen.right() + 24.,
            cy - 11.,
            "Position à l’écran",
            16.,
            TEXT,
        );
        left(ui, screen.right() + 24., cy + 12., name, 14., c.primary);
        if let Some(error) = overlay_error {
            let status = view.with_min_x(view.right() - 212.);
            clipped(ui, status, "Aperçu indisponible", 14., AMBER);
            ui.interact(status, ui.id().with("preview_error"), Sense::hover())
                .on_hover_text(error);
        } else if end_button(ui, view, "Tester l’affichage") {
            action = Action::Preview;
        }
        let [duration, fade, apps, midi] = rows(ui, r.with_min_y(view.bottom() + 14.));
        choice(
            ui,
            duration,
            "Durée d’affichage",
            "Après la dernière commande MIDI.",
            &mut p.lifetime,
            &[
                (Lifetime::Short, "1 s"),
                (Lifetime::Normal, "1,7 s"),
                (Lifetime::Long, "3 s"),
            ],
        );
        toggle(
            ui,
            fade,
            "Fondu de sortie",
            "Fait disparaître progressivement les notifications.",
            &mut p.fade,
        );
        toggle(
            ui,
            apps,
            "Icônes des applications",
            "Affiche les applications ouvertes sur la piste, même sans lecture.",
            &mut p.icons,
        );
        let status = |on| if on { "oui" } else { "non" };
        let details = format!(
            "Volume et voix · {}      Envois · {}",
            status(mix.show_midi_volume),
            status(mix.show_midi_routes)
        );
        row(ui, midi, "Notifications du profil", &details);
        if end_button(ui, midi, "Régler dans MIDI") {
            action = Action::Midi;
        }
        action
    }
}
