//! A downstream design using only the public API.
use forma::{
    design::{Button, ChoiceKey, LiquidGlass, Picker, Switch, liquid_glass, material},
    foundation::{Binding, picker, switch},
    model::{Node, Response},
    prelude::*,
};

struct Studio;
struct Pending<K>(K);

impl Design for Studio {
    type Base = LiquidGlass;

    fn button<'a, M: 'static>(ui: Ui<impl Design>, button: Button<'a, M>) -> View<'a, M> {
        Self::Base::button(ui, button).radius(9)
    }

    fn switch<'a, M: 'static>(_: Ui<impl Design>, control: Switch<'a, M>) -> View<'a, M> {
        switch::click(control, |label| row([text("Power"), label]))
    }

    fn picker<'a, K: ChoiceKey, M: 'static>(
        ui: Ui<impl Design>,
        mut picker: Picker<'a, K, M>,
    ) -> View<'a, M> {
        View::compose(move |ctx| {
            if !ctx.capabilities.keyboard {
                return ctx.compose(picker::inline(ui, picker));
            }
            let (draft, pending) = ctx.local::<Pending<K>>();
            let Some(Pending(candidate)) = pending else {
                let active = picker.active;
                ctx.sample_local(&draft, || Pending(active.clone()));
                return ctx.compose(ui.button_with(
                    "Choose",
                    Binding::new(move |_| draft.set(Pending(active.clone()))),
                ));
            };
            let proposed = candidate.clone();
            let cancel = draft.clone();
            let confirm = draft.clone();
            let mut valid = false;
            let mut items = Vec::new();
            for (k, label) in picker.items.by_ref() {
                let selected = &k == candidate;
                valid |= selected;
                let draft = draft.clone();
                items.push(picker::choice(
                    ChoiceRole::Radio,
                    k,
                    text(label),
                    selected,
                    move |k| draft.set(Pending(k)),
                ));
            }
            let apply = ui
                .button_with(
                    "Apply",
                    Binding::new(move |_| confirm.commit((picker.change)(proposed.clone()))),
                )
                .enabled(valid);
            let cancel = ui.button_with("Cancel", Binding::new(move |_| cancel.clear()));
            ctx.compose(ui.modal(column([column(items), apply, cancel])))
        })
    }
}

struct Pages;
#[derive(Clone, Debug, PartialEq, Eq)]
enum Msg {
    Music(bool),
    Quality(String),
}
impl Views<String, Msg> for Pages {
    fn register<D: Design>(&self, app: Program<String, Msg>, ui: Ui<D>) -> Program<String, Msg> {
        app.screen("settings", move |name| {
            column([
                ui.switch(name.model().as_str(), false, Msg::Music)
                    .key("music"),
                ui.picker(
                    [
                        (String::from("a/1"), "First"),
                        (String::from("b"), "Second"),
                    ],
                    String::from("a/1"),
                    |k| k,
                )
                .map(Msg::Quality)
                .key("quality"),
                ui.stepper(1..=3, 2, |_| Msg::Music(false)),
            ])
            .key("page")
        })
        .world("board", move |s| {
            world::panel(ui.switch(s.model().as_str(), false, Msg::Music))
        })
    }
}

fn program() -> Result<Program<String, Msg>, EngineError> {
    let glass = liquid_glass::system()?;
    Program::new(String::new, |_, _, _| ())
        .views(Pages, design::standard(Theme::dark()))
        .preset("glass", glass.clone())
        .preset("studio", glass.derive::<Studio>())
        .preset("material", material::light())
        .preset("night", material::dark())
        .build()
}

#[test]
fn independent_draft_can_cancel_then_confirm_an_owned_key() {
    let app = program().unwrap();
    // Each family registers once, including palette variants and derived designs.
    assert_eq!(app.resource_hooks().len(), 2);
    let surface = app.surface("settings").unwrap();
    let name = "sound".to_owned();
    let studio = app.resolve_theme(&ThemePreferences::preset("studio"));
    let mut session = Session::default();
    let draw = |s: &Session| surface.compose(&name, &studio, s).unwrap();
    let page = draw(&session);
    assert_eq!(page.children[0].role, Role::Switch);
    assert_eq!(page.children[0].children.len(), 2);
    assert!(page.children[0].drag_action.is_none());
    let pair = &page.children[2].children[1];
    assert_eq!(
        pair.children[0].style.appearance.corners,
        Corners::new(9, 0, 0, 9)
    );
    assert_eq!(
        pair.children[1].style.appearance.corners,
        Corners::new(0, 9, 9, 0)
    );
    let activate = |s: &mut Session, n: &Node<Binding<Msg>>| {
        s.input(n.action.as_ref().unwrap(), &Input::Confirm)
    };
    let other = session.clone();
    for commit in [false, true] {
        assert_eq!(activate(&mut session, &page.children[1]), None);
        assert!(!session.same_view(&other));
        assert_eq!(draw(&other).children[1].role, Role::Button);
        let open = draw(&session);
        let sheet = &open.children[1];
        assert_eq!(sheet.role, Role::Modal);
        let choices = &sheet.children.last().unwrap().children[0];
        assert!(choices.children[0].state.checked);
        assert!(choices.children[0].key.ends_with("a%2F1"));
        assert_eq!(activate(&mut session, &choices.children[1]), None);
        let staged = draw(&session);
        let sheet = staged.children[1].children.last().unwrap();
        assert!(sheet.children[0].children[1].state.checked);
        let glass = app.resolve_theme(&ThemePreferences::preset("glass"));
        let original = surface.compose(&name, &glass, &session).unwrap();
        assert!(!original.children[1].state.expanded);
        let which = if commit { 1 } else { 2 };
        assert_eq!(
            activate(&mut session, &sheet.children[which]),
            commit.then(|| Msg::Quality("b".to_owned()))
        );
        assert!(session.same_view(&other));
    }
}

#[test]
fn edits_preserve_dynamic_paint_and_inherited_accessibility() {
    let glass = liquid_glass::system().unwrap().theme_with(|t| {
        t.edit_style::<SwitchStyle>(|s| s.track_size = Some([68, 30]))
            .edit_style::<SwitchStyle>(|s| s.inset = Some(2))
    });
    for high_contrast in [false, true] {
        let theme = glass.theme().clone().accessible(&Accessibility {
            high_contrast,
            reduced_motion: true,
        });
        for checked in [false, true] {
            let style = theme.style::<SwitchStyle>(
                Control {
                    checked,
                    ..Default::default()
                },
                false,
            );
            let original = liquid_glass::theme()
                .unwrap()
                .accessible(&theme.accessibility());
            let expected = original.style::<SwitchStyle>(
                Control {
                    checked,
                    ..Default::default()
                },
                false,
            );
            assert_eq!(style.track, expected.track);
            assert_eq!(style.thumb, expected.thumb);
            assert_eq!(style.track_size, Some([68, 30]));
            assert_eq!(style.inset, Some(2));
            assert!(theme.motion_for(MotionRole::State).is_none());
        }
    }
}

#[test]
fn switch_tracks_locally_and_cancel_restores_the_controlled_pose() {
    let app = program().unwrap();
    let surface = app.surface("settings").unwrap();
    let theme = app.resolve_theme(&ThemePreferences::preset("material"));
    let mut session = Session::default();
    let draw = |session: &Session| surface.compose(&String::new(), &theme, session).unwrap();
    let frame = draw(&session);
    let drag = frame.children[0].drag_action.as_ref().unwrap();
    let gesture = |phase| {
        Input::Drag(DragEvent {
            phase,
            start: [10, 10],
            position: [17, 10],
            size: [100, 36],
            thumb_value: None,
        })
    };
    let pose = |node: &Node<Binding<Msg>>| {
        node.children[0].children[0].children[0]
            .layer
            .as_ref()
            .unwrap()
            .transform
    };
    assert_eq!(pose(&frame), Affine2::IDENTITY);
    assert_eq!(session.input(drag, &gesture(DragPhase::Move)), None);
    let moving = draw(&session);
    assert!(!moving.children[0].state.checked);
    assert_eq!(pose(&moving), Affine2::translation(7, 0));
    assert_eq!(session.input(drag, &gesture(DragPhase::Cancel)), None);
    assert_eq!(pose(&draw(&session)), Affine2::IDENTITY);
    assert_eq!(
        session.input(drag, &gesture(DragPhase::End)),
        Some(Msg::Music(true))
    );
    assert!(session.locals().is_empty());
    let stored = frame.children[0].action.as_ref().unwrap();
    assert_eq!(
        stored.dispatch(&Input::Confirm),
        Response::Message(Msg::Music(true))
    );
}

#[test]
fn palettes_share_builders_and_alternate_routes_cannot_reconfigure_the_program() {
    use std::cell::Cell;
    struct Count<'a>(&'a Cell<usize>);
    impl Views<bool, bool> for Count<'_> {
        fn register<D: Design>(&self, app: Program<bool, bool>, ui: Ui<D>) -> Program<bool, bool> {
            self.0.set(self.0.get() + 1);
            app.sample(true)
                .screen("music", move |music| ui.switch("Music", *music, |v| v))
        }
    }
    let count = Cell::new(0);
    let app = Program::new(
        || false,
        |music, value, _| {
            music.set(value);
        },
    )
    .screen("shared", |_| text("Always present"))
    .views(Count(&count), design::standard(Theme::dark()))
    .preset("light", material::light())
    .preset("dark", material::dark())
    .build()
    .unwrap();
    assert_eq!(count.get(), 2);
    assert_eq!(app.samples(), &[true]);
    assert_eq!(app.surfaces().len(), 2);
    let page = app.surface("music").unwrap();
    for (id, drag) in [("missing", false), ("light", true), ("dark", true)] {
        let theme = app.resolve_theme(&ThemePreferences::preset(id));
        let control = page.compose(&true, &theme, &Session::default()).unwrap();
        assert_eq!(control.drag_action.is_some(), drag);
        assert!(control.state.checked);
    }
}

#[test]
fn mismatched_routes_fail_at_installation() {
    struct Broken;
    impl Views<(), ()> for Broken {
        fn register<D: Design>(&self, app: Program<(), ()>, _: Ui<D>) -> Program<(), ()> {
            app.screen(std::any::type_name::<D>(), |_| text("A different route"))
        }
    }
    let app = Program::new(|| (), |_, _, _| ())
        .views(Broken, design::standard(Theme::dark()))
        .preset("material", material::light())
        .build();
    assert!(matches!(app, Err(EngineError::Field(error)) if error.contains("inconsistent design")));
}

#[test]
fn glass_preserves_button_emphasis_and_availability() {
    for system in [
        liquid_glass::system().unwrap(),
        liquid_glass::solid().unwrap(),
    ] {
        let ui = system.ui();
        let theme = system.theme();
        for (button, color) in [
            (ui.button("Primary", ()).primary(), Color::Accent),
            (ui.button("Danger", ()).tone(Tone::Danger), Color::Error),
            (ui.toggle_button("On", true, |_| ()), Color::Accent),
            (ui.button("Disabled", ()).enabled(false), Color::Disabled),
        ] {
            let resolved = button.resolve(theme).unwrap();
            assert_eq!(
                resolved.tree().style.appearance.background,
                Some(Background::solid(theme.color(color)))
            );
        }
    }
}

#[test]
fn material_switch_and_button_shapes_follow_state_without_resizing_the_target() {
    for system in [material::light(), material::dark()] {
        let ui = system.ui();
        for checked in [false, true] {
            let view = ui
                .switch("Power", checked, |v| v)
                .resolve(system.theme())
                .unwrap();
            let track = &view.tree().children[0];
            assert_eq!(
                (track.style.width, track.style.height),
                (Size::Px(52), Size::Px(32))
            );
            assert_eq!(track.style.appearance.border.is_some(), !checked);
            let thumb = &track.children[0];
            assert_eq!(thumb.style.width, Size::Px(28));
            assert_eq!(track.style.padding.left, 2);
            assert!(matches!(
                thumb.style.appearance.background,
                Some(Background::Image(_))
            ));
            let mut expanded = thumb.style.clone();
            thumb
                .skin
                .as_ref()
                .unwrap()
                .patch(4)
                .apply(&mut expanded, &mut None, &[]);
            assert_eq!(
                expanded.appearance.background,
                Some(Background::solid(system.theme().color(if checked {
                    Color::OnAccent
                } else {
                    Color::Muted
                })))
            );

            let view = ui
                .toggle_button("Toggle", checked, |v| v)
                .resolve(system.theme())
                .unwrap();
            let node = view.tree();
            let mut pressed = node.style.clone();
            let radius = if checked { 12 } else { 20 };
            assert_eq!(node.style.appearance.corners, Corners::uniform(radius));
            node.skin
                .as_ref()
                .unwrap()
                .patch(2 | 4)
                .apply(&mut pressed, &mut None, &[]);
            assert_eq!(pressed.appearance.corners, Corners::uniform(8));
            assert_eq!(pressed.constraints, node.style.constraints);
        }
    }
}

#[test]
fn material_segments_mirror_the_outer_ends_and_keep_the_selected_pill() {
    let system = material::light();
    for direction in [LayoutDirection::Ltr, LayoutDirection::Rtl] {
        let view = system
            .ui()
            .picker([(0, "A"), (1, "B"), (2, "C")], 1, |v| v)
            .direction(direction)
            .resolve(system.theme())
            .unwrap();
        let group = view.tree();
        let (left, right) = if direction.is_rtl() { (2, 0) } else { (0, 2) };
        let shape = |index: usize| group.children[index].style.appearance.corners;
        assert_eq!(shape(left), Corners::new(20, 8, 8, 20));
        assert_eq!(shape(1), Corners::uniform(20));
        assert_eq!(shape(right), Corners::new(8, 20, 20, 8));
        assert!(group.children[1].state.checked);
        assert_eq!(group.role, Role::RadioGroup);
    }
}

#[test]
fn material_slider_keeps_the_gap_inside_the_track_at_both_limits() {
    let system = material::light();
    let engine = forma::drawing::Engine::default();
    for direction in [LayoutDirection::Ltr, LayoutDirection::Rtl] {
        for value in [0, 1, 50, 99, 100] {
            let slider = system
                .ui()
                .slider(0..=100, value, |v| v)
                .direction(direction)
                .width(204)
                .key("slider");
            let view = stack([slider]).resolve(system.theme()).unwrap();
            let scene = engine.project(view.tree(), Profile::new(240, 64)).unwrap();
            let bounds = |part: &str| {
                scene
                    .layout
                    .boxes
                    .iter()
                    .find(|b| b.key.ends_with(part))
                    .map_or(Rect::new(0, 0, 0, 0), |b| b.bounds)
            };
            let thumb = bounds("/@:thumb");
            let fraction = if direction.is_rtl() {
                100 - value
            } else {
                value
            };
            assert_eq!(thumb, Rect::new(2 * fraction as i32, 2, 4, 44));
            assert_eq!(bounds("/@:fill").width, (2 * value as i32 - 6).max(0));
            assert_eq!(bounds("/@:track").width, (194 - 2 * value as i32).max(0));
        }
    }
}

#[test]
fn loading_masks_respect_the_viewers_motion_preference() {
    fn check<D: Design>(system: &DesignSystem<D>) {
        for reduced_motion in [true, false] {
            let theme = system.theme().clone().accessible(&Accessibility {
                reduced_motion,
                high_contrast: true,
            });
            let view = system
                .ui()
                .loading::<()>("Waiting")
                .resolve(&theme)
                .unwrap();
            assert_eq!(view.tree().role, Role::Progress);
            let Some(forma::model::Paint::Image(image)) = &view.tree().children[0].paint else {
                panic!("expected loading artwork")
            };
            assert_eq!(
                image.source().pixels().unwrap().animation().is_none(),
                reduced_motion
            );
        }
    }
    check(&material::light());
    check(&liquid_glass::system().unwrap());
}

#[test]
fn option_rows_preserve_radio_bindings_and_position_dependent_corners() {
    fn check<D: Design>(system: &DesignSystem<D>, checkmark: bool) {
        for selected in 0..3 {
            let options = [(0, text("A")), (1, text("B")), (2, text("C"))];
            let resolved = system
                .ui()
                .choice_list(options, selected, |key| key)
                .resolve(system.theme())
                .unwrap();
            let group = resolved.tree();
            assert_eq!(group.role, Role::RadioGroup);
            for (index, row) in group.children.iter().enumerate() {
                assert_eq!(row.role, Role::Radio);
                assert_eq!(row.state.checked, index == selected);
                assert_eq!(
                    row.children.len(),
                    1 + usize::from(checkmark && index == selected)
                );
                let (outer, inner) = if checkmark { (14, 0) } else { (16, 4) };
                let rounded = index == selected && !checkmark;
                let top = if index == 0 || rounded { outer } else { inner };
                let bottom = if index == 2 || rounded { outer } else { inner };
                assert_eq!(
                    row.style.appearance.corners,
                    Corners::new(top, top, bottom, bottom)
                );
                let binding = resolved.bindings().get(row.action.unwrap()).unwrap();
                assert_eq!(binding.dispatch(&Input::Confirm), Response::Message(index));
            }
        }
    }
    check(&material::light(), false);
    check(&liquid_glass::system().unwrap(), true);
}

#[test]
fn floating_glass_is_replaced_in_solid_and_high_contrast_dialogs() {
    for opaque in [false, true] {
        let system = if opaque {
            liquid_glass::solid()
        } else {
            liquid_glass::system()
        }
        .unwrap();
        let ui = system.ui();
        for high_contrast in [false, true] {
            let theme = system.theme().clone().accessible(&Accessibility {
                high_contrast,
                ..Default::default()
            });
            let dialog = ui
                .dialog(
                    "Title",
                    "Message",
                    [ui.button("Cancel", false), ui.button("OK", true).primary()],
                )
                .resolve(&theme)
                .unwrap();
            assert_eq!(dialog.tree().role, Role::Modal);
            let panel = dialog.tree().children.last().unwrap();
            let popup = ui
                .menu([ui.menu_item::<()>("Menu")])
                .resolve(&theme)
                .unwrap();
            let toast = ui.toast::<()>("Saved").resolve(&theme).unwrap();
            for body in [&panel.style, &popup.tree().style, &toast.tree().style] {
                assert_eq!(
                    matches!(body.appearance.background, Some(Background::Image(_))),
                    !opaque && !high_contrast
                );
            }
        }
    }
}

#[test]
fn icon_insets_keep_a_twenty_pixel_glyph_and_the_accessible_name() {
    fn check<D: Design>(system: &DesignSystem<D>, side: u16) {
        let resolved = system
            .ui()
            .icon_button(stack([]), "More", true)
            .resolve(system.theme())
            .unwrap();
        let icon = resolved.tree();
        assert_eq!(icon.label.as_deref(), Some("More"));
        assert_eq!(icon.style.width, Size::Px(side));
        assert_eq!(icon.style.height, Size::Px(side));
        assert_eq!(icon.style.padding, Insets::all((side - 20) / 2));
        let binding = resolved.bindings().get(icon.action.unwrap()).unwrap();
        assert_eq!(binding.dispatch(&Input::Confirm), Response::Message(true));
    }
    check(&material::dark(), 40);
    check(&liquid_glass::system().unwrap(), 36);
}
