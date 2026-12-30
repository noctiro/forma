//! Exercise theme APIs using only the public facade.
mod support;
use forma::{
    drawing::{Atlas, CanvasFrame, Engine, SoundCue, WorldPanelFrame},
    model::{Paint, Response, TextRun, Viewports},
    prelude::*,
    theme::{Feedback, Metrics},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct MeterStyle(u16);

#[test]
fn typed_styles_are_local_and_player_constraints_cross_theme_boundaries() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Theme>();
    assert_eq!(std::mem::size_of::<Theme>(), std::mem::size_of::<usize>());
    let theme = Theme::dark()
        .with_style(MeterStyle(5))
        .accessible(&Accessibility {
            high_contrast: true,
            reduced_motion: true,
        });
    let probe = || {
        View::<()>::compose(|ctx| {
            assert!(ctx.theme.motion.reduced);
            assert_eq!(ctx.theme.color(Color::Text), 0xffffff);
            assert_eq!(ctx.theme.cursor.palette, CursorPalette::HighContrast);
            Ok(ctx.node().size(ctx.style::<MeterStyle>().0, 4))
        })
    };
    let view = row([
        probe(),
        probe()
            .theme_with(|t| {
                t.with_style_fn::<MeterStyle>(|cx| {
                    MeterStyle(if cx.control.selected { 12 } else { 7 })
                })
            })
            .selected(true),
        probe().theme(Theme::light().with_color(Color::Text, 0)),
        probe(),
    ]);
    let frame = view.resolve(&theme).unwrap();
    let widths: Vec<_> = frame
        .tree()
        .children
        .iter()
        .map(|n| n.style.width)
        .collect();
    assert_eq!(
        widths,
        [Size::Px(5), Size::Px(12), Size::Px(0), Size::Px(5)]
    );
}

#[test]
fn layers_clear_optional_values_and_semantic_modifiers_observe_local_themes() {
    let sound = ThemeLayer {
        feedback: Some(Feedback {
            click_sound: Some(SoundCue::UI_BUTTON_CLICK),
        }),
        ..Default::default()
    };
    let silent = ThemeLayer {
        feedback: Some(Feedback::default()),
        ..Default::default()
    };
    let theme = Theme::dark().with_layer(&sound);
    let derived = theme.clone().with_layer(&silent).with_metrics(Metrics {
        gap: 16,
        ..Default::default()
    });
    assert_eq!(theme.metrics.gap, 8);
    assert!(derived.feedback.click_sound.is_none());
    assert!(theme.feedback.click_sound.is_some());
    let label = text::<()>("A")
        .foreground(Color::Muted)
        .background(Color::Control)
        .theme_with(|t| {
            t.with_color(Color::Muted, 0x987654)
                .with_color(Color::Control, 0x777777)
        })
        .resolve(&theme)
        .unwrap();
    assert_eq!(
        label.tree().style.appearance.background,
        Some(Background::solid(0x777777))
    );
    let Some(Paint::Text(t)) = &label.tree().paint else {
        panic!()
    };
    assert!(matches!(&t.runs[0],TextRun::Span(s) if s.color==Some(0x987654)));
}

fn control() -> View<'static, ()> {
    let skin = ButtonStyle::default()
        .hovered(
            PaintPatch::default()
                .background(0x345678)
                .foreground(0xabcdef),
        )
        .pressed(PaintPatch::default().background(0x112233));
    stack([button(text(
        RichText::new()
            .push("A")
            .span(TextSpan::new("B").color(0xff1010)),
    ))
    .customize::<ButtonStyle>(move |s| s.merge(&skin))
    .key("button")
    .size(80, 30)
    .on_press(())])
    .key("page")
}

#[test]
fn paint_states_compose_and_restore_without_moving_or_rebinding() {
    let mut atlas = Atlas::default();
    let fonts = crate::support::fonts();
    let engine = Engine::new(&fonts);
    let view = control()
        .resolve(
            &Theme::dark()
                .with_motion_for(forma::model::MotionRole::Interaction, Motion::immediate()),
        )
        .unwrap();
    CanvasFrame::compile(&engine, &mut atlas, view).unwrap();
    atlas.seal();
    let frame = CanvasFrame::render(
        &engine,
        atlas.index(),
        control()
            .resolve(
                &Theme::dark()
                    .with_motion_for(forma::model::MotionRole::Interaction, Motion::immediate()),
            )
            .unwrap(),
    )
    .unwrap();
    let id = frame.at(16., 12.).unwrap();
    let hovered = frame
        .with_interaction(
            atlas.index(),
            std::time::Duration::ZERO,
            Some(id),
            None,
            None,
        )
        .unwrap()
        .unwrap();
    assert!(frame.same_input_map(&hovered));
    assert_eq!(frame.layout_boxes(), hovered.layout_boxes());
    let colors = |frame: &CanvasFrame<forma::model::Binding<()>>| {
        frame
            .stream()
            .runs
            .iter()
            .map(|r| r.color)
            .collect::<Vec<_>>()
    };
    for c in [0x345678, 0xabcdef, 0xff1010] {
        assert!(colors(&hovered).contains(&c));
    }
    assert!(
        hovered
            .with_interaction(
                atlas.index(),
                std::time::Duration::ZERO,
                Some(id),
                None,
                None
            )
            .unwrap()
            .is_none()
    );
    let pressed = hovered
        .with_interaction(
            atlas.index(),
            std::time::Duration::ZERO,
            Some(id),
            Some(id),
            Some(id),
        )
        .unwrap()
        .unwrap();
    for c in [0x112233, 0xabcdef, 0xff1010] {
        assert!(colors(&pressed).contains(&c));
    }
    let rest = pressed
        .with_interaction(atlas.index(), std::time::Duration::ZERO, None, None, None)
        .unwrap()
        .unwrap();
    assert_eq!(frame.stream(), rest.stream());
    assert!(rest.action(id).is_some());
}

#[test]
fn world_feedback_is_private_even_without_a_tooltip() {
    let mut atlas = Atlas::default();
    let fonts = crate::support::fonts();
    let engine = Engine::new(&fonts);
    let view = control()
        .resolve_for(
            &Theme::dark()
                .with_motion_for(forma::model::MotionRole::Interaction, Motion::immediate()),
            &Viewports::new(),
            Capabilities::WORLD_PANEL,
        )
        .unwrap();
    let frame = WorldPanelFrame::compile(&engine, &mut atlas, Profile::new(96, 36), view).unwrap();
    atlas.seal();
    let id = frame.targets()[0].id.0;
    // Retaining state paints must not enlarge the server's interaction entity.
    assert_eq!(frame.interaction_bounds(), Some(Rect::new(0, 0, 80, 30)));
    let shared = frame.shared_planes();
    let hover = frame.with_hover(atlas.index(), Some(id)).unwrap().unwrap();
    assert_eq!(frame.interaction_bounds(), hover.interaction_bounds());
    assert!(frame.same_input_map(&hover));
    assert_ne!(hover.planes(), frame.planes());
    let pressed = hover
        .with_interaction(atlas.index(), std::time::Duration::ZERO, Some(id), Some(id))
        .unwrap()
        .unwrap();
    assert_ne!(pressed.planes(), hover.planes());
    let rest = pressed.with_hover(atlas.index(), None).unwrap().unwrap();
    assert_eq!(rest.planes(), frame.planes());
    assert_eq!(&*shared, frame.planes());
}

#[test]
fn program_rejects_duplicate_presets_and_applies_preferences_to_all_world_panels() {
    let program = Program::<(), ()>::new(|| (), |_, _, _| {})
        .theme_preset("light", Theme::light())
        .theme_for_viewer(|_, _| ThemePreferences::preset("light"))
        .world("public", |_| world::panel(control()))
        .screen("private", |_| control());
    let viewer = Some(Viewer {
        player: PlayerId(1),
        connection: ConnectionId(2),
    });
    let colors: Vec<_> = program
        .surfaces()
        .iter()
        .map(|s| {
            program
                .resolve_theme(&program.preferences(s, &(), viewer))
                .color(Color::Surface)
        })
        .collect();
    assert_eq!(
        colors,
        [
            Theme::light().color(Color::Surface),
            Theme::light().color(Color::Surface)
        ]
    );
    assert!(
        program
            .theme_preset("light", Theme::dark())
            .validate()
            .is_err()
    );
}

#[cfg(feature = "preview-build")]
#[test]
fn open_canvas_switches_player_preset_and_preserves_focus() {
    use forma::preview::Workbench;
    use serde_json::Value;
    let program = Program::<bool, ()>::new(
        || false,
        |day, (), _| {
            day.set(!*day.read());
        },
    )
    .theme_preset(
        "day",
        Theme::light().with_cursor(CursorStyle {
            size: CursorSize::Large,
            palette: CursorPalette::Dark,
        }),
    )
    .theme_for_viewer(|day, viewer| {
        if *day && viewer.player == PlayerId(1) {
            ThemePreferences::preset("day")
        } else {
            ThemePreferences::default()
        }
    })
    .screen("settings", |_| control());
    let mut session = Workbench::program("Test", program)
        .unwrap()
        .into_session()
        .unwrap();
    let parse = |s: String| serde_json::from_str::<Value>(&s).unwrap();
    let first = parse(session.render().unwrap());
    let generation = serde_json::from_value(first["generation"].clone()).unwrap();
    let id = first["frame"]["semantics"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|n| n["target"]["index"].as_u64())
        .unwrap() as usize;
    let down = parse(session.set_pressed(generation, Some(id)).unwrap().unwrap());
    assert_eq!(down["generation"], generation);
    session.advance(50).unwrap();
    let pressed = parse(session.render().unwrap());
    assert_ne!(pressed["frame"]["stream"], first["frame"]["stream"]);
    session.set_pressed(generation, None).unwrap();
    session.dispatch(generation, id).unwrap();
    let day = parse(session.render().unwrap());
    assert_eq!(day["focused"], id);
    assert_eq!(day["frame"]["cursorStyle"]["size"], "Large");
    session.switch_player(1).unwrap();
    let other = parse(session.render().unwrap());
    assert_eq!(other["frame"]["cursorStyle"]["size"], "Normal");
    session.switch_player(0).unwrap();
    let restored = parse(session.render().unwrap());
    assert_eq!(
        restored["frame"]["cursorStyle"],
        day["frame"]["cursorStyle"]
    );
}

#[test]
fn label_roles_and_explicit_foregrounds_survive_nested_content() {
    let theme = Theme::dark();
    let label = Typography {
        weight: 700,
        ..theme.base_typography.clone()
    };
    let theme = theme.with_text_style(TextStyle::Label, label.clone());
    let explicit = theme.color(Color::Text);
    let view = button::<()>(row([
        text("A"),
        text("B")
            .foreground(explicit)
            .theme_with(|t| t.with_color(Color::Text, 0)),
    ]))
    .primary()
    .foreground(0x123456)
    .foreground(0x789abc)
    .on_press(())
    .resolve(&theme)
    .unwrap();
    for (child, rgb) in view.tree().children[0]
        .children
        .iter()
        .zip([0x789abc, explicit])
    {
        assert_eq!(child.style.typography, label);
        let Some(Paint::Text(text)) = &child.paint else {
            panic!()
        };
        assert!(matches!(&text.runs[0], TextRun::Span(span) if span.color == Some(rgb)));
    }
}

#[test]
fn missing_preset_has_a_diagnostic_and_falls_back_with_player_overrides() {
    let program = Program::<(), ()>::new(|| (), |_, _, _| {}).theme(Theme::light());
    let mut p = ThemePreferences::preset("removed");
    p.colors.insert(Color::Accent, 0x123456);
    p.accessibility.reduced_motion = true;
    assert!(
        program
            .try_resolve_theme(&p)
            .unwrap_err()
            .to_string()
            .contains("removed")
    );
    let fallback = program.resolve_theme(&p);
    assert_eq!(
        fallback.color(Color::Surface),
        Theme::light().color(Color::Surface)
    );
    assert_eq!(fallback.color(Color::Accent), 0x123456);
    assert!(fallback.motion.reduced);
}

#[test]
fn feedback_tracks_the_control_key_across_relayout_and_ignores_disabled_controls() {
    let app = |pad, enabled| stack([control().enabled(enabled).at(pad, 0)]).key("root");
    let theme =
        Theme::dark().with_motion_for(forma::model::MotionRole::Interaction, Motion::immediate());
    let mut atlas = Atlas::default();
    let fonts = crate::support::fonts();
    let engine = Engine::new(&fonts);
    let first =
        CanvasFrame::compile(&engine, &mut atlas, app(0, true).resolve(&theme).unwrap()).unwrap();
    atlas.seal();
    let id = first.at(10., 10.).unwrap();
    let active = first
        .with_interaction(
            atlas.index(),
            std::time::Duration::ZERO,
            Some(id),
            Some(id),
            None,
        )
        .unwrap()
        .unwrap();
    let next = active
        .reconcile(
            &engine,
            atlas.index(),
            app(5, true).resolve(&theme).unwrap(),
        )
        .unwrap();
    assert!(next.stream().runs.iter().any(|r| r.color == 0x345678));
    assert!(
        next.semantics
            .iter()
            .any(|s| next.interaction(&s.key).hovered && next.interaction(&s.key).focused)
    );
    let disabled = next
        .reconcile(
            &engine,
            atlas.index(),
            app(5, false).resolve(&theme).unwrap(),
        )
        .unwrap();
    assert!(disabled.at(12., 10.).is_none());
    assert!(!disabled.stream().runs.iter().any(|r| r.color == 0x345678));
}

#[cfg(feature = "preview-build")]
#[test]
fn inactive_preset_and_hover_only_image_are_included_in_pack_discovery() {
    use forma::{
        drawing::{Image, ImageFit, ImageSpec},
        preview::Workbench,
    };
    const TILE: ImageRef = ImageRef::new("test:tile", 2, 2);
    let image = Background::Image(ImageSpec::new(TILE).fit(ImageFit::Fill));
    let alt = Theme::light()
        .with_style(ButtonStyle::default().hovered(PaintPatch::default().background(image)));
    let bench = Workbench::program(
        "Textures",
        Program::<(), ()>::new(|| (), |_, _, _| {})
            .theme_preset("unused", alt)
            .screen("main", |_| button("Test").on_press(())),
    )
    .unwrap();
    let error = bench.build_atlas().err().unwrap().to_string();
    assert!(
        error.contains("unused") && error.contains("tile"),
        "{error}"
    );
    let bench = bench
        .image(&TILE, Image::from_rgba(2, 2, vec![255; 16]).unwrap())
        .unwrap();
    let atlas = bench.build_atlas().unwrap();
    bench.validate(atlas.index()).unwrap();
}

#[test]
fn slider_thumb_handles_both_limits_and_zero_length_ranges() {
    use forma::theme::SliderStyle;
    let theme = Theme::dark().with_style(SliderStyle {
        thumb: Some(PartStyle::default()),
        ..Default::default()
    });
    for (value, end) in [(0, 100), (100, 100), (0, 0)] {
        let view = slider(0..=end, value, |v| v).resolve(&theme).unwrap();
        assert_eq!(view.tree().children[0].skin.is_some(), end != 0);
        CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
    }
}

#[test]
fn feedback_can_mix_the_sampled_background_or_replace_it_explicitly() {
    let theme = Theme::dark().with_color(Color::Text, 0xffffff);
    let style = ButtonStyle::default()
        .hovered(PaintPatch::default().mix_background(Color::Text, 50))
        .pressed(PaintPatch::default().background(0x123456));
    let button = button("Save")
        .on_press(())
        .resolve(&theme.with_style(style))
        .unwrap();
    let skin = button.tree().skin.as_ref().unwrap();
    let mut style = button.tree().style.clone();
    style.appearance.background = Some(Background::rgba(0x113355, 120));
    skin.patch(2).apply(&mut style, &mut None, &[]);
    assert_eq!(
        style.appearance.background,
        Some(Background::rgba(0x8899aa, 120))
    );
    skin.patch(2 | 4).apply(&mut style, &mut None, &[]);
    assert_eq!(
        style.appearance.background,
        Some(Background::solid(0x123456))
    );
}

#[test]
fn an_explicit_translucent_background_keeps_its_alpha_during_interaction() {
    let view = button("OK")
        .background(Background::rgba(0x102030, 120))
        .on_press(())
        .resolve(&Theme::dark())
        .unwrap();
    assert!(view.tree().skin.is_none());
    assert_eq!(
        view.tree().style.appearance.background,
        Some(Background::rgba(0x102030, 120))
    );
    let with_patch = button("OK")
        .customize::<ButtonStyle>(|s| {
            s.merge(&ButtonStyle::default().hovered(PaintPatch::default().opacity(90)))
        })
        .background(Background::rgba(0x102030, 120))
        .on_press(())
        .resolve(&Theme::dark())
        .unwrap();
    assert!(with_patch.tree().skin.is_some());
}

#[test]
fn local_style_scope_is_checked_and_applied_in_order() {
    let theme = Theme::dark().with_style(MeterStyle(3));
    let probe = || View::<()>::compose(|ctx| Ok(ctx.node().size(ctx.style::<MeterStyle>().0, 10)));
    let root = column([
        probe()
            .customize::<MeterStyle>(|s| s.0 += 2)
            .customize::<MeterStyle>(|s| s.0 *= 3),
        probe(),
    ])
    .resolve(&theme)
    .unwrap();
    assert_eq!(root.tree().children[0].style.width, Size::Px(15));
    assert_eq!(root.tree().children[1].style.width, Size::Px(3));
    let err = column([probe()])
        .key("root")
        .customize::<MeterStyle>(|_| {})
        .resolve(&theme)
        .unwrap_err();
    assert!(
        matches!(err,EngineError::UnusedStyle{node,style} if node=="root" && style.ends_with("MeterStyle"))
    );
}

#[test]
fn state_edit_changes_both_semantics_and_next_message() {
    let root = column([
        switch(text("a").key("track"), false, |v| v).checked(true),
        checkbox("b", false, |v| v).checked(true),
        toggle_button("c", false, |v| v).checked(true),
    ])
    .resolve(&Theme::dark())
    .unwrap();
    for (child, role) in
        root.tree()
            .children
            .iter()
            .zip([Role::Switch, Role::Checkbox, Role::Toggle])
    {
        assert_eq!(child.role, role);
        assert!(child.state.checked);
        assert_eq!(
            root.bindings()
                .get(child.action.unwrap())
                .unwrap()
                .dispatch(&Input::Confirm),
            Response::Message(false)
        );
    }
    CanvasFrame::compile(
        &Engine::new(&crate::support::fonts()),
        &mut Atlas::default(),
        root,
    )
    .unwrap();
}

#[test]
fn timed_feedback_is_interruptible_and_idle_at_rest() {
    use std::time::Duration;
    let time = Duration::from_millis;
    let mut atlas = Atlas::default();
    let theme = Theme::dark().with_motion_for(
        forma::model::MotionRole::Interaction,
        Motion::new().easing(Easing::Linear).duration_ms(100),
    );
    let view = control().resolve(&theme).unwrap();
    let frame =
        CanvasFrame::compile(&Engine::new(&crate::support::fonts()), &mut atlas, view).unwrap();
    let id = frame.at(16., 12.).unwrap();
    assert_eq!(frame.next_interaction_change(), None);
    let hover = frame
        .with_interaction(atlas.index(), time(100), Some(id), None, None)
        .unwrap()
        .unwrap();
    assert_eq!(hover.next_interaction_change(), Some(Duration::ZERO));
    let half = hover
        .with_interaction(atlas.index(), time(150), Some(id), None, None)
        .unwrap()
        .unwrap();
    assert_ne!(half.stream(), frame.stream());
    assert!(half.same_input_map(&frame));
    let rebuilt = frame
        .with_interaction_from(atlas.index(), &half)
        .unwrap()
        .unwrap();
    assert_eq!(rebuilt.stream(), half.stream());
    assert_eq!(rebuilt.next_interaction_change(), Some(Duration::ZERO));
    let reverse = half
        .with_interaction(atlas.index(), time(150), None, None, None)
        .unwrap()
        .unwrap();
    assert_eq!(half.stream(), reverse.stream());
    let rebuilt = frame
        .with_interaction_from(atlas.index(), &reverse)
        .unwrap()
        .unwrap();
    assert_eq!(rebuilt.stream(), reverse.stream());
    let end = rebuilt
        .with_interaction(atlas.index(), time(250), None, None, None)
        .unwrap()
        .unwrap();
    assert_eq!(end.stream(), frame.stream());
    assert_eq!(end.next_interaction_change(), None);
}

#[test]
fn tooltip_clip_starts_on_show_and_is_private_to_the_world_viewer() {
    use std::time::Duration;
    let time = Duration::from_millis;
    let mut atlas = Atlas::default();
    let view = stack([button("A")
        .size(28, 20)
        .on_press(())
        .at(6, 40)
        .tooltip(text("hint").animate(Animation::fade_in().duration_ms(100)))])
    .resolve_for(
        &Theme::dark().with_motion_for(forma::model::MotionRole::Interaction, Motion::immediate()),
        &Viewports::new(),
        Capabilities::WORLD_PANEL,
    )
    .unwrap();
    let frame = WorldPanelFrame::compile(
        &Engine::new(&crate::support::fonts()),
        &mut atlas,
        Profile::new(120, 90),
        view,
    )
    .unwrap();
    let id = frame.targets()[0].id.0;
    let first = frame
        .with_interaction(atlas.index(), time(500), Some(id), None)
        .unwrap()
        .unwrap();
    assert_eq!(frame.next_interaction_change(), None);
    assert_eq!(first.next_interaction_change(), Some(Duration::ZERO));
    let last = first
        .with_interaction(atlas.index(), time(600), Some(id), None)
        .unwrap()
        .unwrap();
    assert_ne!(first.planes(), last.planes());
    let rebuilt = frame
        .with_interaction_from(atlas.index(), &first, time(600), Some(id), None)
        .unwrap()
        .unwrap();
    assert_eq!(rebuilt.planes(), last.planes());
    assert_eq!(rebuilt.next_interaction_change(), None);
    assert_eq!(last.next_interaction_change(), None);
    let hidden = last
        .with_interaction(atlas.index(), time(620), None, None)
        .unwrap()
        .unwrap();
    assert_eq!(hidden.next_interaction_change(), None);
    let restart = hidden
        .with_interaction(atlas.index(), time(700), Some(id), None)
        .unwrap()
        .unwrap();
    assert_eq!(restart.planes(), first.planes());
}

#[test]
fn hover_sprite_schedules_only_while_active() {
    for source_only in [false, true] {
        use forma::drawing::Image;
        use std::time::Duration;
        let time = Duration::from_millis;
        let mut atlas = Atlas::default();
        let sheet = ImageRef::new("sheet", 4, 1);
        atlas
            .register_image(
                "sheet",
                Image::from_rgba(
                    4,
                    1,
                    vec![0, 0, 0, 0, 255, 0, 0, 255, 0, 0, 0, 0, 0, 255, 0, 255],
                )
                .unwrap(),
            )
            .unwrap();
        let source = forma_model::PixelSheet::new(sheet, 2, 1).play(4).unwrap();
        let patch = PaintPatch::default();
        let style = ButtonStyle::default().hovered(if source_only {
            patch.image_source(source)
        } else {
            patch.image(forma_model::ImageSpec::new(
                source.crop(forma_model::Rect::new(1, 0, 1, 1)),
            ))
        });
        let theme = Theme::dark().with_style(style);
        let build = |theme: &Theme| {
            stack([button("A").size(32, 20).on_press(())])
                .resolve(theme)
                .unwrap()
        };
        let frame = CanvasFrame::compile(
            &Engine::new(&crate::support::fonts()),
            &mut atlas,
            build(&theme),
        )
        .unwrap();
        atlas.seal();
        let id = frame.at(10., 10.).unwrap();
        let start = frame
            .with_interaction(atlas.index(), time(333), Some(id), None, None)
            .unwrap()
            .unwrap();
        assert_eq!(start.next_interaction_change(), Some(time(250)));
        assert!(
            start
                .with_interaction(atlas.index(), time(500), Some(id), None, None)
                .unwrap()
                .is_none()
        );
        let next = start
            .with_interaction(atlas.index(), time(583), Some(id), None, None)
            .unwrap()
            .unwrap();
        assert_ne!(start.stream(), next.stream());
        let rest = next
            .with_interaction(atlas.index(), time(600), None, None, None)
            .unwrap()
            .unwrap();
        assert_eq!(rest.next_interaction_change(), None);
        assert_eq!(rest.stream(), frame.stream());
        let reduced = theme.accessible(&Accessibility {
            reduced_motion: true,
            ..Default::default()
        });
        let still = CanvasFrame::render(
            &Engine::new(&crate::support::fonts()),
            atlas.index(),
            build(&reduced),
        )
        .unwrap();
        assert_eq!(
            still
                .with_interaction(atlas.index(), time(333), Some(id), None, None)
                .unwrap()
                .unwrap()
                .next_interaction_change(),
            None
        );
    }
}

#[test]
fn progress_uses_the_same_measured_fill_with_and_without_motion() {
    let theme = Theme::dark();
    for (value, max, width) in [(0, 0, 0), (1, 3, 100), (2, 3, 201), (u32::MAX, 1, 301)] {
        let mut sizes = Vec::new();
        for timing in [Motion::immediate(), Motion::new()] {
            let root = stack([progress_bar::<()>(Progress::ratio(value, max))
                .key("meter")
                .width(301)])
            .key("page")
            .resolve(&theme.clone().with_motion(MotionSettings {
                value: timing,
                ..theme.motion
            }))
            .unwrap();
            let scene = Engine::default()
                .project(root.tree(), Profile::new(400, 60))
                .unwrap();
            let fill = scene
                .display_list
                .iter()
                .find(|p| scene.layout.boxes[p.node].key == "page/meter/@:fill");
            sizes.push(match fill {
                None => 0,
                Some(p) if matches!(&p.op, forma::projection::DrawOp::Vector { graphic, .. } if graphic.commands.is_empty()) => 0,
                Some(p) => p.bounds.width,
            });
            let frame =
                CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), root).unwrap();
            let fill = frame
                .layout_boxes()
                .iter()
                .find(|b| b.key == "page/meter/@:fill")
                .map_or(0, |b| b.bounds.width);
            assert_eq!(fill, 301);
        }
        assert_eq!(sizes, [width, width]);
    }
}

#[test]
fn themed_rounding_and_explicit_shapes_control_picking() {
    let theme = Theme::dark().with_style(ButtonStyle::default().radius(10));
    for (square, corner) in [(false, None), (true, Some(0))] {
        let control = button("A").size(40, 24).on_press(());
        let control = if square {
            control.hit_shape(Shape::Rectangle)
        } else {
            control
        };
        let tree = stack([control]).resolve(&theme).unwrap();
        let frame = CanvasFrame::compile(
            &Engine::new(&crate::support::fonts()),
            &mut Atlas::default(),
            tree,
        )
        .unwrap();
        assert_eq!(frame.at(0.5, 0.5), corner);
        assert_eq!(frame.at(15., 12.), Some(0));
    }
}

#[test]
fn switch_reverses_from_its_sampled_pose_without_fading_the_thumb() {
    use forma::motion::Tracks;
    use std::time::Duration;

    let ms = Duration::from_millis;
    for theme in [
        Theme::dark(),
        Theme::light(),
        Theme::dark().accessible(&Accessibility {
            high_contrast: true,
            ..Default::default()
        }),
    ] {
        let build = |on| switch("Music", on, |v| v).resolve(&theme).unwrap();
        let off = build(false);
        let on = build(true);
        let opening = Tracks::default()
            .retarget(off.tree(), ms(0), false)
            .unwrap()
            .retarget(on.tree(), ms(0), false)
            .unwrap();
        let closing = opening.retarget(off.tree(), ms(83), false).unwrap();
        let sample = |tracks: &Tracks, checked, time| {
            let mut view = build(checked);
            tracks.sample(view.tree_mut(), ms(time)).unwrap();
            let track = &view.tree().children[0];
            let thumb = &track.children[0];
            assert_eq!(
                thumb.style.appearance.background,
                Some(Background::solid(theme.color(Color::OnAccent)))
            );
            assert_ne!(
                thumb.style.appearance.background,
                track.style.appearance.background
            );
            let x = thumb.layer.unwrap().transform.map([0., 0.])[0];
            (x, track.style.appearance.background.clone())
        };
        let mid = sample(&opening, true, 83);
        assert!(mid.0.fract() != 0.);
        assert_ne!(mid.1, sample(&opening, true, 0).1);
        assert_ne!(mid.1, sample(&opening, true, 200).1);
        assert_eq!(mid, sample(&closing, false, 83));
        assert!(sample(&closing, false, 133).0 < mid.0);
        assert_eq!(sample(&closing, false, 283), sample(&opening, true, 0));
    }
}

#[test]
fn progress_moves_smoothly_to_and_from_zero() {
    use forma::motion::Tracks;
    use std::time::Duration;
    let theme = Theme::dark().with_motion(MotionSettings {
        value: Motion::new().duration_ms(100).easing(Easing::Linear),
        ..Default::default()
    });
    for styled in [false, true] {
        let build = |value| {
            let bar = progress_bar::<()>(Progress::ratio(value, 100))
                .key("bar")
                .width(Size::Percent(100));
            let bar = if styled {
                bar.customize::<ProgressBarStyle>(|style| {
                    style.fill =
                        PartStyle::default().base(PaintPatch::default().background(Color::Accent));
                })
            } else {
                bar
            };
            stack([bar]).resolve(&theme).unwrap()
        };
        for (a, b) in [(0, 100), (100, 0)] {
            let old = build(a);
            let mut new = build(b);
            let tracks = Tracks::default()
                .retarget(old.tree(), Duration::ZERO, false)
                .unwrap()
                .retarget(new.tree(), Duration::ZERO, false)
                .unwrap();
            let now = Duration::from_millis(50);
            assert_eq!(tracks.patch(now).unwrap().is_none(), styled);
            tracks.sample(new.tree_mut(), now).unwrap();
            let scene = Engine::default()
                .project(new.tree(), Profile::new(140, 24))
                .unwrap();
            let fill = scene
                .display_list
                .iter()
                .find(|p| scene.layout.boxes[p.node].key.ends_with("bar/@:fill"))
                .unwrap();
            assert_eq!(fill.bounds.width, 70);
        }
    }
}

#[cfg(feature = "preview-build")]
#[test]
fn feedback_ticks_reuse_the_view_and_stop_when_the_transition_finishes() {
    use forma::preview::Workbench;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    for (smooth, interval) in [(false, 50), (true, 17)] {
        let calls = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        let program = Program::new(|| (), |_, (), _| ())
            .theme(Theme::dark().with_motion_for(
                forma::model::MotionRole::Interaction,
                Motion::new().duration_ms(100),
            ))
            .screen("page", move |_| {
                count.fetch_add(1, Ordering::Relaxed);
                control()
            });
        let mut session = Workbench::program("Test", program)
            .unwrap()
            .smooth_preview(smooth)
            .into_session()
            .unwrap();
        let parse = |s: String| serde_json::from_str::<serde_json::Value>(&s).unwrap();
        let first = parse(session.render().unwrap());
        let generation = serde_json::from_value(first["generation"].clone()).unwrap();
        let before = calls.load(Ordering::Relaxed);
        let hover = parse(session.hover(generation, Some([14, 12])).unwrap().unwrap());
        assert_eq!(hover["nextMs"], interval);
        session.advance(50).unwrap();
        let middle = parse(session.render().unwrap());
        assert_eq!(middle["nextMs"], interval);
        session.advance(50).unwrap();
        let end = parse(session.render().unwrap());
        assert!(end["nextMs"].is_null());
        assert_eq!(end["generation"], generation);
        assert_eq!(calls.load(Ordering::Relaxed), before);
    }
}

#[test]
fn tooltip_entry_and_explicit_motion_validate_together() {
    let project = |entry| {
        let tip = forma_model::Node::new("tip")
            .size(30, 16)
            .bg_rgb(0x334455)
            .enter(entry)
            .animate(Animation::fade_in());
        let root = forma_model::Node::new("owner")
            .size(80, 32)
            .on_click(())
            .tooltip(tip);
        CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), root)
    };
    assert!(project(Animation::slide_from_y(4)).is_ok());
    assert!(project(Animation::fade_out()).is_err());
}

#[test]
fn switches_commit_a_directional_drag_once_and_keep_primary_activation() {
    let theme = Theme::light();
    let ui = Ui::<design::Material>::default();
    for (direction, sign) in [(LayoutDirection::Ltr, 1), (LayoutDirection::Rtl, -1)] {
        for checked in [true, false] {
            let view = ui
                .switch("Music", false, |v| v)
                .checked(checked)
                .direction(direction)
                .resolve(&theme)
                .unwrap();
            let root = view.tree();
            let binding = |action| view.bindings().get(action).unwrap();
            let primary = binding(root.action.unwrap());
            let drag = binding(root.drag_action.unwrap());
            assert_eq!(
                primary.dispatch(&Input::Confirm),
                Response::Message(!checked)
            );
            let horizontal = if checked { -sign } else { sign };
            let gesture = |phase, dx, dy| {
                drag.dispatch(&Input::Drag(DragEvent {
                    phase,
                    start: [20, 10],
                    position: [20 + dx * horizontal, 10 + dy],
                    size: [60, 20],
                    thumb_value: None,
                }))
            };
            let mut session = Session::default();
            for phase in [DragPhase::Start, DragPhase::Move, DragPhase::Cancel] {
                assert_eq!(session.apply(gesture(phase, 20, 0)), None);
                assert_eq!(session.locals().is_empty(), phase != DragPhase::Move);
            }
            for (dx, dy) in [(0, 0), (-10, 1), (3, 0), (8, 10), (8, -8)] {
                assert_eq!(session.apply(gesture(DragPhase::End, dx, dy)), None);
            }
            assert_eq!(
                session.apply(gesture(DragPhase::End, 10, -2)),
                Some(!checked)
            );
            assert!(session.locals().is_empty());
        }
    }

    let row = row([
        switch("Click only", false, |v| v),
        ui.switch("Off", false, |v| v).enabled(false),
        ui.checkbox("Checkbox", false, |v| v),
        ui.toggle_button("Button", false, |v| v),
        switch::drag(design::Switch::new("Custom", true, |v| v), |label| label),
    ])
    .resolve(&theme)
    .unwrap();
    assert!(
        row.tree().children[..4]
            .iter()
            .all(|item| item.drag_action.is_none())
    );
    assert!(row.tree().children[4].drag_action.is_some());
}

#[test]
fn same_values_and_actions_across_presets_and_surface_fallbacks() {
    use forma::theme::{liquid_glass, material};
    fn controls(ui: Ui<impl Design>) -> View<'static, u8> {
        column([
            ui.switch("Music", true, u8::from),
            ui.picker([(1, "Low"), (2, "High")], 2, |key| key)
                .key("quality"),
        ])
    }
    let glass = liquid_glass::system().unwrap();
    let material = material::light();
    let standard = design::standard(Theme::dark());
    for (controls, theme, caps, layout, drag) in [
        (
            controls(standard.ui()),
            standard.theme(),
            Capabilities::SCREEN,
            forma::model::Layout::Column,
            false,
        ),
        (
            controls(material.ui()),
            material.theme(),
            Capabilities::SCREEN,
            forma::model::Layout::Row,
            true,
        ),
        (
            controls(glass.ui()),
            glass.theme(),
            Capabilities::WORLD_PANEL,
            forma::model::Layout::Column,
            false,
        ),
        (
            controls(glass.ui()),
            glass.theme(),
            Capabilities::NATIVE_DIALOG,
            forma::model::Layout::Column,
            false,
        ),
    ] {
        let view = controls
            .resolve_for(theme, &Viewports::new(), caps)
            .unwrap();
        let switch = &view.tree().children[0];
        assert_eq!(switch.drag_action.is_some(), drag);
        let picker = &view.tree().children[1];
        assert_eq!(picker.role, Role::RadioGroup);
        assert_eq!(picker.style.layout, layout);
        assert!(picker.children[1].state.checked);
        for (item, value) in [
            (switch, 0),
            (&picker.children[0], 1),
            (&picker.children[1], 2),
        ] {
            let binding = view.bindings().get(item.action.unwrap()).unwrap();
            assert_eq!(binding.dispatch(&Input::Confirm), Response::Message(value));
        }
    }

    let mut atlas = Atlas::default();
    liquid_glass::register(&mut atlas).unwrap();
    liquid_glass::register(&mut atlas).unwrap();
    let view = controls(glass.ui()).resolve(glass.theme()).unwrap();
    let picker = &view.tree().children[1];
    assert_eq!(picker.role, Role::Select);
    assert_eq!(picker.children.len(), 1);
    let mut session = Session::default();
    let old = session.sample_requests();
    let trigger = view.bindings().get(picker.action.unwrap()).unwrap();
    assert_eq!(session.apply(trigger.dispatch(&Input::Confirm)), None);
    assert!(!session.locals().is_empty());
    // A frame from before the open request cannot dismiss it. The next
    // published frame with an inline picker must forget the old menu.
    let inline = controls(standard.ui()).resolve(&Theme::light()).unwrap();
    let frame = CanvasFrame::compile(&Engine::new(&support::fonts()), &mut atlas, inline).unwrap();
    assert!(session.publish_screen(old, &frame, None));
    assert!(!session.locals().is_empty());
    assert!(session.publish_screen(session.sample_requests(), &frame, None));
    assert!(session.locals().is_empty());
}
