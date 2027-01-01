use super::*;

fn cc(target: Action, status: u8, cc: u8) -> Assignment {
    Assignment {
        target,
        control: Control { status, cc },
    }
}

#[test]
fn draft_supports_multiple_changes_without_touching_the_session() {
    let mix = Profile::default();
    let mut editor = Editor::new(&mix, false);
    for edit in [
        cc(Action::BusMono(7), 176, 12),
        cc(Action::Route(5, 2), 191, 12),
        cc(Action::Gain(6), 177, 19),
    ] {
        editor.propose(edit, &mix);
        assert_eq!(editor.conflict, None);
        let b = editor.binding(edit.target).unwrap();
        assert_eq!(b.control(), edit.control);
        assert_eq!(b.feedback, !edit.target.continuous());
    }
    editor.remove(Action::BusMono(7), &mix);
    assert_eq!(editor.draft.len(), 2);
    assert_eq!(
        editor.owner(Control {
            status: 191,
            cc: 12
        }),
        Some(Action::Route(5, 2))
    );
    assert_eq!(mix, Profile::default());
}

#[test]
fn conflict_preserves_two_knobs_until_an_explicit_choice() {
    let mix = Profile::load(std::path::Path::new("Patou.json")).unwrap();
    let mut editor = Editor::new(&mix, false);
    let a = Control {
        status: 176,
        cc: 16,
    };
    let b = Control {
        status: 176,
        cc: 17,
    };
    let first = editor.owner(a).unwrap();
    let second = editor.owner(b).unwrap();
    let edit = Assignment {
        target: first,
        control: b,
    };
    editor.propose(edit, &mix);
    assert_eq!(editor.conflict, Some(edit));
    assert_eq!(editor.draft, mix.bindings);
    editor.assign(edit, true, &mix);
    assert_eq!(editor.owner(b), Some(first));
    assert_eq!(editor.owner(a), Some(second));
    assert_eq!(editor.draft.len(), 42);
    let edit = cc(Action::VoicePower(true), 176, 17);
    editor.propose(edit, &mix);
    assert_eq!(editor.conflict, Some(edit));
    editor.assign(edit, false, &mix);
    assert_eq!(editor.draft.len(), 41);
    assert_eq!(editor.owner(b), Some(Action::VoicePower(true)));
    assert_eq!(editor.binding(first), None);
    assert_eq!(editor.owner(a), Some(second));
}

#[test]
fn moving_an_alias_keeps_its_led_settings_and_rejects_ambiguous_mappings() {
    let mut mix = Profile::default();
    mix.bindings.push(Binding {
        id: "InMute01".into(),
        status: 176,
        cc: 48,
        on: 86,
        off: 4,
        feedback: true,
    });
    let mut editor = Editor::new(&mix, false);
    let edit = cc(Action::Mute(0), 179, 74);
    editor.propose(edit, &mix);
    assert_eq!(editor.conflict, Some(edit));
    editor.assign(edit, false, &mix);
    let mut expected = mix.bindings[0].clone();
    expected.status = 179;
    expected.cc = 74;
    assert_eq!(editor.draft, vec![expected]);
    mix.bindings.push(mix.bindings[0].clone());
    let mut editor = Editor::new(&mix, false);
    editor.propose(edit, &mix);
    editor.remove(edit.target, &mix);
    assert_eq!(editor.draft, mix.bindings);
}

#[test]
fn learning_uses_the_rendered_widgets_and_real_indices_on_every_layout() {
    // In-memory egui only. No window, OS input or MIDI port.
    let ctx = Context::default();
    settings::install(&ctx, settings::Preferences::default());
    let mut p = Profile::default();
    let mut editor = Editor::new(&p, false);
    for (width, height) in [(108., 200.), (126., 270.), (182., 505.)] {
        let r = box_at(18., 18., width, height);
        let output = box_at(240., 18., 130., 142.);
        let row = box_at(400., 18., 268., 60.);
        let actions = [
            Action::Gain(5),
            Action::Mute(5),
            Action::Solo(5),
            Action::Route(5, 7),
            Action::BusMute(3),
            Action::Master(3),
            Action::BusMono(7),
            Action::Master(7),
        ];
        let mut centers = Vec::new();
        for expected in std::iter::once(None).chain(actions.into_iter().map(Some)) {
            let mut input = RawInput {
                screen_rect: Some(box_at(0., 0., 990., 655.)),
                ..Default::default()
            };
            if expected.is_some() {
                input.events.push(Event::PointerMoved(centers.remove(0)));
            }
            editor.hover = None;
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let mut a = surface(ui, r, ("input", 5));
                    channel(
                        &mut a,
                        r,
                        5,
                        &mut p,
                        0.,
                        &Connections::default(),
                        &Default::default(),
                    );
                    editor.input(&a, 5);
                    let mut b = surface(ui, output, ("output", 3));
                    master(&mut b, output, 3, &mut p, 0., &[]);
                    editor.output(&b, 3);
                    let mut c = surface(ui, row, ("output", 7));
                    bus_row(&mut c, row, 7, &mut p, 0., &[]);
                    editor.output(&c, 7);
                    if expected.is_none() {
                        for (index, action) in actions.iter().enumerate() {
                            let panel = if index < 4 {
                                &a
                            } else if index < 6 {
                                &b
                            } else {
                                &c
                            };
                            let widget = ctx.read_response(panel.id().with(action)).unwrap();
                            assert!(!widget.enabled());
                            centers.push(widget.interact_rect.center());
                        }
                    }
                });
            });
            if expected.is_some() {
                assert_eq!(editor.hover, expected);
            }
        }
    }
    assert_eq!(p, Profile::default());
}
