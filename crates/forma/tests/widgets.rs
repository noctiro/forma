//! Integration of themed widgets with packaged frames and input.

mod support;
use forma::{
    drawing::*,
    model::{Binding, Capabilities, Input, NodeId, Response, View, Viewports},
    widgets::*,
};

fn confirm<M>(binding: &Binding<M>) -> Option<M> {
    match binding.dispatch(&Input::Confirm) {
        Response::Message(message) => Some(message),
        _ => None,
    }
}

#[expect(clippy::unwrap_used, reason = "test helper")]
fn drag<M>(
    frame: &CanvasFrame<Binding<M>>,
    key: &str,
    phase: forma::prelude::DragPhase,
    end: impl FnOnce(forma::model::Rect) -> [i32; 2],
) -> Response<M> {
    let hit = frame
        .targets()
        .iter()
        .find(|hit| hit.area.key == key)
        .unwrap();
    let bounds = hit.visible_bounds();
    let start = [bounds.left + 4, bounds.top + bounds.height / 2];
    let capture = forma::runtime::input::DragCapture::begin(frame, hit.id.0, start).unwrap();
    let (binding, input) = capture.event(frame, end(bounds), phase).unwrap();
    binding.dispatch(&input)
}

#[test]
fn disabled_controls_block_clicks_but_keep_help_and_skip_keyboard_navigation() {
    let theme = Theme::default()
        .with_font(forma_model::Font::Native)
        .with_feedback(forma::theme::Feedback {
            click_sound: Some(SoundCue::UI_BUTTON_CLICK),
        });
    for availability in [Availability::Disabled, Availability::Loading] {
        let unavailable = button("Save")
            .key("save")
            .radius(0)
            .on_press("save")
            .on_secondary("more")
            .tooltip(tooltip("Wait").crossfade())
            .enabled(availability != Availability::Disabled)
            .loading(availability == Availability::Loading)
            .size(80, 28);
        let root = stack([
            canvas(|_| {}).size(80, 28).on_press("under"),
            unavailable,
            canvas(|_| {}).at(90, 0).size(40, 28).on_press("back"),
        ])
        .key("root")
        .resolve(&theme)
        .unwrap();
        let mut atlas = Atlas::default();
        let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, root).unwrap();
        let hover = frame.at(30., 10.).unwrap();
        assert_eq!(frame.action(hover), None);
        let hit = frame
            .targets()
            .iter()
            .find(|hit| hit.area.key == "root/save")
            .unwrap();
        assert_eq!(frame.action_for(hit.id.0, MouseButton::Secondary), None);
        assert_eq!(hit.sound, None);
        let focused = frame.traverse(None, false).unwrap();
        assert_eq!(frame.action(focused).and_then(confirm), Some("back"));
        assert_eq!(frame.neighbor(Some(hover), Direction::Left), Some(focused));
        assert_eq!(
            frame.neighbor(Some(focused), Direction::Left),
            Some(focused)
        );
        let shown = frame
            .with_interaction(
                atlas.index(),
                std::time::Duration::ZERO,
                Some(hover),
                None,
                None,
            )
            .unwrap()
            .unwrap();
        assert!(shown.next_interaction_change().is_some());
        let shown = shown
            .with_interaction(
                atlas.index(),
                std::time::Duration::from_millis(150),
                Some(hover),
                None,
                None,
            )
            .unwrap()
            .unwrap();
        assert!(
            shown
                .stream()
                .runs
                .iter()
                .any(|run| run.as_text().is_some_and(|text| text.contains("Wait")))
        );
    }
}

#[test]
fn custom_button_preserves_child_keys_and_composes_local_actions() {
    #[derive(Clone, Debug, PartialEq)]
    enum Action {
        Open,
        Item(u32),
    }
    let theme = Theme::default();
    let caption = row([
        text("Inbox").size(60, 20),
        text("7").key("count").size(20, 20).on_press(7),
    ])
    .key("caption")
    .map(Action::Item);
    let page = stack([button(caption)
        .key("inbox")
        .primary()
        .on_press(Action::Open)
        .label("Inbox")
        .size(Size::Percent(50), 40)])
    .key("nav")
    .resolve(&theme)
    .unwrap();
    let frame = CanvasFrame::compile(
        &Engine::new(&crate::support::fonts()),
        &mut Atlas::default(),
        page,
    )
    .unwrap();
    let click = |x| {
        frame
            .at(x, 20.)
            .and_then(|id| frame.action(id))
            .and_then(confirm)
    };
    assert_eq!(click(30.), Some(Action::Open));
    let nested = frame
        .targets()
        .iter()
        .find(|hit| hit.area.key == "nav/inbox/caption/count")
        .unwrap();
    assert_eq!(
        frame.action(nested.id.0).and_then(confirm),
        Some(Action::Item(7))
    );
    assert_eq!(click(490.), None);
}

#[test]
fn toggles_can_change_value_after_pack_compilation() {
    let theme = Theme::default();
    let controls = |checked| {
        column([
            checkbox("Check", checked, |v| v).key("a"),
            switch("Switch", checked, |v| v).key("b"),
        ])
        .key("settings")
        .resolve(&theme)
        .unwrap()
    };
    let mut atlas = Atlas::default();
    let fonts = crate::support::fonts();
    let engine = Engine::new(&fonts);
    let frame = CanvasFrame::compile(&engine, &mut atlas, controls(false)).unwrap();
    atlas.seal();
    let updated = frame
        .reconcile(&engine, atlas.index(), controls(true))
        .unwrap();
    let toggles: Vec<_> = updated
        .semantics
        .iter()
        .filter(|n| matches!(n.role, Role::Checkbox | Role::Switch))
        .collect();
    assert_eq!(toggles.len(), 2);
    for node in toggles {
        assert!(node.state.checked);
        assert_eq!(
            updated.action(node.target.unwrap().0).and_then(confirm),
            Some(false)
        );
    }
}

#[test]
#[cfg(feature = "preview")]
fn checkbox_renders_an_even_outline_and_a_check_after_the_atlas_is_sealed() {
    use forma::preview::{PreviewBundle, RasterOptions, Rasterizer};
    for theme in [Theme::dark(), Theme::light()] {
        let theme = theme.with_font(Font::Native);
        let view = |on| checkbox("", on, |v| v).key("loop").resolve(&theme).unwrap();
        let engine = Engine::default();
        let mut atlas = Atlas::default();
        let off = CanvasFrame::compile(&engine, &mut atlas, view(false)).unwrap();
        atlas.seal();
        let on = off.reconcile(&engine, atlas.index(), view(true)).unwrap();
        let bundle = PreviewBundle::from_atlas(&atlas).unwrap();
        let area = off
            .layout_boxes()
            .iter()
            .find(|b| b.key == "loop/@:indicator")
            .unwrap()
            .bounds;
        let render = |frame| {
            Rasterizer::new(&bundle)
                .rasterize_canvas(frame, area, RasterOptions::default())
                .unwrap()
        };
        let empty = render(&off);
        let checked = render(&on);
        let d = usize::from(forma_model::DENSITY);
        let pixel = |data: &[u8], x: usize, y: usize| {
            let i = ((y * d + d / 2) * area.width as usize * d + x * d + d / 2) * 4;
            u32::from_be_bytes([0, data[i], data[i + 1], data[i + 2]])
        };
        let edge = pixel(&empty, 0, 8);
        assert_ne!(edge, theme.color(Color::Control));
        for (x, y) in [(15, 8), (8, 0), (8, 15)] {
            assert_eq!(pixel(&empty, x, y), edge);
        }
        // The two arms flank an empty space above the bend.
        for (x, y) in [(4, 9), (6, 11), (11, 6)] {
            assert_eq!(pixel(&empty, x, y), theme.color(Color::Control));
            assert_eq!(pixel(&checked, x, y), theme.color(Color::OnAccent));
        }
        assert_eq!(pixel(&checked, 7, 6), theme.color(Color::Accent));
    }
}

#[test]
fn switch_samples_keep_the_thumb_crisp_and_the_action_current() {
    use forma::{
        i18n::LayoutDirection,
        motion::{Motion, Tracks},
        theme::SwitchStyle,
    };
    use std::time::Duration;

    let ms = Duration::from_millis;
    let theme = Theme::dark()
        .with_font(forma_model::Font::Native)
        .with_motion_for(forma_model::MotionRole::Interaction, Motion::immediate())
        .with_style(SwitchStyle::default().track_size(44, 24));
    for direction in [LayoutDirection::Ltr, LayoutDirection::Rtl] {
        let build = |checked| {
            switch("", checked, |v| v)
                .key("music")
                .direction(direction)
                .resolve(&theme)
                .unwrap()
        };
        let engine = Engine::default();
        let mut atlas = Atlas::default();
        let mut frame = CanvasFrame::compile(&engine, &mut atlas, build(false)).unwrap();
        atlas.seal();
        let glyphs = frame.stream().glyphs;
        let target = frame.bounds(0);
        let mut tracks = Tracks::default()
            .retarget(build(false).tree(), ms(0), false)
            .unwrap();
        for (checked, start, positions) in [
            (true, 0, [0, 4, 11, 17, 20]),
            (false, 200, [20, 16, 9, 3, 0]),
        ] {
            tracks = tracks
                .retarget(build(checked).tree(), ms(start), false)
                .unwrap();
            for (i, x) in positions.into_iter().enumerate() {
                let now = ms(start + 50 * i as u64);
                let mut next = build(checked);
                tracks.sample(next.tree_mut(), now).unwrap();
                let Some(Background::Solid(base)) =
                    next.tree().children[0].style.appearance.background
                else {
                    panic!("expected a solid track");
                };
                let hover = base.mix_rgb(theme.color(Color::Text), 10).rgb_bits();
                frame = frame.reconcile(&engine, atlas.index(), next).unwrap();
                frame
                    .set_interaction(atlas.index(), now, Some(0), None, None)
                    .unwrap();
                assert!(frame.stream().runs.iter().any(|run| run.color == hover));
                let boxes = frame.layout_boxes();
                let track = boxes[1].bounds;
                let thumb = boxes[2].bounds;
                let offset = if direction.is_rtl() { 20 - x } else { x };
                assert_eq!(
                    thumb,
                    Rect::new(track.left + 2 + offset, track.top + 2, 20, 20)
                );
                assert!(frame.stream().glyphs <= glyphs + 2);
                assert_eq!(frame.bounds(0), target);
                assert_eq!(frame.action(0).and_then(confirm), Some(!checked));
            }
            assert!(!tracks.playing(ms(start + 200)));
        }
    }
}

#[test]
fn modal_scrim_respects_accessibility() {
    use forma::theme::Scrim;
    let theme = Theme::default();
    let contrast = theme.clone().accessible(&Accessibility {
        high_contrast: true,
        reduced_motion: true,
    });
    for (theme, alpha) in [(&theme, 112), (&contrast, 155)] {
        assert_eq!(
            Scrim::default().resolve(theme),
            Rgba::rgba(theme.color(Color::Scrim), alpha)
        );
    }
}

#[test]
fn modal_dismissal_only_covers_the_backdrop() {
    use forma::theme::ModalStyle;
    for style in [ModalStyle::default(), ModalStyle { scrim: None }] {
        let theme = Theme::default().with_style(style);
        let prompt = modal(card(button("OK").on_press("accept").size(80, 28)).size(180, 96))
            .on_press("dismiss")
            .size(Size::Percent(100), Size::Percent(100));
        let root = stack([canvas(|_| {}).size(300, 200).on_press("under"), prompt])
            .resolve(&theme)
            .unwrap();
        let frame = CanvasFrame::compile(
            &Engine::new(&crate::support::fonts()),
            &mut Atlas::default(),
            root,
        )
        .unwrap();
        let click = |x, y| {
            frame
                .at(x, y)
                .and_then(|id| frame.action(id))
                .and_then(confirm)
        };

        assert_eq!(click(12., 12.), Some("dismiss"));
        assert_eq!(click(420., 247.), Some("accept"));
        assert_eq!(click(480., 300.), None);
    }
}

#[test]
fn a_tooltip_alone_cannot_be_a_modal_exit() {
    let modal = modal(text::<()>("Waiting").tooltip(tooltip("Busy")))
        .resolve(&Theme::default())
        .unwrap();
    assert!(matches!(
        CanvasFrame::compile(
            &Engine::new(&crate::support::fonts()),
            &mut Atlas::default(),
            modal
        ),
        Err(EngineError::Unreachable(_))
    ));
}

#[test]
fn slider_exposes_only_steps_that_change_the_value() {
    for (value, max, expected) in [
        (0, 0, vec![]),
        (0, 2, vec![1]),
        (1, 2, vec![-1, 1]),
        (2, 2, vec![-1]),
        (u32::MAX, 2, vec![-1]),
    ] {
        let slider = slider(0..=max, value, move |v| {
            i64::from(v) - i64::from(value.min(max))
        })
        .width(90)
        .resolve(&Theme::default())
        .unwrap();
        assert_eq!(slider.tree().role, Role::Slider);
        let actions: Vec<_> = slider
            .tree()
            .shortcuts
            .values()
            .map(|id| confirm(slider.bindings().get(*id).unwrap()).unwrap())
            .collect();
        assert_eq!(actions, expected);
    }
}

#[test]
fn default_inventory_slot_keeps_both_digits_of_a_full_stack_visible() {
    let slot = stack([item_slot(NativeAsset::item("minecraft:item/diamond"), 64).on_press("take")])
        .resolve(&Theme::default().with_font(forma_model::Font::Native))
        .unwrap();
    let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), slot).unwrap();
    let text: String = frame
        .stream()
        .runs
        .iter()
        .filter_map(GlyphRun::as_text)
        .collect();
    assert!(text.contains("64"), "{text:?}");
    assert_eq!(
        frame.action(frame.at(16., 16.).unwrap()).and_then(confirm),
        Some("take")
    );
}

#[test]
fn scroll_view_measures_rows_and_clamps_the_initial_offset() {
    let list = |offset| {
        let viewport = column((0..4).map(|i| canvas(|_| {}).height(25).on_press(i)))
            .key("list")
            .size(100, 60)
            .padding(2)
            .gap(4)
            .scrollable(ScrollAxis::Vertical)
            .style(move |style| style.scroll = [0, offset]);
        row([
            viewport,
            scroll_bar(&NodeId::new("one").child("list"), Axis::Vertical)
                .height(60)
                .key("bar"),
        ])
        .key("one")
        .gap(4)
        .resolve(&Theme::default())
        .unwrap()
    };
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    let frame = CanvasFrame::compile(&engine, &mut atlas, list(0)).unwrap();
    atlas.seal();
    let thumb = |frame: &CanvasFrame<Binding<i32>>| {
        frame
            .layout_boxes()
            .iter()
            .find(|area| area.key == "one/bar/@:thumb")
            .unwrap()
            .bounds
    };
    assert_eq!(thumb(&frame), Rect::new(104, 0, 4, 30));
    let end = frame
        .scrolled(atlas.index(), [20, 20], [0, 500])
        .unwrap()
        .frame
        .unwrap();
    assert_eq!(thumb(&end), Rect::new(104, 30, 4, 30));
    let initial = CanvasFrame::render(&engine, atlas.index(), list(i32::MAX)).unwrap();
    assert_eq!(thumb(&initial), thumb(&end));
    assert_eq!(
        initial
            .action(initial.at(20., 50.).unwrap())
            .and_then(confirm),
        Some(3)
    );
    assert_eq!(initial.targets(), end.targets());
}

#[test]
fn flexible_slider_uses_the_allocated_width_and_can_drag_outside() {
    let view = stack([slider(0..=100, 50, |v| v)
        .key("volume")
        .width(Size::Percent(50))])
    .key("panel")
    .resolve(&Theme::dark())
    .unwrap();
    let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
    let hit = frame.pick_for(120., 4., MouseButton::Primary).unwrap();
    let input = forma::runtime::input::press(&hit, MouseButton::Primary, Modifiers::default());
    assert_eq!(hit.action.dispatch(&input), Response::Message(25));
    let (binding, input) =
        forma::runtime::input::DragCapture::begin(&frame, hit.target.id.0, [120, 4])
            .unwrap()
            .event(&frame, [560, 4], forma::prelude::DragPhase::End)
            .unwrap();
    assert_eq!(binding.dispatch(&input), Response::Message(100));
    let fill = frame
        .layout_boxes()
        .iter()
        .find(|b| b.key == "panel/volume/@:fill")
        .unwrap()
        .bounds;
    assert_eq!(fill.width, hit.target.size[0] / 2);
}

#[test]
fn rtl_slider_uses_the_same_origin_for_pointer_drag_and_fill() {
    let view = stack([slider(0..=100, 25, |value| value).key("value").width(200)])
        .key("panel")
        .direction(forma::i18n::LayoutDirection::Rtl)
        .resolve(&Theme::dark())
        .unwrap();
    let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
    let bounds = frame.layout_boxes();
    let rail = bounds
        .iter()
        .find(|b| b.key == "panel/value")
        .unwrap()
        .bounds;
    let fill = bounds
        .iter()
        .find(|b| b.key == "panel/value/@:fill")
        .unwrap()
        .bounds;
    assert_eq!(fill.right(), rail.right());
    assert_eq!(fill.width, 50);
    let hit = frame
        .pick_for(f64::from(rail.left), 4., MouseButton::Primary)
        .unwrap();
    let input = forma::runtime::input::press(&hit, MouseButton::Primary, Modifiers::default());
    assert_eq!(hit.action.dispatch(&input), Response::Message(100));
    let (action, input) =
        forma::runtime::input::DragCapture::begin(&frame, hit.target.id.0, [rail.left, 4])
            .unwrap()
            .event(
                &frame,
                [rail.right() + 10, 4],
                forma::prelude::DragPhase::End,
            )
            .unwrap();
    assert_eq!(action.dispatch(&input), Response::Message(0));
}

#[test]
fn inventory_slot_scales_the_image_without_changing_hit_bounds() {
    for item in ["diamond", "emerald", "apple", "compass_16"] {
        let asset = NativeAsset::item(format!("minecraft:item/{item}"));
        let view = stack([item_slot(asset.clone(), 64).size(56, 56).on_press("take")])
            .resolve(&Theme::default().with_font(forma_model::Font::Native))
            .unwrap();
        let scene = Engine::default()
            .project(view.tree(), Profile::new(120, 80))
            .unwrap();
        let image = scene
            .display_list
            .iter()
            .find(|p| {
                matches!(&p.op, forma_projection::DrawOp::NativeAsset { asset: actual, .. }
                if actual.as_ref() == &asset)
            })
            .unwrap();
        assert_eq!(image.bounds, forma_model::Rect::new(8, 8, 40, 40));
        let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
        assert_eq!(
            frame.action(frame.at(54., 28.).unwrap()).and_then(confirm),
            Some("take")
        );
        assert!(frame.at(57., 28.).is_none());
    }
}

#[test]
fn inventory_avatar_uses_the_requested_size_and_position() {
    let profile = forma_model::PlayerProfile {
        name: Some("Player".into()),
        uuid: None,
    };
    for size in [8, 28, 56] {
        let view = stack([avatar::<()>(&profile).size(size, size).at(4, 6)])
            .resolve(&Theme::default())
            .unwrap();
        let scene = Engine::default()
            .project(view.tree(), Profile::new(96, 80))
            .unwrap();
        let expected = NativeAsset::PlayerHead {
            profile: profile.clone(),
            hat: true,
        };
        let head = scene
            .display_list
            .iter()
            .find(|p| {
                matches!(&p.op, forma_projection::DrawOp::NativeAsset { asset, .. }
                if asset.as_ref() == &expected)
            })
            .unwrap();
        assert_eq!(
            head.bounds,
            forma_model::Rect::new(4, 6, size.into(), size.into())
        );
        CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
    }
}

#[test]
fn custom_slots_respect_explicit_size_position_and_absent_badges() {
    let asset = NativeAsset::item("minecraft:item/diamond");
    let view = stack([
        slot::<()>(
            image(asset.clone()).size(16, 24),
            Some(canvas(|_| {}).size(5, 7).at(2, 4)),
        )
        .size(56, 56),
        slot(image(asset).height(12), None).size(56, 56).at(60, 0),
    ])
    .resolve(&Theme::default())
    .unwrap();
    let scene = Engine::default()
        .project(view.tree(), Profile::new(120, 60))
        .unwrap();
    let icons = scene
        .display_list
        .iter()
        .filter(|p| matches!(p.op, forma_projection::DrawOp::NativeAsset { .. }))
        .map(|p| p.bounds)
        .collect::<Vec<_>>();
    assert_eq!(
        icons,
        [Rect::new(20, 20, 16, 16), Rect::new(82, 22, 12, 12)]
    );
    assert!(
        scene
            .layout
            .boxes
            .iter()
            .any(|b| b.bounds == Rect::new(5, 7, 5, 7))
    );
}

#[test]
fn switch_drags_toward_the_other_state_and_short_drags_click() {
    let fonts = crate::support::fonts();
    let frame = |checked, rtl| {
        let view = column([switch("Music", checked, |v| v).key("music")]).key("settings");
        let view = if rtl {
            view.direction(forma::i18n::LayoutDirection::Rtl)
        } else {
            view
        };
        CanvasFrame::compile(
            &Engine::new(&fonts),
            &mut Atlas::default(),
            view.resolve(&Theme::dark()).unwrap(),
        )
        .unwrap()
    };
    let horizontal = |delta: i32| {
        move |bounds: forma::model::Rect| [bounds.left + 4 + delta, bounds.top + bounds.height / 2]
    };

    let off = frame(false, false);
    assert_eq!(
        drag(
            &off,
            "settings/music",
            forma::prelude::DragPhase::Move,
            horizontal(20)
        ),
        Response::Message(true)
    );
    assert_eq!(
        drag(
            &off,
            "settings/music",
            forma::prelude::DragPhase::End,
            horizontal(2)
        ),
        Response::Message(true)
    );
    assert_eq!(
        drag(
            &off,
            "settings/music",
            forma::prelude::DragPhase::Cancel,
            horizontal(20)
        ),
        Response::Ignored
    );

    let on = frame(true, false);
    assert_eq!(
        drag(
            &on,
            "settings/music",
            forma::prelude::DragPhase::End,
            horizontal(-20)
        ),
        Response::Message(false)
    );
    assert_eq!(
        drag(
            &on,
            "settings/music",
            forma::prelude::DragPhase::Move,
            horizontal(20)
        ),
        Response::Ignored
    );

    let rtl = frame(false, true);
    assert_eq!(
        drag(
            &rtl,
            "settings/music",
            forma::prelude::DragPhase::Move,
            horizontal(-20)
        ),
        Response::Message(true)
    );

    let fixed = switch("Music", false, |v| v)
        .key("music")
        .resolve_for(&Theme::dark(), &Viewports::new(), Capabilities::WORLD_PANEL)
        .unwrap();
    assert!(fixed.tree().drag_action.is_none());
    assert!(fixed.tree().action.is_some());
}

#[test]
fn checkbox_and_toggle_button_drag_like_switches() {
    let fonts = crate::support::fonts();
    let frame = |button_kind, checked, rtl| {
        let control: View<'_, bool> = if button_kind {
            toggle_button("Music", checked, |v| v)
        } else {
            checkbox("Music", checked, |v| v)
        };
        let view = column([control.key("music")]).key("settings");
        let view = if rtl {
            view.direction(forma::i18n::LayoutDirection::Rtl)
        } else {
            view
        };
        CanvasFrame::compile(
            &Engine::new(&fonts),
            &mut Atlas::default(),
            view.resolve(&Theme::dark()).unwrap(),
        )
        .unwrap()
    };
    let horizontal = |delta: i32| {
        move |bounds: forma::model::Rect| [bounds.left + 4 + delta, bounds.top + bounds.height / 2]
    };
    for button_kind in [false, true] {
        let off = frame(button_kind, false, false);
        assert_eq!(
            drag(
                &off,
                "settings/music",
                forma::prelude::DragPhase::Move,
                horizontal(20)
            ),
            Response::Message(true)
        );
        assert_eq!(
            drag(
                &off,
                "settings/music",
                forma::prelude::DragPhase::End,
                horizontal(2)
            ),
            Response::Message(true)
        );
        assert_eq!(
            drag(
                &off,
                "settings/music",
                forma::prelude::DragPhase::Cancel,
                horizontal(20)
            ),
            Response::Ignored
        );
        let on = frame(button_kind, true, false);
        assert_eq!(
            drag(
                &on,
                "settings/music",
                forma::prelude::DragPhase::End,
                horizontal(-20)
            ),
            Response::Message(false)
        );
        let rtl = frame(button_kind, false, true);
        assert_eq!(
            drag(
                &rtl,
                "settings/music",
                forma::prelude::DragPhase::Move,
                horizontal(-20)
            ),
            Response::Message(true)
        );
        let fixed = if button_kind {
            toggle_button("Music", false, |v| v)
        } else {
            checkbox("Music", false, |v| v)
        }
        .key("music")
        .resolve_for(&Theme::dark(), &Viewports::new(), Capabilities::WORLD_PANEL)
        .unwrap();
        assert!(fixed.tree().drag_action.is_none());
        assert!(fixed.tree().action.is_some());
    }
}

#[test]
fn selection_controls_drag_to_neighbor_choices() {
    let fonts = crate::support::fonts();
    let items = || {
        [
            ("audio", text("Audio")),
            ("video", text("Video")),
            ("quests", text("Quests")),
        ]
    };
    let compile = |view: View<'static, &'static str>, rtl: bool| {
        let page = stack([view.key("control")]).key("page");
        let page = if rtl {
            page.direction(forma::i18n::LayoutDirection::Rtl)
        } else {
            page
        };
        CanvasFrame::compile(
            &Engine::new(&fonts),
            &mut Atlas::default(),
            page.resolve(&Theme::dark()).unwrap(),
        )
        .unwrap()
    };
    let right = |bounds: forma::model::Rect| [bounds.right() + 5, bounds.top + bounds.height / 2];
    let left = |bounds: forma::model::Rect| [bounds.left - 5, bounds.top + bounds.height / 2];
    let down = |bounds: forma::model::Rect| [bounds.left + 4, bounds.bottom() + 5];
    let up = |bounds: forma::model::Rect| [bounds.left + 4, bounds.top - 5];
    let stay = |bounds: forma::model::Rect| [bounds.left + 6, bounds.top + bounds.height / 2];

    let tab_frame = compile(tabs(items(), "audio", |key| key), false);
    assert_eq!(
        drag(
            &tab_frame,
            "page/control/audio",
            forma::prelude::DragPhase::Move,
            right
        ),
        Response::Message("video")
    );
    let tab_frame = compile(tabs(items(), "video", |key| key), false);
    assert_eq!(
        drag(
            &tab_frame,
            "page/control/video",
            forma::prelude::DragPhase::Move,
            left
        ),
        Response::Message("audio")
    );
    let tab_frame = compile(tabs(items(), "video", |key| key), false);
    assert_eq!(
        drag(
            &tab_frame,
            "page/control/audio",
            forma::prelude::DragPhase::End,
            stay
        ),
        Response::Message("audio")
    );
    let tab_frame = compile(tabs(items(), "audio", |key| key), false);
    assert_eq!(
        drag(
            &tab_frame,
            "page/control/quests",
            forma::prelude::DragPhase::Move,
            right
        ),
        Response::Ignored
    );
    assert_eq!(
        drag(
            &tab_frame,
            "page/control/audio",
            forma::prelude::DragPhase::Cancel,
            right
        ),
        Response::Ignored
    );
    let rtl_frame = compile(tabs(items(), "audio", |key| key), true);
    assert_eq!(
        drag(
            &rtl_frame,
            "page/control/audio",
            forma::prelude::DragPhase::Move,
            left
        ),
        Response::Message("video")
    );

    let segmented = compile(segmented_control(items(), "audio", |key| key), false);
    assert_eq!(
        drag(
            &segmented,
            "page/control/audio",
            forma::prelude::DragPhase::Move,
            right
        ),
        Response::Message("video")
    );

    let radio = compile(radio_group(items(), "audio", |key| key), false);
    assert_eq!(
        drag(
            &radio,
            "page/control/audio",
            forma::prelude::DragPhase::Move,
            down
        ),
        Response::Message("video")
    );
    let radio = compile(radio_group(items(), "video", |key| key), false);
    assert_eq!(
        drag(
            &radio,
            "page/control/video",
            forma::prelude::DragPhase::Move,
            up
        ),
        Response::Message("audio")
    );
    let radio = compile(radio_group(items(), "video", |key| key), false);
    assert_eq!(
        drag(
            &radio,
            "page/control/audio",
            forma::prelude::DragPhase::End,
            stay
        ),
        Response::Message("audio")
    );

    let fixed = tabs(items(), "audio", |key| key)
        .key("control")
        .resolve_for(&Theme::dark(), &Viewports::new(), Capabilities::WORLD_PANEL)
        .unwrap();
    assert!(fixed.tree().children[0].drag_action.is_none());
}
