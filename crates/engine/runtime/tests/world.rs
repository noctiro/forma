//! End-to-end checks of the public spatial mount and per-panel geometry.
use forma_model::{Motion, Theme, View};
use forma_runtime::{ConnectionId, PlayerId, Program, Viewer, world};
use std::time::Duration;

#[test]
fn animated_parent_keeps_panel_content_and_finishes_once() {
    let viewer = Viewer {
        player: PlayerId(1),
        connection: ConnectionId(2),
    };
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(viewer);
    let ms = Duration::from_millis;
    let build = || {
        Ok(
            world::group([world::panel(View::from("board")).position([0., 1., 0.])])
                .animation(world::translate_by([2., 0., 0.]).motion(Motion::ease_out_ms(100))),
        )
    };
    mount
        .update(1, &[viewer], &Theme::dark(), ms(10), build)
        .unwrap();
    let panel = |mount: &world::WorldMount<()>| {
        let (_, instance) = mount.presentation(viewer).unwrap();
        let (id, pose, node) = instance.nodes().nth(1).unwrap();
        (id, pose.position(), std::ptr::from_ref(node))
    };
    let (id, _, original) = panel(&mount);
    let updates = mount.sample(ms(110)).unwrap();
    assert_eq!(updates[0].1.len(), 2);
    assert_eq!(panel(&mount), (id, [2., 1., 0.], original));
    assert!(mount.sample(ms(200)).unwrap().is_empty());
    mount
        .update(2, &[viewer], &Theme::dark(), ms(300), build)
        .unwrap();
    assert_eq!(panel(&mount).1, [2., 1., 0.]);
}

#[test]
fn panel_geometry_can_change_without_losing_the_logical_node() {
    let v = login(1);
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(v);
    let mut first = None;
    for revision in 1..=2 {
        let width = revision as f64;
        mount
            .update(revision, &[v], &Theme::dark(), Duration::ZERO, || {
                Ok(
                    world::panel_with(View::from("title"), world::PanelOptions::new().width(width))
                        .key("board")
                        .scale(2.)
                        .child(world::item("extra")),
                )
            })
            .unwrap();
        let (_, instance) = mount.presentation(v).unwrap();
        let (id, pose, node) = instance.nodes().next().unwrap();
        assert_eq!(*first.get_or_insert(id), id);
        assert_eq!(node.panel_size(), Some((width, [320, 180])));
        assert_eq!(pose.scale(), 2.);
        assert_eq!(instance.nodes().count(), 2);
    }
    assert!(
        mount
            .update(3, &[v], &Theme::dark(), Duration::ZERO, || Ok(
                world::panel_with(
                    View::from("bad"),
                    world::PanelOptions::new().width(f64::NAN)
                )
            ))
            .is_err()
    );
}

fn login(id: u64) -> Viewer {
    Viewer {
        player: PlayerId(id.into()),
        connection: ConnectionId(id),
    }
}

#[test]
fn authorization_and_input_are_mount_local() {
    let a = login(1);
    let mut first = world::WorldMount::default();
    let mut second = world::WorldMount::default();
    let theme = Theme::dark();
    let now = Duration::ZERO;
    let build = || Ok(world::item("a").on_press(1));
    let ray = world::Ray::new([0., 0., 2.], [0., 0., -1.]).unwrap();
    for mount in [&mut first, &mut second] {
        mount.grant(a);
        mount.update(1, &[a], &theme, now, build).unwrap();
    }
    let input = first.presentation(a).unwrap().0;
    assert_eq!(second.activate(a, input, ray), None);
    first.revoke(a);
    assert!(first.update(1, &[a], &theme, now, build).is_err());
    assert!(first.presentation(a).is_none());
    first.grant(a);
    first.update(1, &[a], &theme, now, build).unwrap();
    assert_eq!(first.activate(a, input, ray), None);
    let current = first.presentation(a).unwrap().0;
    assert!(
        first
            .update(2, &[a], &theme, now, || Err(
                forma_model::EngineError::InvalidState("new team failed")
            ))
            .is_err()
    );
    assert!(first.presentation(a).is_none());
    assert_eq!(first.activate(a, current, ray), None);
}

#[test]
fn capture_survives_join_and_rebind_but_not_scope_change() {
    let (a, b) = (login(1), login(2));
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(a);
    mount.grant(b);
    let theme = Theme::dark();
    let now = Duration::ZERO;
    let build = |group| {
        world::group([
            world::item("base").identity("same").position([3., 0., 0.]),
            world::variant(
                move |_| group,
                |_| world::item("a").identity("same").pickable(),
            ),
            world::for_viewer(|_| world::item("b").identity("same").position([4., 0., 0.])),
        ])
    };
    mount.update(1, &[a], &theme, now, || Ok(build(1))).unwrap();
    let input = mount.presentation(a).unwrap().0;
    let ray = world::Ray::new([0., 0., 2.], [0., 0., -1.]).unwrap();
    let Some(world::Activation::Pickup(id)) = mount.activate(a, input, ray) else {
        panic!("expected pickup")
    };
    for rev in [1, 2] {
        mount
            .update(rev, &[a, b], &theme, now, || Ok(build(1)))
            .unwrap();
        assert_eq!(mount.presentation(a).unwrap().1.captured(), Some(id));
        assert_eq!(mount.presentation(b).unwrap().1.captured(), None);
    }
    mount
        .update(3, &[a, b], &theme, now, || Ok(build(2)))
        .unwrap();
    assert_eq!(mount.presentation(a).unwrap().1.captured(), None);
}

#[test]
fn hidden_mount_resumes_at_current_time() {
    let a = login(1);
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(a);
    let ms = Duration::from_millis;
    let theme = Theme::dark();
    let build = || {
        Ok(world::item("a")
            .animation(world::translate_by([2., 0., 0.]).motion(Motion::ease_out_ms(100))))
    };
    mount.update(1, &[a], &theme, ms(0), build).unwrap();
    mount.update(1, &[], &theme, ms(50), build).unwrap();
    assert!(mount.sample(ms(75)).unwrap().is_empty());
    mount.update(1, &[a], &theme, ms(200), build).unwrap();
    assert_eq!(
        mount
            .presentation(a)
            .unwrap()
            .1
            .nodes()
            .next()
            .unwrap()
            .1
            .position(),
        [2., 0., 0.]
    );
}

#[test]
fn eight_observers_share_one_timeline_and_three_appearance_batches() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    struct Message(u128);
    let program = Program::new(
        || (),
        |_, m: Message, _| {
            let _ = m.0;
        },
    )
    .theme_for_viewer(|_, v| {
        forma_model::ThemePreferences::preset(format!("theme{}", v.player.0 % 3))
    })
    .world("shop", move |_| {
        count.fetch_add(1, Ordering::Relaxed);
        world::group([
            world::panel(View::from("title")).position([0., 2., 0.]),
            world::item("diamond")
                .motion_hit(world::MotionHit::Follow)
                .on_press_with(|e| Message(e.viewer.player.0)),
        ])
        .animation(world::translate_by([1., 0., 0.]).motion(Motion::ease_out_ms(100)))
    });
    let store = program.store();
    let mut mount = world::WorldMount::default();
    let session = forma_runtime::Session::default();
    let mut observers: Vec<_> = (1..=8)
        .map(|i| {
            let viewer = login(i);
            mount.grant(viewer);
            world::Observer {
                viewer,
                locale: None,
                accessibility: Default::default(),
                session: &session,
            }
        })
        .collect();
    let ms = Duration::from_millis;
    assert!(
        mount
            .present(&program, "shop", &store, &observers, ms(0))
            .unwrap()
    );
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    assert_eq!(mount.spatial_count(), 1);
    assert!(
        !mount
            .present(&program, "shop", &store, &observers, ms(1))
            .unwrap()
    );
    let key = mount.presentation(login(2)).unwrap().0;
    let ray = world::Ray::new([0., 0., 2.], [0., 0., -1.]).unwrap();
    assert!(matches!(
        mount.activate(login(2), key, ray),
        Some(world::Activation::Press(Message(2)))
    ));
    assert_eq!(mount.sample(ms(50)).unwrap().len(), 8);
    assert_eq!(mount.spatial_count(), 1);
    observers[0].accessibility.reduced_motion = true;
    assert!(
        mount
            .present(&program, "shop", &store, &observers, ms(50))
            .unwrap()
    );
    assert_eq!(calls.load(Ordering::Relaxed), 4);
    assert_eq!(mount.presentation(login(2)).unwrap().0, key);
}

#[test]
fn global_identity_does_not_bypass_sibling_key_validation() {
    let viewer = Viewer {
        player: PlayerId(3),
        connection: ConnectionId(4),
    };
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(viewer);
    assert!(
        mount
            .update(1, &[viewer], &Theme::dark(), Duration::ZERO, || {
                Ok(world::group([
                    world::item("a").identity("first").key("same"),
                    world::item("b").identity("second").key("same"),
                ]))
            })
            .is_err()
    );
}

#[test]
fn late_join_uses_existing_animation_clock_even_on_revision_change() {
    let mut mount = world::WorldMount::<()>::default();
    let a = login(1);
    let b = login(2);
    let c = login(3);
    let ms = Duration::from_millis;
    let build = || {
        Ok(world::item("piece")
            .animation(world::translate_by([2., 0., 0.]).motion(Motion::ease_out_ms(100))))
    };
    for v in [a, b, c] {
        mount.grant(v);
    }
    mount.update(1, &[a], &Theme::dark(), ms(0), build).unwrap();
    mount
        .update(1, &[b, a], &Theme::dark(), ms(20), build)
        .unwrap();
    assert_eq!(mount.spatial_count(), 1);
    assert!(visual_x(&mount, b)[0] > 0.);
    assert_eq!(visual_x(&mount, b), visual_x(&mount, a));
    mount
        .update(2, &[c, b, a], &Theme::dark(), ms(50), build)
        .unwrap();
    assert_eq!(mount.spatial_count(), 1);
    mount.sample(ms(100)).unwrap();
    for v in [a, b, c] {
        let (_, instance) = mount.presentation(v).unwrap();
        assert_eq!(instance.nodes().next().unwrap().1.position(), [2., 0., 0.]);
    }
}

#[test]
fn mixed_scene_keeps_models_and_panels_in_the_same_world_space() {
    let v = login(9);
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(v);
    mount
        .update(1, &[v], &Theme::dark(), Duration::ZERO, || {
            Ok(world::group([
                world::panel(View::from("board")).position([0., 1., 0.]),
                world::item("minecraft:apple")
                    .position([1., 1., 0.])
                    .on_press(()),
                world::block("minecraft:stone").position([-1., 1., 0.]),
                world::panel(View::from("second")).rotation([0., 0., 45.]),
            ])
            .position([3., 0., 1.])
            .rotation([90., 0., 0.])
            .scale(2.))
        })
        .unwrap();
    let nodes: Vec<_> = mount.presentation(v).unwrap().1.nodes().collect();
    assert_eq!(nodes.len(), 5);
    assert_eq!(nodes[1].1.position(), [3., 2., 1.]);
    assert!((nodes[2].1.position()[2] - 3.).abs() < 1e-6);
    assert!((nodes[3].1.position()[2] + 1.).abs() < 1e-6);
    assert_eq!(nodes[3].1.scale(), 2.);
    assert!(nodes[2].2.accepts_press());
    assert!(nodes[4].2.panel_size().is_some());
}

#[test]
fn billboard_is_inspectable_from_every_side_but_never_actionable() {
    let v = login(5);
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(v);
    mount
        .update(1, &[v], &Theme::dark(), Duration::ZERO, || {
            Ok(world::panel_with(
                View::from("shop"),
                world::PanelOptions::new().facing(world::Facing::Camera),
            ))
        })
        .unwrap();
    let (input, instance) = mount.presentation(v).unwrap();
    for eye in [[2., 0., 0.], [0., 0., -2.], [0., 2., 0.]] {
        let ray = world::Ray::new(eye, eye.map(|v| -v)).unwrap();
        assert!(instance.pick(v, input, ray).is_none());
        let (_, hit, _) = instance.inspect(v, input, ray).unwrap();
        let [x, y] = hit.pixel.unwrap();
        assert!((x - 160.).abs() < 1e-6 && (y - 90.).abs() < 1e-6);
    }
}

#[test]
fn shared_clock_survives_an_empty_audience_and_a_different_login() {
    let ms = Duration::from_millis;
    for initial in [true, false] {
        let mut mount = world::WorldMount::<()>::default();
        let (a, b) = (login(1), login(2));
        mount.grant(a);
        let build = || {
            Ok(world::item("a")
                .animation(world::translate_by([2., 0., 0.]).motion(Motion::ease_out_ms(100))))
        };
        let viewers = [a];
        mount
            .update(
                1,
                if initial { &viewers } else { &[] },
                &Theme::dark(),
                ms(0),
                build,
            )
            .unwrap();
        mount.revoke(a);
        mount.update(1, &[], &Theme::dark(), ms(50), build).unwrap();
        mount.grant(b);
        mount
            .update(1, &[b], &Theme::dark(), ms(200), build)
            .unwrap();
        let instance = mount.presentation(b).unwrap().1;
        assert_eq!(instance.nodes().next().unwrap().1.position(), [2., 0., 0.]);
        assert!(!instance.is_active());
    }
}

#[test]
fn rejected_drop_does_not_consume_capture_or_accept_old_tickets() {
    let viewer = login(1);
    let mut mount = world::WorldMount::<u32>::default();
    mount.grant(viewer);
    let build = || {
        Ok(world::group([
            world::item("a").position([0., 0., 2.]).pickable(),
            world::block("b").on_drop(1),
        ]))
    };
    let theme = Theme::dark();
    mount
        .update(1, &[viewer], &theme, Duration::ZERO, build)
        .unwrap();
    let ticket = mount.presentation(viewer).unwrap().0;
    let ray = world::Ray::new([0., 0., 5.], [0., 0., -1.]).unwrap();
    let Some(world::Activation::Pickup(id)) = mount.activate(viewer, ticket, ray) else {
        panic!("expected pickup")
    };
    assert_eq!(
        mount.try_activate(viewer, ticket, ray, |_| Err("rejected")),
        Err("rejected")
    );
    assert_eq!(mount.presentation(viewer).unwrap().1.captured(), Some(id));
    mount.revoke(viewer);
    mount.grant(viewer);
    mount
        .update(1, &[viewer], &theme, Duration::ZERO, build)
        .unwrap();
    assert_eq!(mount.presentation(viewer).unwrap().1.captured(), None);
    assert_eq!(mount.activate(viewer, ticket, ray), None);
}

#[test]
fn identical_panel_viewports_are_scoped_before_composition_and_survive_reorder() {
    use forma_model::{ScrollAxis, ScrollPosition};
    use forma_runtime::{Session, Store};
    use std::sync::{Arc, Mutex};
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    let app = Program::new(
        || false,
        |reverse, (), _| {
            reverse.set(true);
        },
    )
    .world("lists", move |reverse| {
        let names = if *reverse {
            ["right", "left"]
        } else {
            ["left", "right"]
        };
        world::group(names.map(|name| {
            let record = Arc::clone(&record);
            let list = View::compose(move |ctx| {
                record.lock().unwrap().push((
                    name,
                    ctx.id.clone(),
                    ctx.scroll_position().map(|p| p.offset[1]),
                ));
                Ok(ctx.node().size(120, 80).scrollable(ScrollAxis::Vertical))
            })
            .key("rows");
            world::panel(list).key(name)
        }))
    });
    let mut store = app.store();
    let viewer = login(1);
    let mut mount = world::WorldMount::default();
    mount.grant(viewer);
    let mut present = |store: &Store<bool>, session: &Session| {
        mount
            .present(
                &app,
                "lists",
                store,
                &[world::Observer {
                    viewer,
                    locale: None,
                    session,
                    accessibility: Default::default(),
                }],
                Duration::ZERO,
            )
            .unwrap();
    };
    let mut session = Session::default();
    present(&store, &session);
    let original = std::mem::take(&mut *seen.lock().unwrap());
    let left = original[0].1.clone();
    let right = original[1].1.clone();
    assert_ne!(left, right);
    session.set_position(left.clone(), ScrollPosition::new([0, 20]));
    session.set_position(right.clone(), ScrollPosition::new([0, 60]));
    let _ = store.update(&app, ()).unwrap();
    present(&store, &session);
    assert_eq!(
        *seen.lock().unwrap(),
        [("right", right, Some(60)), ("left", left, Some(20))]
    );
}

#[test]
fn group_clock_survives_visibility_gaps_without_inheriting_personal_motion() {
    let (a, b, c) = (login(1), login(2), login(3));
    let mut mount = world::WorldMount::<()>::default();
    let theme = Theme::dark();
    let ms = Duration::from_millis;
    let scene = || {
        let moving = || {
            world::item("a")
                .animation(world::translate_by([2., 0., 0.]).motion(Motion::ease_out_ms(100)))
        };
        Ok(world::group([
            world::variant(|_| 1, move |_| moving()),
            world::for_viewer(move |_| moving()),
        ]))
    };
    mount.grant(a);
    mount.update(1, &[a], &theme, ms(0), scene).unwrap();
    mount.update(1, &[], &theme, ms(50), scene).unwrap();
    mount.grant(b);
    mount.update(1, &[b], &theme, ms(150), scene).unwrap();
    let positions = |mount: &world::WorldMount<()>, viewer| {
        mount
            .presentation(viewer)
            .unwrap()
            .1
            .nodes()
            .filter(|(_, _, node)| node.visual.is_some())
            .map(|(_, pose, _)| pose.position()[0])
            .collect::<Vec<_>>()
    };
    assert_eq!(positions(&mount, b), [2., 0.]);
    mount.revoke(a);
    mount.revoke(b);
    mount.grant(c);
    mount.update(1, &[c], &theme, ms(300), scene).unwrap();
    assert_eq!(positions(&mount, c), [0., 0.]);
}

fn moving_item<'a>() -> world::WorldView<'a, ()> {
    world::item("a").animation(world::translate_by([2., 0., 0.]).motion(Motion::ease_out_ms(100)))
}
fn visual_x(mount: &world::WorldMount<()>, viewer: Viewer) -> Vec<f64> {
    let Some((_, spatial)) = mount.presentation(viewer) else {
        return Vec::new();
    };
    spatial
        .nodes()
        .filter(|(_, _, n)| n.visual.is_some())
        .map(|(_, p, _)| p.position()[0])
        .collect()
}
#[test]
fn independent_groups_keep_both_clocks_for_late_joiners() {
    let (a, b, c) = (login(1), login(2), login(3));
    let scene = || {
        Ok(world::group([
            world::variant(|v| v != b, |_| moving_item()),
            world::variant(|v| v != a, |_| moving_item()),
        ]))
    };
    for order in [[a, b], [b, a]] {
        let mut m = world::WorldMount::default();
        for v in order {
            m.grant(v);
        }
        m.update(1, &order, &Theme::dark(), Duration::ZERO, scene)
            .unwrap();
        m.grant(c);
        m.update(
            1,
            &[a, b, c],
            &Theme::dark(),
            Duration::from_millis(200),
            scene,
        )
        .unwrap();
        assert_eq!(visual_x(&m, c), [2., 2.]);
    }
}
#[test]
fn hidden_group_survives_unrelated_model_writes() {
    let (a, c) = (login(1), login(3));
    let scene = || Ok(world::variant(|_| 1, |_| moving_item()));
    for initial in [&[a][..], &[]] {
        let mut m = world::WorldMount::default();
        m.grant(a);
        m.update(1, initial, &Theme::dark(), Duration::ZERO, scene)
            .unwrap();
        m.update(2, &[], &Theme::dark(), Duration::from_millis(50), scene)
            .unwrap();
        m.grant(c);
        m.update(2, &[c], &Theme::dark(), Duration::from_millis(200), scene)
            .unwrap();
        assert_eq!(visual_x(&m, c), [2.]);
    }
}
#[test]
fn reduced_motion_only_finishes_the_observers_visual_sample() {
    let app = Program::new(|| (), |_, _: (), _| {}).world("board", |_| moving_item());
    let store = app.store();
    let mut m = world::WorldMount::default();
    let session = forma_runtime::Session::default();
    let mut observers = [1, 2].map(|i| {
        let viewer = login(i);
        m.grant(viewer);
        world::Observer {
            viewer,
            locale: None,
            accessibility: forma_model::Accessibility {
                reduced_motion: i == 2,
                ..Default::default()
            },
            session: &session,
        }
    });
    m.present(&app, "board", &store, &observers, Duration::ZERO)
        .unwrap();
    let now = Duration::from_millis(50);
    m.sample(now).unwrap();
    assert_eq!(visual_x(&m, login(2)), [2.]);
    assert!(!m.presentation(login(2)).unwrap().1.is_active());
    assert!(m.presentation(login(1)).unwrap().1.is_active());
    observers[1].accessibility.reduced_motion = false;
    m.present(&app, "board", &store, &observers, now).unwrap();
    assert_eq!(visual_x(&m, login(2)), visual_x(&m, login(1)));
}

#[test]
fn a_visible_theme_refresh_keeps_hidden_animation_dependencies() {
    #[derive(Default, forma_runtime::Observable)]
    struct Game {
        ready: bool,
    }
    let (visible, hidden) = (login(1), login(2));
    let program = Program::new(Game::default, |tx, (), _| {
        tx.set_ready(true);
    })
    .world("game", move |game| {
        world::for_viewer(move |viewer| {
            let item = world::item("stone").identity("token");
            if viewer == hidden && *game.ready() {
                item.animation(world::scale_by(2.).motion(Motion::ease_out_ms(100)))
            } else {
                item
            }
        })
    });
    let mut store = program.store();
    let mut mount = world::WorldMount::default();
    mount.grant(visible);
    mount.grant(hidden);
    let session = forma_runtime::Session::default();
    let mut audience = [world::Observer {
        viewer: visible,
        session: &session,
        locale: None,
        accessibility: Default::default(),
    }];
    let ms = Duration::from_millis;
    mount
        .present(&program, "game", &store, &audience, ms(0))
        .unwrap();
    audience[0].accessibility.reduced_motion = true;
    mount
        .present(&program, "game", &store, &audience, ms(10))
        .unwrap();
    let _ = store.update(&program, ()).unwrap();
    mount
        .present(&program, "game", &store, &audience, ms(20))
        .unwrap();
    assert!(mount.presentation(hidden).is_none());
    assert_eq!(mount.next_animation_deadline(), Some(ms(120)));
    let events = mount.take_animation_events(ms(120));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].scope, forma_runtime::WorldScope::Personal(hidden));
}

#[test]
fn hidden_grants_do_not_compose_panels() {
    let (a, b) = (login(1), login(2));
    let seen = std::cell::RefCell::new(Vec::new());
    let scene = || {
        Ok(world::for_viewer(|v| {
            let seen = &seen;
            world::panel(View::<()>::compose(move |ctx| {
                seen.borrow_mut().push(v);
                Ok(ctx.node())
            }))
        }))
    };
    let mut mount = world::WorldMount::default();
    mount.grant(a);
    mount.grant(b);
    mount
        .update(1, &[], &Theme::dark(), Duration::ZERO, scene)
        .unwrap();
    assert!(seen.borrow().is_empty());
    mount
        .update(1, &[b], &Theme::dark(), Duration::ZERO, scene)
        .unwrap();
    assert_eq!(*seen.borrow(), [b]);
}

#[test]
fn direct_batch_failure_retires_tickets_but_keeps_panel_and_playback_history() {
    let mut mount = world::WorldMount::<()>::default();
    let (a, b) = (login(1), login(2));
    let theme = Theme::dark();
    let session = forma_runtime::Session::default();
    let observer = |viewer| world::Observer {
        viewer,
        locale: None,
        accessibility: Default::default(),
        session: &session,
    };
    let audience = [(observer(a), &theme), (observer(b), &theme)];
    mount.grant(a);
    mount.grant(b);
    let build = |_| {
        Ok(world::panel(View::from("hello"))
            .key("title")
            .animation(world::translate_by([2., 0., 0.]).motion(Motion::ease_out_ms(100))))
    };
    let ms = Duration::from_millis;
    mount.present_views(1, &audience, ms(0), build).unwrap();
    let inspect = |m: &world::WorldMount<()>, v| {
        let (ticket, instance) = m.presentation(v).unwrap();
        let (id, pose, node) = instance.nodes().next().unwrap();
        (
            ticket,
            id,
            node.panel_namespace().unwrap().clone(),
            pose.position(),
        )
    };
    let first = inspect(&mount, a);
    let second = inspect(&mount, b);
    assert_eq!(first.2, second.2);
    assert_ne!(first.0, second.0);
    let mut samples = 0;
    mount
        .sample_groups(ms(25), |viewers, dirty| {
            samples += 1;
            assert_eq!(viewers, [a, b]);
            assert_eq!(dirty, [first.1]);
        })
        .unwrap();
    assert_eq!(samples, 1);
    let failed = mount.present_views(2, &audience, ms(50), |v| {
        if v == Some(b) {
            return Err(forma_model::EngineError::InvalidState("injected"));
        }
        build(v)
    });
    assert!(failed.is_err());
    assert!(mount.presentation(a).is_none());
    assert!(mount.presentation(b).is_none());
    assert!(mount.present_views(1, &audience, ms(55), build).is_err());
    mount.present_views(2, &audience, ms(100), build).unwrap();
    let next = inspect(&mount, a);
    assert_ne!(first.0, next.0);
    assert_eq!(first.1, next.1);
    assert_eq!(first.2, next.2);
    assert_eq!(next.3, [2., 0., 0.]);
}

#[test]
fn borrowed_layout_retargets_without_restarting_properties_or_clip() {
    let viewer = login(9);
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(viewer);
    let ms = Duration::from_millis;
    let motion = |t| Motion::ease_out_ms(t).easing(forma_model::Easing::Linear);
    let theme = Theme::dark();
    let update = |mount: &mut world::WorldMount<()>, rev, now, x, y| {
        let offsets = [x];
        mount
            .update(rev, &[viewer], &theme, ms(now), || {
                Ok(world::group([world::item("a")
                    .key("a")
                    .position([0., y, 0.])
                    .transition(motion(200))
                    .animation(world::translate_by([0., 0., 4.]).motion(motion(400)))])
                .custom_layout(|children, frames| {
                    assert_eq!(children.len(), offsets.len());
                    for (pose, x) in frames.iter_mut().zip(&offsets) {
                        *pose = world::Transform3::new([*x, 0., 0.], [0.; 3], 1., [0.; 3]).unwrap();
                    }
                    Ok(())
                })
                .layout_transition(motion(100)))
            })
            .unwrap();
    };
    let at = |mount: &mut world::WorldMount<()>, now| {
        mount.sample(ms(now)).unwrap();
        mount
            .presentation(viewer)
            .unwrap()
            .1
            .nodes()
            .nth(1)
            .unwrap()
            .1
            .position()
    };
    update(&mut mount, 1, 0, 0., 0.);
    update(&mut mount, 2, 0, 2., 2.);
    assert_eq!(at(&mut mount, 50), [1., 0.5, 0.5]);
    update(&mut mount, 3, 50, 5., 2.);
    assert_eq!(at(&mut mount, 100), [3., 1., 1.]);
    assert_eq!(at(&mut mount, 200), [5., 2., 2.]);
    assert_eq!(at(&mut mount, 400), [5., 2., 4.]);
    assert!(mount.sample(ms(500)).unwrap().is_empty());
}

#[test]
fn named_playback_events_belong_to_logical_scopes_without_visual_sampling() {
    use forma_model::{AnimationCommand as C, AnimationOutcome as O, Easing};
    use forma_runtime::WorldScope;
    let ms = Duration::from_millis;
    let viewers = [login(1), login(2), login(3)];
    let mut mount = world::WorldMount::<()>::default();
    for v in viewers {
        mount.grant(v);
    }
    let clip = || {
        world::item("a").identity("token").animation(
            world::translate_by([10., 0., 0.])
                .motion(Motion::ease_out_ms(100).easing(Easing::Linear)),
        )
    };
    let build = || {
        Ok(world::group([
            clip(),
            world::variant(|v| v.player.0 % 2, |_| clip()),
            world::for_viewer(|_| clip()),
        ]))
    };
    let theme = Theme::dark();
    mount.update(1, &viewers, &theme, ms(0), build).unwrap();
    assert_eq!(mount.next_animation_deadline(), Some(ms(100)));
    let shared = Some(&WorldScope::Shared);
    assert_eq!(mount.control(shared, "token", C::Pause, ms(40)).unwrap(), 1);
    mount.sample(ms(75)).unwrap();
    let x = |m: &world::WorldMount<()>| {
        m.presentation(viewers[0])
            .unwrap()
            .1
            .nodes()
            .nth(1)
            .unwrap()
            .1
            .position()[0]
    };
    assert!((x(&mount) - 4.).abs() < 1e-7);
    mount
        .control(shared, "token", C::Seek(ms(25)), ms(80))
        .unwrap();
    assert!((x(&mount) - 2.5).abs() < 1e-7);
    mount.update(1, &[], &theme, ms(90), build).unwrap();
    let events = mount.take_animation_events(ms(100));
    assert_eq!(events.len(), 5);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e.scope, WorldScope::Personal(_)))
            .count(),
        3
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e.scope, WorldScope::Group(_)))
            .count(),
        2
    );
    assert!(mount.take_animation_events(ms(105)).is_empty());
    mount.control(shared, "token", C::Resume, ms(120)).unwrap();
    assert_eq!(mount.next_animation_deadline(), Some(ms(195)));
    assert!(mount.take_animation_events(ms(194)).is_empty());
    let events = mount.take_animation_events(ms(195));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].scope, WorldScope::Shared);
    assert_eq!(events[0].outcome, O::Finished);
    mount.control(shared, "token", C::Replay, ms(200)).unwrap();
    mount.update(2, &viewers, &theme, ms(225), build).unwrap();
    assert!((x(&mount) - 2.5).abs() < 1e-7);
    mount.control(shared, "token", C::Cancel, ms(235)).unwrap();
    assert_eq!(x(&mount), 0.);
    let events = mount.take_animation_events(ms(235));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].generation, 2);
    assert_eq!(events[0].outcome, O::Cancelled);
    assert!(mount.take_animation_events(ms(500)).is_empty());
}

#[test]
fn audience_validation_does_not_change_at_the_small_batch_boundary() {
    let theme = Theme::dark();
    for n in [1, 16, 17, 64] {
        let mut mount = world::WorldMount::<()>::default();
        let mut viewers: Vec<_> = (0..n).map(login).collect();
        for &v in &viewers {
            mount.grant(v);
        }
        mount
            .update(1, &viewers, &theme, Duration::ZERO, || {
                Ok(world::item("stone"))
            })
            .unwrap();
        let old = mount.presentation(viewers[0]).unwrap().0;
        let unexpected = || panic!("unexpected rebuild");
        viewers.reverse();
        assert!(
            !mount
                .update(1, &viewers, &theme, Duration::ZERO, unexpected)
                .unwrap()
        );
        let mut invalid = viewers.clone();
        invalid[0] = login(n + 1);
        assert!(
            mount
                .update(1, &invalid, &theme, Duration::ZERO, unexpected)
                .is_err()
        );
        if n > 1 {
            invalid[0] = viewers[1];
            assert!(
                mount
                    .update(1, &invalid, &theme, Duration::ZERO, unexpected)
                    .is_err()
            );
        }
        let last = viewers.pop().unwrap();
        assert_eq!(mount.presentation(last).unwrap().0, old);
        mount
            .update(1, &viewers, &theme, Duration::ZERO, unexpected)
            .unwrap();
        assert!(mount.presentation(last).is_none());
    }
}

#[test]
fn rejected_completion_does_not_discard_or_replay_its_sibling() {
    use forma_model::EngineError;
    use forma_runtime::{Effects, MountId};
    let program: Program<(), ()> = Program::new(|| (), |_, (), _| ())
        .world("w", |_| {
            world::group(["a", "b"].map(|name| {
                world::item(name)
                    .identity(name)
                    .animation(world::scale_by(2.).motion(Motion::ease_out_ms(20)))
            }))
        })
        .on_world_animation(|_, _| Some(()));
    let viewer = login(1);
    let mut mount = world::WorldMount::default();
    mount.grant(viewer);
    let id = program.surface("w").unwrap().id();
    mount
        .update(1, &[viewer], &Theme::dark(), Duration::ZERO, || {
            program.surface("w")?.world_view(&())
        })
        .unwrap();
    let mut calls = 0;
    for ms in [21, 22] {
        let result = mount.advance_program(
            &program,
            id,
            MountId(1),
            Duration::from_millis(ms),
            |(), _| {
                calls += 1;
                if calls == 1 {
                    Err(EngineError::InvalidState("rejected"))
                } else {
                    Ok(Effects::none())
                }
            },
        );
        assert_eq!(result.is_err(), ms == 21);
        assert_eq!(calls, 2);
    }
}

#[test]
fn dependency_reuses_bindings_until_model_or_appearance_changes() {
    let app = Program::new(
        || 0u32,
        |s, n: u32, _| {
            s.set(n);
        },
    )
    .world(world::memoized("w", |n: &u32| n / 10), |n| {
        world::item("a").on_press(*n / 10)
    });
    let mut store = app.store();
    let initial = store.clone();
    let mut mount = world::WorldMount::default();
    let viewer = login(1);
    mount.grant(viewer);
    let session = forma_runtime::Session::default();
    let mut audience = [world::Observer {
        viewer,
        session: &session,
        locale: None,
        accessibility: Default::default(),
    }];
    for (n, changed) in [(1, true), (2, false), (10, true), (11, false)] {
        let _ = store.update(&app, n).unwrap();
        assert_eq!(
            mount
                .present(&app, "w", &store, &audience, Duration::ZERO)
                .unwrap(),
            changed
        );
        if n == 2 {
            // The initial value and 2 have the same key. A matching key
            // cannot move the mount backwards to a discarded snapshot.
            let ticket = mount.presentation(viewer).unwrap().0;
            assert!(!mount.matches_store(app.surface("w").unwrap(), &initial));
            assert!(
                mount
                    .present(&app, "w", &initial, &audience, Duration::ZERO)
                    .is_err()
            );
            assert_eq!(mount.presentation(viewer).unwrap().0, ticket);
            assert!(mount.matches_store(app.surface("w").unwrap(), &store));
        }
    }
    audience[0].accessibility.reduced_motion = true;
    assert!(
        mount
            .present(&app, "w", &store, &audience, Duration::ZERO)
            .unwrap()
    );
}

#[test]
fn equal_world_keys_skip_theme_selection_but_preserve_theme_dependencies() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    #[derive(Default, forma_runtime::Observable)]
    struct Game {
        score: u32,
        clock: u32,
        dark: bool,
    }
    enum Action {
        Tick,
        Theme,
        Point,
    }
    let keys = Arc::new(AtomicUsize::default());
    let themes = Arc::new(AtomicUsize::default());
    let (key_calls, theme_calls) = (Arc::clone(&keys), Arc::clone(&themes));
    let app = Program::new(Game::default, |tx, action, _| {
        match action {
            Action::Tick => tx.set_clock(tx.clock() + 1),
            Action::Theme => tx.set_dark(!*tx.dark()),
            Action::Point => tx.set_score(tx.score() + 1),
        };
    })
    .theme_preset("dark", Theme::dark())
    .theme_for_viewer(move |s, _| {
        theme_calls.fetch_add(1, Ordering::Relaxed);
        if *s.dark() {
            forma_model::ThemePreferences::preset("dark")
        } else {
            Default::default()
        }
    })
    .world(
        world::memoized("match", move |game: &Game| {
            key_calls.fetch_add(1, Ordering::Relaxed);
            game.score
        }),
        |s| world::item("stone").position([f64::from(*s.score()), 0., 0.]),
    );
    let mut store = app.store();
    let mut mount = world::WorldMount::default();
    let session = forma_runtime::Session::default();
    let observers = [login(1), login(2)].map(|viewer| {
        mount.grant(viewer);
        world::Observer {
            viewer,
            session: &session,
            locale: None,
            accessibility: Default::default(),
        }
    });
    for (action, changed, expected_keys, expected_themes) in [
        (None, true, 1, 2),
        (None, false, 1, 2),
        (Some(Action::Tick), false, 2, 2),
        (Some(Action::Theme), true, 3, 4),
        (Some(Action::Tick), false, 4, 4),
        (Some(Action::Point), true, 5, 6),
    ] {
        if let Some(action) = action {
            let _ = store.update(&app, action).unwrap();
        }
        assert_eq!(
            mount
                .present(&app, "match", &store, &observers, Duration::ZERO)
                .unwrap(),
            changed
        );
        assert_eq!(keys.load(Ordering::Relaxed), expected_keys);
        assert_eq!(themes.load(Ordering::Relaxed), expected_themes);
    }
}

#[test]
fn proximity_uses_transformed_authorized_panels_without_composing_them() {
    let scene = || {
        world::for_viewer::<()>(|viewer| {
            world::group([world::panel_with(
                View::compose(|_| panic!("offline observer")),
                world::PanelOptions::new().width(4.),
            )
            .position([10., 0., 0.])])
            .scale(2.)
            .position([100., 0., 0.])
            .visible(viewer == login(1))
        })
    };
    let bounds = scene().bounds_for(login(1));
    assert!(bounds.near([124., 0., 0.], 1.));
    assert!(!bounds.near([0.; 3], 2.));
    assert!(!scene().bounds_for(login(2)).near([120., 0., 0.], 1.));
    let moving = world::item::<()>("a")
        .animation(world::translate_by([50., 0., 0.]))
        .bounds_for(login(1));
    assert!(moving.near([50., 0., 0.], 1.));
}

#[test]
fn indexed_picking_preserves_equal_distance_order_and_tracks_pose_changes() {
    let viewer = login(1);
    let mut mount = world::WorldMount::default();
    mount.grant(viewer);
    mount
        .update(0, &[viewer], &Theme::dark(), Duration::ZERO, || {
            Ok(world::group((0..32).map(|i| {
                world::item("a")
                    .position([f64::from(i / 2), 0., 0.])
                    .motion_hit(world::MotionHit::Follow)
                    .on_press(i)
            }))
            .animation(world::translate_by([40., 0., 0.]).motion(Motion::ease_out_ms(100))))
        })
        .unwrap();
    let (ticket, _) = mount.presentation(viewer).unwrap();
    let ray = |x| world::Ray::new([x, 0., 5.], [0., 0., -1.]).unwrap();
    assert_eq!(
        mount.activate(viewer, ticket, ray(8.)),
        Some(world::Activation::Press(16))
    );
    mount.sample(Duration::from_millis(100)).unwrap();
    assert_eq!(mount.activate(viewer, ticket, ray(8.)), None);
    assert_eq!(
        mount.activate(viewer, ticket, ray(48.)),
        Some(world::Activation::Press(16))
    );
}

#[test]
fn held_assembly_uses_one_frame_and_only_accepts_compatible_external_targets() {
    let user = login(12);
    let mut mount = world::WorldMount::default();
    mount.grant(user);
    let shape = world::Shape::Box([1.; 3]);
    let build = || {
        Ok(world::group([
            world::for_viewer(move |_| {
                world::group([
                    world::item("inside").position([0., 0., -1.]).on_drop(99),
                    world::item("outside").position([1., 0., 0.]),
                ])
                .hit_shape(shape)
                .position([0., 0., 3.])
                .shared_element("assembly")
                .pickable_with(42_u32)
            }),
            world::region(shape)
                .position([0., 0., 1.])
                .on_drop_typed::<u16>(|_, _| 0),
            world::variant(
                |_| 1,
                move |_| world::region(shape).on_drop_typed::<u32>(|_, id| *id),
            ),
        ]))
    };
    mount
        .update(1, &[user], &Theme::dark(), Duration::ZERO, build)
        .unwrap();
    let ticket = mount.presentation(user).unwrap().0;
    let ray = world::Ray::new([0., 0., 6.], [0., 0., -1.]).unwrap();
    assert!(matches!(
        mount.activate(user, ticket, ray),
        Some(world::Activation::Pickup(_))
    ));
    let held: Vec<_> = mount
        .presentation(user)
        .unwrap()
        .1
        .display_nodes()
        .filter(|n| n.3)
        .map(|n| n.1.position())
        .collect();
    assert_eq!(held.len(), 3);
    assert!((held[1][2] + 0.2).abs() < 1e-10);
    assert!((held[2][0] - 0.2).abs() < 1e-10);
    assert!(matches!(
        mount.activate(user, ticket, ray),
        Some(world::Activation::Drop(_, _, 42))
    ));
    mount
        .update(
            2,
            &[user],
            &Theme::dark(),
            Duration::from_millis(10),
            || {
                Ok(world::item("placed")
                    .identity("destination")
                    .shared_element("assembly")
                    .transition(Motion::ease_out_ms(100)))
            },
        )
        .unwrap();
    let origin = mount
        .presentation(user)
        .unwrap()
        .1
        .nodes()
        .next()
        .unwrap()
        .1;
    assert!((origin.position()[2] - 0.65).abs() < 1e-10);
    assert!((origin.scale() - 0.2).abs() < 1e-10);
}

#[test]
fn private_pose_is_only_an_entrance_for_its_original_observer() {
    let (a, b) = (login(1), login(2));
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(a);
    mount.grant(b);
    let theme = Theme::dark();
    let ms = Duration::from_millis;
    mount
        .update(1, &[a, b], &theme, ms(0), || {
            Ok(world::for_viewer(move |v| {
                if v == a {
                    world::item("private")
                        .position([8., 0., 0.])
                        .shared_element("move")
                } else {
                    world::group([])
                }
            }))
        })
        .unwrap();
    let offset = world::Transform3::new([0., 2., 0.], [0.; 3], 1., [0.; 3]).unwrap();
    mount
        .update(2, &[a, b], &theme, ms(10), || {
            Ok(world::item("public")
                .identity("new")
                .shared_element("move")
                .enter_from(offset)
                .transition(Motion::ease_out_ms(100)))
        })
        .unwrap();
    let position = |m: &world::WorldMount<()>, v| {
        m.presentation(v)
            .unwrap()
            .1
            .nodes()
            .next()
            .unwrap()
            .1
            .position()
    };
    assert_eq!(position(&mount, a), [8., 0., 0.]);
    assert_eq!(position(&mount, b), [0., 2., 0.]);
    mount.sample(ms(110)).unwrap();
    assert_eq!(position(&mount, a), [0.; 3]);
    assert_eq!(position(&mount, b), [0.; 3]);
}

#[test]
fn transparent_region_contributes_to_interest_bounds() {
    let bounds = world::region::<()>(world::Shape::Box([2.; 3]))
        .position([100., 0., 0.])
        .bounds_for(login(1));
    assert!(bounds.near([100., 0., 0.], 1.));
    assert!(!bounds.near([0.; 3], 1.));
}

#[test]
fn a_rotating_object_keeps_its_declared_pivot_fixed() {
    let viewer = login(1);
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(viewer);
    let pivot = [1., 0., 0.];
    let item = |angle| {
        Ok(world::item("arm")
            .pivot(pivot)
            .rotation([0., 0., angle])
            .transition(Motion::ease_out_ms(100).easing(forma_model::Easing::Linear)))
    };
    for (rev, angle) in [(1, 0.), (2, 180.)] {
        mount
            .update(rev, &[viewer], &Theme::dark(), Duration::ZERO, || {
                item(angle)
            })
            .unwrap();
    }
    mount.sample(Duration::from_millis(50)).unwrap();
    let pose = mount
        .presentation(viewer)
        .unwrap()
        .1
        .nodes()
        .next()
        .unwrap()
        .1;
    let fixed = pose.transform_point(pivot).unwrap();
    assert!(
        fixed
            .into_iter()
            .zip(pivot)
            .all(|(a, b)| (a - b).abs() < 1e-10)
    );
}

#[test]
fn matching_names_in_distinct_personal_branches_have_distinct_event_sources() {
    let viewer = login(1);
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(viewer);
    let branch = || {
        world::for_viewer(|_| {
            world::item("same")
                .identity("same")
                .animation(world::scale_by(2.).motion(Motion::ease_out_ms(5)))
        })
    };
    mount
        .update(1, &[viewer], &Theme::dark(), Duration::ZERO, || {
            Ok(world::group([branch(), branch()]))
        })
        .unwrap();
    let events = mount.take_animation_events(Duration::from_millis(10));
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].scope, events[1].scope);
    assert_ne!(events[0].node, events[1].node);
    let instance = mount.presentation(viewer).unwrap().1;
    let nodes: Vec<_> = instance
        .nodes()
        .filter_map(|(id, _, _)| instance.logical_id(id))
        .collect();
    assert_eq!(nodes.len(), 2);
    assert!(events.iter().all(|e| nodes.contains(&e.node)));
    let replay = forma_model::AnimationCommand::Replay;
    let ms = Duration::from_millis;
    assert!(mount.control_node(nodes[0], replay, ms(12)).unwrap());
    let replayed = mount.take_animation_events(ms(18));
    assert_eq!(replayed.len(), 1);
    assert_eq!(replayed[0].node, nodes[0]);
    assert_eq!(replayed[0].generation, 2);
    mount
        .update(2, &[viewer], &Theme::dark(), ms(20), || {
            Ok(world::group([]))
        })
        .unwrap();
    mount
        .update(3, &[viewer], &Theme::dark(), ms(21), || {
            Ok(world::group([branch()]))
        })
        .unwrap();
    assert!(!mount.control_node(nodes[0], replay, ms(22)).unwrap());
}

#[test]
fn movement_blocks_activation_until_settled_and_preserves_published_picker() {
    let viewer = login(1);
    let mut mount = world::WorldMount::default();
    mount.grant(viewer);
    mount
        .update(1, &[viewer], &Theme::dark(), Duration::ZERO, || {
            Ok(world::group([
                world::item("moving")
                    .on_secondary(|_| 1)
                    .animation(world::translate_by([2., 0., 0.]).motion(Motion::ease_out_ms(100))),
                world::item("behind").on_press(2).position([0., 0., -2.]),
            ]))
        })
        .unwrap();
    let ray = |x| world::Ray::new([x, 0., 4.], [0., 0., -1.]).unwrap();
    let (ticket, instance) = mount.presentation(viewer).unwrap();
    let old = instance.picker();
    assert!(instance.inspect(viewer, ticket, ray(0.)).is_some());
    assert!(instance.secondary(viewer, ticket, ray(0.)).is_none());
    assert!(mount.activate(viewer, ticket, ray(0.)).is_none());
    mount.sample(Duration::from_millis(100)).unwrap();
    let (_, instance) = mount.presentation(viewer).unwrap();
    assert_eq!(instance.secondary(viewer, ticket, ray(2.)), Some(1));
    assert!(old.pick(ray(2.)).is_none());
    assert_eq!(
        mount.activate(viewer, ticket, ray(0.)),
        Some(world::Activation::Press(2))
    );
}

#[test]
fn memo_reuses_only_unchanged_scoped_children_and_rebases_parents() {
    let (a, b) = (login(1), login(2));
    let mut mount = world::WorldMount::<u64>::default();
    mount.grant(a);
    mount.grant(b);
    let theme = Theme::dark();
    let calls = std::cell::Cell::new(0);
    let mut publish = |rev: u64, group: u64, key: u64, theme: &Theme| {
        let calls = &calls;
        mount
            .update(rev, &[a, b], theme, Duration::from_millis(rev), || {
                Ok(world::group([
                    world::block("other").visible(rev > 1),
                    world::variant(
                        move |_| group,
                        move |g| {
                            world::memo(key, move || {
                                calls.set(calls.get() + 1);
                                world::group([
                                    world::item("item").on_press(g).identity("action"),
                                    world::panel(View::from("label")).identity("caption"),
                                ])
                            })
                        },
                    )
                    .key("group"),
                ]))
            })
            .unwrap();
        let tree = mount.presentation(a).unwrap().1;
        let (idx, (_, _, panel)) = tree.nodes().enumerate().last().unwrap();
        assert_eq!(tree.parent_index(idx), Some(idx - 2));
        panel.panel_namespace().unwrap().clone()
    };
    let original = publish(1, 1, 0, &theme);
    assert_eq!(original, publish(2, 1, 0, &theme));
    assert_eq!(calls.get(), 1);
    assert_eq!(original, publish(3, 1, 1, &theme));
    assert_eq!(calls.get(), 2);
    assert_ne!(original, publish(4, 2, 1, &theme));
    assert_eq!(calls.get(), 3);
    publish(5, 2, 1, &Theme::dark());
    assert_eq!(calls.get(), 4);
}

#[test]
fn memo_never_freezes_personal_membership() {
    let (a, b) = (login(1), login(2));
    let mut mount = world::WorldMount::<u128>::default();
    mount.grant(a);
    mount.grant(b);
    let theme = Theme::dark();
    for (rev, audience) in [(1, &[a][..]), (2, &[a, b][..])] {
        mount
            .update(rev, audience, &theme, Duration::ZERO, || {
                Ok(world::memo((), || {
                    world::for_viewer(|v| world::item("private").on_press(v.player.0))
                }))
            })
            .unwrap();
        for &viewer in audience {
            let token = mount.presentation(viewer).unwrap().0;
            let ray = world::Ray::new([0., 0., 3.], [0., 0., -1.]).unwrap();
            assert_eq!(
                mount.activate(viewer, token, ray),
                Some(world::Activation::Press(viewer.player.0))
            );
        }
    }
}

#[test]
fn named_drop_reports_both_logical_nodes_across_branches() {
    let user = login(1);
    let mut mount = world::WorldMount::default();
    mount.grant(user);
    mount
        .update(1, &[user], &Theme::dark(), Duration::ZERO, || {
            Ok(world::group([
                world::for_viewer(|_| {
                    world::item("a")
                        .identity("source")
                        .position([0., 0., 2.])
                        .pickable()
                }),
                world::region(world::Shape::Box([1.; 3]))
                    .identity("target")
                    .on_drop_with(|event| event),
            ]))
        })
        .unwrap();
    let (ticket, instance) = mount.presentation(user).unwrap();
    let logical: Vec<_> = instance
        .nodes()
        .filter_map(|(id, _, _)| instance.logical_id(id))
        .collect();
    assert_eq!(logical.len(), 2);
    let ray = world::Ray::new([0., 0., 5.], [0., 0., -1.]).unwrap();
    assert!(matches!(
        mount.activate(user, ticket, ray),
        Some(world::Activation::Pickup(_))
    ));
    let Some(world::Activation::Drop(_, _, event)) = mount.activate(user, ticket, ray) else {
        panic!("expected a drop")
    };
    assert_eq!(event.source_node, Some(logical[0]));
    assert_eq!(event.target_node, Some(logical[1]));
}

#[test]
fn nested_transfers_preserve_both_absolute_origins_through_an_intermediate_group() {
    let viewer = login(4);
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(viewer);
    let theme = Theme::dark();
    for (rev, x, child_x) in [(1, 10., 3.), (2, 20., 5.)] {
        mount
            .update(rev, &[viewer], &theme, Duration::ZERO, || {
                let leaf = world::item("leaf")
                    .identity(format!("leaf-{rev}"))
                    .position([child_x, 0., 0.])
                    .shared_element("leaf")
                    .transition(Motion::ease_out_ms(100));
                Ok(world::group([world::group([leaf]).position([2., 0., 0.])])
                    .identity(format!("root-{rev}"))
                    .position([x, 0., 0.])
                    .shared_element("root")
                    .transition(Motion::ease_out_ms(100)))
            })
            .unwrap();
    }
    let xs = |mount: &world::WorldMount<()>| {
        mount
            .presentation(viewer)
            .unwrap()
            .1
            .nodes()
            .map(|(_, pose, _)| pose.position()[0])
            .collect::<Vec<_>>()
    };
    assert_eq!(xs(&mount), [10., 12., 15.]);
    mount.sample(Duration::from_millis(100)).unwrap();
    assert_eq!(xs(&mount), [20., 22., 27.]);
}

#[test]
fn backend_culling_suppresses_only_the_affected_logins_origin() {
    let (a, b) = (login(1), login(2));
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(a);
    mount.grant(b);
    let theme = Theme::dark();
    mount
        .update(1, &[a, b], &theme, Duration::ZERO, || {
            Ok(world::item("old")
                .identity("old")
                .position([7., 0., 0.])
                .shared_element("transfer"))
        })
        .unwrap();
    let (ticket, instance) = mount.presentation(a).unwrap();
    let id = instance.nodes().next().unwrap().0;
    mount.record_culled(a, ticket, [id]);
    mount.record_culled(b, ticket, [id]);
    mount
        .update(2, &[a, b], &theme, Duration::ZERO, || {
            Ok(world::item("new")
                .identity("new")
                .shared_element("transfer")
                .transition(Motion::ease_out_ms(100)))
        })
        .unwrap();
    let x = |v| {
        mount
            .presentation(v)
            .unwrap()
            .1
            .nodes()
            .next()
            .unwrap()
            .1
            .position()[0]
    };
    assert_eq!(x(a), 0.);
    assert_eq!(x(b), 7.);
}

#[test]
fn panel_request_only_invalidates_memos_that_read_that_namespace() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let counts = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
    let builders = Arc::clone(&counts);
    let app = Program::new(|| (), |_, (): (), _| {}).world("w", move |_| {
        world::group([0, 1].map(|i| {
            let calls = Arc::clone(&builders);
            world::memo((), move || {
                calls[i].fetch_add(1, Ordering::Relaxed);
                world::panel(View::from("panel"))
            })
        }))
    });
    let store = app.store();
    let viewer = login(1);
    let mut mount = world::WorldMount::default();
    mount.grant(viewer);
    let present = |mount: &mut world::WorldMount<()>, session: &forma_runtime::Session| {
        mount
            .present(
                &app,
                "w",
                &store,
                &[world::Observer {
                    viewer,
                    session,
                    locale: None,
                    accessibility: Default::default(),
                }],
                Duration::ZERO,
            )
            .unwrap()
    };
    assert!(present(&mut mount, &Default::default()));
    let id = mount
        .presentation(viewer)
        .unwrap()
        .1
        .nodes()
        .find_map(|(_, _, node)| node.panel_namespace().cloned())
        .unwrap();
    let before = counts.each_ref().map(|c| c.load(Ordering::Relaxed));
    let mut panel = forma_runtime::Session::default();
    panel.scroll_by(forma_model::NodeId::new("list"), [0, 15]);
    let edit = forma_runtime::Session::world(Arc::new([(id, Arc::new(panel))].into()));
    assert!(present(&mut mount, &edit));
    assert!(!present(&mut mount, &edit));
    assert_eq!(
        counts.each_ref().map(|c| c.load(Ordering::Relaxed)),
        [before[0] + 1, before[1]]
    );
}

#[test]
fn panel_namespace_retires_only_with_the_last_group_member() {
    let [a, b] = [login(1), login(2)];
    let mut mount = world::WorldMount::<()>::default();
    let theme = Theme::dark();
    let show = |mount: &mut world::WorldMount<()>, audience: &[Viewer]| {
        for &user in audience {
            mount.grant(user);
        }
        mount
            .update(1, audience, &theme, Duration::ZERO, || {
                Ok(world::variant(|_| 0, |_| world::panel(View::from("group"))))
            })
            .unwrap();
        mount
            .presentation(audience[0])
            .unwrap()
            .1
            .nodes()
            .find_map(|(_, _, n)| n.panel_namespace().cloned())
            .unwrap()
    };
    let initial = show(&mut mount, &[a, b]);
    mount.revoke(a);
    assert_eq!(initial, show(&mut mount, &[b]));
    mount.revoke(b);
    assert_ne!(initial, show(&mut mount, &[a]));
}

#[test]
fn sparse_visibility_matches_full_projection_through_motion_and_slot_reuse() {
    let v = login(9);
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(v);
    let ms = Duration::from_millis;
    let theme = Theme::dark();
    let mut retired = None;
    for revision in 1..=3 {
        mount
            .update(revision, &[v], &theme, ms(revision * 100), || {
                Ok(world::group((0..257).map(|i| {
                    let item = world::item("a").key(format!("{i}")).position([
                        f64::from(i) - 128.,
                        0.,
                        0.,
                    ]);
                    if i == 8 {
                        item.animation(
                            world::translate_by([45., 0., 0.]).motion(Motion::ease_out_ms(80)),
                        )
                    } else {
                        item.visible(i != 10 || revision != 2)
                    }
                })))
            })
            .unwrap();
        for step in 0..10 {
            mount.sample(ms(revision * 100 + step * 10)).unwrap();
            let (_, view) = mount.presentation(v).unwrap();
            if retired.is_none() {
                retired = view
                    .nodes()
                    .find(|(_, _, n)| n.key() == Some("10"))
                    .map(|t| t.0);
            }
            if revision > 1 {
                assert!(view.node(retired.unwrap()).is_none());
            }
            let old = [step as f64 * 17. - 119., 0., 0.];
            let new = [old[0] + 12., 1., 0.];
            let mut actual = std::collections::HashSet::new();
            view.visibility_changes(old, new, 12., |id| {
                actual.insert(id);
            });
            for (id, pose, node) in view.nodes().filter(|(_, _, node)| node.visual.is_some()) {
                let (p, r) = node.bounding_sphere(pose);
                let near = |eye: [f64; 3]| (p[0] - eye[0]).hypot(p[1] - eye[1]) <= r + 12.;
                assert_eq!(actual.contains(&id), near(old) != near(new));
            }
        }
    }
}

#[test]
fn joining_on_last_sample_publishes_the_retained_observers_final_pose() {
    let [a, b] = [login(1), login(2)];
    let mut mount = world::WorldMount::<()>::default();
    let theme = Theme::dark();
    let build = || {
        Ok(world::item("a")
            .animation(world::translate_by([1., 0., 0.]).motion(Motion::ease_out_ms(50))))
    };
    mount.grant(a);
    mount
        .update(1, &[a], &theme, Duration::ZERO, build)
        .unwrap();
    mount.grant(b);
    let end = Duration::from_millis(50);
    mount.update(1, &[a, b], &theme, end, build).unwrap();
    let changed = mount.sample(end).unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].0, a);
    assert!(mount.sample(end).unwrap().is_empty());
}

#[test]
fn staged_samples_keep_their_group_and_retire_with_the_ticket() {
    let [a, b, c, d] = [1, 2, 3, 4].map(login);
    let mut mount = world::WorldMount::<()>::default();
    let theme = Theme::dark();
    let build = || {
        Ok(world::item("a")
            .animation(world::translate_by([1., 0., 0.]).motion(Motion::ease_out_ms(100))))
    };
    for v in [a, b, c] {
        mount.grant(v);
    }
    mount
        .update(1, &[a, b, c], &theme, Duration::ZERO, build)
        .unwrap();
    let rev = mount.presentation(a).unwrap().1.sample_revision();
    mount.grant(d);
    let mid = Duration::from_millis(50);
    mount.update(1, &[a, b, c, d], &theme, mid, build).unwrap();
    assert_eq!(
        mount
            .presentation(a)
            .unwrap()
            .1
            .changes_since(rev)
            .unwrap()
            .len(),
        1
    );
    mount.invalidate_input(c);
    let mut groups = Vec::new();
    mount
        .sample_groups(mid, |vs, ids| groups.push((vs.to_vec(), ids.len())))
        .unwrap();
    assert_eq!(groups, [(vec![a, b], 1)]);
    mount.sample(Duration::from_millis(100)).unwrap();
    assert!(
        mount
            .presentation(a)
            .unwrap()
            .1
            .changes_since(rev)
            .is_none()
    );
}

#[test]
fn broad_refit_deduplicates_handles_and_preserves_the_previous_snapshot() {
    let viewer = login(1);
    let mut mount = world::WorldMount::<()>::default();
    mount.grant(viewer);
    mount
        .update(1, &[viewer], &Theme::dark(), Duration::ZERO, || {
            Ok(world::group((0..256).map(|_| world::item("a"))))
        })
        .unwrap();
    let view = mount.presentation(viewer).unwrap().1;
    let mut ids: Vec<_> = view.nodes().skip(1).map(|(id, _, _)| id).collect();
    let mut index = forma_spatial::SpatialIndex::new(
        ids.iter()
            .enumerate()
            .map(|(i, &id)| (id, [i as f64, 0., 0.]))
            .collect(),
        |p| (*p, 0.1),
    );
    let before = index.clone();
    ids.reverse();
    ids.extend_from_within(..);
    let mut edits = 0;
    index.update(&ids, |_, p| {
        p[0] += 500.;
        edits += 1;
    });
    assert_eq!(edits, 256);
    let ray = world::Ray::new([0., 0., 5.], [0., 0., -1.]).unwrap();
    let mut candidates = 0;
    before.ray(ray, |_, _, _| candidates += 1);
    assert!((1..=8).contains(&candidates));
    index.ray(ray, |_, _, _| panic!("stale bounds after refit"));
}

#[test]
fn observed_world_skips_unrelated_commits_and_rebuilds_after_a_gap() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    #[derive(Default, forma_runtime::Observable)]
    struct Game {
        points: u32,
        clock: u32,
    }
    let count = Arc::new(AtomicUsize::default());
    let builds = Arc::clone(&count);
    let program = Program::new(Game::default, |tx, score: bool, _| {
        if score {
            tx.set_points(*tx.points() + 1);
        } else {
            tx.set_clock(*tx.clock() + 1);
        }
    })
    .world("game", move |state| {
        builds.fetch_add(1, Ordering::Relaxed);
        world::item("a").on_press(*state.points() > 0)
    });
    let mut store = program.store();
    let mut mount = world::WorldMount::default();
    let viewer = login(1);
    mount.grant(viewer);
    let session = forma_runtime::Session::default();
    let audience = [world::Observer {
        viewer,
        session: &session,
        locale: None,
        accessibility: Default::default(),
    }];
    for (steps, expected) in [
        (&[][..], 1),
        (&[false], 1),
        (&[true], 2),
        (&[true, false], 3),
    ] {
        for &msg in steps {
            let _ = store.update(&program, msg).unwrap();
        }
        mount
            .present(&program, "game", &store, &audience, Duration::ZERO)
            .unwrap();
        assert_eq!(count.load(Ordering::Relaxed), expected);
        assert!(mount.matches_store(program.surface("game").unwrap(), &store));
    }
}

#[test]
fn direct_world_bindings_cannot_claim_a_program_revision() {
    let viewer = login(1);
    let session = forma_runtime::Session::default();
    let observer = || world::Observer {
        viewer,
        session: &session,
        locale: None,
        accessibility: Default::default(),
    };
    let program: Program<u32, u32> = Program::new(
        || 1,
        |tx, n, _| {
            tx.set(n);
        },
    )
    .world("board", |s| world::item("stone").on_press(*s));
    let store = program.store();
    let surface = program.surface("board").unwrap();
    let mut mount = world::WorldMount::default();
    mount.grant(viewer);
    let now = Duration::ZERO;
    let present = |mount: &mut world::WorldMount<_>| {
        mount
            .present(&program, "board", &store, &[observer()], now)
            .unwrap()
    };
    let ray = world::Ray::new([0., 0., 4.], [0., 0., -1.]).unwrap();
    assert!(present(&mut mount));
    for per_viewer in [true, false] {
        let original = mount.presentation(viewer).unwrap().0;
        let theme = program.appearance();
        let direct = || Ok(world::item("stone").on_press(2));
        let changed = if per_viewer {
            mount.present_views(store.revision(), &[(observer(), theme)], now, |_| direct())
        } else {
            mount.update(store.revision(), &[viewer], theme, now, direct)
        };
        assert!(changed.unwrap());
        assert!(!mount.matches_store(surface, &store));
        let ticket = mount.presentation(viewer).unwrap().0;
        assert_eq!(mount.activate(viewer, original, ray), None);
        assert_eq!(
            mount.activate(viewer, ticket, ray),
            Some(world::Activation::Press(2))
        );
        assert!(present(&mut mount));
        assert!(mount.matches_store(surface, &store));
        let current = mount.presentation(viewer).unwrap().0;
        assert_eq!(mount.activate(viewer, ticket, ray), None);
        assert_eq!(
            mount.activate(viewer, current, ray),
            Some(world::Activation::Press(1))
        );
        assert!(!present(&mut mount));
    }
}

#[test]
fn duplicate_detection_survives_every_order_and_an_interrupted_scan() {
    let program: Program<(), ()> =
        Program::new(|| (), |_, _, _| ()).world("display", |_| world::item("stone"));
    let store = program.store();
    let mut mount = world::WorldMount::default();
    let session = forma_runtime::Session::default();
    let observer = |viewer| world::Observer {
        viewer,
        session: &session,
        locale: None,
        accessibility: Default::default(),
    };
    let viewers = [login(1), login(2), login(3), login(4)];
    for v in viewers {
        mount.grant(v);
    }
    let show = |mount: &mut world::WorldMount<()>, audience: [Viewer; 4]| {
        mount.present(
            &program,
            "display",
            &store,
            &audience.map(observer),
            Duration::ZERO,
        )
    };
    assert!(show(&mut mount, viewers).unwrap());
    for mut code in 0..256 {
        let order = std::array::from_fn(|_| {
            let viewer = viewers[code % 4];
            code /= 4;
            viewer
        });
        let unique = viewers.iter().all(|v| order.contains(v));
        let result = show(&mut mount, order);
        if unique {
            assert!(!result.unwrap());
        } else {
            assert!(result.is_err());
        }
    }
    assert!(!show(&mut mount, viewers).unwrap());
    mount.invalidate_input(viewers[0]);
    assert!(show(&mut mount, viewers).unwrap());
    mount.revoke(viewers[0]);
    assert!(show(&mut mount, viewers).is_err());
}

#[test]
fn reordered_world_observers_keep_their_tickets_across_unrelated_changes() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    #[derive(Default, forma_runtime::Observable)]
    struct Game {
        clock: u32,
        score: u32,
        alternate: bool,
    }
    enum Message {
        Tick,
        Switch,
        Point,
    }
    let choices = Arc::new(AtomicUsize::default());
    let themes = Arc::clone(&choices);
    let program = Program::new(Game::default, |tx, message, _| {
        match message {
            Message::Tick => tx.set_clock(tx.clock() + 1),
            Message::Switch => tx.set_alternate(!*tx.alternate()),
            Message::Point => tx.set_score(tx.score() + 1),
        };
    })
    .theme_for_viewer(move |state, viewer| {
        themes.fetch_add(1, Ordering::Relaxed);
        if viewer == login(1) && *state.alternate() {
            forma_model::ThemePreferences::preset("alt")
        } else {
            Default::default()
        }
    })
    .theme_preset("alt", Theme::dark())
    .world("game", |state| {
        let score = *state.score();
        world::item("stone").position([f64::from(score), 0., 0.])
    });
    let surface = program.surface("game").unwrap();
    let mut store = program.store();
    let mut mount = world::WorldMount::default();
    let session = forma_runtime::Session::default();
    let mut audience: Vec<_> = (1..=32)
        .map(|id| {
            let viewer = login(id);
            mount.grant(viewer);
            world::Observer {
                viewer,
                session: &session,
                locale: None,
                accessibility: Default::default(),
            }
        })
        .collect();
    let show = |mount: &mut world::WorldMount<_>, store: &_, audience: &[_]| {
        mount.present(&program, "game", store, audience, Duration::ZERO)
    };
    assert!(show(&mut mount, &store, &audience).unwrap());
    let tickets = |mount: &world::WorldMount<_>| {
        (1..=32)
            .map(|id| mount.presentation(login(id)).unwrap().0)
            .collect::<Vec<_>>()
    };
    let first = tickets(&mount);
    assert!(!show(&mut mount, &store, &audience).unwrap());
    assert_eq!(choices.load(Ordering::Relaxed), 32);
    audience.rotate_left(13);
    let _ = store.update(&program, Message::Tick).unwrap();
    assert!(mount.matches_store(surface, &store));
    assert!(!show(&mut mount, &store, &audience).unwrap());
    assert_eq!(choices.load(Ordering::Relaxed), 32);
    assert_eq!(tickets(&mount), first);

    let saved = audience[0].viewer;
    audience[0].viewer = audience[1].viewer;
    assert!(show(&mut mount, &store, &audience).is_err());
    audience[0].viewer = saved;
    assert_eq!(tickets(&mount), first);

    let _ = store.update(&program, Message::Switch).unwrap();
    assert!(!mount.matches_store(surface, &store));
    assert!(show(&mut mount, &store, &audience).unwrap());
    let second = tickets(&mount);
    assert_ne!(second[0], first[0]);
    assert_eq!(second[1..], first[1..]);
    let _ = store.update(&program, Message::Point).unwrap();
    assert!(!mount.matches_store(surface, &store));
    assert!(show(&mut mount, &store, &audience).unwrap());
    assert!(tickets(&mount).iter().zip(second).all(|(a, b)| *a != b));
}
