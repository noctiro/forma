//! The application-facing API is exercised without the low-level widget recipes.
mod support;
use forma::{
    model::{Response, Viewports},
    prelude::*,
    render::{Atlas, CanvasFrame, Engine},
    runtime::FocusMemory,
};

#[test]
fn borrowed_rows_are_scoped_and_can_emit_non_clone_messages() {
    #[derive(Debug, PartialEq)]
    enum Msg {
        Change(u8, bool),
    }
    fn page<'a>(a: &'a str, b: &'a str) -> View<'a, Msg> {
        let control = |id: u8, label: &'a str| {
            column([switch(label, false, |value| value).key("value")])
                .key(id)
                .map(move |value| Msg::Change(id, value))
        };
        row([control(2, a), control(9, b)]).key("audio")
    }
    let tree = {
        let labels = [String::from("Music"), String::from("Speech")];
        page(&labels[0], &labels[1])
            .resolve(&Theme::light())
            .unwrap()
    };
    let speech = &tree.tree().children[1].children[0];
    assert_eq!(speech.key, "audio/9/value");
    assert_eq!(
        tree.bindings()
            .get(speech.action.unwrap())
            .unwrap()
            .dispatch(&Input::Confirm),
        Response::Message(Msg::Change(9, true))
    );
    assert_ne!(NodeId::new("audio/9"), NodeId::new("audio").child(9));
    assert_ne!(NodeId::new("@0").as_str(), "@0");
    let path = NodeId::new("目录/%2F").child("鍵%@/🔊");
    assert_eq!(path.as_str(), "目录%2F%252F/鍵%25%40%2F🔊");
    CanvasFrame::compile(
        &Engine::new(&crate::support::fonts()),
        &mut Atlas::default(),
        tree,
    )
    .unwrap();
}

#[test]
fn primary_drag_and_shortcuts_are_independent_of_modifier_order() {
    for reverse in [false, true] {
        let tool = button("Draw");
        let tool = if reverse {
            tool.on_press(1).on_drag_end(|_, end| end[0])
        } else {
            tool.on_drag_end(|_, end| end[0]).on_press(1)
        };
        let tree = tool
            .on_secondary(2)
            .on_shortcut(Shortcut::ShiftRight, 3)
            .resolve(&Theme::dark())
            .unwrap();
        let binding = |id| tree.bindings().get(id).unwrap();
        let press = binding(tree.tree().action.unwrap());
        assert_eq!(press.dispatch(&Input::Confirm), Response::Message(1));
        assert_eq!(
            binding(tree.tree().drag_action.unwrap()).dispatch(&Input::Drag(DragEvent {
                thumb_value: None,
                phase: DragPhase::End,
                size: [60, 40],
                start: [0, 0],
                position: [41, 20]
            })),
            Response::Message(41)
        );
        assert_eq!(
            binding(tree.tree().secondary_action.unwrap()).dispatch(&Input::Confirm),
            Response::Message(2)
        );
        assert_eq!(
            binding(tree.tree().shortcuts[&Shortcut::ShiftRight]).dispatch(&Input::Confirm),
            Response::Message(3)
        );
    }
}

#[test]
fn input_capabilities_are_checked_including_unselected_width_alternatives() {
    let dialog = |view: View<'_, u8>| {
        view.resolve_for(
            &Theme::dark(),
            &Viewports::new(),
            Capabilities::NATIVE_DIALOG,
        )
    };
    let bad = button("Open")
        .on_press(1)
        .at_width(900, button("Open").on_secondary(2));
    assert!(matches!(
        dialog(bad),
        Err(EngineError::Unsupported {
            feature: "secondary activation",
            surface: "native dialog",
            ..
        })
    ));
    assert!(dialog(button("Open").tooltip(tooltip("Required"))).is_err());
    let optional = dialog(button("Open").optional_tooltip(tooltip("Hint")).on_press(1)).unwrap();
    assert!(optional.tree().tooltip.is_none());
    assert!(optional.tree().action.is_some());
    assert!(
        slider(10..=100, 32, |n| n)
            .resolve_for(
                &Theme::light(),
                &Viewports::new(),
                Capabilities::WORLD_PANEL
            )
            .is_ok()
    );
}

#[test]
fn keyboard_focus_respects_groups_exclusions_and_modal_history() {
    let group = column([
        button("A").on_press(1).size(40, 20).autofocus(),
        button("B").on_press(2).size(40, 20),
    ])
    .key("group")
    .gap(60)
    .focus_group();
    let tree = stack([
        button("Pointer")
            .at(60, 0)
            .size(56, 20)
            .on_press(0)
            .focusable(false),
        group.at(0, 0).size(40, 100),
        button("Other").at(0, 32).size(40, 20).on_press(3),
    ])
    .key("page")
    .resolve(&Theme::dark())
    .unwrap();
    let frame = CanvasFrame::compile(
        &Engine::new(&crate::support::fonts()),
        &mut Atlas::default(),
        tree,
    )
    .unwrap();
    let first = frame.initial_focus().unwrap();
    assert_eq!(
        frame.action(first).unwrap().dispatch(&Input::Confirm),
        Response::Message(1)
    );
    let next = frame.neighbor(Some(first), Direction::Down).unwrap();
    assert_eq!(
        frame.action(next).unwrap().dispatch(&Input::Confirm),
        Response::Message(2)
    );
    assert!(
        frame
            .target_at(80.5, 10.5)
            .is_some_and(|hit| !hit.focusable())
    );
    let mut memory = FocusMemory::default();
    assert_eq!(memory.retarget(None, &["modal"], Some("page/a")), None);
    assert_eq!(
        memory.retarget(Some("modal"), &["modal", "nested"], Some("modal/b")),
        None
    );
    assert_eq!(
        memory.retarget(Some("nested"), &["modal"], None).as_deref(),
        Some("modal/b")
    );
    assert_eq!(
        memory.retarget(Some("modal"), &[], None).as_deref(),
        Some("page/a")
    );
}

#[test]
fn a_large_variable_height_list_rebuilds_only_its_window_and_keeps_the_anchor() {
    use std::cell::Cell;
    let rows = VirtualList::new((0..100_000).map(|i| (i.to_string(), 20))).unwrap();
    let built = Cell::new(0);
    let render = |session: &Session| {
        let view = virtual_list(&rows, |key| {
            built.set(built.get() + 1);
            button(key.to_owned()).on_press(key.to_owned())
        })
        .height(48)
        .width(130)
        .key("rows");
        stack([view])
            .key("page")
            .resolve_in(
                &Theme::dark().with_font(forma_model::Font::Native),
                session.viewports(),
            )
            .unwrap()
    };
    let mut session = Session::default();
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    let frame = CanvasFrame::compile(&engine, &mut atlas, render(&session)).unwrap();
    assert_eq!(built.get(), 4);
    let (binding, region) = frame.scroll_binding([8, 8], [0, 1225]).unwrap();
    assert!(
        session
            .input(binding, &Input::Scroll(region.scroll_input([0, 1225])))
            .is_none()
    );
    let view = render(&session);
    assert_eq!(built.get(), 9);
    assert_eq!(view.tree().children[0].children[1].key, "page/rows/61");
    assert_eq!(view.tree().children[0].style.scroll, [0, 25]);
    let next = frame.reconcile(&engine, atlas.index(), view).unwrap();
    assert!(next.target_at(8.5, 8.5).unwrap().area.key.ends_with("/61"));
    let reordered =
        VirtualList::<String>::new([("new".into(), 30), ("61".into(), 32), ("62".into(), 44)])
            .unwrap();
    let tree = stack([virtual_list(&reordered, |key| text::<()>(key.to_owned()))
        .height(48)
        .key("rows")])
    .key("page")
    .resolve_in(
        &Theme::dark().with_font(forma_model::Font::Native),
        session.viewports(),
    )
    .unwrap();
    assert_eq!(tree.tree().children[0].children[1].key, "page/rows/61");
    assert_eq!(tree.tree().children[0].style.scroll, [0, 35]);
}

#[test]
fn program_names_and_model_revisions_are_isolated() {
    let app = Program::new(
        || 0,
        |n, delta: i32, _| {
            n.set(*n.read() + delta);
        },
    )
    .screen("first", |count| text(count.to_string()));
    let mut a = app.store();
    let b = app.store();
    let _ = a.update(&app, 3).unwrap();
    assert_eq!((*a.model(), a.revision()), (3, 1));
    assert_eq!((*b.model(), b.revision()), (0, 0));
    assert!(app.validate().is_ok());
    let duplicate = app.native_dialog("first", NativeDialogMode::Snapshot, |_| text("Duplicate"));
    assert!(duplicate.validate().is_err());
}

#[test]
fn a_sealed_pack_supports_intermediate_widths_without_sampling_every_value() {
    let render = |value| {
        column([
            slider(0..=100, value, |v| v).width(101),
            progress_bar(Progress::ratio(value, 100)).width(137),
        ])
        .gap(4)
        .resolve(&Theme::dark())
        .unwrap()
    };
    let engine = Engine::default();
    let mut atlas = Atlas::default();
    let mut frame = CanvasFrame::compile(&engine, &mut atlas, render(0)).unwrap();
    for value in [1, 3, 5, 15, 37, 50, 90, 99, 100, 0] {
        frame = frame
            .reconcile(&engine, atlas.index(), render(value))
            .unwrap();
    }
}

#[test]
fn custom_drawing_references_and_width_variants_share_the_slot_identity() {
    use forma::model::Node;
    let drawing = Node::<()>::column("old")
        .scrollable(ScrollAxis::Vertical)
        .child(Node::new("thumb").scroll_thumb("old", [ThumbAxis::Fixed, ThumbAxis::Travel(20)]));
    let tree = View::from_node(drawing)
        .at_width(100, column([text("Wide").key("thumb")]))
        .key("renamed")
        .resolve(&Theme::dark())
        .unwrap();
    assert_eq!(
        tree.tree().children[0]
            .scroll
            .as_ref()
            .unwrap()
            .thumb
            .as_ref()
            .unwrap()
            .viewport,
        "renamed"
    );
    assert_eq!(tree.tree().children[0].key, "renamed/thumb");
    assert_eq!(tree.tree().resolve(120).children[0].key, "renamed/thumb");
}

#[test]
fn independent_availability_modifiers_and_invalid_control_ranges() {
    for control in [
        button::<()>("Save").enabled(false).loading(false),
        button("Save").loading(false).enabled(false),
        button("Save").enabled(false).loading(true).loading(false),
    ] {
        assert_eq!(
            control
                .resolve(&Theme::dark())
                .unwrap()
                .tree()
                .state
                .availability,
            Availability::Disabled
        );
    }
    let reversed = std::ops::RangeInclusive::new(2, 1);
    for control in [
        stepper(reversed.clone(), 1, |n| n),
        slider(reversed, 1, |n| n),
    ] {
        assert!(matches!(
            control.resolve(&Theme::light()),
            Err(EngineError::Field(_))
        ));
    }
}

#[test]
fn both_hosts_reject_unmountable_commands_before_publishing() {
    use std::time::Duration;
    let app = Program::new(|| (), |_, _: (), _| {})
        .screen("main", |_| text("Page"))
        .world("board", |_| world::panel(text("Score")));
    let timer: Effects<()> = Command::After(Duration::from_secs(1), ()).into();
    assert!(timer.validate(&app, &"main".into()).is_ok());
    assert!(timer.validate(&app, &"board".into()).is_ok());
    let open: Effects<()> = Command::OpenPage("board".into()).into();
    assert!(open.validate(&app, &"main".into()).is_err());
    for leave in [
        Command::OpenPage("main".into()),
        Command::Back,
        Command::ClosePage,
    ] {
        let batch: Effects<()> = Effects::none()
            .then(leave)
            .then(Command::After(Duration::ZERO, ()));
        assert!(batch.validate(&app, &"main".into()).is_err());
    }
    let batch: Effects<(), &str> = Effects::none()
        .then(Command::External("save"))
        .then(Command::ClosePage);
    let app = Program::new(|| (), |_, _: (), _| Effects::<(), &str>::none())
        .screen("main", |_| text("Page"));
    assert!(batch.validate(&app, &"main".into()).is_ok());
}

#[test]
fn virtual_rows_keep_numeric_keys_and_borrow_labels_from_the_model() {
    let before = VirtualList::new([(10_u32, 20), (20, 20), (30, 20)]).unwrap();
    let after = VirtualList::new([(20_u32, 30), (10, 20), (30, 20)]).unwrap();
    let names = ["North".to_owned(), "South".to_owned(), "West".to_owned()];
    let mut session = Session::default();
    let resolve = |rows, session: &Session| {
        virtual_list(rows, |&id: &u32| {
            button(names[(id / 10 - 1) as usize].as_str()).on_press(id)
        })
        .height(20)
        .key("players")
        .resolve_in(&Theme::default(), session.viewports())
        .unwrap()
    };
    let tree = resolve(&before, &session);
    let scroll = Input::Scroll(ScrollInput {
        offset: [0, 0],
        delta: [0, 27],
    });
    assert_eq!(
        session.input(
            tree.bindings()
                .get(tree.tree().scroll.as_ref().unwrap().action.unwrap())
                .unwrap(),
            &scroll
        ),
        None
    );
    let tree = resolve(&after, &session);
    assert_eq!(tree.tree().children[0].key, "players/20");
    assert_eq!(tree.tree().style.scroll, [0, 7]);
    assert_eq!(
        tree.bindings()
            .get(tree.tree().children[0].action.unwrap())
            .unwrap()
            .dispatch(&Input::Confirm),
        Response::Message(20)
    );
}

#[test]
fn responsive_alternatives_cannot_lift_the_outer_input_restrictions() {
    let make = |enabled, visible, focusable| {
        let view = button("Narrow")
            .key("action")
            .width(180)
            .enabled(enabled)
            .visible(visible)
            .focusable(focusable)
            .at_width(
                100,
                button("Wide")
                    .key("inner")
                    .on_press(2)
                    .at_width(140, button("Full").key("nested").on_press(3)),
            );
        let tree = stack([view]).key("page").resolve(&Theme::dark()).unwrap();
        CanvasFrame::compile(
            &Engine::new(&crate::support::fonts()),
            &mut Atlas::default(),
            tree,
        )
        .unwrap()
    };
    let active = make(true, true, true);
    let target = active.target_at(8., 8.).unwrap();
    assert_eq!(target.area.key, "page/action");
    assert_eq!(
        active
            .action(target.id.0)
            .unwrap()
            .dispatch(&Input::Confirm),
        Response::Message(3)
    );
    assert!(make(false, true, true).pick(8., 8.).is_none());
    assert!(make(true, false, true).target_at(8., 8.).is_none());
    let pointer = make(true, true, false);
    assert!(pointer.pick(8., 8.).is_some());
    assert_eq!(pointer.initial_focus(), None);
}

#[test]
fn a_drag_only_target_routes_shortcuts_and_retains_its_local_extent() {
    let view = canvas(|_| {})
        .key("pad")
        .size(60, 30)
        .on_drag_end(|_, end| end)
        .on_shortcut(Shortcut::ShiftDown, [0, 1]);
    let tree = stack([view]).resolve(&Theme::dark()).unwrap();
    let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), tree).unwrap();
    let focus = frame.initial_focus().unwrap();
    assert!(frame.action(focus).is_none());
    let key = frame
        .resolve_shortcut(Some(focus), Shortcut::ShiftDown)
        .unwrap();
    assert_eq!(
        key.dispatch(&Input::Shortcut(Shortcut::ShiftDown)),
        Response::Message([0, 1])
    );
    let (binding, input) = forma::runtime::input::DragCapture::begin(&frame, focus, [2, 2])
        .unwrap()
        .event(&frame, [999, 540], forma::prelude::DragPhase::End)
        .unwrap();
    assert_eq!(input.size(), Some([60, 30]));
    assert_eq!(input.local(), Some([999, 540]));
    assert_eq!(binding.dispatch(&input), Response::Message([999, 540]));
}

#[test]
fn queued_scroll_uses_the_receiving_session_even_with_one_binding() {
    let rows = VirtualList::new((0..200).map(|i| (i, 18))).unwrap();
    let view = virtual_list::<_, ()>(&rows, |key| text(key.to_string()))
        .height(54)
        .key("users")
        .resolve(&Theme::light())
        .unwrap();
    let action = view.tree().scroll.as_ref().unwrap().action.unwrap();
    let binding = view.bindings().get(action).unwrap();
    let mut first = Session::default();
    let mut other = Session::default();
    for _ in 0..3 {
        assert_eq!(
            first.input(
                binding,
                &Input::Scroll(ScrollInput {
                    offset: [0, 0],
                    delta: [0, 24]
                })
            ),
            None
        );
    }
    other.input(
        binding,
        &Input::Scroll(ScrollInput {
            offset: [0, 0],
            delta: [0, 12],
        }),
    );
    let pos = &first.viewports()["users"];
    assert_eq!(pos.offset, [0, 72]);
    assert_eq!(pos.anchor.as_ref().unwrap().key, "4");
    assert_eq!(other.viewports()["users"].offset, [0, 12]);
    assert_ne!(first.id(), other.id());
}

#[test]
fn controlled_rows_propose_anchors_and_are_not_moved_locally() {
    let rows = VirtualList::new((0..20).map(|i| (i, 20))).unwrap();
    let mut session = Session::default();
    let tree = virtual_list(&rows, |key| text(key.to_string()))
        .height(60)
        .key("users")
        .controlled_scroll(ScrollPosition::new([0, 83]), Some)
        .map(|r| r.unwrap())
        .resolve(&Theme::dark())
        .unwrap();
    let mut atlas = Atlas::default();
    let frame =
        CanvasFrame::compile(&Engine::new(&crate::support::fonts()), &mut atlas, tree).unwrap();
    let update = frame.scrolled(atlas.index(), [5, 5], [0, 24]).unwrap();
    assert!(update.frame.is_none());
    let (binding, scroll) = &update.actions[0];
    let request = session.input(binding, &Input::Scroll(*scroll)).unwrap();
    assert_eq!(request.current.offset, [0, 83]);
    assert_eq!(request.proposed.offset, [0, 107]);
    assert_eq!(request.proposed.anchor.as_ref().unwrap().key, "5");
    assert_eq!(request.session, session.id());
    assert_eq!(request.viewport, NodeId::new("users"));
    let batch = frame
        .scrolled_batch_at(atlas.index(), [5, 5], &[[0, 500], [0, -24]], None)
        .unwrap();
    let requests: Vec<_> = batch
        .actions
        .into_iter()
        .map(|(binding, scroll)| {
            let request = session.input(&binding, &Input::Scroll(scroll)).unwrap();
            (request.current.offset[1], request.proposed.offset[1])
        })
        .collect();
    assert_eq!(requests, [(83, 340), (340, 316)]);
    assert!(session.viewports().is_empty());
}

#[test]
fn world_options_reject_unsupported_control_paths_and_navigation() {
    let p = Program::new(|| (), |_, _: (), _| {})
        .world("notice", |_| {
            world::panel_with(
                button("Press").on_press(()),
                world::PanelOptions::new().facing(world::Facing::Camera),
            )
        })
        .world("public", |_| world::panel(text("Hello")));
    let viewer = Viewer {
        player: PlayerId(1),
        connection: ConnectionId(1),
    };
    assert!(
        p.surface("notice")
            .unwrap()
            .world_view(&())
            .unwrap()
            .resolve(p.appearance(), &[viewer])
            .is_err()
    );
    for command in [
        Command::Back,
        Command::ClosePage,
        Command::Focus(NodeId::new("x")),
    ] {
        assert!(
            Effects::from(command)
                .validate(&p, &"public".into())
                .is_err()
        );
    }
    assert!(
        Effects::from(Command::ScrollBy(NodeId::new("x"), [0, 24]))
            .validate(&p, &"public".into())
            .is_ok()
    );
}

#[test]
fn a_position_command_wins_once_even_when_it_repeats_the_initial_offset() {
    let program = Program::new(|| (), |_, _: (), _| {}).screen("page", |_| {
        let rows = list((0..6).map(|n| text("Row").key(n).size(80, 24)))
            .size(80, 48)
            .key("rows")
            .scrollable(ScrollAxis::Vertical);
        stack([rows]).key("page")
    });
    let surface = program.surface("page").unwrap();
    let resolve = |s: &Session| surface.resolve(&(), program.appearance(), s).unwrap();
    let mut session = Session::default();
    let rows = NodeId::new("page").child("rows");
    let mut atlas = Atlas::default();
    let fonts = crate::support::fonts();
    let engine = Engine::new(&fonts);
    let mut frame = CanvasFrame::compile(&engine, &mut atlas, resolve(&session)).unwrap();
    atlas.seal();
    for _ in 0..2 {
        session.scroll_to(rows.clone(), ScrollTarget::Start);
        let mut old = frame.declared_scroll_regions()[0].clone();
        old.offset = [0, 24];
        session.remember_retained(&old);
        frame = frame
            .reconcile(&engine, atlas.index(), resolve(&session))
            .unwrap();
        assert_eq!(frame.scroll_regions().next().unwrap().1.offset, [0, 0]);
        let mut sample = frame.clone();
        session.publish(
            session.sample_requests(),
            frame.declared_scroll_regions(),
            None,
        );
        let moved = frame
            .scrolled(atlas.index(), [5, 5], [0, 24])
            .unwrap()
            .frame
            .unwrap();
        sample.keep_scroll(atlas.index(), &moved).unwrap();
        assert_eq!(sample.scroll_regions().next().unwrap().1.offset, [0, 24]);
        frame = sample
            .reconcile(&engine, atlas.index(), resolve(&session))
            .unwrap();
        assert_eq!(frame.scroll_regions().next().unwrap().1.offset, [0, 24]);
    }
}

#[test]
fn published_requests_are_generation_scoped_and_inactive_history_is_bounded() {
    let mut session = Session::default();
    let key = NodeId::new("rows");
    session.scroll_by(key.clone(), [0, 1]);
    let older = session.sample_requests();
    session.scroll_to(key, ScrollTarget::End);
    session.publish(older, &[], None);
    assert!(session.has_pending_requests());
    session.publish(session.sample_requests(), &[], None);
    assert!(!session.has_pending_requests());
    for i in 0..10_000 {
        session.set_position(NodeId::new(i), ScrollPosition::new([0, 10]));
        session.publish(session.sample_requests(), &[], None);
    }
    assert_eq!(session.viewports().len(), 32);
    session.set_retention(2);
    assert!(session.viewports().contains_key("9998"));
    assert_eq!(session.viewports().len(), 2);
    session.clear_inactive();
    assert!(session.viewports().is_empty());
}

#[test]
fn ranges_use_the_entire_document_and_survive_reorder() {
    let rows = VirtualList::new((0..1000).map(|k| (k, 20))).unwrap();
    let mut selection = Selection::new(SelectionMode::Multiple);
    selection.activate(4, false, rows.keys());
    selection.activate(900, true, rows.keys());
    assert_eq!(selection.iter().len(), 897);
    assert!(selection.contains(&305));
    selection.apply(SelectionChange::Extend(901), &[4, 901, 900]);
    assert_eq!(selection.iter().len(), 2);
    selection.retain(|k| *k != 4);
    selection.activate(900, true, &[901, 900]);
    assert_eq!(selection.iter().len(), 1);
    assert!(selection.contains(&900));
}

#[test]
fn personal_world_requires_observer_context() {
    let app = Program::new(|| (), |_, (), _| {}).world("board", |_| {
        world::for_viewer(|_| world::panel(text("private")))
    });
    app.validate().unwrap();
    let surface = app.surface("board").unwrap();
    assert!(
        surface
            .compose(&(), app.appearance(), &Session::default())
            .is_err()
    );
    assert!(!surface.is_memoized());
}

#[test]
fn retained_wheel_updates_the_bar_and_suspends_follow_before_another_action() {
    let id = NodeId::new("page").child("rows");
    let program = Program::new(|| (), |_, _: (), _| {}).screen("page", {
        let id = id.clone();
        move |_| {
            row([
                scroll_view(ScrollAxis::Vertical, text("body").size(80, 200))
                    .size(80, 40)
                    .key("rows")
                    .scroll_follow(ScrollFollow::End),
                scroll_bar(&id, Axis::Vertical).height(40).key("bar"),
            ])
            .key("page")
        }
    });
    let mut session = Session::default();
    session.scroll_to(id.clone(), ScrollTarget::End);
    let view = program
        .surface("page")
        .unwrap()
        .resolve(&(), program.appearance(), &session)
        .unwrap();
    let mut atlas = Atlas::default();
    let frame =
        CanvasFrame::compile(&Engine::new(&crate::support::fonts()), &mut atlas, view).unwrap();
    atlas.seal();
    session.publish(
        session.sample_requests(),
        frame.declared_scroll_regions(),
        None,
    );
    assert!(session.viewports().at_end.contains(&id));
    let moved = frame
        .scrolled(atlas.index(), [5, 5], [0, -24])
        .unwrap()
        .frame
        .unwrap();
    session.remember_retained(&moved.declared_scroll_regions()[0]);
    assert!(!session.viewports().at_end.contains(&id));
    let bar = moved
        .targets()
        .iter()
        .find(|hit| hit.area.key.as_str() == "page/bar")
        .unwrap();
    let binding = moved.action(bar.id.0).unwrap();
    session.input(binding, &Input::Shortcut(Shortcut::PageUp));
    assert_eq!(session.viewports()[&id].offset, [0, 96]);
}

#[test]
fn only_pages_are_navigation_destinations() {
    let app = Program::new(|| (), |_, _: (), _| ())
        .screen("home", |_| text("Home"))
        .hud("score", HudPlacement::default(), |_| text("Score"))
        .world("board", |_| world::panel(text("Board")))
        .native_dialog("details", NativeDialogMode::Snapshot, |_| text("Details"))
        .native_dialog(
            "live",
            NativeDialogMode::Live {
                exit: NodeId::new("exit"),
            },
            |_| button("Exit").key("exit").on_press(()),
        )
        .native_form(
            "profile",
            |_| NativeForm::new("Profile").toggle("visible", "Visible", true),
            |_| (),
        );
    app.validate().unwrap();
    for surface in app.surfaces() {
        let is_page = matches!(
            surface.id().as_str(),
            "home" | "details" | "live" | "profile"
        );
        assert_eq!(surface.kind().is_page(), is_page);
        let open: Effects<()> = Command::OpenPage(surface.id().clone()).into();
        assert_eq!(open.validate(&app, &"home".into()).is_ok(), is_page);
    }
}
