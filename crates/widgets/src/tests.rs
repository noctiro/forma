use super::*;
use forma_model::{
    Background, Color, Control, Font, Input, NativeAsset, Paint, Response, RichText, Role,
    SoundCue, TextSpan, Theme, Typography,
};

#[test]
fn inherited_appearance_respects_rich_text_overrides_and_sound() {
    let theme = Theme::dark()
        .with_color(Color::Text, 0x123456)
        .with_feedback(forma_model::Feedback {
            click_sound: Some(SoundCue::UI_BUTTON_CLICK),
        })
        .with_typography(Typography {
            size: 21,
            line_height: 26,
            ..Default::default()
        });
    let label = RichText::new()
        .push("Save ")
        .span(TextSpan::new("now").color(0xff0000));
    let view = column([
        checkbox("Sync", true, |_| 1),
        switch("Music", false, |_| 2),
        button(text(label)).on_press(3),
        toast("Saved"),
    ])
    .resolve(&theme)
    .unwrap();
    let rows = &view.tree().children;
    for row in &rows[..3] {
        assert_eq!(row.sound, theme.feedback.click_sound);
        assert_eq!(
            row.children.last().unwrap().style.typography,
            theme.typography(forma_model::TextStyle::Label)
        );
    }
    assert_eq!(rows[3].children[0].style.typography, theme.base_typography);
    assert_eq!(
        rows[2].children[0].paint,
        Some(Paint::Text(
            RichText::new()
                .colored("Save ", 0x123456)
                .colored("now", 0xff0000)
        ))
    );
}

#[test]
fn primary_emphasis_is_independent_of_selection_and_tone() {
    let theme = Theme::default().with_color(Color::Accent, 0x3344ee);
    let view = button("Apply")
        .primary()
        .on_press(1)
        .resolve(&theme)
        .unwrap();
    assert_eq!(
        view.tree().style.appearance.background,
        Some(Background::solid(0x3344ee))
    );
    assert_eq!(view.tree().state, Control::default());
}

#[test]
fn quantities_preserve_local_fonts_and_explicit_roles() {
    let theme = Theme::dark();
    let slot = || item_slot::<()>(NativeAsset::item("minecraft:item/diamond"), 64);
    let view = column([
        slot(),
        slot().font(Font::Native),
        slot().text_style(forma_model::TextStyle::Heading),
    ])
    .font(Font::baked_family("Custom"))
    .resolve(&theme)
    .unwrap();
    let rows = &view.tree().children;
    let quantity = |i: usize| &rows[i].children[1].style.typography;
    let digits = Font::baked_family("Custom").with_charset("0123456789");
    assert_eq!(quantity(0).font, digits);
    assert_eq!(
        quantity(0).size,
        theme.typography(forma_model::TextStyle::Caption).size
    );
    assert_eq!(quantity(1).font, Font::Native);
    assert_eq!(quantity(2).font, digits);
    assert_eq!(
        quantity(2).size,
        theme.typography(forma_model::TextStyle::Heading).size
    );
}

#[test]
fn disabled_toggles_pair_the_disabled_fill_and_mark_in_both_palettes() {
    for theme in [Theme::light(), Theme::dark()] {
        for control in [switch("Music", true, |v| v), checkbox("Music", true, |v| v)] {
            let result = control.enabled(false).resolve(&theme).unwrap();
            let indicator = &result.tree().children[0];
            assert_eq!(
                indicator.style.appearance.background,
                Some(Background::solid(theme.color(Color::Disabled)))
            );
            let mark = &indicator.children[0];
            let ink = theme.color(Color::OnDisabled);
            match &mark.paint {
                Some(Paint::Image(image)) => assert_eq!(image.tint_rgb(), ink),
                _ => assert_eq!(
                    mark.style.appearance.background,
                    Some(Background::solid(ink))
                ),
            }
            assert!(indicator.skin.is_none());
        }
    }
}

#[test]
fn checkbox_mark_scales_with_the_box_and_accepts_tint_or_replacement_artwork() {
    use crate::styles::CheckboxStyle;
    use forma_model::{ImageSpec, PaintPatch, PartStyle, Size};
    let theme = Theme::light();
    let replacement = ImageSpec::new(NativeAsset::item("minecraft:item/diamond"));
    for paint in [
        PaintPatch::default().tint(Color::Success),
        PaintPatch::default().image(replacement.clone()),
    ] {
        let custom = paint.image.is_some();
        let view = checkbox("Loop", true, |v| v)
            .customize::<CheckboxStyle>(|style| {
                style.size = Some(24);
                style.mark = PartStyle::default().base(paint.clone());
            })
            .resolve(&theme)
            .unwrap();
        let mark = &view.tree().children[0].children[0];
        assert_eq!(
            (mark.style.width, mark.style.height),
            (Size::Px(24), Size::Px(24))
        );
        let Some(Paint::Image(image)) = &mark.paint else {
            panic!("missing check mark")
        };
        if custom {
            assert_eq!(image, &replacement);
        } else {
            assert_eq!(image.tint_rgb(), theme.color(Color::Success));
        }
    }
}

#[test]
fn controls_share_theme_timing_and_honor_reduced_motion() {
    use forma_model::{Accessibility, Easing, Motion, MotionSettings};
    let theme = Theme::dark();
    let linear = Motion::new().duration_ms(320).easing(Easing::Linear);
    for theme in [
        theme.clone(),
        theme
            .clone()
            .with_motion_for(forma_model::MotionRole::State, linear),
        theme.clone().with_motion(MotionSettings {
            state: Motion::new(),
            ..theme.motion
        }),
    ] {
        let timing = Some(theme.motion.state);
        for control in [switch("Music", true, |v| v), checkbox("Music", true, |v| v)] {
            let view = control.resolve(&theme).unwrap();
            let indicator = &view.tree().children[0];
            for part in [indicator, &indicator.children[0]] {
                assert_eq!(part.transition.as_ref().unwrap().default, timing);
            }
        }
        let choices = tabs([(1, text("One")), (2, text("Two"))], 1, |k| k)
            .resolve(&theme)
            .unwrap();
        let indicator = choices.tree().children.last().unwrap();
        assert_eq!(indicator.transition.as_ref().unwrap().layout, timing);
    }

    let still = theme.clone().accessible(&Accessibility {
        reduced_motion: true,
        ..Default::default()
    });
    for t in [
        still,
        theme.with_motion_for(forma_model::MotionRole::State, Motion::immediate()),
    ] {
        let result = switch("Music", true, |v| v).resolve(&t).unwrap();
        let track = &result.tree().children[0];
        assert!(track.transition.is_none());
        assert!(track.children[0].transition.is_none());
        assert_eq!(track.style.justify, forma_model::Align::End);
    }
}

#[test]
fn local_theme_reduces_only_its_own_subtree() {
    let theme = Theme::dark();
    let still = theme.clone().with_motion(forma_model::MotionSettings {
        reduced: true,
        ..theme.motion
    });
    let item = || text::<()>("notice").animate(forma_model::Animation::fade_in());
    let tree = column([item().theme(still), item()])
        .resolve(&theme)
        .unwrap();
    assert!(tree.tree().children[0].transition.is_none());
    assert!(tree.tree().children[1].transition.is_some());
}

#[test]
fn disclosure_and_trailing_indicator_follow_the_resolved_state() {
    let theme = Theme::dark().with_style(crate::styles::SwitchStyle {
        label_first: true,
        ..Default::default()
    });
    let view = column([
        accordion("Details", false, text("Visible"), |v| v).expanded(true),
        switch("Music", false, |v| v).checked(true),
    ])
    .resolve(&theme)
    .unwrap();
    let disclosure = &view.tree().children[0];
    assert_eq!(disclosure.children.len(), 2);
    assert!(disclosure.children[0].state.expanded);
    let toggle = &view.tree().children[1];
    assert_eq!(toggle.children[0].role, Role::Label);
    for control in [&disclosure.children[0], toggle] {
        let action = view.bindings().get(control.action.unwrap()).unwrap();
        assert_eq!(action.dispatch(&Input::Confirm), Response::Message(false));
    }
}

#[test]
fn disabling_state_transitions_preserves_loading_and_presentation() {
    use forma_model::{Motion, MotionRole, Theme};
    let theme = Theme::dark().with_motion_for(MotionRole::State, Motion::immediate());
    assert!(theme.motion_for(MotionRole::State).is_none());
    for role in [
        MotionRole::Value,
        MotionRole::Presentation,
        MotionRole::Interaction,
    ] {
        assert!(theme.motion_for(role).is_some());
    }
    let view = crate::loading::<()>("Wait").resolve(&theme).unwrap();
    assert!(
        view.tree().children[0]
            .transition
            .as_ref()
            .unwrap()
            .animation
            .is_some()
    );
}

#[test]
fn custom_toggles_render_and_emit_from_the_same_resolved_value() {
    use forma_model::{Node, View};

    for (kind, role) in [
        (ToggleRole::Toggle, Role::Toggle),
        (ToggleRole::Switch, Role::Switch),
        (ToggleRole::Checkbox, Role::Checkbox),
    ] {
        let artwork = View::compose(|ctx| {
            assert!(ctx.control.checked);
            Ok(Node::new("art").bg_rgb(0x123456))
        })
        .key("option")
        .on_press(true)
        .on_secondary(true);
        let view = toggleable(kind, artwork, false, |next| next)
            .checked(true)
            .resolve(&Theme::dark())
            .unwrap();
        let item = view.tree();
        assert_eq!(item.role, role);
        assert_eq!(item.key, "option");
        assert!(item.state.checked);
        for (binding, expected) in [(item.action, false), (item.secondary_action, true)] {
            let action = view.bindings().get(binding.unwrap()).unwrap();
            assert_eq!(
                action.dispatch(&Input::Confirm),
                Response::Message(expected)
            );
        }
    }
}

#[test]
fn custom_choices_keep_keys_feedback_and_selection_across_reordering() {
    use forma_model::{Feedback, View};
    let theme = Theme::dark().with_feedback(Feedback {
        click_sound: Some(SoundCue::UI_BUTTON_CLICK),
    });
    for (kind, group_role, role) in [
        (ChoiceRole::Tab, Role::TabList, Role::Tab),
        (ChoiceRole::Radio, Role::RadioGroup, Role::Radio),
        (ChoiceRole::Segment, Role::RadioGroup, Role::Radio),
        (ChoiceRole::MenuItem, Role::Menu, Role::MenuItem),
    ] {
        for keys in [[5, 7], [7, 5]] {
            let items = keys.map(|key| {
                let content = View::compose(move |ctx| {
                    assert_eq!(ctx.control.selected, key == 7);
                    assert_eq!(ctx.control.checked, role == Role::Radio && key == 7);
                    let label = ctx.child(0, text("Label").key("caption"))?;
                    assert!(!label.state.selected);
                    Ok(ctx.node().child(label))
                })
                .on_press(99)
                .on_secondary(42);
                (key, content)
            });
            let view = choice_group(kind, items, 7, |key| key)
                .key("group")
                .resolve(&theme)
                .unwrap();
            let group = view.tree();
            assert_eq!(group.role, group_role);
            assert!(group.focus.group);
            assert_eq!(group.children.len(), 2);
            for (node, key) in group.children.iter().zip(keys) {
                assert_eq!(node.role, role);
                assert_eq!(node.key, format!("group/{key}"));
                assert_eq!(node.children[0].key, format!("group/{key}/caption"));
                assert_eq!(node.state.selected, key == 7);
                assert_eq!(node.state.checked, role == Role::Radio && key == 7);
                assert_eq!(node.sound, theme.feedback.click_sound);
                for (binding, expected) in [(node.action, key), (node.secondary_action, 42)] {
                    let action = view.bindings().get(binding.unwrap()).unwrap();
                    assert_eq!(
                        action.dispatch(&Input::Confirm),
                        Response::Message(expected)
                    );
                }
            }
        }
    }
}

#[test]
fn custom_choices_only_request_keyboard_focus_on_supported_hosts() {
    use forma_model::{Capabilities, Viewports};
    let view = choice_group(
        ChoiceRole::Radio,
        [(1, text("Low")), (2, text("High"))],
        2,
        |n| n,
    )
    .resolve_for(
        &Theme::dark(),
        &Viewports::new(),
        Capabilities::NATIVE_DIALOG,
    )
    .unwrap();
    assert!(!view.tree().focus.group);
    assert!(view.tree().children[1].state.checked);
    assert!(view.tree().children[0].action.is_some());
}

#[test]
fn responsive_content_shares_an_action_only_when_the_control_root_is_stable() {
    let label = text("Pin").at_width(120, text("Pin trail"));
    let control = toggleable(ToggleRole::Checkbox, row([label]), true, u32::from)
        .key("trail")
        .at_width(240, button("Open trail").on_press(2))
        .resolve(&Theme::dark())
        .unwrap();
    for width in [80, 160, 320] {
        let item = control.tree().resolve(width);
        assert_eq!(item.key, "trail");
        let action = control.bindings().get(item.action.unwrap()).unwrap();
        if width < 240 {
            assert_eq!(item.role, Role::Checkbox);
            assert!(item.state.checked);
            let label = item.children[0].resolve(width);
            let expected = if width < 120 { "Pin" } else { "Pin trail" };
            assert_eq!(label.semantic_label().as_deref(), Some(expected));
            assert_eq!(action.dispatch(&Input::Confirm), Response::Message(0));
        } else {
            assert_eq!(item.role, Role::Button);
            assert_eq!(action.dispatch(&Input::Confirm), Response::Message(2));
        }
    }
}

#[test]
fn disabled_choices_and_sliders_pair_their_fill_and_ink() {
    use crate::styles::SliderStyle;
    use forma_model::{Availability, PartStyle};
    for theme in [Theme::light(), Theme::dark()] {
        let theme = theme.with_style(SliderStyle {
            thumb: Some(PartStyle::default()),
            ..Default::default()
        });
        let disabled = Some(Background::solid(theme.color(Color::Disabled)));
        let ink = Some(Background::solid(theme.color(Color::OnDisabled)));
        for state in [Availability::Disabled, Availability::Loading] {
            let view = column([
                radio_group([(0, text("A")), (1, text("B"))], 0, |i| i),
                slider(0..=100, 50, |v| v),
            ])
            .enabled(state != Availability::Disabled)
            .loading(state == Availability::Loading)
            .resolve(&theme)
            .unwrap();
            let choices = &view.tree().children[0].children;
            for item in choices {
                assert_eq!(item.style.appearance.background, disabled);
                assert!(item.skin.is_none());
            }
            assert_ne!(
                choices[0].style.appearance.border,
                choices[1].style.appearance.border
            );
            let slider = &view.tree().children[1];
            let track = &slider.children[0];
            assert_eq!(track.style.appearance.background, disabled);
            assert_eq!(track.children[0].style.appearance.background, ink);
            assert!(track.skin.is_none());
            assert!(track.children[0].skin.is_none());
            let thumb = &slider.children[1].children[1];
            assert_ne!(
                thumb.style.appearance.background,
                Some(Background::solid(theme.color(Color::Text)))
            );
        }
    }
}

#[test]
fn explicit_choice_surfaces_and_heights_win_over_default_feedback() {
    use crate::styles::MenuItemStyle;
    use forma_model::{PaintPatch, PartStyle, Rgba};
    let theme = Theme::dark();
    let surface = Rgba::rgba(0x334455, 88);
    let items = column([
        menu_item("custom")
            .height(18)
            .background(surface)
            .on_press(()),
        menu_item("styled")
            .customize::<MenuItemStyle>(move |style| {
                style.item.body =
                    PartStyle::default().base(PaintPatch::default().background(surface));
            })
            .on_press(()),
    ])
    .resolve(&theme)
    .unwrap();
    assert_eq!(items.tree().children[0].style.constraints.min_height, 0);
    for item in &items.tree().children {
        assert_eq!(
            item.style.appearance.background,
            Some(Background::Solid(surface))
        );
        assert!(
            item.skin
                .as_ref()
                .is_none_or(|skin| skin.patch(2).background.is_none())
        );
    }
}

#[test]
fn full_slider_feedback_reaches_the_visible_fill_without_replacing_custom_artwork() {
    use crate::styles::SliderStyle;
    use forma_model::{PaintPatch, PartStyle, Rgba};
    let theme = Theme::dark();
    let slider = || slider(0..=100, 100, |v| v).background(Rgba::rgba(0x112233, 128));
    let view = slider().resolve(&theme).unwrap();
    let track = &view.tree().children[0];
    assert!(track.skin.is_some());
    assert!(track.children[0].skin.is_some());
    let view = slider()
        .customize::<SliderStyle>(|style| {
            style.fill = PartStyle::default().base(PaintPatch::default().background(0xfaa321));
        })
        .resolve(&theme)
        .unwrap();
    assert!(view.tree().children[0].children[0].skin.is_none());
}

#[test]
fn picker_handles_empty_and_missing_options_and_local_presentation() {
    let theme = Theme::light();
    let ui = design::Ui::<design::Standard>::default();
    let empty = picker::menu(
        ui,
        design::Picker::new(std::iter::empty::<(u8, &str)>(), 0, |key| key),
    )
    .resolve(&theme)
    .unwrap();
    assert!(!empty.tree().state.interactive());
    assert!(empty.tree().action.is_none());

    let options = || {
        design::Picker::new([("one/two", "First"), ("@", "Second")], "missing", |key| {
            key
        })
    };
    let missing = picker::menu(ui, options()).resolve(&theme).unwrap();
    assert_eq!(missing.tree().label.as_deref(), Some("—"));
    assert!(missing.tree().action.is_some());
    let group = picker::segmented(ui, options())
        .customize::<styles::SegmentedControlStyle>(|style| style.inset = Some(6))
        .key("choice")
        .resolve(&theme)
        .unwrap();
    assert_eq!(group.tree().role, Role::RadioGroup);
    assert_eq!(group.tree().style.padding, forma_model::Insets::all(6));
    assert_eq!(group.tree().children.len(), 2);
    for (item, path) in group
        .tree()
        .children
        .iter()
        .zip(["choice/one%2Ftwo", "choice/%40"])
    {
        assert_eq!(item.key, path);
        assert!(!item.state.checked);
        assert_eq!(item.style.constraints.grow, 1);
    }
}
