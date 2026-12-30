//! Direct and model-driven spatial publications.
#![cfg(all(feature = "build", not(target_arch = "wasm32")))]
#[cfg(test)]
mod tests {
    use forma_model::{Motion, View};
    use forma_preview::Workbench;
    use forma_runtime::{
        Program,
        world::{self, Shape},
    };
    use serde_json::{Value, json};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    };
    #[test]
    fn region_with_panel_geometry() {
        let count = Arc::new(AtomicUsize::new(0));
        let hits = Arc::clone(&count);
        let p = Program::new(
            || (),
            move |_, (), _| {
                hits.fetch_add(1, SeqCst);
            },
        )
        .world("shop", |_| {
            world::region(Shape::Panel([1., 1.], [320, 180])).on_press(())
        });
        let mut s = Workbench::program("shop", p)
            .unwrap()
            .into_session()
            .unwrap();
        let before: Value = serde_json::from_str(&s.render().unwrap()).unwrap();
        assert!(before["frame"].is_null());
        assert!(s.pixels_hd().unwrap().is_empty());
        let key = before["generation"].as_u64().unwrap() as u32;
        s.world_ray(key, [0., 0., 2.], [0., 0., -1.]).unwrap();
        s.render().unwrap();
        assert_eq!(
            count.load(SeqCst),
            1,
            "panel-shaped region drops primary action"
        );
    }
    #[test]
    fn same_pixels_new_binding_retires_old_input() {
        let hits = Arc::new(AtomicUsize::new(0));
        let h = Arc::clone(&hits);
        let app = Program::new(
            || 1usize,
            move |kind, action, _| {
                h.store(action, SeqCst);
                kind.set(*kind.read() + 1);
            },
        )
        .world("w", |kind| world::item("item").on_press(*kind));
        let mut s = Workbench::program("rebind", app)
            .unwrap()
            .into_session()
            .unwrap();
        let first: Value = serde_json::from_str(&s.render().unwrap()).unwrap();
        let click = |source: &Value| {
            json!({"client":0,"connection":source["connection"],"mount":source["mount"],"request":{"kind":"worldRay","generation":source["generation"],"origin":[0,0,2],"direction":[0,0,-1]}}).to_string()
        };
        let next: Value =
            serde_json::from_str(&s.request(&click(&first)).unwrap().unwrap()).unwrap();
        assert_eq!(hits.load(SeqCst), 1);
        assert!(s.request(&click(&first)).is_err());
        assert_eq!(hits.load(SeqCst), 1);
        s.request(&click(&next)).unwrap();
        assert_eq!(hits.load(SeqCst), 2);
    }
    #[test]
    fn direct_motion_damage() {
        let mut s = Workbench::new("D")
            .world(
                "a",
                "a",
                |_| {
                    world::panel(View::from("test")).animation(
                        world::translate_by([0., 0., 0.5]).motion(Motion::ease_out_ms(200)),
                    )
                },
                |_, (): ()| Ok(()),
            )
            .into_session()
            .unwrap();
        let before: Value = serde_json::from_str(&s.render().unwrap()).unwrap();
        s.advance(100).unwrap();
        let moved: Value = serde_json::from_str(&s.render().unwrap()).unwrap();
        assert_ne!(
            before["world"]["objects"][0]["position"],
            moved["world"]["objects"][0]["position"]
        );
        assert_eq!(moved["damage"]["kind"], "none");
    }

    #[test]
    fn direct_different_accessibility() {
        let mut s = Workbench::new("direct")
            .world(
                "w",
                "world",
                |env| {
                    world::item("item").position([if env.reduced_motion { 1. } else { 0. }, 0., 0.])
                },
                |_, (): ()| Ok(()),
            )
            .players(2)
            .into_session()
            .unwrap();
        s.render().unwrap();
        s.compare(Some(1)).unwrap();
        s.render().unwrap();
        s.reduce_motion(true);
        let next: Value = serde_json::from_str(&s.render().unwrap()).unwrap();
        assert!(next["peerError"].is_null(), "{}", next["peerError"]);
        assert_ne!(
            next["world"]["objects"][0]["position"],
            next["peer"]["world"]["objects"][0]["position"]
        );
    }
    #[test]
    fn direct_idle() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&runs);
        let mut s = Workbench::new("idle")
            .world(
                "w",
                "world",
                move |_| {
                    let c = Arc::clone(&counter);
                    world::panel(View::compose(move |ctx| {
                        c.fetch_add(1, SeqCst);
                        Ok(ctx.node().size(40, 40))
                    }))
                },
                |_, (): ()| Ok(()),
            )
            .into_session()
            .unwrap();
        s.render().unwrap();
        let before = runs.load(SeqCst);
        let second: Value = serde_json::from_str(&s.render().unwrap()).unwrap();
        assert_eq!(
            runs.load(SeqCst),
            before,
            "unchanged frame recomposed, damage {}",
            second["damage"]
        );
    }

    #[test]
    fn direct_different_clip() {
        clip_endpoints(true);
    }

    #[test]
    fn direct_equivalent_clip_control() {
        clip_endpoints(false);
    }

    fn clip_endpoints(vary: bool) {
        let mut s = Workbench::new("direct")
            .world(
                "w",
                "world",
                move |env| {
                    let distance = if vary && env.reduced_motion { 2. } else { 1. };
                    world::item("item").animation(
                        world::translate_by([distance, 0., 0.]).motion(Motion::ease_out_ms(200)),
                    )
                },
                |_, (): ()| Ok(()),
            )
            .players(2)
            .into_session()
            .unwrap();
        s.render().unwrap();
        s.compare(Some(1)).unwrap();
        s.render().unwrap();
        s.reduce_motion(true);
        let first: Value = serde_json::from_str(&s.render().unwrap()).unwrap();
        s.advance(250).unwrap();
        let next: Value = serde_json::from_str(&s.render().unwrap()).unwrap();
        let xpos = |output: &Value| {
            output["world"]["objects"][0]["position"][0]
                .as_f64()
                .unwrap()
        };
        assert!(
            first["hostReducedMotion"] != first["peer"]["hostReducedMotion"],
            "host values {} {} keys {:?}",
            first["hostReducedMotion"],
            first["peer"]["hostReducedMotion"],
            first.as_object().unwrap().keys().collect::<Vec<_>>()
        );
        assert_eq!(
            (xpos(&next), xpos(&next["peer"])),
            (if vary { 2. } else { 1. }, 1.),
            "observer-specific animations must keep their own endpoints"
        );
    }

    #[test]
    fn independent_panel_layout_and_ray_on_last_page() {
        let presses = Arc::new(AtomicUsize::new(0));
        let record = Arc::clone(&presses);
        let mut session = Workbench::new("Pages")
            .world(
                "pages",
                "Pages",
                |_| {
                    world::group((0..23).map(|i| {
                        world::panel(View::from("page"))
                            .key(format!("p{i}"))
                            .position([f64::from(i), 0., 0.])
                            .on_press(i)
                    }))
                },
                move |_, i| {
                    record.store(i as usize, SeqCst);
                    Ok(())
                },
            )
            .into_session()
            .unwrap();
        let state: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
        let page = &state["world"]["objects"][22]["panel"];
        let x = page[0].as_u64().unwrap() as u16;
        let y = page[1].as_u64().unwrap() as u16;
        let expected = session.pixels(x, y, 320, 180).unwrap();
        let mut pixels = vec![0; expected.len()];
        let area = forma_model::Rect::new(0, 0, 320, 180);
        session
            .panel_pixels_into(false, 22, area, &mut pixels, Default::default())
            .unwrap();
        assert!(pixels == expected);
        assert!(
            session
                .panel_pixels_into(false, 23, area, &mut pixels, Default::default())
                .is_err()
        );
        assert!(
            session
                .panel_pixels_into(
                    false,
                    22,
                    forma_model::Rect::new(1, 0, 320, 180),
                    &mut pixels,
                    Default::default()
                )
                .is_err()
        );
        session
            .world_ray(
                state["generation"].as_u64().unwrap() as u32,
                [22., 0., 2.],
                [0., 0., -1.],
            )
            .unwrap();
        assert_eq!(presses.load(SeqCst), 22);
    }

    #[test]
    fn two_observers_share_one_animation_event_and_its_timer() {
        use forma_runtime::{Command, Effects, UpdateContext, UpdateSource, WorldScope};
        let count = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        let app: Program<(), bool> = Program::new(
            || (),
            move |_, timer, ctx| {
                let UpdateContext::World {
                    scope: WorldScope::Shared,
                    source,
                    ..
                } = ctx
                else {
                    panic!("unexpected actor")
                };
                assert_eq!(
                    source,
                    if timer {
                        UpdateSource::AnimationTimer
                    } else {
                        UpdateSource::Animation
                    }
                );
                seen.fetch_add(1, SeqCst);
                if timer {
                    Effects::none()
                } else {
                    Effects::from(Command::After(std::time::Duration::from_millis(25), true))
                }
            },
        )
        .world("w", |_| {
            world::item("item")
                .identity("box")
                .animation(world::scale_by(2.).motion(Motion::ease_out_ms(80)))
        })
        .on_world_animation(|_, event| (event.identity == "box").then_some(false));
        let mut session = Workbench::program("Shared", app)
            .unwrap()
            .players(2)
            .into_session()
            .unwrap();
        session.render().unwrap();
        session.compare(Some(1)).unwrap();
        session.render().unwrap();
        for _ in 0..3 {
            session.advance(100).unwrap();
            session.render().unwrap();
        }
        assert_eq!(count.load(SeqCst), 2);
    }

    #[test]
    fn direct_observers_can_have_different_hierarchies() {
        let mut session = Workbench::new("Hierarchy")
            .world(
                "w",
                "W",
                |env| {
                    if env.reduced_motion {
                        world::group([world::item("a"), world::item("b")])
                    } else {
                        world::item("a")
                    }
                },
                |_, ()| Ok(()),
            )
            .players(2)
            .into_session()
            .unwrap();
        session.render().unwrap();
        session.compare(Some(1)).unwrap();
        session.reduce_motion(true);
        let snapshot: Value = serde_json::from_str(&session.render().unwrap()).unwrap();
        assert_eq!(snapshot["world"]["objects"].as_array().unwrap().len(), 2);
        assert_eq!(
            snapshot["peer"]["world"]["objects"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}
