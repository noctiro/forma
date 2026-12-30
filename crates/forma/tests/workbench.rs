//! Program behavior through the live and offline session boundary.
#![cfg(all(feature = "preview-build", not(target_arch = "wasm32")))]
use forma::{
    prelude::*,
    preview::{PreviewSession, Workbench},
};
use serde_json::Value;
use std::time::Duration;

fn render(session: &mut PreviewSession<Workbench>) -> Result<Value, String> {
    serde_json::from_str(&session.render()?).map_err(|e| e.to_string())
}

#[derive(Clone)]
enum Msg {
    Dialog,
    Submit(Option<FormValues>),
    Begin,
    Finished,
    Invalid,
    Volume(u32),
}

#[derive(Clone, Default)]
struct Model {
    muted: bool,
    finished: bool,
    invalid: bool,
    volume: u32,
}

fn update(s: &mut Transaction<'_, Model>, msg: Msg, _: UpdateContext) -> Effects<Msg> {
    match msg {
        Msg::Dialog => return Command::OpenPage("profile".into()).into(),
        Msg::Submit(values) => {
            if let Some(values) = values {
                s.edit(|s| s.muted = values.bool("mute").unwrap_or_default());
            }
            return Command::Back.into();
        }
        Msg::Begin => return Command::After(Duration::from_millis(120), Msg::Finished).into(),
        Msg::Finished => s.edit(|s| s.finished = true),
        Msg::Invalid => s.edit(|s| s.invalid = true),
        Msg::Volume(value) => s.edit(|s| s.volume = value),
    }
    Effects::none()
}

fn view(model: Read<'_, Model>) -> View<'_, Msg> {
    if model.invalid {
        return text("Invalid").key("");
    }
    column([
        button("Edit").key("edit").on_press(Msg::Dialog),
        button("Start").key("start").on_press(Msg::Begin),
        button("Fail").key("fail").on_press(Msg::Invalid),
        slider(0..=100, model.volume, Msg::Volume)
            .width(101)
            .key("volume")
            .on_shortcut(Shortcut::ShiftRight, Msg::Volume(90)),
        text(format!(
            "{} / {} / {}",
            model.muted, model.finished, model.volume
        ))
        .font(Font::Native)
        .key("summary"),
    ])
    .key("page")
    .width(150)
    .gap(8)
}

fn session() -> Result<PreviewSession<Workbench>, forma::preview::PreviewError> {
    let app = Program::new(Model::default, update)
        .theme(
            Theme::dark()
                .with_motion_for(forma::model::MotionRole::Interaction, Motion::immediate()),
        )
        .screen("audio", view)
        .native_form(
            "profile",
            |s| NativeForm::new("Profile").toggle("mute", "Mute", s.muted),
            Msg::Submit,
        );
    Workbench::program("Settings", app)?.into_session()
}

fn envelope(frame: &Value, request: &Value) -> String {
    serde_json::json!({"client":0,"connection":frame["connection"],"mount":frame["mount"],"request":request}).to_string()
}

fn node<'a>(snapshot: &'a Value, key: &str) -> Option<&'a Value> {
    snapshot["frame"]["semantics"]
        .as_array()?
        .iter()
        .find(|n| n["key"] == key)
}
fn generation(snapshot: &Value) -> Option<u32> {
    snapshot["generation"].as_u64()?.try_into().ok()
}
fn index(snapshot: &Value, key: &str) -> Option<usize> {
    node(snapshot, key)?["target"]["index"]
        .as_u64()?
        .try_into()
        .ok()
}

#[test]
fn form_actions_delayed_messages_and_reset_share_one_model() {
    let mut s = session().unwrap();
    let initial = render(&mut s).unwrap();
    s.dispatch(
        generation(&initial).unwrap(),
        index(&initial, "page/edit").unwrap(),
    )
    .unwrap();
    let profile = render(&mut s).unwrap();
    assert_eq!(profile["presentation"], "NativeForm");
    s.form(
        generation(&profile).unwrap(),
        Some(FormValues([("mute".into(), FormValue::Bool(true))].into())),
    )
    .unwrap();
    let edited = render(&mut s).unwrap();
    assert_eq!(
        node(&edited, "page/summary").unwrap()["label"],
        "true / false / 0"
    );
    s.dispatch(
        generation(&edited).unwrap(),
        index(&edited, "page/start").unwrap(),
    )
    .unwrap();
    assert_eq!(render(&mut s).unwrap()["nextMs"], 120);
    s.advance(119).unwrap();
    assert_eq!(render(&mut s).unwrap()["nextMs"], 1);
    s.advance(1).unwrap();
    assert_eq!(
        node(&render(&mut s).unwrap(), "page/summary").unwrap()["label"],
        "true / true / 0"
    );
    s.reset();
    assert_eq!(
        node(&render(&mut s).unwrap(), "page/summary").unwrap()["label"],
        "false / false / 0"
    );
}

#[test]
fn failed_drawing_keeps_the_accepted_model_but_disables_the_stale_frame() {
    let mut s = session().unwrap();
    let before = render(&mut s).unwrap();
    s.dispatch(
        generation(&before).unwrap(),
        index(&before, "page/fail").unwrap(),
    )
    .unwrap();
    assert!(s.render().unwrap_err().contains("empty key"));
    assert!(
        s.dispatch(
            generation(&before).unwrap(),
            index(&before, "page/fail").unwrap()
        )
        .is_err()
    );
    assert!(s.render().unwrap_err().contains("empty key"));
    s.reset();
    let after = render(&mut s).unwrap();
    assert_ne!(generation(&after), generation(&before));
    assert_eq!(
        node(&after, "page/summary").unwrap()["label"],
        "false / false / 0"
    );
}

#[test]
fn commands_after_navigation_reject_the_whole_update_before_effects_run() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let saved = Arc::new(AtomicBool::new(false));
    let observed = Arc::clone(&saved);
    let app = Program::new(
        || 0,
        |count, (), _| {
            count.set(*count.read() + 1);
            Effects::none()
                .then(Command::External(()))
                .then(Command::ClosePage)
                .then(Command::Back)
        },
    )
    .screen("main", |count| {
        button(count.to_string()).key("count").on_press(())
    });
    let mut s = Workbench::program_with("Commands", app, move |_, ()| {
        observed.store(true, Ordering::Relaxed);
        Ok(())
    })
    .unwrap()
    .into_session()
    .unwrap();
    let first = render(&mut s).unwrap();
    let result = s.dispatch(generation(&first).unwrap(), index(&first, "count").unwrap());
    assert!(
        result
            .unwrap_err()
            .contains("navigation must be the last command")
    );
    assert!(!saved.load(Ordering::Relaxed));
    let next = render(&mut s).unwrap();
    assert_eq!(generation(&next), generation(&first));
    assert_eq!(node(&next, "count").unwrap()["label"], "0");
}

#[test]
fn navigating_during_a_timer_batch_discards_the_remaining_messages() {
    #[derive(Clone)]
    enum Action {
        Start,
        Leave,
        Stale,
    }
    let app = Program::new(
        || false,
        |changed, msg, _| match msg {
            Action::Start => Effects::none()
                .then(Command::After(Duration::ZERO, Action::Leave))
                .then(Command::After(Duration::ZERO, Action::Stale)),
            Action::Leave => Command::OpenPage("result".into()).into(),
            Action::Stale => {
                changed.set(true);
                Effects::none()
            }
        },
    )
    .screen("start", |_| {
        button("Start").key("start").on_press(Action::Start)
    })
    .screen("result", |changed| {
        text(if *changed { "stale" } else { "fresh" }).key("result")
    });
    let mut s = Workbench::program("Timers", app)
        .unwrap()
        .into_session()
        .unwrap();
    let first = render(&mut s).unwrap();
    s.dispatch(generation(&first).unwrap(), index(&first, "start").unwrap())
        .unwrap();
    render(&mut s).unwrap();
    s.advance(1).unwrap();
    let next = render(&mut s).unwrap();
    assert_eq!(node(&next, "result").unwrap()["label"], "fresh");
    assert!(next["nextMs"].is_null());
}

#[test]
fn drag_capture_uses_local_coordinates_and_stale_keys_cannot_dispatch() {
    let mut s = session().unwrap();
    let initial = render(&mut s).unwrap();
    let volume = index(&initial, "page/volume").unwrap();
    let region = &node(&initial, "page/volume").unwrap()["target"]["regions"][0];
    let y: i32 = serde_json::from_value(region["top"].clone()).unwrap();
    let x: i32 = serde_json::from_value(region["left"].clone()).unwrap();
    let first = generation(&initial).unwrap();
    let origin = [x + 3, y + 2];
    let end = [x + 160, y + 2];
    assert!(
        s.drag(first, volume, [x, y - 2], origin, DragPhase::Start)
            .is_err()
    );
    assert!(s.drag(first, volume, origin, end, DragPhase::End).is_err());
    let mut request = serde_json::json!({
        "kind": "drag", "generation": first, "index": volume, "start": origin, "end": origin
    });
    assert!(s.request(&envelope(&initial, &request)).is_err());
    request["phase"] = "Start".into();
    s.request(&envelope(&initial, &request)).unwrap();
    render(&mut s).unwrap();
    request["phase"] = "End".into();
    request["end"] = serde_json::json!(end);
    s.request(&envelope(&initial, &request)).unwrap();
    let dragged = render(&mut s).unwrap();
    assert_eq!(
        node(&dragged, "page/summary").unwrap()["label"],
        "false / false / 100"
    );
    assert!(s.navigate(first, Shortcut::ShiftRight).is_err());
    let current = generation(&dragged).unwrap();
    s.focus(current, index(&dragged, "page/volume").unwrap())
        .unwrap();
    let next = s.navigate(current, Shortcut::ShiftRight).unwrap().unwrap();
    let updated: Value = serde_json::from_str(&next).unwrap();
    assert_eq!(
        node(&updated, "page/summary").unwrap()["label"],
        "false / false / 90"
    );
}

#[test]
fn wheel_scroll_rebuilds_the_lazy_rows_in_a_program() {
    let data = VirtualList::new((0..100).map(|n| (n.to_string(), 22))).unwrap();
    use std::sync::Arc;
    // A model clone would retain another strong reference to the sentinel.
    let sentinel = Arc::new(());
    let model = (data, Arc::clone(&sentinel));
    let app = Program::new(move || model.clone(), |_, _: (), _| {}).screen("list", |state| {
        let (rows, _) = state.model();
        stack([virtual_list(rows, |key| {
            text(key.to_owned()).font(Font::baked_charset("0123456789"))
        })
        .height(66)
        .key("rows")
        .width(120)])
        .key("root")
    });
    let mut s = Workbench::program("List", app)
        .unwrap()
        .into_session()
        .unwrap();
    let first = render(&mut s).unwrap();
    let owners = Arc::strong_count(&sentinel);
    assert_eq!(node(&first, "root/rows/0").unwrap()["label"], "0");
    let moved = s
        .scroll(generation(&first).unwrap(), [10, 10], [0, 48])
        .unwrap()
        .unwrap();
    let next: Value = serde_json::from_str(&moved).unwrap();
    assert_eq!(node(&next, "root/rows/2").unwrap()["label"], "2");
    assert_eq!(Arc::strong_count(&sentinel), owners);
    s.reset();
    assert_eq!(
        node(&render(&mut s).unwrap(), "root/rows/0").unwrap()["label"],
        "0"
    );
}

#[test]
fn navigating_away_cancels_the_previous_pages_delayed_messages() {
    let mut session = session().unwrap();
    let start = render(&mut session).unwrap();
    session
        .dispatch(
            generation(&start).unwrap(),
            index(&start, "page/start").unwrap(),
        )
        .unwrap();
    let scheduled = render(&mut session).unwrap();
    assert_eq!(scheduled["nextMs"], 120);
    session
        .dispatch(
            generation(&scheduled).unwrap(),
            index(&scheduled, "page/edit").unwrap(),
        )
        .unwrap();
    let profile = render(&mut session).unwrap();
    assert_eq!(profile["presentation"], "NativeForm");
    session.advance(120).unwrap();
    let profile = render(&mut session).unwrap();
    session.form(generation(&profile).unwrap(), None).unwrap();
    let page = render(&mut session).unwrap();
    assert_eq!(
        node(&page, "page/summary").unwrap()["label"],
        "false / false / 0"
    );
}

#[test]
fn keyboard_reveals_variable_height_rows_with_display_only_keys() {
    #[derive(Clone, PartialEq, Eq, Hash)]
    struct Key(u16);
    impl std::fmt::Display for Key {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "row/{}@%", self.0)
        }
    }
    let data = VirtualList::new((0..40).map(|n| (Key(n), 22 + n % 3))).unwrap();
    let app = Program::new(move || data.clone(), |_, _: (), _| {}).screen("list", |rows| {
        let rows = rows.model();
        virtual_list(rows, |_| stack([button("Open").key("open").on_press(())]))
            .height(46)
            .key("rows")
            .width(120)
    });
    let mut s = Workbench::program("List", app)
        .unwrap()
        .into_session()
        .unwrap();
    let mut current = render(&mut s).unwrap();
    let path = |row| format!("rows/row%2F{row}%40%25/open");
    for (before, after) in [(0, 1), (1, 2), (2, 3), (3, 4), (4, 3), (3, 2), (2, 1)] {
        let direction = if after > before {
            Shortcut::Down
        } else {
            Shortcut::Up
        };
        assert_eq!(current["focused"], index(&current, &path(before)).unwrap());
        let next = s
            .navigate(generation(&current).unwrap(), direction)
            .unwrap()
            .unwrap();
        current = serde_json::from_str(&next).unwrap();
        let expected = index(&current, &path(after)).unwrap();
        assert_eq!(current["focused"], expected, "expected row {after}");
        assert_eq!(
            node(&current, &path(after)).unwrap()["interaction"]["focused"],
            true
        );
    }
}

#[test]
fn focus_is_one_shot_visual_updates_preserve_input_and_close_ends_history() {
    #[derive(Clone)]
    enum Action {
        Focus,
        Open,
        Close,
    }
    let app = Program::new(
        || (),
        |_, action, _| -> Effects<Action> {
            match action {
                Action::Focus => Command::Focus(NodeId::new("page").child("second")),
                Action::Open => Command::OpenPage("other".into()),
                Action::Close => Command::ClosePage,
            }
            .into()
        },
    )
    .screen("main", |_| {
        column([
            button("Focus").key("go").on_press(Action::Focus),
            button("Open").key("second").on_press(Action::Open),
        ])
        .key("page")
    })
    .screen("other", |_| {
        button("Close").key("close").on_press(Action::Close)
    });
    let mut s = Workbench::program("Actions", app)
        .unwrap()
        .into_session()
        .unwrap();
    let first = render(&mut s).unwrap();
    let go = index(&first, "page/go").unwrap();
    let second = index(&first, "page/second").unwrap();
    s.dispatch(generation(&first).unwrap(), go).unwrap();
    let focused = render(&mut s).unwrap();
    assert_eq!(focused["focused"], second);
    assert!(s.dispatch(generation(&first).unwrap(), second).is_err());
    let valid = generation(&focused).unwrap();
    s.focus(valid, go).unwrap();
    s.advance(16).unwrap();
    let repaint = render(&mut s).unwrap();
    assert_eq!(repaint["focused"], go);
    assert_eq!(generation(&repaint), Some(valid));
    assert!(repaint["visualRevision"].as_u64() > focused["visualRevision"].as_u64());
    s.dispatch(valid, second).unwrap();
    let other = render(&mut s).unwrap();
    let id = index(&other, "close").unwrap();
    s.dispatch(generation(&other).unwrap(), id).unwrap();
    let closed = render(&mut s).unwrap();
    assert_eq!(closed["status"], "Closed");
    assert!(closed["focused"].is_null());
    assert!(s.dispatch(generation(&other).unwrap(), id).is_err());
    s.open(0).unwrap();
    assert_eq!(render(&mut s).unwrap()["focused"], go);
}

#[test]
fn input_protocol_rejects_incomplete_forms_without_consuming_the_generation() {
    let mut s = session().unwrap();
    let first = render(&mut s).unwrap();
    s.dispatch(
        generation(&first).unwrap(),
        index(&first, "page/edit").unwrap(),
    )
    .unwrap();
    let form = render(&mut s).unwrap();
    let id = generation(&form).unwrap();
    for request in [
        serde_json::json!({"kind":"submit","generation":id}),
        serde_json::json!({"kind":"submit","generation":id,"values":{}}),
        serde_json::json!({"kind":"cancel","generation":id,"values":{}}),
    ] {
        assert!(s.request(&envelope(&form, &request)).is_err());
    }
    s.request(&envelope(
        &form,
        &serde_json::json!({"kind":"cancel","generation":id}),
    ))
    .unwrap();
    let next = render(&mut s).unwrap();
    assert_eq!(
        node(&next, "page/summary").unwrap()["label"],
        "false / false / 0"
    );
}

#[test]
fn reopening_a_surface_is_independent_and_back_restores_the_previous_viewport() {
    #[derive(Clone)]
    enum Action {
        Open,
        Back,
    }
    let data = VirtualList::new((0..12).map(|n| (n, 22))).unwrap();
    let app = Program::new(
        move || data.clone(),
        |_, message, _| -> Effects<Action> {
            match message {
                Action::Open => Command::OpenPage("list".into()),
                Action::Back => Command::Back,
            }
            .into()
        },
    )
    .screen("list", |rows| {
        let rows = rows.model();
        column([
            virtual_list(rows, |key| {
                text(key.to_string()).font(Font::baked_charset("0123456789"))
            })
            .height(44)
            .key("rows")
            .width(120),
            button("Again").key("open").on_press(Action::Open),
            button("Back").key("back").on_press(Action::Back),
        ])
        .key("page")
        .width(120)
    });
    let mut s = Workbench::program("History", app)
        .unwrap()
        .into_session()
        .unwrap();
    let initial = render(&mut s).unwrap();
    let moved: Value = serde_json::from_str(
        &s.scroll(generation(&initial).unwrap(), [5, 5], [0, 110])
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert!(node(&moved, "page/rows/5").is_some());
    s.dispatch(
        generation(&moved).unwrap(),
        index(&moved, "page/open").unwrap(),
    )
    .unwrap();
    let fresh = render(&mut s).unwrap();
    assert!(node(&fresh, "page/rows/0").is_some());
    assert!(node(&fresh, "page/rows/5").is_none());
    s.dispatch(
        generation(&fresh).unwrap(),
        index(&fresh, "page/back").unwrap(),
    )
    .unwrap();
    let restored = render(&mut s).unwrap();
    assert!(node(&restored, "page/rows/5").is_some());
    assert!(node(&restored, "page/rows/0").is_none());
}

#[test]
fn quick_and_full_checks_visit_the_declared_windows() {
    use forma::preview::Coverage;
    let data = VirtualList::new((0..60).map(|n| (n, 22))).unwrap();
    let program = |rows: VirtualList<i32>| {
        Program::new(move || rows.clone(), |_, _: (), _| {}).screen("list", |rows| {
            let rows = rows.model();
            virtual_list(rows, |key| {
                if *key == 14 {
                    View::compose(|_| Err(EngineError::InvalidState("row fourteen")))
                } else {
                    text(key.to_string()).font(Font::baked_charset("0123456789"))
                }
            })
            .height(44)
            .key("rows")
        })
    };
    let wb = Workbench::program("List", program(data.clone())).unwrap();
    let atlas = wb.build_atlas().unwrap();
    wb.validate(atlas.index()).unwrap();
    assert!(
        wb.build_atlas_with(Coverage::Full)
            .err()
            .unwrap()
            .to_string()
            .contains("fourteen")
    );
    assert!(wb.validate_with(atlas.index(), Coverage::Full).is_err());
    let explicit = program(data.clone()).sample_viewport(
        "list",
        data,
        NodeId::new("rows"),
        ScrollTarget::row(14, ScrollAlign::Start),
    );
    assert!(
        Workbench::program("List", explicit)
            .unwrap()
            .build_atlas()
            .is_err()
    );
}

#[test]
fn commands_position_a_list_by_key_then_by_pixels() {
    let data = VirtualList::new((0..50).map(|n| (n, 20))).unwrap();
    let app = Program::new(
        move || data.clone(),
        |_, relative, _| {
            if relative {
                Command::ScrollBy(NodeId::new("page").child("rows"), [0, 100])
            } else {
                Command::ScrollTo(
                    NodeId::new("page").child("rows"),
                    ScrollTarget::row(10, ScrollAlign::Start),
                )
            }
        },
    )
    .screen("page", |rows| {
        let rows = rows.model();
        column([
            virtual_list(rows, |key| {
                text(key.to_string()).font(Font::baked_charset("0123456789"))
            })
            .height(60)
            .key("rows")
            .width(140),
            button("Jump").key("jump").on_press(false),
            button("More").key("more").on_press(true),
        ])
        .key("page")
    });
    let mut s = Workbench::program("Commands", app)
        .unwrap()
        .into_session()
        .unwrap();
    let mut current = render(&mut s).unwrap();
    for (key, expected) in [("jump", 10), ("more", 15)] {
        s.dispatch(
            generation(&current).unwrap(),
            index(&current, &format!("page/{key}")).unwrap(),
        )
        .unwrap();
        current = render(&mut s).unwrap();
        assert!(node(&current, &format!("page/rows/{expected}")).is_some());
    }
}

#[test]
fn live_dialog_ticks_and_its_exit_bypasses_the_reducer() {
    #[derive(Clone)]
    enum Action {
        Begin,
        Done,
        Unexpected,
    }
    let app = Program::new(
        || false,
        |done, msg, _| match msg {
            Action::Begin => Command::After(Duration::from_millis(50), Action::Done).into(),
            Action::Done => {
                done.set(true);
                Effects::none()
            }
            Action::Unexpected => panic!("dedicated exit must not dispatch"),
        },
    )
    .sample(true)
    .native_dialog(
        "notice",
        NativeDialogMode::Live {
            exit: NodeId::new("page").child("exit"),
        },
        |done| {
            stack([
                button("Exit")
                    .size(64, 24)
                    .at(0, 0)
                    .key("exit")
                    .on_press(Action::Unexpected),
                button(if *done { "Done" } else { "Start" })
                    .size(76, 24)
                    .at(72, 0)
                    .key("start")
                    .on_press(Action::Begin),
            ])
            .key("page")
        },
    );
    let mut s = Workbench::program("Live", app)
        .unwrap()
        .into_session()
        .unwrap();
    let first = render(&mut s).unwrap();
    s.dispatch(
        generation(&first).unwrap(),
        index(&first, "page/start").unwrap(),
    )
    .unwrap();
    let next = render(&mut s).unwrap();
    assert_eq!(next["nextMs"], 50);
    s.advance(50).unwrap();
    let done = render(&mut s).unwrap();
    assert_eq!(node(&done, "page/start").unwrap()["label"], "Done");
    s.dispatch(
        generation(&done).unwrap(),
        index(&done, "page/exit").unwrap(),
    )
    .unwrap();
    assert_eq!(render(&mut s).unwrap()["status"], "Closed");
}

#[test]
fn back_restores_the_scrolled_opener_and_an_explicit_reset_wins() {
    #[derive(Clone)]
    enum Action {
        Open,
        Back,
        Reset,
    }
    let app = Program::new(
        || (),
        |_, action, _| match action {
            Action::Open => Command::OpenPage("next".into()),
            Action::Back => Command::Back,
            Action::Reset => {
                Command::ScrollTo(NodeId::new("page").child("rows"), ScrollTarget::Start)
            }
        },
    )
    .screen("page", |_| {
        let rows = list((0..6).map(|i| button("Open").key(i).size(80, 24).on_press(Action::Open)))
            .size(80, 48)
            .key("rows")
            .scrollable(ScrollAxis::Vertical);
        column([rows, button("Reset").key("reset").on_press(Action::Reset)]).key("page")
    })
    .screen("next", |_| {
        button("Back").key("back").on_press(Action::Back)
    });
    let mut s = Workbench::program("History", app)
        .unwrap()
        .into_session()
        .unwrap();
    let initial = render(&mut s).unwrap();
    let moved: Value = serde_json::from_str(
        &s.scroll(generation(&initial).unwrap(), [3, 3], [0, 48])
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    s.dispatch(
        generation(&moved).unwrap(),
        index(&moved, "page/rows/3").unwrap(),
    )
    .unwrap();
    let next = render(&mut s).unwrap();
    s.dispatch(generation(&next).unwrap(), index(&next, "back").unwrap())
        .unwrap();
    let restored = render(&mut s).unwrap();
    assert_eq!(restored["frame"]["scrollRegions"][0]["up"], true);
    assert_eq!(
        restored["focused"],
        index(&restored, "page/rows/3").unwrap()
    );
    s.dispatch(
        generation(&restored).unwrap(),
        index(&restored, "page/reset").unwrap(),
    )
    .unwrap();
    let reset = render(&mut s).unwrap();
    assert_eq!(reset["frame"]["scrollRegions"][0]["up"], false);
    assert!(index(&reset, "page/rows/0").is_some());
}

#[test]
fn one_wheel_event_moves_a_virtual_list_and_its_retained_parent() {
    let data = VirtualList::new((0..5).map(|n| (n, 20))).unwrap();
    let app = Program::new(move || data.clone(), |_, _: (), _| {}).screen("page", |rows| {
        let rows = rows.model();
        let inner = virtual_list(rows, |n| text(n.to_string()))
            .height(60)
            .key("rows")
            .width(100);
        let outer = column([inner, spacer().height(100).grow(0)])
            .key("outer")
            .size(100, 80)
            .scrollable(ScrollAxis::Vertical);
        stack([outer]).key("page")
    });
    let mut s = Workbench::program("Nested", app)
        .unwrap()
        .into_session()
        .unwrap();
    let mut frame = render(&mut s).unwrap();
    for (point, amount) in [([5, 70], 10), ([5, 5], 55)] {
        frame = serde_json::from_str(
            &s.scroll(generation(&frame).unwrap(), point, [0, amount])
                .unwrap()
                .unwrap(),
        )
        .unwrap();
    }
    let regions = &frame["frame"]["scrollRegions"];
    assert_eq!(regions[0]["up"], true);
    assert_eq!(regions[1]["down"], false);
    assert_eq!(regions[1]["height"], 35);
    let hints: Vec<forma::render::ScrollHint> = serde_json::from_value(regions.clone()).unwrap();
    assert!(forma::render::ScrollHint::accepts(&hints, [5, 5], [0, 24]));
    assert!(node(&frame, "page/outer/rows/4").is_some());
}

// Project a pixel center on the one-unit 200x100 panel used by the wheel tests.
fn wheel(
    session: &mut PreviewSession<Workbench>,
    world: bool,
    generation: u32,
    [x, y]: [i32; 2],
    delta: [i32; 2],
) -> Result<Option<String>, String> {
    if !world {
        return session.scroll(generation, [x, y], delta);
    }
    let eye = [
        (f64::from(x) + 0.5) / 200. - 0.5,
        0.25 - (f64::from(y) + 0.5) / 200.,
        2.,
    ];
    session.world_gesture(
        generation,
        eye,
        [0., 0., -1.],
        forma::preview::RayGesture::Scroll(delta),
    )
}

#[test]
fn mixed_wheel_keeps_the_retained_parents_new_destination_after_rebuilding_rows() {
    for (world, behavior) in [
        (
            false,
            ScrollBehavior::Smooth(Motion::new().duration_ms(100)),
        ),
        (true, ScrollBehavior::Inertia(Decay::new(10.).unwrap())),
    ] {
        let app = Program::new(
            || VirtualList::new((0..5).map(|i| (i, 20))).unwrap(),
            |_, _: (), _| {},
        );
        fn view(rows: &VirtualList<i32>, behavior: ScrollBehavior) -> View<'_, ()> {
            let inner = virtual_list(rows, |n| text(n.to_string()))
                .key("rows")
                .size(100, 60);
            stack([column([inner, spacer().height(100).grow(0)])
                .key("outer")
                .size(100, 80)
                .scrollable(ScrollAxis::Vertical)
                .scroll_behavior(behavior)])
            .key("page")
        }
        let app = if world {
            app.world("panel", move |rows| {
                world::panel_with(
                    view(rows.model(), behavior),
                    world::PanelOptions::new().resolution([200, 100]),
                )
            })
        } else {
            app.screen("page", move |rows| view(rows.model(), behavior))
        };
        let mut s = Workbench::program("Nested", app)
            .unwrap()
            .into_session()
            .unwrap();
        let first = render(&mut s).unwrap();
        let in_flight: Value = serde_json::from_str(
            &wheel(&mut s, world, generation(&first).unwrap(), [5, 70], [0, 10])
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        wheel(
            &mut s,
            world,
            generation(&in_flight).unwrap(),
            [5, 5],
            [0, 55],
        )
        .unwrap()
        .unwrap();
        let outer = if world {
            s.session()
                .unwrap()
                .viewports()
                .keys()
                .find_map(|id| id.as_str().strip_suffix("/page/outer/rows"))
                .map(|prefix| NodeId::from_path(prefix).child("page").child("outer"))
                .unwrap()
        } else {
            NodeId::new("page").child("outer")
        };
        let offset = |s: &PreviewSession<Workbench>| {
            s.session()
                .unwrap()
                .viewports()
                .get(&outer)
                .map_or(0, |p| p.offset[1])
        };
        assert_eq!(
            s.session().unwrap().viewports()[&outer.child("rows")].offset[1],
            40
        );
        assert_eq!(offset(&s), 0);
        s.advance(40).unwrap();
        render(&mut s).unwrap();
        assert!((1..25).contains(&offset(&s)));
        s.advance(1000).unwrap();
        render(&mut s).unwrap();
        assert_eq!(offset(&s), 25);
    }
}

#[test]
fn a_mixed_reversal_cancels_a_flight_even_when_the_binding_keeps_the_same_rows() {
    let app = Program::new(
        || VirtualList::new((0..5).map(|i| (i, 20))).unwrap(),
        |_, _: (), _| {},
    )
    .screen("page", |rows| {
        let rows = rows.model();
        let inner = virtual_list(rows, |_| text("Row"))
            .key("rows")
            .size(100, 60)
            .controlled_scroll(ScrollPosition::new([0, 40]), |_| ());
        let outer = column([inner, spacer().height(100).grow(0)])
            .key("outer")
            .size(100, 80)
            .scrollable(ScrollAxis::Vertical)
            .scroll_behavior(ScrollBehavior::Smooth(Motion::new().duration_ms(100)));
        stack([outer]).key("page")
    });
    let mut s = Workbench::program("Reverse", app)
        .unwrap()
        .into_session()
        .unwrap();
    let mut frame = render(&mut s).unwrap();
    for dy in [10, -50] {
        frame = serde_json::from_str(
            &s.scroll(generation(&frame).unwrap(), [5, 5], [0, dy])
                .unwrap()
                .unwrap(),
        )
        .unwrap();
    }
    s.advance(150).unwrap();
    let final_frame = render(&mut s).unwrap();
    assert_eq!(final_frame["frame"]["scrollRegions"][0]["up"], false);
}

#[test]
fn full_check_visits_every_viewer_of_an_explicit_viewport_sample() {
    use forma::preview::Coverage;
    let rows = VirtualList::new((0..60).map(|n| (n, 20))).unwrap();
    let data = rows.clone();
    let program = Program::new(move || (data.clone(), false), |_, _: (), _| {})
        .screen_for_viewer("list", |state, viewer| {
            let (rows, special) = state.model();
            virtual_list(rows, move |key| {
                if viewer.player == PlayerId(2) && *special && *key == 14 {
                    View::compose(|_| Err(EngineError::InvalidState("sample row fourteen")))
                } else {
                    text("Row")
                }
            })
            .height(40)
            .key("rows")
        })
        .sample_viewport(
            "list",
            (rows, true),
            NodeId::new("rows"),
            ScrollTarget::row(5, ScrollAlign::Start),
        );
    let workbench = Workbench::program("Samples", program).unwrap();
    let atlas = workbench.build_atlas().unwrap();
    assert!(
        workbench
            .validate_with(atlas.index(), Coverage::Full)
            .is_err()
    );
    assert!(workbench.build_atlas_with(Coverage::Full).is_err());
}

#[test]
fn queued_wheels_follow_only_the_original_client_point_and_viewport() {
    let app = Program::new(
        || VirtualList::new((0..30).map(|i| (i, 20))).unwrap(),
        |_, _: (), _| {},
    )
    .screen("page", |rows| {
        let rows = rows.model();
        stack([virtual_list(rows, |_| text("Row"))
            .key("rows")
            .size(100, 60)])
        .key("page")
    });
    let mut s = Workbench::program("Queue", app)
        .unwrap()
        .into_session()
        .unwrap();
    let original = render(&mut s).unwrap();
    let request = |client, x, dy| {
        serde_json::json!({
        "client": client, "connection": original["connection"], "mount": original["mount"],
        "request": {"kind":"hover","generation":generation(&original), "point":[x,5], "scroll":[0,dy]},
    }).to_string()
    };
    let first = s.request(&request(1, 5, 40)).unwrap().unwrap();
    assert_ne!(
        generation(&original),
        generation(&serde_json::from_str(&first).unwrap())
    );
    assert!(s.request(&request(2, 5, 20)).is_err());
    assert!(s.request(&request(1, 6, 20)).is_err());
    for dy in [40, -20] {
        s.request(&request(1, 5, dy)).unwrap().unwrap();
    }
    assert_eq!(s.session().unwrap().viewports()["page/rows"].offset[1], 60);
    render(&mut s).unwrap();
    assert!(s.request(&request(1, 5, 40)).is_err());
}

#[test]
fn queued_wheel_cannot_jump_from_a_scrolled_out_child_to_its_parent() {
    let app = Program::new(
        || VirtualList::new((0..5).map(|i| (i, 20))).unwrap(),
        |_, _: (), _| {},
    )
    .screen("page", |rows| {
        let rows = rows.model();
        let inner = virtual_list(rows, |i| text(i.to_string()))
            .key("rows")
            .size(100, 60);
        let outer = column([inner, spacer().height(200).grow(0)])
            .key("outer")
            .size(100, 80)
            .scrollable(ScrollAxis::Vertical);
        stack([outer]).key("page")
    });
    let mut s = Workbench::program("Queue", app)
        .unwrap()
        .into_session()
        .unwrap();
    let frame = render(&mut s).unwrap();
    let input = envelope(
        &frame,
        &serde_json::json!({
            "kind":"hover","generation":generation(&frame),"point":[5,5],"scroll":[0,100],
        }),
    );
    s.request(&input).unwrap().unwrap();
    assert!(s.request(&input).is_err());
    assert_eq!(s.session().unwrap().viewports()["page/outer"].offset[1], 60);
}

#[test]
fn an_unconsumed_wheel_request_never_changes_hover() {
    let program = Program::new(|| (), |_, _: (), _| {}).screen("page", |_| {
        list((0..6).map(|i| button("Open").key(i).size(80, 24).on_press(())))
            .size(80, 48)
            .key("rows")
            .scrollable(ScrollAxis::Vertical)
    });
    let mut s = Workbench::program("Wheel", program)
        .unwrap()
        .into_session()
        .unwrap();
    let current = render(&mut s).unwrap();
    let wheel = serde_json::json!({"kind":"hover","generation":generation(&current),"point":[5,5],"scroll":[0,-24]});
    assert!(s.request(&envelope(&current, &wheel)).unwrap().is_none());
}

#[test]
fn a_controlled_list_scrolls_back_from_its_clamped_end() {
    let position = std::sync::Arc::new(std::sync::Mutex::new(None));
    let observed = std::sync::Arc::clone(&position);
    let program = Program::new(
        || ScrollPosition::new([0, 400]),
        move |p, request: ScrollRequest, _| {
            *observed.lock().unwrap() = Some((request.current.offset, request.proposed.offset));
            p.set(request.proposed);
        },
    )
    .screen("page", |position| {
        let list = list((0..6).map(|i| text("Row").key(i).size(80, 24)))
            .size(80, 48)
            .key("rows")
            .scrollable(ScrollAxis::Vertical)
            .controlled_scroll(position.model().clone(), |request| request);
        stack([list])
    });
    let mut s = Workbench::program("Controlled", program)
        .unwrap()
        .into_session()
        .unwrap();
    let frame = render(&mut s).unwrap();
    s.scroll(generation(&frame).unwrap(), [5, 5], [0, -24])
        .unwrap()
        .unwrap();
    assert_eq!(*position.lock().unwrap(), Some(([0, 96], [0, 72])));
}

#[test]
fn commands_are_ordered_and_restore_the_actual_top_row() {
    let app = Program::new(
        || VirtualList::new((0..50).map(|i| (i, 20))).unwrap(),
        |rows, op: u8, _| {
            let id = NodeId::new("page").child("rows");
            match op {
                0 => Effects::from(Command::scroll_to(
                    &id,
                    ScrollTarget::row(10, ScrollAlign::Start),
                ))
                .then(Command::scroll_by(&id, [0, 20])),
                1 => Command::scroll_to(&id, [0, 200]).into(),
                2 => {
                    rows.replace(VirtualList::new((-1..50).map(|i| (i, 20))).unwrap());
                    Effects::none()
                }
                _ => Effects::from(Command::scroll_to(
                    &id,
                    ScrollTarget::row("unknown", ScrollAlign::Start),
                ))
                .then(Command::scroll_by(&id, [0, 20])),
            }
        },
    )
    .screen("page", |rows| {
        let rows = rows.model();
        column([
            virtual_list(rows, |_| text("row"))
                .height(60)
                .width(100)
                .key("rows"),
            button("Jump").key("jump").on_press(0),
            button("Pixels").key("px").on_press(1),
            button("Insert").key("insert").on_press(2),
            button("Missing").key("missing").on_press(3),
        ])
        .key("page")
    });
    let mut session = Workbench::program("Moves", app)
        .unwrap()
        .into_session()
        .unwrap();
    let mut frame = render(&mut session).unwrap();
    for (op, key, y) in [
        ("jump", "11", 220),
        ("px", "10", 200),
        ("insert", "10", 220),
        ("missing", "11", 240),
    ] {
        session
            .dispatch(
                generation(&frame).unwrap(),
                index(&frame, &format!("page/{op}")).unwrap(),
            )
            .unwrap();
        frame = render(&mut session).unwrap();
        let state = session.session().unwrap();
        let pos = &state.viewports()["page/rows"];
        assert_eq!(pos.offset[1], y);
        assert_eq!(pos.anchor.as_ref().unwrap().key, key);
        assert_eq!(state.diagnostics().len(), usize::from(op == "missing"));
        assert!(!state.has_pending_requests());
    }
}

#[test]
fn viewer_switch_preserves_local_state_and_consumes_send_only_timers_once() {
    use std::cell::Cell;
    enum Action {
        Start,
        Done(Cell<u32>),
    }
    let app = Program::new(
        || 0u32,
        |count, msg, ctx| {
            assert_eq!(ctx.viewer().unwrap().player, PlayerId(1));
            match msg {
                Action::Start => {
                    Command::After(Duration::from_millis(20), Action::Done(Cell::new(1))).into()
                }
                Action::Done(n) => {
                    count.set(*count.read() + n.get());
                    Effects::none()
                }
            }
        },
    )
    .screen_for_viewer("page", |count, viewer| {
        column([
            button("Start").key("go").on_input(|_| Action::Start),
            text(format!("{}-{}", viewer.player.0, *count)).key("who"),
        ])
        .key("root")
    })
    .sample(1);
    let mut s = Workbench::program("Players", app)
        .unwrap()
        .into_session()
        .unwrap();
    let a = render(&mut s).unwrap();
    let start = generation(&a).unwrap();
    let id = index(&a, "root/go").unwrap();
    s.dispatch(start, id).unwrap();
    render(&mut s).unwrap();
    let first = s.session().unwrap().id();
    s.reduce_motion(true);
    render(&mut s).unwrap();
    s.switch_player(1).unwrap();
    let b = render(&mut s).unwrap();
    assert_eq!(b["reducedMotion"], true);
    assert!(s.dispatch(start, id).is_err());
    assert_eq!(b["nextMs"], 20);
    assert_ne!(s.session().unwrap().id(), first);
    s.advance(25).unwrap();
    let b = render(&mut s).unwrap();
    assert_eq!(node(&b, "root/who").unwrap()["label"], "2-1");
    s.switch_player(0).unwrap();
    assert_eq!(s.session().unwrap().id(), first);
    render(&mut s).unwrap();
    s.advance(25).unwrap();
    let a = render(&mut s).unwrap();
    assert_eq!(node(&a, "root/who").unwrap()["label"], "1-1");
    let before = s.viewer();
    s.reconnect(0).unwrap();
    assert_eq!(render(&mut s).unwrap()["reducedMotion"], true);
    let after = s.viewer();
    assert_eq!(before.player, after.player);
    assert_ne!(before.connection, after.connection);
}

#[test]
fn scrollbar_and_paging_move_a_text_only_document() {
    let app = Program::new(
        || VirtualList::new((0..60).map(|i| (i, 20))).unwrap(),
        |_, (), _| {},
    )
    .screen("page", |rows| {
        let rows = rows.model();
        row([
            virtual_list(rows, |_| text("Row"))
                .key("rows")
                .width(100)
                .height(60),
            scroll_bar(&NodeId::new("page").child("rows"), Axis::Vertical)
                .height(60)
                .key("bar"),
        ])
        .key("page")
    });
    let mut s = Workbench::program("Bar", app)
        .unwrap()
        .into_session()
        .unwrap();
    let initial = render(&mut s).unwrap();
    let id = index(&initial, "page/bar").unwrap();
    s.press(generation(&initial).unwrap(), id, [102, 44], false)
        .unwrap();
    let page = render(&mut s).unwrap();
    let y = |s: &PreviewSession<Workbench>| s.session().unwrap().viewports()["page/rows"].offset[1];
    assert_eq!(y(&s), 60);
    let g = generation(&page).unwrap();
    for (phase, point) in [
        (DragPhase::Start, 3),
        (DragPhase::Move, 3),
        (DragPhase::Move, 40),
        (DragPhase::Move, 3),
        (DragPhase::End, 60),
    ] {
        s.drag(g, id, [102, 3], [102, point], phase).unwrap();
        render(&mut s).unwrap();
        if point == 3 {
            assert_eq!(y(&s), 60);
        } else if phase == DragPhase::Move {
            assert!(y(&s) > 60);
        }
    }
    assert_eq!(y(&s), 1140);
    let frame = render(&mut s).unwrap();
    s.navigate(generation(&frame).unwrap(), Shortcut::Home)
        .unwrap();
    assert_eq!(y(&s), 0);
}

#[test]
fn world_scroll_scope_survives_player_switch_and_reconnect() {
    {
        let program = Program::new(
            || VirtualList::new((0..20).map(|i| (i, 20))).unwrap(),
            |_, _: (), _| {},
        )
        .world("panel", |rows| {
            let rows = rows.model();
            world::panel_with(
                virtual_list(rows, |_| text("row"))
                    .key("list")
                    .size(100, 60),
                world::PanelOptions::new().resolution([200, 100]),
            )
        });
        let mut s = Workbench::program("Panel", program)
            .unwrap()
            .on_tick(std::time::Duration::from_millis(16), |_| {})
            .into_session()
            .unwrap();
        let initial = render(&mut s).unwrap();
        let first = s.viewer();
        let generation_before_scroll = generation(&initial).unwrap();
        assert_eq!(initial["frame"]["scrollRegions"][0]["down"], true);
        assert!(
            wheel(&mut s, true, generation_before_scroll, [5, 5], [0, -24])
                .unwrap()
                .is_none()
        );
        let moved = wheel(&mut s, true, generation_before_scroll, [5, 5], [0, 120])
            .unwrap()
            .unwrap();
        let moved: Value = serde_json::from_str(&moved).unwrap();
        let list = s
            .session()
            .unwrap()
            .viewports()
            .keys()
            .find(|id| id.as_str().ends_with("/list"))
            .unwrap()
            .clone();
        assert!(node(&moved, list.child(6).as_str()).is_some());
        assert!(node(&moved, list.child(0).as_str()).is_none());
        assert!(wheel(&mut s, true, generation_before_scroll, [5, 5], [0, 120]).is_err());
        s.advance(16).unwrap();
        assert_eq!(generation(&render(&mut s).unwrap()), generation(&moved));
        let offset =
            |s: &PreviewSession<Workbench>| s.session().unwrap().viewports()[&list].offset[1];
        assert_eq!(offset(&s), 120);
        s.switch_player(1).unwrap();
        render(&mut s).unwrap();
        let expected = 0;
        assert_eq!(offset(&s), expected);
        s.switch_player(0).unwrap();
        render(&mut s).unwrap();
        assert_eq!(offset(&s), 120);
        // A shared wake must leave the latest active scroll position intact.
        let current = render(&mut s).unwrap();
        wheel(&mut s, true, generation(&current).unwrap(), [5, 5], [0, 60])
            .unwrap()
            .unwrap();
        s.advance(16).unwrap();
        render(&mut s).unwrap();
        assert_eq!(offset(&s), 180);
        let expected = 0;
        s.disconnect(0).unwrap();
        render(&mut s).unwrap();
        s.switch_player(0).unwrap();
        render(&mut s).unwrap();
        assert_ne!(s.viewer().connection, first.connection);
        assert_eq!(offset(&s), expected);
    }
}

#[test]
fn nested_node_alignment_and_follow_use_the_published_position() {
    let program = Program::new(
        || 4u16,
        |count, op: u8, _| {
            let list = NodeId::new("page").child("list");
            match op {
                0 => Command::scroll_to(
                    &list,
                    ScrollTarget::node(&list.child("body").child("2"), ScrollAlign::Center),
                )
                .into(),
                1 => Command::scroll_to(&list, ScrollTarget::End).into(),
                _ => {
                    count.set(*count.read() + 1);
                    Effects::none()
                }
            }
        },
    )
    .screen("page", |count| {
        let body = column((0..*count).map(|i| text("row").key(i).size(100, 20)))
            .key("body")
            .size(100, *count * 20);
        column([
            scroll_view(ScrollAxis::Vertical, body)
                .key("list")
                .size(100, 40)
                .scroll_follow(ScrollFollow::End),
            button("Locate").key("locate").on_press(0),
            button("End").key("end").on_press(1),
            button("Append").key("append").on_press(2),
        ])
        .key("page")
    });
    let mut s = Workbench::program("Follow", program)
        .unwrap()
        .into_session()
        .unwrap();
    let mut frame = render(&mut s).unwrap();
    for (name, expected) in [
        ("locate", 30),
        ("append", 30),
        ("end", 60),
        ("append", 80),
        ("append", 100),
        ("locate", 30),
        ("append", 30),
    ] {
        s.dispatch(
            generation(&frame).unwrap(),
            index(&frame, &format!("page/{name}")).unwrap(),
        )
        .unwrap();
        render(&mut s).unwrap();
        let session = s.session().unwrap();
        assert!(
            session.diagnostics().is_empty(),
            "{:?}",
            session.diagnostics()
        );
        assert_eq!(
            session.viewports()["page/list"].offset[1],
            expected,
            "{name}"
        );
        frame = render(&mut s).unwrap();
    }
}

#[test]
fn quantity_controls_prepare_digits_before_the_first_increment() {
    let program = Program::new(
        || 9_u32,
        |value, next, _| {
            value.set(next);
        },
    )
    .screen("order", |value| {
        column([
            stepper(0..=64, *value, |n| n).key("quantity"),
            item_slot(NativeAsset::item("minecraft:item/diamond"), *value as u16).key("stack"),
        ])
    });
    let mut player = Workbench::program("Order", program)
        .unwrap()
        .into_session()
        .unwrap();
    let initial = render(&mut player).unwrap();
    let plus = initial["frame"]["semantics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["label"] == "+" && n["target"].is_object())
        .unwrap();
    player
        .dispatch(
            generation(&initial).unwrap(),
            plus["target"]["index"].as_u64().unwrap() as usize,
        )
        .unwrap();
    let updated = render(&mut player).unwrap();
    assert!(
        updated["frame"]["semantics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["label"] == "10")
            .count()
            >= 2
    );
}

#[test]
fn raw_motion_is_independent_of_program_registration_and_survives_remounts() {
    use forma::model::{Effect, Node, Oscillator, Rect, Wave};
    for mixed in [false, true] {
        let base = if mixed {
            let program: Program<(), ()> = Program::new(|| (), |_, _, _| ())
                .screen("start", |_| {
                    View::compose(|ctx| Ok(ctx.node().size(12, 12)))
                });
            Workbench::program("mixed", program).unwrap()
        } else {
            Workbench::new("raw")
        };
        let app = base.screen(
            "raw",
            "Raw",
            |env| {
                Node::<()>::new(if env.reduced_motion {
                    "still"
                } else {
                    "material"
                })
                .size(8, 8)
                .draw(|p| {
                    let effect = Effect::opacity(Oscillator {
                        wave: Wave::Square,
                        ticks: 40.try_into().unwrap(),
                        phase: 0,
                        range: [128, 255],
                    })
                    .with_color(Oscillator {
                        wave: Wave::Triangle,
                        ticks: 20.try_into().unwrap(),
                        phase: 128,
                        range: [[255, 0, 0], [0, 0, 255]],
                    });
                    p.effect(effect, |p| p.fill(Rect::new(0, 0, 8, 8), 0xffffff));
                })
            },
            |_, _| Ok(()),
        );
        let mut s = app.into_session().unwrap();
        s.reduce_motion(true);
        s.open(usize::from(mixed)).unwrap();
        s.render().unwrap();

        assert!(s.timing().reduced_motion);
        let first = s.pixels(2, 2, 1, 1).unwrap();
        s.advance(500).unwrap();
        s.render().unwrap();
        assert_eq!(first, s.pixels(2, 2, 1, 1).unwrap());
        s.reduce_motion(false);
        assert!(s.open(usize::MAX).is_err());
        s.render().unwrap();
        assert!(!s.timing().reduced_motion);
        let moving = s.pixels(2, 2, 1, 1).unwrap();
        s.advance(500).unwrap();
        s.render().unwrap();
        assert_ne!(moving, s.pixels(2, 2, 1, 1).unwrap());
        s.open(usize::from(mixed)).unwrap();
        s.reduce_motion(true);
        s.render().unwrap();
        assert_eq!(first, s.pixels(2, 2, 1, 1).unwrap());
        s.reset();
        s.render().unwrap();
        assert!(s.timing().reduced_motion);
    }
}

#[test]
fn viewport_samples_may_target_only_one_motion_layout() {
    let build = |key: &'static str| {
        let program = Program::new(|| (), |_, (), _| {})
            .screen("page", |_| {
                View::compose(|ctx| {
                    let root = ctx.node().size(80, 40);
                    Ok(if ctx.theme.motion.reduced {
                        root
                    } else {
                        root.scrollable(forma::model::ScrollAxis::Vertical)
                    })
                })
                .key("rows")
            })
            .sample_viewport("page", (), NodeId::new(key), ScrollTarget::End);
        Workbench::program("Viewport", program)
            .unwrap()
            .build_atlas()
    };
    build("rows").unwrap();
    assert!(
        build("missing")
            .err()
            .unwrap()
            .to_string()
            .contains("unknown sampled viewport")
    );
}

#[test]
fn a_rejected_wheel_never_commits_child_effects_and_navigation_ends_the_batch() {
    use forma::model::Node;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    #[derive(Clone)]
    enum Action {
        Child,
        Parent,
        Timer,
    }
    for navigate in [false, true] {
        let external = Arc::new(AtomicUsize::new(0));
        let log = Arc::clone(&external);
        let app = Program::new(
            || (),
            move |_, msg: Action, _| -> Effects<Action, ()> {
                match msg {
                    Action::Child if navigate => Command::OpenPage("next".into()).into(),
                    Action::Child => {
                        Effects::from(Command::After(Duration::from_millis(10), Action::Timer))
                            .then(Command::External(()))
                    }
                    Action::Parent => Command::OpenPage("missing".into()).into(),
                    Action::Timer => panic!("rejected timer delivered"),
                }
            },
        )
        .screen("list", |_| {
            let mut inner = Node::column("inner")
                .size(100, 40)
                .scrollable(ScrollAxis::Vertical)
                .child(Node::new("content").size(100, 60));
            inner.scroll_mut().action = Some(Action::Child);
            let mut outer = Node::column("outer")
                .size(100, 60)
                .scrollable(ScrollAxis::Vertical)
                .child(inner)
                .child(Node::new("tail").size(100, 100));
            outer.scroll_mut().action = Some(Action::Parent);
            View::from_node(Node::stack("root").child(outer))
        })
        .screen("next", |_| text("Next"));
        let mut s = Workbench::program_with("Scroll", app, move |_, ()| {
            log.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
        .unwrap()
        .into_session()
        .unwrap();
        let first = render(&mut s).unwrap();
        let result = s.scroll(generation(&first).unwrap(), [10, 10], [0, 39]);
        if navigate {
            assert!(result.unwrap().is_some());
            assert_eq!(render(&mut s).unwrap()["entry"], 1);
        } else {
            assert!(result.unwrap_err().contains("missing"));
            assert_eq!(s.timing().local_deadline, None);
            s.advance(10).unwrap();
            assert_eq!(render(&mut s).unwrap()["entry"], 0);
        }
        assert_eq!(external.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn failed_external_keeps_accepted_model_and_earlier_timer_but_stops_navigation() {
    #[derive(Clone)]
    enum Action {
        Save,
        Fired,
    }
    let app = Program::new(
        || 0,
        |model, msg, _| match msg {
            Action::Save => {
                model.set(1);
                Effects::from(Command::After(Duration::from_millis(7), Action::Fired))
                    .then(Command::External(()))
                    .then(Command::OpenPage("next".into()))
            }
            Action::Fired => {
                model.set(*model.read() + 1);
                Effects::none()
            }
        },
    )
    .sample(1)
    .sample(2)
    .screen("save", |n| {
        button(n.to_string()).key("save").on_press(Action::Save)
    })
    .screen("next", |_| text("Next"));
    let mut s = Workbench::program_with("Save", app, |ctx, ()| {
        ctx.open_page("next");
        Err("disk unavailable".into())
    })
    .unwrap()
    .into_session()
    .unwrap();
    let first = render(&mut s).unwrap();
    s.dispatch(generation(&first).unwrap(), index(&first, "save").unwrap())
        .unwrap();
    let saved = render(&mut s).unwrap();
    assert_eq!(saved["entry"], 0);
    assert_eq!(saved["status"], "disk unavailable");
    assert_eq!(node(&saved, "save").unwrap()["label"], "1");
    s.advance(7).unwrap();
    assert_eq!(
        node(&render(&mut s).unwrap(), "save").unwrap()["label"],
        "2"
    );
}

#[test]
fn live_dialog_acknowledges_replay_after_publishing() {
    let app = Program::new(
        || (),
        |_, (): (), _| -> Effects<()> {
            Command::Animation(
                AnimationId(NodeId::new("page").child("mark")),
                AnimationCommand::Replay,
            )
            .into()
        },
    )
    .native_dialog(
        "notice",
        NativeDialogMode::Live {
            exit: NodeId::new("page").child("exit"),
        },
        |_| {
            stack([
                button("Exit")
                    .size(64, 24)
                    .at(0, 0)
                    .key("exit")
                    .on_press(()),
                button("Start")
                    .size(76, 24)
                    .at(72, 0)
                    .key("start")
                    .on_press(()),
                text("Anim")
                    .key("mark")
                    .at(10, 29)
                    .animate(Animation::fade_in().duration_ms(180)),
            ])
            .key("page")
        },
    );
    let mut s = Workbench::program("Live", app)
        .unwrap()
        .into_session()
        .unwrap();
    for _ in 0..3 {
        let frame = render(&mut s).unwrap();
        s.dispatch(
            generation(&frame).unwrap(),
            index(&frame, "page/start").unwrap(),
        )
        .unwrap();
        assert!(s.session().unwrap().has_pending_requests());
        render(&mut s).unwrap();
        assert!(!s.session().unwrap().has_pending_requests());
    }
}

#[test]
fn host_preconditions_are_checked_before_delivering_external_commands() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let log = Arc::clone(&calls);
    let app = Program::new(
        || (),
        |_, open, _| {
            Effects::from(Command::External(())).then(if open {
                Command::OpenPage("self".into())
            } else {
                Command::After(Duration::MAX, true)
            })
        },
    )
    .screen("self", |_| {
        column([
            button("Push").key("push").on_press(true),
            button("Delay").key("delay").on_press(false),
        ])
        .key("page")
    });
    let mut s = Workbench::program_with("Preflight", app, move |_, ()| {
        log.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })
    .unwrap()
    .into_session()
    .unwrap();
    s.advance(1).unwrap();
    let mut frame = render(&mut s).unwrap();
    let dispatch = |s: &mut PreviewSession<Workbench>, frame: &Value, key| {
        s.dispatch(generation(frame).unwrap(), index(frame, key).unwrap())
    };
    assert!(
        dispatch(&mut s, &frame, "page/delay")
            .unwrap_err()
            .contains("deadline")
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    for _ in 0..=128 {
        dispatch(&mut s, &frame, "page/push").unwrap();
        frame = render(&mut s).unwrap();
    }
    assert!(
        dispatch(&mut s, &frame, "page/push")
            .unwrap_err()
            .contains("navigation depth")
    );
    assert_eq!(calls.load(Ordering::Relaxed), 129);
}

#[test]
fn picker_popup_belongs_to_one_player_and_commits_only_on_selection() {
    let app = Program::new(
        || (1, 0),
        |state, (key, increment), _| {
            state.set((key, state.read().1 + increment));
        },
    )
    .screen("choices", |state| {
        let (active, count) = *state;
        column([
            Ui::<design::LiquidGlass>::default()
                .picker([(1, "First"), (2, "Second")], active, |v| v)
                .map(|key| (key, 1))
                .key("picker"),
            button("Other").key("other").on_press((1, 1)),
            text(count.to_string()).font(Font::Native).key("updates"),
        ])
        .key("root")
        .gap(8)
        .role(Role::Modal)
        .on_page_shortcut(Shortcut::Escape, (1, 10))
    });
    let mut s = Workbench::program("Choices", app)
        .unwrap()
        .players(2)
        .into_session()
        .unwrap();
    let trigger = "root/picker";
    let open = |s: &mut PreviewSession<Workbench>| {
        let frame = render(s).unwrap();
        let id = index(&frame, trigger).unwrap();
        s.dispatch(generation(&frame).unwrap(), id).unwrap();
        render(s).unwrap()
    };
    let popup = open(&mut s);
    assert_eq!(node(&popup, trigger).unwrap()["state"]["expanded"], true);
    assert!(index(&popup, "root/other").is_none());
    assert_eq!(
        popup["focused"],
        index(&popup, "root/picker/@1/@0/1").unwrap()
    );
    s.switch_player(1).unwrap();
    let other = render(&mut s).unwrap();
    assert_eq!(node(&other, trigger).unwrap()["state"]["expanded"], false);
    s.switch_player(0).unwrap();
    let popup = render(&mut s).unwrap();
    let dismiss = index(&popup, "root/picker/@1").unwrap();
    s.press(generation(&popup).unwrap(), dismiss, [800, 400], false)
        .unwrap();
    let closed = render(&mut s).unwrap();
    assert_eq!(closed["focused"], index(&closed, trigger).unwrap());
    assert_eq!(node(&closed, trigger).unwrap()["label"], "First");
    let popup = open(&mut s);
    s.navigate(generation(&popup).unwrap(), Shortcut::Left)
        .unwrap()
        .unwrap();
    let closed = render(&mut s).unwrap();
    assert_eq!(closed["focused"], index(&closed, trigger).unwrap());
    assert_eq!(node(&closed, "root/updates").unwrap()["label"], "0");
    let popup = open(&mut s);
    let active = node(&popup, "root/picker/@1/@0/1").unwrap();
    assert!(
        active["target"]["keys"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "Escape")
    );
    s.navigate(generation(&popup).unwrap(), Shortcut::Escape)
        .unwrap()
        .unwrap();
    let closed = render(&mut s).unwrap();
    assert_eq!(closed["focused"], index(&closed, trigger).unwrap());
    assert_eq!(node(&closed, "root/updates").unwrap()["label"], "0");
    let popup = open(&mut s);
    let second = index(&popup, "root/picker/@1/@0/2").unwrap();
    s.dispatch(generation(&popup).unwrap(), second).unwrap();
    let closed = render(&mut s).unwrap();
    assert_eq!(node(&closed, trigger).unwrap()["label"], "Second");
    assert_eq!(node(&closed, "root/updates").unwrap()["label"], "1");
    assert_eq!(closed["focused"], index(&closed, trigger).unwrap());
    assert!(s.session().unwrap().locals().is_empty());
}

#[test]
fn live_dialog_samples_temporary_content_and_retires_it_on_unmount() {
    use forma::foundation::Binding;
    struct Draft;
    let app = Program::new(
        || true,
        |shown, value, _| {
            shown.set(value);
        },
    )
    .sample(false)
    .native_dialog(
        "notice",
        NativeDialogMode::Live {
            exit: NodeId::new("page").child("exit"),
        },
        |shown| {
            let shown = *shown;
            let ui = Ui::<Standard>::default();
            let mut controls = vec![
                ui.button("Exit", false).size(64, 24).key("exit"),
                ui.button("Toggle", !shown)
                    .size(96, 24)
                    .at(72, 0)
                    .key("toggle"),
            ];
            if shown {
                controls.push(
                    View::compose(move |ctx| {
                        let (draft, value) = ctx.local::<Draft>();
                        let pending = value.is_some();
                        if !pending {
                            ctx.sample_local(&draft, || Draft);
                        }
                        ctx.compose(ui.button_with(
                            if pending { "Preview" } else { "Edit" },
                            Binding::new(move |_| draft.set(Draft)),
                        ))
                    })
                    .key("edit")
                    .size(96, 24)
                    .at(0, 32),
                );
            }
            stack(controls).key("page")
        },
    );
    let mut session = Workbench::program("Live", app)
        .unwrap()
        .into_session()
        .unwrap();
    let mut frame = render(&mut session).unwrap();
    for (key, mounted) in [
        ("page/edit", true),
        ("page/toggle", false),
        ("page/toggle", true),
    ] {
        session
            .dispatch(generation(&frame).unwrap(), index(&frame, key).unwrap())
            .unwrap();
        frame = render(&mut session).unwrap();
        assert_eq!(index(&frame, "page/edit").is_some(), mounted);
        assert_eq!(
            session.session().unwrap().locals().is_empty(),
            key != "page/edit"
        );
    }
    assert_eq!(node(&frame, "page/edit").unwrap()["label"], "Edit");
}

#[test]
fn a_program_commit_cannot_suppress_a_raw_comparison_screen() {
    use forma::model::Node;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let online = Arc::new(AtomicBool::new(false));
    let status = Arc::clone(&online);
    let program = Program::new(
        || false,
        |tx, (), _| {
            tx.set(true);
        },
    )
    .screen("control", |_| button("Start").key("start").on_press(()));
    let mut session = Workbench::program("Mixed", program)
        .unwrap()
        .screen(
            "status",
            "Status",
            move |_| {
                let key = if status.load(Ordering::Relaxed) {
                    "online"
                } else {
                    "offline"
                };
                Node::new(key).size(20, 20).on_click(())
            },
            |_, ()| Ok(()),
        )
        .into_session()
        .unwrap();
    session.open(1).unwrap();
    let _ = render(&mut session).unwrap();
    session.compare(Some(1)).unwrap();
    let _ = render(&mut session).unwrap();
    session.open(0).unwrap();
    let first = render(&mut session).unwrap();
    assert!(node(&first["peer"], "offline").is_some());
    online.store(true, Ordering::Relaxed);
    session
        .dispatch(generation(&first).unwrap(), index(&first, "start").unwrap())
        .unwrap();
    let next = render(&mut session).unwrap();
    assert!(node(&next["peer"], "online").is_some());
}

#[test]
fn unrelated_program_updates_reuse_the_idle_preview_frame() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    #[derive(Observable, Clone, Default)]
    struct Game {
        points: u32,
        clock: u32,
    }
    let builds = Arc::new(AtomicUsize::default());
    let calls = Arc::clone(&builds);
    let app = Program::new(Game::default, |tx, goal: bool, _| {
        if goal {
            tx.set_points(*tx.points() + 1);
        } else {
            tx.set_clock(*tx.clock() + 1);
        }
    })
    .screen("score", move |s| {
        calls.fetch_add(1, Ordering::Relaxed);
        column([
            button("Clock").key("tick").on_press(false),
            button("Goal").key("goal").on_press(true),
            text(s.points().to_string()).key("value").font(Font::Native),
        ])
        .key("root")
    });
    let mut session = Workbench::program("Match", app)
        .unwrap()
        .into_session()
        .unwrap();
    let mut frame = render(&mut session).unwrap();
    let initial = builds.load(Ordering::Relaxed);
    for (button, expected) in [
        ("root/tick", initial),
        ("root/tick", initial),
        ("root/goal", initial + 1),
    ] {
        session
            .dispatch(generation(&frame).unwrap(), index(&frame, button).unwrap())
            .unwrap();
        frame = render(&mut session).unwrap();
        assert_eq!(builds.load(Ordering::Relaxed), expected);
    }
    assert_eq!(node(&frame, "root/value").unwrap()["label"], "1");
}

#[test]
fn unrelated_writes_do_not_skip_active_or_paused_animation_samples() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    #[derive(Observable, Clone, Default)]
    struct Game {
        clock: u32,
    }
    let builds = Arc::new(AtomicUsize::default());
    let calls = Arc::clone(&builds);
    let app = Program::new(Game::default, |tx, pause: bool, _| -> Effects<bool> {
        tx.set_clock(tx.clock() + 1);
        if pause {
            return Command::Animation(
                AnimationId(NodeId::new("root").child("mark")),
                AnimationCommand::Pause,
            )
            .into();
        }
        Effects::none()
    })
    .screen("game", move |_| {
        calls.fetch_add(1, Ordering::Relaxed);
        column([
            button("Tick").key("tick").on_press(false),
            button("Pause").key("pause").on_press(true),
            text("Moving")
                .key("mark")
                .animate(Animation::fade_in().duration_ms(500)),
        ])
        .key("root")
    });
    let mut session = Workbench::program("Match", app)
        .unwrap()
        .into_session()
        .unwrap();
    let mut frame = render(&mut session).unwrap();
    assert!(session.timing().frame_update.is_some());
    for button in ["root/tick", "root/pause", "root/tick", "root/tick"] {
        let before = builds.load(Ordering::Relaxed);
        session
            .dispatch(generation(&frame).unwrap(), index(&frame, button).unwrap())
            .unwrap();
        frame = render(&mut session).unwrap();
        assert_eq!(builds.load(Ordering::Relaxed), before + 1);
    }
    assert!(session.timing().frame_update.is_none());
}
