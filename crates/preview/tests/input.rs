//! Input dispatch through the same workbench interface as the browser.
#![cfg(all(feature = "build", not(target_arch = "wasm32")))]

use forma_model::{Affine2, Direction, Input, Layer, Modifiers, MouseButton, Node, Shortcut};
use forma_preview::{ActionContext, Workbench};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn generation(json: &str) -> serde_json::Result<u32> {
    #[derive(serde::Deserialize)]
    struct Snapshot {
        generation: u32,
    }
    Ok(serde_json::from_str::<Snapshot>(json)?.generation)
}

fn target<'a>(snapshot: &'a Value, key: &str) -> Option<&'a Value> {
    snapshot["frame"]["semantics"]
        .as_array()?
        .iter()
        .find(|node| node["key"] == key)?
        .get("target")
}

#[test]
fn preview_validates_targets_and_preserves_buttons_modifiers_and_local_pixels() {
    let view = |_: &forma_preview::PreviewEnvironment| {
        Node::stack("root").child(
            Node::new("tool")
                .at(10, 10)
                .size(20, 20)
                .layer(Layer {
                    transform: Affine2::scale(0.5, 0.5).unwrap(),
                    ..Layer::default()
                })
                .on_click("draw")
                .on_secondary("erase"),
        )
    };
    let events = Arc::new(Mutex::new(Vec::new()));
    let record = {
        let events = Arc::clone(&events);
        move |ctx: &mut ActionContext, action: &&'static str| {
            events.lock().unwrap().push((*action, ctx.input().clone()));
            Ok(())
        }
    };
    let workbench = Workbench::new("Tools")
        .screen("canvas", "Canvas", view, record.clone())
        .world(
            "panel",
            "Panel",
            move |env| {
                forma_runtime::world::panel_with(
                    forma_model::View::from_node(view(env)),
                    forma_runtime::world::PanelOptions::new().resolution([60, 60]),
                )
            },
            move |ctx, msg| record(ctx, &msg),
        );
    let mut session = workbench.into_session().unwrap();
    for entry in 0..2 {
        session.open(entry).unwrap();
        let initial = session.render().unwrap();
        let first = generation(&initial).unwrap();
        let snapshot: Value = serde_json::from_str(&initial).unwrap();
        let tool = target(
            &snapshot,
            if entry == 0 {
                "tool"
            } else {
                "panel-1/root/tool"
            },
        )
        .unwrap();
        assert_eq!(tool["primary"], true);
        assert_eq!(tool["secondary"], true);
        assert_eq!(tool["drag"], false);
        let point = [16, 17];
        assert!(session.press(first, 1, point, false).is_err());
        assert!(session.press(first, 0, [2, 2], false).is_err());
        if entry == 0 {
            session.press(first, 0, point, true).unwrap();
            assert!(!session.secondary_press(first, point, false).unwrap());
            let second = generation(&session.render().unwrap()).unwrap();
            assert!(!session.secondary_press(first, point, false).unwrap());
            assert!(session.secondary_press(second, point, false).unwrap());
            session.render().unwrap();
        } else {
            use forma_preview::RayGesture;
            assert!(session.press(first, 0, point, true).is_err());
            let eye = [16.5 / 60. - 0.5, 0.5 - 17.5 / 60., 2.];
            let dir = [0., 0., -1.];
            let result = session
                .world_gesture(first, eye, dir, RayGesture::ShiftPress)
                .unwrap()
                .unwrap();
            session
                .world_gesture(
                    generation(&result).unwrap(),
                    eye,
                    dir,
                    RayGesture::Secondary { shift: false },
                )
                .unwrap();
        }
        let press = |button, shift| Input::Press {
            thumb_value: None,
            size: [20, 20],
            local: [3, 5],
            button,
            modifiers: Modifiers { shift },
        };
        assert_eq!(
            events.lock().unwrap().drain(..).collect::<Vec<_>>(),
            [
                ("draw", press(MouseButton::Primary, true)),
                ("erase", press(MouseButton::Secondary, false)),
            ]
        );
    }
}

#[test]
fn dialog_tiles_and_confirmations_share_the_visible_target() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&events);
    let mut session = Workbench::new("Actions")
        .interactive_native_dialog(
            "menu",
            "Menu",
            |_| {
                Node::row("actions")
                    .child(
                        Node::new("open")
                            .size(300, 22)
                            .on_click("compact")
                            .at_width(48, Node::new("wide").size(300, 22).on_click("wide")),
                    )
                    .child(Node::new("close").size(36, 22).on_click("close"))
                    .into()
            },
            move |ctx, action| {
                recorded
                    .lock()
                    .unwrap()
                    .push((*action, ctx.input().clone()));
                Ok(())
            },
        )
        .into_session()
        .unwrap();

    let initial = session.render().unwrap();
    let first = generation(&initial).unwrap();
    let snapshot: Value = serde_json::from_str(&initial).unwrap();
    let open = target(&snapshot, "open").unwrap();
    assert_eq!(open["index"], 0);
    assert_eq!(open["primary"], true);
    assert_eq!(open["secondary"], false);
    assert!(open["regions"].as_array().unwrap().len() > 1);
    assert_eq!(target(&snapshot, "close").unwrap()["index"], 1);
    assert!(session.dispatch(first, 2).is_err());
    assert!(session.press(first, 1, [280, 5], false).is_err());
    session.press(first, 0, [280, 5], false).unwrap();
    let next = generation(&session.render().unwrap()).unwrap();
    session.dispatch(next, 1).unwrap();
    assert_eq!(
        *events.lock().unwrap(),
        [("wide", Input::Confirm), ("close", Input::Confirm)]
    );
}

#[test]
fn preview_routes_only_bound_keys_and_leaves_other_keys_for_focus() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&events);
    let mut session = Workbench::new("Settings")
        .screen(
            "audio",
            "Audio",
            |_| {
                Node::column("page")
                    .on_page_shortcut(Direction::Up, "back")
                    .child(
                        Node::new("volume")
                            .size(40, 20)
                            .on_click("mute")
                            .on_shortcut(Direction::Right, "louder"),
                    )
                    .child(Node::new("save").size(40, 20).on_click("save"))
            },
            move |ctx, action| {
                recorded
                    .lock()
                    .unwrap()
                    .push((*action, ctx.input().clone()));
                Ok(())
            },
        )
        .into_session()
        .unwrap();

    let snapshot: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    let first: u32 = serde_json::from_value(snapshot["generation"].clone()).unwrap();
    let volume_target = target(&snapshot, "volume").unwrap();
    let volume: usize = serde_json::from_value(volume_target["index"].clone()).unwrap();
    let save = &target(&snapshot, "save").unwrap()["index"];
    assert_eq!(snapshot["focused"], volume);
    assert_eq!(volume_target["shortcuts"], json!(["Up", "Right"]));
    assert_eq!(volume_target["keys"], json!(["Up", "Down", "Right"]));
    let envelope = |request: &Value| {
        json!({"client":0, "connection":snapshot["connection"], "mount":snapshot["mount"], "request":request}).to_string()
    };
    for request in [
        json!({"kind":"shortcut", "generation":first, "focus":volume, "key":3}),
        json!({"kind":"navigate", "generation":first, "key":3}),
        json!({"kind":"navigate", "generation":first, "key":"Right", "focus":save}),
        json!({"kind":"navigate", "generation":first, "key":"ArrowRight"}),
    ] {
        assert!(session.request(&envelope(&request)).is_err(), "{request}");
    }
    assert!(
        session
            .navigate(first, Shortcut::ShiftUp)
            .unwrap()
            .is_none()
    );
    let down = json!({"kind":"navigate", "generation":first, "key":"Down"});
    let moved = session.request(&envelope(&down)).unwrap().unwrap();
    let state: Value = serde_json::from_str(&moved).unwrap();
    assert_eq!(state["focused"], *save);
    assert!(events.lock().unwrap().is_empty());
    let current = generation(&moved).unwrap();
    assert!(
        session
            .navigate(current, Shortcut::Right)
            .unwrap()
            .is_none()
    );
    session.focus(current, volume).unwrap();
    let louder = session.navigate(current, Shortcut::Right).unwrap().unwrap();
    let second = generation(&louder).unwrap();
    assert!(session.navigate(current, Shortcut::Up).is_err());
    let back = session.navigate(second, Shortcut::Up).unwrap().unwrap();
    let third = generation(&back).unwrap();
    session.dispatch(third, volume).unwrap();
    assert!(session.navigate(third, Shortcut::Up).is_err());
    assert_eq!(
        *events.lock().unwrap(),
        [
            ("louder", Input::Shortcut(Shortcut::Right)),
            ("back", Input::Shortcut(Shortcut::Up)),
            ("mute", Input::Confirm),
        ]
    );
}

#[test]
fn page_shortcuts_work_without_a_focusable_target() {
    let mut session = Workbench::new("Page")
        .screen(
            "empty",
            "Empty",
            |_| Node::text("title", "Empty").on_page_shortcut(Shortcut::ShiftUp, ()),
            |ctx, ()| {
                assert_eq!(ctx.input(), &Input::Shortcut(Shortcut::ShiftUp));
                Ok(())
            },
        )
        .into_session()
        .unwrap();
    let initial = session.render().unwrap();
    let state: Value = serde_json::from_str(&initial).unwrap();
    assert!(state["focused"].is_null());
    let current = generation(&initial).unwrap();
    assert!(session.navigate(current, Shortcut::Up).unwrap().is_none());
    assert!(
        session
            .navigate(current, Shortcut::ShiftUp)
            .unwrap()
            .is_some()
    );
}

#[test]
fn hover_follows_the_pointer_across_relayout_and_clears_on_remount() {
    use std::sync::atomic::{AtomicBool, Ordering};

    fn hovered(snapshot: &str) -> Option<String> {
        let snapshot: Value = serde_json::from_str(snapshot).ok()?;
        let nodes = snapshot["frame"]["semantics"].as_array()?;
        let node = nodes
            .iter()
            .find(|node| node["interaction"]["hovered"] == true)?;
        Some(node["key"].as_str()?.to_owned())
    }

    let swapped = Arc::new(AtomicBool::new(false));
    let model = Arc::clone(&swapped);
    let mut session = Workbench::new("Pointer")
        .screen(
            "main",
            "Main",
            move |_| {
                let (a, b) = if model.load(Ordering::Relaxed) {
                    (60, 0)
                } else {
                    (0, 60)
                };
                Node::stack("page")
                    .child(Node::new("a").at(a, 0).size(40, 20).on_click(()))
                    .child(Node::new("b").at(b, 0).size(40, 20).on_click(()))
            },
            move |_, _| {
                swapped.store(true, Ordering::Relaxed);
                Ok(())
            },
        )
        .into_session()
        .unwrap();
    let first = generation(&session.render().unwrap()).unwrap();
    let hover = session.hover(first, Some([10, 5])).unwrap().unwrap();
    assert_eq!(hovered(&hover).as_deref(), Some("a"));
    session
        .press(generation(&hover).unwrap(), 0, [10, 5], false)
        .unwrap();
    let moved = session.render().unwrap();
    assert_eq!(hovered(&moved).as_deref(), Some("b"));
    session.open(0).unwrap();
    let fresh = session.render().unwrap();
    assert_eq!(hovered(&fresh), None);
    assert!(session.dispatch(generation(&moved).unwrap(), 0).is_err());
}

#[test]
fn world_hover_rejects_pending_and_superseded_input() {
    let mut session = Workbench::new("World")
        .world(
            "panel",
            "Panel",
            |_| {
                forma_runtime::world::panel_with(
                    forma_model::View::from_node(Node::new("control").size(40, 20).on_click(())),
                    forma_runtime::world::PanelOptions::new().resolution([100, 50]),
                )
            },
            |_, _| Ok(()),
        )
        .into_session()
        .unwrap();
    let first = generation(&session.render().unwrap()).unwrap();
    let hover = |s: &mut forma_preview::PreviewSession<Workbench>| {
        s.world_gesture(
            first,
            [-0.4, 0.2, 2.],
            [0., 0., -1.],
            forma_preview::RayGesture::Hover,
        )
        .unwrap()
    };
    assert!(hover(&mut session).is_some());
    session.open(0).unwrap();
    assert!(hover(&mut session).is_none());
    assert!(session.render().is_ok());
    assert!(hover(&mut session).is_none());
}

#[test]
fn semantic_feedback_preserves_the_published_pixels_without_requesting_a_repaint() {
    let mut session = Workbench::new("Feedback")
        .screen(
            "buttons",
            "Buttons",
            |_| {
                Node::stack("root")
                    .child(Node::new("a").size(40, 20).bg_rgb(0xff0000).on_click(()))
                    .child(
                        Node::new("b")
                            .at(44, 0)
                            .size(40, 20)
                            .bg_rgb(0x0000ff)
                            .on_click(()),
                    )
            },
            |_, _| Ok(()),
        )
        .into_session()
        .unwrap();
    let first = session.render().unwrap();
    let revision = generation(&first).unwrap();
    let pixels = session.pixels(0, 0, 90, 24).unwrap();
    for event in [
        session.navigate(revision, Shortcut::Right),
        session.hover(revision, Some([3, 4])),
    ] {
        let snapshot: Value = serde_json::from_str(&event.unwrap().unwrap()).unwrap();
        assert_eq!(snapshot["generation"], revision);
        assert_eq!(snapshot["damage"]["kind"], "none");
        assert_eq!(snapshot["focused"], 1);
        assert_eq!(session.pixels(0, 0, 90, 24).unwrap(), pixels);
    }
}

#[test]
fn canvas_prediction_and_cursor_bindings_reach_the_workbench() {
    use forma_model::{Cursor, CursorIcon, CursorPalette, CursorSize, CursorStyle, Theme, View};
    let style = CursorStyle {
        size: CursorSize::Large,
        palette: CursorPalette::Dark,
    };
    let program = forma_runtime::Program::new(|| (), |_, (), _| {})
        .theme(Theme::dark().with_cursor(style))
        .screen("tools", |_| {
            View::from_node(
                Node::stack("root")
                    .child(
                        Node::new("ink")
                            .at(0, 0)
                            .size(40, 40)
                            .cursor(CursorIcon::Text),
                    )
                    .child(
                        Node::new("tool")
                            .at(50, 0)
                            .size(40, 40)
                            .cursor(Cursor::Hidden)
                            .on_drag(())
                            .drag_cursor(CursorIcon::Move),
                    ),
            )
        });
    let mut session = Workbench::program("Tools", program)
        .unwrap()
        .into_session()
        .unwrap();
    let snapshot: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert_eq!(snapshot["frame"]["allowsCursorPrediction"], true);
    assert_eq!(snapshot["frame"]["cursorStyle"], json!(style));
    assert_eq!(snapshot["frame"]["cursors"][0]["icon"], "Text");
    assert!(target(&snapshot, "root/ink").is_none());
    let tool = target(&snapshot, "root/tool").unwrap();
    assert_eq!(tool.get("cursor"), Some(&Value::Null));
    assert_eq!(tool["dragCursor"], "Move");
    assert_eq!(tool["index"], 0);
    session.reduce_motion(true);
    let reduced: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert_eq!(reduced["frame"]["allowsCursorPrediction"], false);
    session.reduce_motion(false);
    let restored: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert_eq!(restored["frame"]["allowsCursorPrediction"], true);
}

#[test]
fn a_scrolling_canvas_suspends_cursor_prediction_until_settled() {
    use forma_model::{Motion, ScrollAxis, ScrollBehavior, View};
    let program = forma_runtime::Program::new(|| (), |_, (), _| {}).screen("rows", |_| {
        View::from_node(
            Node::stack("page").child(
                Node::column("rows")
                    .size(80, 40)
                    .scrollable(ScrollAxis::Vertical)
                    .scroll_behavior(ScrollBehavior::Smooth(Motion::ease_out_ms(100)))
                    .child(Node::new("tall").size(80, 200).bg_rgb(0x223344)),
            ),
        )
    });
    let mut session = Workbench::program("Rows", program)
        .unwrap()
        .into_session()
        .unwrap();
    let start = generation(&session.render().unwrap()).unwrap();
    let moved = session.scroll(start, [10, 10], [0, 40]).unwrap().unwrap();
    let snapshot: Value = serde_json::from_str(&moved).unwrap();
    assert_eq!(snapshot["frame"]["allowsCursorPrediction"], false);
    session.advance(150).unwrap();
    let settled: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert_eq!(settled["frame"]["allowsCursorPrediction"], true);
}

#[test]
fn world_inspector_scopes_repeated_panel_controls() {
    use forma_model::View;
    use forma_runtime::world;
    let program = forma_runtime::Program::new(|| (), |_, (), _| {}).world("shop", |_| {
        let panel = || world::panel(View::from_node(Node::new("buy").size(48, 20).on_click(())));
        world::group([world::item("minecraft:diamond"), panel(), panel()])
    });
    let mut session = Workbench::program("World", program)
        .unwrap()
        .into_session()
        .unwrap();
    let snapshot: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    let controls = snapshot["frame"]["semantics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["target"]["primary"] == true)
        .collect::<Vec<_>>();
    assert_eq!(controls.len(), 2);
    let generation = snapshot["generation"].as_u64().unwrap() as u32;
    for (i, control) in controls.iter().enumerate() {
        assert_eq!(control["target"]["panel"], i);
        assert_eq!(control["target"]["index"], 0);
    }
    assert!(session.dispatch(generation, 0).is_err());
    assert!(session.dispatch_panel_for_test(generation, 2, 0).is_err());
    session.dispatch_panel_for_test(generation, 1, 0).unwrap();
    assert_ne!(controls[0]["key"], controls[1]["key"]);
}

#[test]
fn moving_program_panel_keeps_its_pixels_until_a_new_publication() {
    use forma_model::{Motion, View};
    use forma_runtime::world;
    let program = forma_runtime::Program::new(
        || false,
        |state, (), _| {
            state.set(true);
        },
    )
    .world("shop", |pressed| {
        world::panel(View::from_node(
            Node::new(if *pressed { "sold" } else { "buy" })
                .size(320, 180)
                .on_click(()),
        ))
        .motion_hit(world::MotionHit::Follow)
        .animation(world::translate_by([0., 0., 0.5]).motion(Motion::ease_out_ms(200)))
    });
    let mut session = Workbench::program("World", program)
        .unwrap()
        .into_session()
        .unwrap();
    let before: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    session.advance(100).unwrap();
    let moved: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert_ne!(
        before["world"]["objects"][0]["position"],
        moved["world"]["objects"][0]["position"]
    );
    assert_eq!(moved["damage"]["kind"], "none");
    let ray = json!({"client":0, "connection":moved["connection"], "mount":moved["mount"],
        "request":{"kind":"worldRay","generation":moved["generation"], "origin":[0,0,2],
            "direction":[0,0,-1]}})
    .to_string();
    let after: Value = serde_json::from_str(&session.request(&ray).unwrap().unwrap()).unwrap();
    assert!(target(&after, "panel-1/sold").is_some());
    assert!(session.request(&ray).is_err());
}

#[test]
fn spatial_probe_reports_the_published_hierarchy_without_activating_it() {
    use forma_runtime::world;
    let program = forma_runtime::Program::new(
        || false,
        |state, (), _| {
            state.set(true);
        },
    )
    .world("shop", |pressed| {
        world::group([world::item(if *pressed { "sold" } else { "lamp" })
            .position([0., 0., 0.5])
            .on_press(())])
    });
    let mut session = Workbench::program("World", program)
        .unwrap()
        .into_session()
        .unwrap();
    let before: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert!(before.get("worldInspection").is_none());
    let ray = json!({"client":0, "connection":before["connection"], "mount":before["mount"],
        "request":{"kind":"worldRay","generation":before["generation"], "origin":[0,0,2],
            "direction":[0,0,-1],"gesture":"inspect"}})
    .to_string();
    let after: Value = serde_json::from_str(&session.request(&ray).unwrap().unwrap()).unwrap();
    let report = after["worldInspection"].as_str().unwrap();
    for label in [
        "Nodes 2",
        "Hit #1",
        "Input candidate #1",
        "← #0",
        "Local bounds",
    ] {
        assert!(report.contains(label), "{report}");
    }
    assert_eq!(after["world"]["objects"][0]["name"], "lamp");
}

#[test]
fn world_ray_hits_current_object_and_respects_generation() {
    use forma_runtime::world;
    let program = forma_runtime::Program::new(
        || false,
        |state, (), _| {
            state.set(true);
        },
    )
    .world("shop", |pressed| {
        world::item(if *pressed { "after" } else { "before" }).on_press(())
    });
    let mut session = Workbench::program("World", program)
        .unwrap()
        .into_session()
        .unwrap();
    let before = session.render().unwrap();
    let key = generation(&before).unwrap();
    let snap: Value = serde_json::from_str(&before).unwrap();
    assert_eq!(snap["world"]["objects"][0]["name"], "before");
    assert!(session.world_ray(key, [0.; 3], [0.; 3]).is_err());
    session.world_ray(key, [0., 0., 2.], [0., 0., -1.]).unwrap();
    assert!(session.world_ray(key, [0., 0., 2.], [0., 0., -1.]).is_err());
    let after: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert_eq!(after["world"]["objects"][0]["name"], "after");
}

#[test]
fn model_catalog_survives_offline_bundle() {
    use forma_assets::models::{Mesh, StaticModel};
    let mut atlas = forma_assets::Atlas::default();
    let model = StaticModel {
        meshes: vec![Mesh::cuboid([0.; 3], [1.; 3], [[0., 0., 1., 1.]; 6])],
        textures: vec![],
    };
    atlas.preview_model("shop:custom", Arc::new(model)).unwrap();
    atlas.seal();
    let bytes = forma_preview::PreviewBundle::encode(&atlas).unwrap();
    let bundle = forma_preview::PreviewBundle::decode(&bytes).unwrap();
    assert_eq!(bundle.models()["shop:custom"].meshes[0].indices.len(), 36);
}

#[test]
fn spatial_panel_routes_secondary_and_rejects_stale_ray() {
    use forma_model::View;
    use forma_runtime::world;
    let program = forma_runtime::Program::new(
        || false,
        |state, (), _| {
            state.set(true);
        },
    )
    .world("shop", |pressed| {
        world::panel(View::from_node(
            Node::new(if *pressed { "sold" } else { "buy" })
                .size(320, 180)
                .on_secondary(()),
        ))
    });
    let mut session = Workbench::program("World", program)
        .unwrap()
        .into_session()
        .unwrap();
    let first: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    let ray = json!({"client":0, "connection":first["connection"], "mount":first["mount"],
        "request":{"kind":"worldRay","generation":first["generation"], "origin":[0,0,2],
            "direction":[0,0,-1],"gesture":{"secondary":{"shift":true}}}})
    .to_string();
    let next: Value = serde_json::from_str(&session.request(&ray).unwrap().unwrap()).unwrap();
    assert!(target(&next, "panel-1/sold").is_some());
    assert!(session.request(&ray).is_err());
}

#[test]
fn world_pickup_is_local_and_secondary_cancels_before_drop() {
    use forma_runtime::world;
    let program = forma_runtime::Program::new(
        || false,
        |state, (), _| {
            state.set(true);
        },
    )
    .world("table", |placed| {
        world::group([
            world::item("piece").position([0., 0., 2.]).pickable(),
            world::block(if *placed { "filled" } else { "empty" }).on_drop_with(|event| {
                assert!(event.source.is_some());
            }),
        ])
    });
    let mut session = Workbench::program("Table", program)
        .unwrap()
        .into_session()
        .unwrap();
    let mut frame: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    for (gesture, held, name) in [
        (json!("press"), true, "empty"),
        (json!({"secondary":{"shift":false}}), false, "empty"),
        (json!("press"), true, "empty"),
        (json!("press"), false, "filled"),
    ] {
        let ray = json!({"client":0,"connection":frame["connection"], "mount":frame["mount"],
            "request":{"kind":"worldRay","generation":frame["generation"],"origin":[0,0,5],
            "direction":[0,0,-1],"gesture":gesture}})
        .to_string();
        frame = serde_json::from_str(&session.request(&ray).unwrap().unwrap()).unwrap();
        assert_eq!(frame["world"]["objects"][0]["captured"], held);
        assert_eq!(frame["world"]["objects"][1]["name"], name);
    }
}

#[test]
fn world_panel_root_receives_only_unconsumed_primary_presses() {
    use forma_model::View;
    use forma_runtime::{Program, world};
    for control in [false, true] {
        let messages = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&messages);
        let p = Program::new(
            || (),
            move |_, message, _| record.lock().unwrap().push(message),
        )
        .world("board", move |_| {
            let view = if control {
                View::from_node(Node::new("button").size(320, 180).on_click(1))
            } else {
                View::from("board")
            };
            world::panel(view).on_press(2)
        });
        let mut s = Workbench::program("World", p)
            .unwrap()
            .into_session()
            .unwrap();
        let key = generation(&s.render().unwrap()).unwrap();
        s.world_ray(key, [0., 0., 2.], [0., 0., -1.]).unwrap();
        s.render().unwrap();
        assert_eq!(*messages.lock().unwrap(), [if control { 1 } else { 2 }]);
    }
}

#[test]
fn world_timer_uses_the_original_login_and_fires_once_without_a_page() {
    use forma_runtime::{
        Command, Effects, Program, UpdateContext, UpdateSource, WorldScope, world,
    };
    let received = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&received);
    let program: Program<(), bool> = Program::new(
        || (),
        move |_, scheduled, ctx| {
            record.lock().unwrap().push(ctx);
            if scheduled {
                Effects::none()
            } else {
                Command::After(std::time::Duration::from_millis(100), true).into()
            }
        },
    )
    .world("board", |_| world::item("clock").on_press(false));
    let mut s = Workbench::program("World", program)
        .unwrap()
        .into_session()
        .unwrap();
    let key = generation(&s.render().unwrap()).unwrap();
    s.world_ray(key, [0., 0., 2.], [0., 0., -1.]).unwrap();
    s.render().unwrap();
    s.advance(99).unwrap();
    s.render().unwrap();
    assert_eq!(received.lock().unwrap().len(), 1);
    s.advance(1).unwrap();
    s.render().unwrap();
    s.advance(200).unwrap();
    let messages = received.lock().unwrap();
    assert_eq!(messages.len(), 2);
    let UpdateContext::Mounted {
        viewer,
        mount,
        surface,
        ..
    } = &messages[0]
    else {
        panic!("missing initiating login")
    };
    assert_eq!(
        messages[1],
        UpdateContext::World {
            scope: WorldScope::Personal(*viewer),
            mount: *mount,
            surface: surface.clone(),
            source: UpdateSource::Timer
        }
    );
}

#[test]
fn comparison_keeps_two_outputs_one_model_and_one_clock() {
    use forma_runtime::world;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    let ticks = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&ticks);
    let program = forma_runtime::Program::new(
        || false,
        |state, (), _| {
            state.set(!*state.read());
        },
    )
    .world("shop", |pressed| {
        world::item(if *pressed { "after" } else { "before" }).on_press(())
    })
    .screen("menu", |_| forma_model::View::from("menu"));
    let mut session = Workbench::program("Compare", program)
        .unwrap()
        .players(2)
        .on_tick(Duration::from_millis(50), move |_| {
            counter.fetch_add(1, Ordering::Relaxed);
        })
        .into_session()
        .unwrap();
    let first: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    let request = |snapshot: &Value, event: Value| {
        json!({
        "client":0, "connection":snapshot["connection"], "mount":snapshot["mount"], "request":event
    }).to_string()
    };
    let before: Value = serde_json::from_str(
        &session
            .request(&request(&first, json!({"kind":"compare","slot":1})))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(before["comparison"], 1);
    assert_eq!(before["peer"]["player"], 1);
    assert_ne!(before["connection"], before["peer"]["connection"]);
    assert_eq!(before["peer"]["world"]["objects"][0]["name"], "before");
    assert!(session.compare(Some(0)).is_err());
    let old = request(
        &before,
        json!({"kind":"worldRay", "generation":before["generation"], "origin":[0,0,2], "direction":[0,0,-1]}),
    );
    let after: Value = serde_json::from_str(&session.request(&old).unwrap().unwrap()).unwrap();
    assert_eq!(after["world"]["objects"][0]["name"], "after");
    assert_eq!(after["peer"]["world"]["objects"][0]["name"], "after");
    session.advance(50).unwrap();
    session.render().unwrap();
    assert_eq!(ticks.load(Ordering::Relaxed), 1);
    session.open(1).unwrap();
    let menu: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert_eq!(menu["entry"], 1);
    assert_eq!(menu["peer"]["entry"], 0);
    session.switch_player(1).unwrap();
    let swapped: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert_eq!(swapped["player"], 1);
    assert_eq!(swapped["peer"]["entry"], 1);
    assert_eq!(swapped["world"]["objects"][0]["name"], "after");
    assert!(session.request(&old).is_err());
    session.compare(None).unwrap();
    let single: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert!(single.get("peer").is_none());
    session.switch_player(0).unwrap();
    let restored: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert_eq!(restored["entry"], 1);
}
