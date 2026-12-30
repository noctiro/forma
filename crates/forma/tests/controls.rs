//! Control composition, layout, and interrupted interaction feedback.
#![cfg(feature = "preview")]

use forma::{
    drawing::{Atlas, CanvasFrame, Engine, WorldPanelFrame},
    model::{Response, Viewports},
    motion::Tracks,
    prelude::*,
    preview::{PreviewBundle, Rasterizer},
};
use std::time::Duration;

fn theme() -> Theme {
    Theme::dark().with_font(Font::Native)
}

#[test]
fn active_tab_does_not_expand_the_hit_area_of_its_label() {
    for active in [0, 1] {
        let shifted = button("More")
            .size(48, 20)
            .key("more")
            .position(Position::Relative(-36, 0))
            .on_press(9);
        let tabs = tabs([(0, text("Left").width(48)), (1, shifted)], active, |v| v);
        let view = stack([tabs.height(32)]).resolve(&theme()).unwrap();
        let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
        let hit = frame.pick(60., 16.).unwrap();
        assert_eq!(
            hit.0.dispatch(&Input::Confirm),
            Response::Message(0),
            "active = {active}"
        );
    }
}

#[test]
fn closed_select_does_not_retain_an_unrelated_column() {
    let engine = Engine::default();
    let trigger = select(button("Options").on_press(0), None);
    let rows = (0..200).map(|i| text("item").width(64).height(12).key(i));
    let view = column([trigger, column(rows).key("rows").height(2400)])
        .key("page")
        .resolve(&theme())
        .unwrap();
    let scene = engine.project(view.tree(), Profile::new(960, 540)).unwrap();
    let retained = scene
        .layers
        .iter()
        .filter(|l| l.key.starts_with("page/rows/"))
        .count();
    assert_eq!(retained, 0, "unrelated retained rows");
}

#[test]
fn hover_duration_survives_changes_to_the_background() {
    let theme = theme().with_motion_for(
        forma::model::MotionRole::Interaction,
        Motion::new().duration_ms(500).easing(Easing::Linear),
    );
    let ms = Duration::from_millis;
    for moving in [false, true] {
        let view = |on| switch("", on, |v| v).key("switch").resolve(&theme).unwrap();
        let mut atlas = Atlas::default();
        let engine = Engine::default();
        let off = view(false);
        let tracks = Tracks::default()
            .retarget(off.tree(), ms(0), false)
            .unwrap()
            .retarget(view(moving).tree(), ms(0), false)
            .unwrap();
        let mut frame = CanvasFrame::compile(&engine, &mut atlas, off).unwrap();
        atlas.seal();
        for now in [ms(0), ms(50)] {
            let mut next = view(moving);
            tracks.sample(next.tree_mut(), now).unwrap();
            frame = frame.reconcile(&engine, atlas.index(), next).unwrap();
            let stream = frame.shared_stream();
            frame
                .set_interaction(atlas.index(), now, Some(0), None, None)
                .unwrap();
            if now.is_zero() {
                assert!(std::sync::Arc::ptr_eq(&stream, &frame.shared_stream()));
            }
            assert!(
                frame.next_interaction_change().is_some(),
                "hover ended at {now:?}, moving = {moving}"
            );
        }
    }
}

#[test]
fn reversing_a_half_pixel_translation_keeps_the_displayed_position() {
    let theme = theme().with_motion_for(
        forma::model::MotionRole::State,
        Motion::new().duration_ms(200).easing(Easing::Linear),
    );
    let ms = Duration::from_millis;
    let view = |selected| {
        stack([tabs(
            [(0, text("A").width(67)), (1, text("B").width(67))],
            selected,
            |v| v,
        )
        .key("mode")
        .height(36)])
        .resolve(&theme)
        .unwrap()
    };
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    let start = view(0);
    let mut tracks = Tracks::default()
        .retarget(start.tree(), ms(0), false)
        .unwrap();
    let mut frame = CanvasFrame::compile(&engine, &mut atlas, start).unwrap();
    atlas.seal();
    frame
        .bind_layout(atlas.index(), &mut tracks, ms(0))
        .unwrap();
    let bundle = PreviewBundle::from_atlas(&atlas).unwrap();
    let mut sample = |time, selected| {
        let now = ms(time);
        let mut next = view(selected);
        tracks = tracks.retarget(next.tree(), now, false).unwrap();
        tracks.sample(next.tree_mut(), now).unwrap();
        frame = frame.reconcile(&engine, atlas.index(), next).unwrap();
        frame.bind_layout(atlas.index(), &mut tracks, now).unwrap();
        let left = frame
            .layout_boxes()
            .iter()
            .find(|b| b.key.ends_with("/@:indicator"))
            .unwrap()
            .bounds
            .left;
        let pixels = Rasterizer::new(&bundle)
            .rasterize_canvas(&frame, Rect::new(0, 0, 200, 36), Default::default())
            .unwrap();
        (left, pixels)
    };
    let _ = sample(0, 1);
    let (before, a) = sample(100, 1);
    let (after, b) = sample(100, 0);
    assert_eq!(before, after, "indicator moved at reversal");
    assert!(a == b, "indicator pixels changed at reversal");
}

#[test]
fn near_accent_background_preserves_a_distinct_indicator() {
    let theme = theme();
    let base = theme.color(Color::Accent) + 1;
    let custom = theme.with_style(TabsStyle {
        track: PaintPatch::default().background(base),
        ..Default::default()
    });
    let view = tabs([(0, text("A")), (1, text("B"))], 0, |n| n)
        .resolve(&custom)
        .unwrap();
    let indicator = view.tree().children.last().unwrap();
    let Some(Background::Solid(ink)) = indicator.style.appearance.background else {
        panic!("missing indicator")
    };
    let delta = ink
        .rgb_bits()
        .to_be_bytes()
        .into_iter()
        .zip(base.to_be_bytes())
        .map(|(a, b)| a.abs_diff(b))
        .max()
        .unwrap();
    assert!(
        delta > 1,
        "indicator #{:06x} on #{base:06x}",
        ink.rgb_bits()
    );
}

#[test]
fn world_tabs_keep_a_selection_cue_with_an_explicit_button_variant() {
    let engine = Engine::default();
    let theme = theme().with_style(ButtonStyle::default().variant(ButtonVariant::Tonal));
    let mut atlas = Atlas::default();
    let mut render = |selected| {
        let v = tabs([(0, text("One")), (1, text("Two"))], selected, |n| n)
            .resolve_for(&theme, &Viewports::default(), Capabilities::WORLD_PANEL)
            .unwrap();
        WorldPanelFrame::compile(&engine, &mut atlas, Profile::new(200, 40), v).unwrap()
    };
    let a = render(0);
    let b = render(1);
    assert!(
        a.planes() != b.planes(),
        "selection change produced identical world planes"
    );
}

#[test]
fn surface_patches_match_full_render_during_hover_and_reversal() {
    let ms = Duration::from_millis;
    let theme = theme()
        .with_motion_for(
            forma::model::MotionRole::State,
            Motion::new().duration_ms(200),
        )
        .with_motion_for(
            forma::model::MotionRole::Interaction,
            Motion::new().duration_ms(400),
        );
    let view = |checked| {
        column([
            switch("Music", checked, |v| v).key("music"),
            checkbox("Loop", checked, |v| v).key("loop"),
        ])
        .resolve(&theme)
        .unwrap()
    };
    let engine = Engine::default();
    let mut atlas = Atlas::default();
    let mut frame = CanvasFrame::compile(&engine, &mut atlas, view(false)).unwrap();
    CanvasFrame::compile(&engine, &mut atlas, view(true)).unwrap();
    atlas.seal();
    let mut tracks = Tracks::default()
        .retarget(view(false).tree(), ms(0), false)
        .unwrap();
    let mut full = frame.clone();
    for (time, on) in [
        (0, true),
        (50, true),
        (80, false),
        (120, false),
        (320, false),
    ] {
        let now = ms(time);
        let mut tree = view(on);
        if time == 0 || time == 80 {
            tracks = tracks.retarget(tree.tree(), now, false).unwrap();
        }
        tracks.sample(tree.tree_mut(), now).unwrap();
        if time == 0 || time == 80 {
            frame = frame
                .reconcile(&engine, atlas.index(), tree.clone())
                .unwrap();
        } else {
            let patch = tracks.patch(now).unwrap().expect("solid surface patch");
            assert!(frame.accepts(&patch));
            frame = frame.patched(atlas.index(), patch).unwrap();
        }
        let next = CanvasFrame::render(&engine, atlas.index(), tree).unwrap();
        full = next
            .with_interaction_from(atlas.index(), &full)
            .unwrap()
            .unwrap_or(next);
        for f in [&mut full, &mut frame] {
            f.set_interaction(atlas.index(), now, Some(0), Some(1), None)
                .unwrap();
        }
        assert_eq!(frame.stream(), full.stream(), "at {time} ms");
        assert_eq!(frame.targets(), full.targets());
    }
}

#[test]
fn custom_behavior_preserves_the_root_and_honors_range_boundaries() {
    use forma::model::Response;
    let theme = theme();
    let toggle = toggleable(
        ToggleRole::Toggle,
        row([text("Sound"), button("More").key("more").on_press(3)]).key("audio"),
        false,
        u32::from,
    )
    .checked(true)
    .resolve(&theme)
    .unwrap();
    let root = toggle.tree();
    assert_eq!(root.key, "audio");
    assert_eq!(root.children[1].key, "audio/more");
    assert_eq!(root.role, Role::Toggle);
    assert!(root.state.checked);
    assert_eq!(
        toggle
            .bindings()
            .get(root.action.unwrap())
            .unwrap()
            .dispatch(&Input::Confirm),
        Response::Message(0)
    );
    let value = slider_with(
        10..=20,
        25,
        |v| v,
        |progress| {
            assert_eq!(progress.sample(Duration::ZERO), 1.);
            text("Gain").key("gain").size(180, 40)
        },
    )
    .label("Gain")
    .resolve(&theme)
    .unwrap();
    assert_eq!(value.tree().key, "gain");
    assert_eq!(value.tree().role, Role::Slider);
    assert!(value.tree().drag_action.is_some());
    assert!(
        slider_with(5..=5, 2, |v| v, |_| text("Gain"))
            .resolve(&theme)
            .unwrap()
            .tree()
            .action
            .is_none()
    );
    let range = std::ops::RangeInclusive::new(20, 10);
    assert!(
        slider_with(range, 12, |v| v, |_| unreachable!())
            .resolve(&theme)
            .is_err()
    );
}

#[test]
fn slider_track_and_custom_thumb_share_the_center_of_the_input_target() {
    let theme = theme().with_style(SliderStyle {
        height: Some(6),
        hit_height: Some(36),
        thumb_size: Some([12, 22]),
        thumb_radius: Some(6),
        thumb: Some(PartStyle::default()),
        ..Default::default()
    });
    let view = stack([slider(0..=100, 50, |v| v).key("gain").width(200)])
        .resolve(&theme)
        .unwrap();
    let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
    let area = |key: &str| {
        frame
            .layout_boxes()
            .iter()
            .find(|b| b.key.ends_with(key))
            .unwrap()
            .bounds
    };
    assert_eq!(area("gain").height, 36);
    assert_eq!(area("/@:track"), Rect::new(0, 15, 200, 6));
    assert_eq!(area("/@:thumb"), Rect::new(94, 7, 12, 22));
    assert_eq!(frame.bounds(0).unwrap(), area("gain"));
}

#[test]
fn press_and_release_clocks_survive_rebuilds_without_active_input() {
    let theme = theme().with_motion_for(
        forma::model::MotionRole::Interaction,
        Motion::new().duration_ms(500).easing(Easing::Linear),
    );
    let view = |on| switch("", on, |v| v).key("power").resolve(&theme).unwrap();
    let engine = Engine::default();
    let mut atlas = Atlas::default();
    let mut frame = CanvasFrame::compile(&engine, &mut atlas, view(false)).unwrap();
    atlas.seal();
    for (ms, active, on, playing) in [
        (0, true, false, true),
        (25, true, true, true),
        (50, true, true, false),
        (65, false, false, true),
        (160, false, true, true),
        (565, false, true, false),
    ] {
        frame = frame.reconcile(&engine, atlas.index(), view(on)).unwrap();
        frame
            .set_interaction(
                atlas.index(),
                Duration::from_millis(ms),
                None,
                None,
                active.then_some(0),
            )
            .unwrap();
        assert_eq!(
            frame.next_interaction_change().is_some(),
            playing,
            "at {ms} ms"
        );
    }
}

#[test]
fn slider_owns_horizontal_keys_even_at_limits_and_preserves_other_bindings() {
    use forma::i18n::LayoutDirection;
    let content = |_| {
        row([button("More").key("child").on_press(42)])
            .key("level")
            .on_press(77)
            .on_drag(|_| 78)
            .on_shortcut(Shortcut::Left, 79)
            .on_shortcut(Shortcut::Right, 80)
            .on_shortcut(Shortcut::ShiftLeft, 81)
            .on_shortcut(Shortcut::Up, 82)
    };
    for direction in [LayoutDirection::Ltr, LayoutDirection::Rtl] {
        for (max, input, less, more) in [
            (10, 2, None, None),
            (20, 2, None, Some(11)),
            (20, 15, Some(14), Some(16)),
            (20, u32::MAX, Some(19), None),
        ] {
            let view = slider_with(10..=max, input, |x| x, content)
                .direction(direction)
                .label("Volume")
                .resolve(&theme())
                .unwrap();
            let root = view.tree();
            assert_eq!(
                root.range,
                Some(forma::model::RangeValue {
                    min: 10,
                    max,
                    value: input.clamp(10, max),
                })
            );
            assert_eq!(root.label.as_deref(), Some("Volume"));
            let dispatch = |id| view.bindings().get(id).unwrap().dispatch(&Input::Confirm);
            let key = |k| root.shortcuts.get(&k).copied().map(dispatch);
            let [left, right] = if direction.is_rtl() {
                [more, less]
            } else {
                [less, more]
            };
            assert_eq!(key(Shortcut::Left), left.map(Response::Message));
            assert_eq!(key(Shortcut::Right), right.map(Response::Message));
            assert_eq!(key(Shortcut::ShiftLeft), Some(Response::Message(81)));
            assert_eq!(key(Shortcut::Up), Some(Response::Message(82)));
            assert_eq!(
                dispatch(root.children[0].action.unwrap()),
                Response::Message(42)
            );
            assert_eq!(root.action.is_some(), max != 10);
            assert_eq!(root.drag_action.is_some(), max != 10);
            assert_eq!(root.state.interactive(), max != 10);
        }
    }
}

#[test]
fn world_slider_drops_custom_drag_and_keyboard_handlers_but_keeps_pointer_input() {
    let view = slider_with(
        0..=20,
        10,
        |x| x,
        |_| {
            text("Level")
                .size(100, 20)
                .on_drag(|_| 77)
                .on_shortcut(Shortcut::Right, 78)
        },
    )
    .resolve_for(&theme(), &Viewports::default(), Capabilities::WORLD_PANEL)
    .unwrap();
    assert!(view.tree().shortcuts.is_empty());
    assert!(view.tree().drag_action.is_none());
    assert!(view.tree().action.is_some());
}

#[test]
fn world_boolean_controls_sample_on_the_host_and_respect_reduced_motion() {
    use forma::i18n::LayoutDirection;
    let ms = Duration::from_millis;
    let engine = Engine::default();
    let profile = Profile::new(180, 60);
    for direction in [LayoutDirection::Ltr, LayoutDirection::Rtl] {
        for reduced_motion in [false, true] {
            let theme = theme().accessible(&Accessibility {
                reduced_motion,
                ..Default::default()
            });
            let view = |checked| {
                column([
                    switch("", checked, |v| v).key("music"),
                    checkbox("", checked, |v| v).key("loop"),
                ])
                .key("settings")
                .direction(direction)
                .resolve_for(&theme, &Viewports::default(), Capabilities::WORLD_PANEL)
                .unwrap()
            };
            let mut atlas = Atlas::default();
            let start = view(false);
            let tracks = Tracks::default()
                .retarget(start.tree(), ms(0), false)
                .unwrap()
                .retarget(view(true).tree(), ms(0), false)
                .unwrap();
            let off = WorldPanelFrame::compile(&engine, &mut atlas, profile, start).unwrap();
            let on = WorldPanelFrame::compile(&engine, &mut atlas, profile, view(true)).unwrap();
            atlas.seal();
            let thumb = |frame: &WorldPanelFrame<forma::model::Binding<bool>>| {
                frame
                    .layout_boxes()
                    .iter()
                    .find(|b| b.key.ends_with("/@:thumb"))
                    .unwrap()
                    .bounds
                    .left
            };
            let delta = thumb(&on) - thumb(&off);
            assert_eq!(delta, if direction.is_rtl() { -14 } else { 14 });
            let mut sample = view(true);
            tracks.sample(sample.tree_mut(), ms(100)).unwrap();
            let mark = &sample.tree().children[1].children[0].children[0];
            assert!(mark.key.ends_with("/@:mark"));
            let opacity = mark.layer.map_or(255, |layer| layer.opacity);
            if reduced_motion {
                assert_eq!(opacity, 255);
            } else {
                assert!((1..255).contains(&opacity));
            }
            let mid = WorldPanelFrame::render(&engine, atlas.index(), profile, sample).unwrap();
            assert_eq!(mid.targets(), on.targets());
            assert_eq!(mid.semantics(), on.semantics());
            if reduced_motion {
                assert_eq!(thumb(&mid), thumb(&on));
                assert_eq!(mid.planes(), on.planes());
            } else {
                let travel = (thumb(&mid) - thumb(&off)).abs();
                assert!((1..14).contains(&travel), "travel = {travel}");
                assert_ne!(mid.planes(), off.planes());
                assert_ne!(mid.planes(), on.planes());
            }
        }
    }
}

#[test]
fn unavailable_adapters_retain_their_values_and_expose_no_live_target() {
    for loading in [false, true] {
        let view = column([
            toggleable(ToggleRole::Toggle, button("Pin"), true, u32::from).key("pin"),
            choice_group(ChoiceRole::Radio, [(1, text("Auto"))], 1, |value| value).key("mode"),
            slider_with(0..=10, 3, |v| v, |_| text("Gain").size(80, 20)).key("gain"),
        ])
        .key("settings")
        .enabled(loading)
        .loading(loading)
        .resolve(&theme())
        .unwrap();
        let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
        let expected = if loading {
            Availability::Loading
        } else {
            Availability::Disabled
        };
        for role in [Role::Toggle, Role::Radio, Role::Slider] {
            let node = frame.semantics.iter().find(|n| n.role == role).unwrap();
            assert_eq!(node.state.availability, expected);
            assert!(node.target.is_none());
            if role == Role::Slider {
                assert_eq!(node.range.unwrap().value, 3);
            } else {
                assert!(node.state.checked);
            }
        }
    }
}

#[test]
#[cfg(all(feature = "preview-build", not(target_arch = "wasm32")))]
fn reduced_motion_reaches_custom_views_before_layout_and_effect_selection() {
    use std::sync::{Arc, Mutex};
    let observed = Arc::new(Mutex::new(Vec::new()));
    let views = Arc::clone(&observed);
    let app: Program<(), ()> = Program::new(|| (), |_, _, _| ()).screen(
        ScreenSpec::new("motion").post_effect_if(PostEffect::external("test:trail"), |_, ctx| {
            assert!(!ctx.preferences.accessibility.reduced_motion);
            !ctx.accessibility.reduced_motion
        }),
        move |_| {
            let views = Arc::clone(&views);
            View::compose(move |ctx| {
                let reduced = ctx.theme.accessibility().reduced_motion;
                assert_eq!(ctx.theme.motion_for(MotionRole::State).is_none(), reduced);
                views.lock().unwrap().push(reduced);
                Ok(ctx.node().size(if reduced { 48 } else { 32 }, 32))
            })
        },
    );
    let mut session = forma::preview::Workbench::program("motion", app)
        .unwrap()
        .into_session()
        .unwrap();
    assert!(observed.lock().unwrap().contains(&true));
    for reduced in [false, true, false] {
        observed.lock().unwrap().clear();
        session.reduce_motion(reduced);
        let snapshot = session.render().unwrap();
        assert_eq!(snapshot.contains("test:trail"), !reduced);
        assert_eq!(observed.lock().unwrap().last(), Some(&reduced));
    }
}

#[test]
fn slider_uses_the_visible_thumb_and_keeps_the_grab_point_across_rebuilds() {
    use forma::runtime::input::{DragCapture, press};
    let theme = theme().with_style(SliderStyle {
        thumb: Some(PartStyle::default()),
        thumb_size: Some([20, 16]),
        ..Default::default()
    });
    let build = |value, width| {
        let view = stack([slider(0..=100, value, |v| v)
            .key("gain")
            .size(width, 36)
            .padding(10)])
        .resolve(&theme)
        .unwrap();
        CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap()
    };
    let frame = build(30, 140);
    let click = |frame: &CanvasFrame<forma::model::Binding<u32>>, x| {
        let hit = frame.pick_for(x, 18.5, MouseButton::Primary).unwrap();
        hit.action
            .dispatch(&press(&hit, MouseButton::Primary, Modifiers::default()))
    };
    for (x, value) in [(20.5, 0), (50.5, 30), (57.5, 30), (70.5, 50), (120.5, 100)] {
        assert_eq!(click(&frame, x), Response::Message(value), "x = {x}");
    }
    let capture = DragCapture::begin(&frame, 0, [57, 18]).unwrap();
    for (x, before, value, phase) in [
        (57, 30, 30, DragPhase::Start),
        (67, 30, 40, DragPhase::Move),
        (77, 40, 50, DragPhase::End),
    ] {
        let current = build(before, 140);
        let (action, input) = capture.event(&current, [x, 18], phase).unwrap();
        assert_eq!(action.dispatch(&input), Response::Message(value));
    }
    for width in [40, 35] {
        let narrow = build(30, width);
        assert_eq!(click(&narrow, 18.5), Response::Ignored);
        assert_eq!(
            narrow
                .target(0)
                .unwrap()
                .range_axis
                .as_ref()
                .unwrap()
                .travel,
            0
        );
    }
}

#[test]
fn slider_respects_custom_content_direction_and_explicit_track_insets() {
    use forma::{i18n::LayoutDirection, runtime::input::press};
    let view = stack([slider_with(
        0..=100,
        50,
        |v| v,
        |_| {
            stack([])
                .size(131, 24)
                .direction(LayoutDirection::Rtl)
                .range_insets(10, 20)
        },
    )])
    .resolve(&theme())
    .unwrap();
    let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
    for (x, value) in [(20.5, 100), (70.5, 50), (120.5, 0)] {
        let hit = frame.pick_for(x, 10.5, MouseButton::Primary).unwrap();
        assert_eq!(
            hit.action
                .dispatch(&press(&hit, MouseButton::Primary, Modifiers::default())),
            Response::Message(value)
        );
    }
    let left = frame.resolve_shortcut(Some(0), Shortcut::Left).unwrap();
    assert_eq!(left.dispatch(&Input::Confirm), Response::Message(51));
}

#[test]
fn focus_and_its_tooltip_do_not_survive_loss_of_keyboard_participation() {
    let view = |focusable| {
        button("Open")
            .key("open")
            .on_press(())
            .focusable(focusable)
            .tooltip(text("Hint"))
            .resolve(&theme())
            .unwrap()
    };
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    let frame = CanvasFrame::compile(&engine, &mut atlas, view(true)).unwrap();
    let next = CanvasFrame::compile(&engine, &mut atlas, view(false)).unwrap();
    let focused = frame
        .with_interaction(atlas.index(), Duration::ZERO, None, Some(0), None)
        .unwrap()
        .unwrap();
    assert_eq!(focused.tooltip_owner(), Some("open"));
    let restored = next
        .with_interaction_from(atlas.index(), &focused)
        .unwrap()
        .unwrap_or(next);
    assert_eq!(restored.tooltip_owner(), None);
    assert_eq!(
        restored.interaction("open"),
        forma::model::InteractionState::default()
    );
}

#[test]
fn progress_measures_the_content_box_after_parent_constraints_and_padding() {
    let theme = theme();
    let engine = Engine::default();
    let half = Progress::ratio(1, 2);
    for rtl in [false, true] {
        let bar = progress_bar::<()>(half)
            .size(200, 24)
            .padding(4)
            .style(|s| s.constraints.max_width = Some(108))
            .direction(if rtl {
                forma::i18n::LayoutDirection::Rtl
            } else {
                forma::i18n::LayoutDirection::Ltr
            });
        let view = stack([bar.key("bar")]).resolve(&theme).unwrap();
        let scene = engine.project(view.tree(), Profile::new(320, 100)).unwrap();
        let ink = scene
            .display_list
            .iter()
            .find(|p| scene.layout.boxes[p.node].key.ends_with("/@:fill"))
            .unwrap();
        assert_eq!(ink.bounds, Rect::new(if rtl { 54 } else { 4 }, 4, 50, 16));
    }
    let ring = progress_ring::<()>(half)
        .size(Size::Percent(100), 40)
        .padding(4);
    let view = stack([ring.key("ring")])
        .size(96, 60)
        .resolve(&theme)
        .unwrap();
    let scene = engine.project(view.tree(), Profile::new(96, 60)).unwrap();
    assert_eq!(scene.display_list.len(), 2);
    for ink in &scene.display_list {
        assert_eq!(ink.bounds, Rect::new(32, 4, 32, 32));
    }
}

#[test]
fn world_slider_uses_the_same_thumb_travel_in_right_to_left_layout() {
    use forma::{i18n::LayoutDirection, runtime::input::press};
    let theme = theme().with_style(SliderStyle {
        thumb_size: Some([20, 16]),
        thumb: Some(PartStyle::default()),
        ..Default::default()
    });
    let view = stack([slider(0..=100, 30, |v| v)
        .key("gain")
        .size(140, 36)
        .padding(10)
        .direction(LayoutDirection::Rtl)])
    .resolve_for(&theme, &Viewports::default(), Capabilities::WORLD_PANEL)
    .unwrap();
    let frame = WorldPanelFrame::compile(
        &Engine::default(),
        &mut Atlas::default(),
        Profile::new(140, 36),
        view,
    )
    .unwrap();
    for (x, value) in [(20.5, 100), (70.5, 50), (90.5, 30), (97.5, 30), (120.5, 0)] {
        let hit = frame.pick_for(x, 18.5, MouseButton::Primary).unwrap();
        assert_eq!(
            hit.action
                .dispatch(&press(&hit, MouseButton::Primary, Modifiers::default())),
            Response::Message(value),
            "x = {x}"
        );
    }
}

#[test]
fn clipped_thumb_does_not_disable_the_visible_part_of_a_slider() {
    use forma::runtime::input::press;
    let theme = theme().with_style(SliderStyle {
        thumb_size: Some([20, 16]),
        thumb: Some(PartStyle::default()),
        ..Default::default()
    });
    let view = stack([slider(0..=100, 0, |v| v)
        .key("gain")
        .size(120, 24)
        .at(-40, 0)])
    .resolve(&theme)
    .unwrap();
    let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
    let hit = frame.pick_for(20.5, 12.5, MouseButton::Primary).unwrap();
    assert_eq!(
        hit.action
            .dispatch(&press(&hit, MouseButton::Primary, Modifiers::default())),
        Response::Message(50)
    );
}

#[test]
fn thumb_grabs_preserve_subpixel_values_until_the_pointer_moves() {
    use forma::{
        i18n::LayoutDirection,
        runtime::input::{DragCapture, press},
    };
    let theme = theme().with_style(SliderStyle {
        thumb: Some(PartStyle::default()),
        thumb_size: Some([20, 16]),
        ..Default::default()
    });
    let build = |value, max, width, direction| {
        let tree = stack([slider(0..=max, value, |v| v)
            .key("gain")
            .size(width, 36)
            .direction(direction)])
        .resolve(&theme)
        .unwrap();
        CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), tree).unwrap()
    };
    for direction in [LayoutDirection::Ltr, LayoutDirection::Rtl] {
        let sign = if direction.is_rtl() { -1 } else { 1 };
        for (value, max) in [
            (1, 1000),
            (123, 1000),
            (499, 1000),
            (999, 1000),
            (123456789, u32::MAX),
        ] {
            let frame = build(value, max, 120, direction);
            assert!(!frame.same_input_map(&build(value + 1, max, 120, direction)));
            let thumb = frame
                .target(0)
                .unwrap()
                .range_axis
                .as_ref()
                .unwrap()
                .thumb
                .unwrap();
            for x in [thumb.left, thumb.left + 10, thumb.right() - 1] {
                let hit = frame
                    .pick_for(f64::from(x) + 0.5, 18.5, MouseButton::Primary)
                    .unwrap();
                let input = press(&hit, MouseButton::Primary, Modifiers::default());
                assert_eq!(hit.action.dispatch(&input), Response::Message(value));
                let capture = DragCapture::begin(&frame, 0, [x, 18]).unwrap();
                let (action, input) = capture.event(&frame, [x, 18], DragPhase::Start).unwrap();
                assert_eq!(action.dispatch(&input), Response::Message(value));
                let resized = build(0, max, 160, direction);
                for (dx, expected) in [(-120, 0), (120, max), (0, value)] {
                    let (action, input) = capture
                        .event(&resized, [x + dx * sign, 18], DragPhase::Move)
                        .unwrap();
                    assert_eq!(action.dispatch(&input), Response::Message(expected));
                }
                if value == 123 {
                    for (dx, expected) in [(1, 133), (-1, 113)] {
                        let (action, input) = capture
                            .event(&resized, [x + dx * sign, 18], DragPhase::Move)
                            .unwrap();
                        assert_eq!(action.dispatch(&input), Response::Message(expected));
                    }
                    assert!(!capture.active(&build(value, 2000, 120, direction)));
                    assert!(!capture.active(&build(
                        value,
                        max,
                        120,
                        if direction.is_rtl() {
                            LayoutDirection::Ltr
                        } else {
                            LayoutDirection::Rtl
                        }
                    )));
                }
                let (action, input) = capture.event(&resized, [x, 18], DragPhase::End).unwrap();
                assert_eq!(action.dispatch(&input), Response::Message(value));
            }
        }
    }
}
