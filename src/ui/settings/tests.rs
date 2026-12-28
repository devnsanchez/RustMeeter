use super::*;
use crate::overlay::{Lifetime, Position};
use page::{Action, Section};

#[test]
fn missing_and_partial_files_keep_safe_defaults() {
    let path = std::env::temp_dir().join(format!("missing-{}-{FILE}", std::process::id()));
    let defaults = Preferences::read(&path).unwrap();
    assert_eq!(defaults, Preferences::default());
    assert_eq!(defaults.home, Page::Console);
    assert!(!defaults.pinned && !defaults.maximize && !defaults.confirm_close);
    assert!(
        defaults.auto_mix
            && defaults.auto_midi
            && defaults.close_to_tray
            && defaults.start_in_tray
            && defaults.auto_update_check
    );
    assert!(defaults.hints && defaults.show_scale && defaults.show_apps);
    assert!(!defaults.relative_drag);
    assert_eq!(defaults.colors().primary, Color32::from_rgb(96, 231, 191));
    assert_eq!(
        defaults.colors().secondary,
        Color32::from_rgb(179, 164, 255)
    );
    assert_eq!(defaults.decay.factor(0.125), (-5.5_f32 * 0.125).exp());
    assert!(Decay::Fast.factor(0.25) < defaults.decay.factor(0.25));
    assert!(Decay::Slow.factor(0.25) > defaults.decay.factor(0.25));

    let loaded: Preferences =
        serde_json::from_str(r#"{"hints":false,"notifications":{"icons":false}}"#).unwrap();
    assert_eq!(
        loaded,
        Preferences {
            hints: false,
            notifications: overlay::Options {
                icons: false,
                ..Default::default()
            },
            ..defaults
        }
    );
}

#[test]
fn save_undo_redo_and_recover_without_overwriting_an_unreadable_file() {
    let dir = std::env::temp_dir().join(format!("rustmeeter-prefs-{}", std::process::id()));
    let path = dir.join(FILE);
    let initial = Preferences::default();
    let mut settings = Settings::load_from(&path);
    let custom = Preferences {
        home: Page::Matrix,
        theme: Theme::Graphite,
        pinned: true,
        maximize: true,
        auto_mix: false,
        start_in_tray: false,
        ..initial
    };
    settings.prefs = custom;
    settings.record_change(initial, &path);
    assert!(matches!(settings.error, Some(FileError::Write(_))));
    assert_eq!(settings.prefs, custom);
    fs::create_dir(&dir).unwrap();
    settings.save(&path);
    assert!(settings.error.is_none());
    let saved = Settings::load_from(&path);
    assert_eq!(saved.prefs, custom);
    let start = saved.viewport(ViewportBuilder::default(), false);
    assert_eq!(start.maximized, Some(true));
    assert_eq!(start.window_level, Some(WindowLevel::AlwaysOnTop));

    settings.restore_previous();
    settings.record_change(custom, &path);
    assert!(settings.redo);
    assert_eq!(Preferences::read(&path).unwrap(), initial);
    settings.restore_previous();
    settings.record_change(initial, &path);
    assert!(!settings.redo);
    assert_eq!(Preferences::read(&path).unwrap(), custom);
    settings.prefs = initial;
    settings.record_change(custom, &path);
    assert!(!settings.redo);

    fs::write(&path, b"{").unwrap();
    let mut broken = Settings::load_from(&path);
    assert!(matches!(broken.error, Some(FileError::Read(_))));
    assert_eq!(broken.prefs, initial);
    broken.prefs = custom;
    broken.record_change(initial, &path);
    assert_eq!(fs::read(&path).unwrap(), b"{");
    broken.save(&path);
    assert_eq!(Preferences::read(&path).unwrap(), custom);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn studio_uses_the_suite_palette_and_alternative_themes_keep_their_shades() {
    let studio = Preferences::default().colors();
    assert_eq!(studio.bg, Color32::from_rgb(17, 20, 25));
    assert_eq!(studio.panel, Color32::from_rgb(25, 29, 35));
    assert_eq!(studio.button, Color32::from_rgb(36, 42, 50));
    assert_eq!(ACTION, Color32::from_rgb(146, 200, 246));
    assert_eq!(selection_color(studio.panel), Color32::from_rgb(40, 50, 60));
    assert_ne!(studio.primary, ACTION);
    for theme in [Theme::Studio, Theme::Midnight, Theme::Graphite] {
        for contrast in [false, true] {
            let prefs = Preferences {
                theme,
                contrast,
                ..Default::default()
            };
            let c = prefs.colors();
            let shades = [c.dark, c.bg, c.idle, c.panel, c.button, c.line, c.soft];
            assert!(shades.windows(2).all(|pair| pair[0].r() < pair[1].r()));
            if theme != Theme::Studio {
                for color in shades {
                    assert_eq!(color, Color32::from_gray(color.g()));
                }
            }
        }
    }
}

#[test]
fn theme_is_preserved_when_windows_changes_appearance() {
    let ctx = Context::default();
    let prefs = Preferences {
        theme: Theme::Midnight,
        accent: Accent::Lime,
        contrast: true,
        ..Default::default()
    };
    install(&ctx, prefs);
    for theme in [eframe::egui::Theme::Light, eframe::egui::Theme::Dark] {
        let input = RawInput {
            system_theme: Some(theme),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            let style = ctx.style();
            assert_eq!(style.visuals.window_fill, prefs.colors().panel);
            assert_eq!(style.visuals.panel_fill, prefs.colors().bg);
            assert_eq!(style.visuals.text_cursor.stroke.color, FOCUS);
            assert_eq!(style.visuals.hyperlink_color, ACTION);
            assert_eq!(
                style.visuals.widgets.active.bg_fill,
                selection_color(prefs.colors().panel)
            );
        });
    }
}

#[test]
fn all_seven_sections_are_interactive_in_the_minimum_window() {
    let ctx = Context::default();
    let mut settings = Settings::default();
    let mix = Profile::default();
    let frame = |settings: &mut Settings, events| {
        let mut action = Action::None;
        install(&ctx, settings.prefs);
        let input = RawInput {
            screen_rect: Some(box_at(0., 0., 990., 655.)),
            events,
            ..Default::default()
        };
        let draw = ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                assert_eq!(current(ui), settings.prefs);
                action = settings.show(
                    ui,
                    box_at(21., 77., 948., 520.),
                    &mix,
                    None,
                    &crate::updates::Updates::default(),
                );
            });
        });
        for item in draw.shapes {
            if let Shape::Text(text) = item.shape {
                assert!(!text.galley.elided, "{}", text.galley.text());
            }
        }
        action
    };
    let click = |settings: &mut Settings, x, y| {
        let pos = pos2(x, y);
        let button = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(settings, vec![]);
        frame(settings, vec![Event::PointerMoved(pos), button(true)]);
        frame(settings, vec![button(false)])
    };

    click(&mut settings, 580., 245.);
    click(&mut settings, 735., 450.);
    click(&mut settings, 930., 535.);
    assert_eq!(settings.prefs.theme, Theme::Midnight);
    assert_eq!(settings.prefs.accent, Accent::Sky);
    assert!(settings.prefs.contrast);

    click(&mut settings, 110., 230.);
    assert!(settings.section == Section::Console);
    assert_eq!(click(&mut settings, 880., 211.), Action::Grid);
    for y in [293., 375., 457., 538.] {
        click(&mut settings, 930., y);
    }
    assert!(!settings.prefs.show_scale && !settings.prefs.hints && !settings.prefs.show_apps);
    assert!(settings.prefs.relative_drag);

    click(&mut settings, 110., 278.);
    click(&mut settings, 880., 225.);
    assert!(settings.pulse.is_some());
    click(&mut settings, 900., 350.);
    click(&mut settings, 700., 435.);
    click(&mut settings, 810., 535.);
    assert_eq!(settings.prefs.meter, Meter::Solid);
    assert_eq!(settings.prefs.decay, Decay::Fast);
    assert_eq!(settings.prefs.precision, Precision::Whole);

    click(&mut settings, 110., 326.);
    click(&mut settings, 410., 211.);
    click(&mut settings, 910., 347.);
    click(&mut settings, 910., 413.);
    click(&mut settings, 910., 479.);
    assert_eq!(
        settings.prefs.notifications,
        overlay::Options {
            position: Position::TopRight,
            lifetime: Lifetime::Long,
            fade: false,
            icons: false,
        }
    );
    assert_eq!(click(&mut settings, 880., 235.), Action::Preview);
    assert_eq!(click(&mut settings, 880., 545.), Action::Midi);

    click(&mut settings, 110., 374.);
    for y in [323., 426., 528.] {
        click(&mut settings, 930., y);
    }
    assert!(settings.prefs.maximize && settings.prefs.pinned && settings.prefs.confirm_close);
    // The local shortcut is an explicit action, independent from saved preferences.
    let unchanged = settings.prefs;
    settings.startup = Some(Ok(true));
    click(&mut settings, 110., 422.);
    assert!(settings.section == Section::Startup);
    assert_eq!(click(&mut settings, 930., 211.), Action::Startup(false));
    settings.startup = Some(Ok(false));
    assert_eq!(click(&mut settings, 930., 211.), Action::Startup(true));
    assert_eq!(settings.prefs, unchanged);
    assert_eq!(click(&mut settings, 930., 273.), Action::None);
    assert_eq!(settings.startup, Some(Ok(false)));
    assert!(!settings.prefs.start_in_tray && settings.prefs.close_to_tray);
    click(&mut settings, 930., 341.);
    assert!(!settings.prefs.auto_mix && settings.prefs.auto_midi);
    click(&mut settings, 930., 409.);
    click(&mut settings, 930., 477.);
    assert!(!settings.prefs.auto_midi && !settings.prefs.close_to_tray);
    settings.startup = Some(Ok(true));
    assert_eq!(click(&mut settings, 930., 273.), Action::None);
    assert!(settings.prefs.start_in_tray && !settings.prefs.close_to_tray);
    assert_eq!(click(&mut settings, 880., 538.), Action::Quit);
    settings.tray_error = Some("Explorer indisponible".into());
    assert_eq!(click(&mut settings, 880., 477.), Action::RetryTray);
    settings.startup = Some(Err("Autre installation".into()));
    assert_eq!(click(&mut settings, 880., 211.), Action::RefreshStartup);
    click(&mut settings, 110., 470.);
    assert!(settings.section == Section::Updates);
    assert_eq!(click(&mut settings, 880., 324.), Action::Updates);
    click(&mut settings, 930., 426.);
    assert!(!settings.prefs.auto_update_check);
    let before = settings.prefs;
    click(&mut settings, 100., 558.);
    assert!(settings.confirm_reset);
    assert_eq!(settings.prefs, before);
}
