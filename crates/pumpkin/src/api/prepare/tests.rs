use super::*;
use crate::{
    Hud, HudId, Key, Page, PageId, ProgramHost, State,
    declaration::BoundView,
    lock,
    schedule::{Inbox, Task},
};
use forma_model::{Layout, Node, Visual};
use forma_render::HudPlacement;
use forma_runtime::{Program, SurfaceSpec};
use std::{collections::HashMap, sync::atomic::AtomicUsize, thread};

fn keyed(key: &str, action: usize) -> BoundView<usize> {
    BoundView::new(Node::new(key).size(20, 20).on_click(action), None).unwrap()
}

#[test]
fn identical_action_slots_share_geometry_but_keep_distinct_actions() {
    let frames = Frames::default();
    let cfg = Config::Screen(
        forma_model::MotionSettings {
            focus_ms: 20,
            ..Default::default()
        }
        .into(),
        Default::default(),
        RenderBudget::default(),
    );
    let a = keyed("accept", 12);
    let b = keyed("accept", 83);
    let first = frames.find(cfg.clone(), a.view);
    let next = frames.find(cfg.clone(), b.view);
    assert!(Arc::ptr_eq(&first, &next));
    assert_eq!(a.values.unwrap().as_slice(), &[12]);
    assert_eq!(b.values.unwrap().as_slice(), &[83]);
    let mut different = keyed("other", 12);
    Arc::get_mut(&mut different.view).unwrap().fingerprint =
        first.view.as_ref().unwrap().fingerprint;
    assert!(!Arc::ptr_eq(
        &first,
        &frames.find(cfg.clone(), different.view)
    ));
    assert!(!Arc::ptr_eq(
        &first,
        &frames.find(
            Config::Screen(
                Default::default(),
                Default::default(),
                RenderBudget::default()
            ),
            keyed("accept", 12).view
        )
    ));
    let weak = Arc::downgrade(&first);
    drop((first, next));
    assert!(weak.upgrade().is_none());
    let custom = BoundView::<usize>::new(
        Node::new("custom").layout(Layout::Custom("custom".into())),
        None,
    )
    .unwrap();
    assert!(!Arc::ptr_eq(
        &frames.find(cfg.clone(), Arc::clone(&custom.view)),
        &frames.find(cfg, custom.view)
    ));
}

#[test]
fn a_failed_incremental_update_cannot_poison_a_valid_shared_declaration() {
    use forma_model::{DisplayList, StaticLayerRef};
    let index = GlyphIndex::default();
    let frames = Frames::default();
    let config = Config::Screen(
        Default::default(),
        Default::default(),
        RenderBudget::default(),
    );
    let source = || {
        Arc::new(Declaration::new(
            Node::new("slot").size(20, 20).dynamic().into(),
        ))
    };
    let old = Prepared::new(config.clone(), Some(source()));
    let base = old.finish(&index, &[], None).unwrap();
    let patch = || {
        FramePatch::default().redraw(
            "slot",
            DisplayList::record(|p| {
                p.static_layer(0, 0, StaticLayerRef::new("missing:art", 20, 20));
            }),
        )
    };
    assert!(base.accepts(&patch()));
    assert!(base.patched(&index, patch()).is_err());
    let next = frames.find(config.clone(), source());
    let result = next.finish(&index, &[], Some((base, patch()))).unwrap();
    let other = frames.find(config, source());
    assert!(std::ptr::eq(result, other.frame().unwrap()));
}

#[test]
fn worker_joins_identical_jobs_and_stops_on_shutdown() {
    let frames = Frames::default();
    let index = Arc::new(GlyphIndex::default());
    let entry = frames.find(
        Config::Screen(
            Default::default(),
            Default::default(),
            RenderBudget::default(),
        ),
        keyed("a", 1).view,
    );
    let inbox = Arc::new(Inbox::default());
    let key = Key::Page(PageId(1));
    let subscription = frames.defer(&index, &entry, &inbox, key);
    assert!(subscription.is_some() || entry.ready());
    for _ in 0..500 {
        let same = frames.find(
            Config::Screen(
                Default::default(),
                Default::default(),
                RenderBudget::default(),
            ),
            keyed("a", 12).view,
        );
        assert!(Arc::ptr_eq(&entry, &same));
        assert!(entry.queued.get().is_some());
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !entry.ready() && Instant::now() < deadline {
        thread::yield_now();
    }
    assert!(matches!(entry.frame(), Ok(Frame::Canvas(_))));
    frames.shutdown();
    assert!(lock(&frames.worker).is_none());
    let next = frames.find(
        Config::Screen(
            Default::default(),
            Default::default(),
            RenderBudget::default(),
        ),
        keyed("b", 1).view,
    );
    assert!(frames.defer(&index, &next, &inbox, key).is_none());
}

#[test]
fn interrupted_job_wakes_current_waiters_and_rejects_late_joiners() {
    let inbox = Arc::new(Inbox::default());
    let entry = Prepared::new(
        Config::Screen(
            Default::default(),
            Default::default(),
            RenderBudget::default(),
        ),
        Some(keyed("active", 1).view),
    );
    let key = Key::Page(PageId(1));
    let token = Arc::new(Notify::new(&inbox));
    assert!(entry.queued.set(Arc::downgrade(&token)).is_ok());
    let _waiting = entry.join(key).unwrap();
    drop(token);
    assert!(!entry.ready());
    assert!(entry.join(Key::Page(PageId(2))).is_none());
    assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
    entry.finish(&GlyphIndex::default(), &[], None).unwrap();
    assert!(entry.ready());
    assert!(inbox.due(Instant::now()).is_empty());
}

#[test]
fn waiters_sleep_until_completion_and_cancel_independently_even_on_error() {
    let frames = Frames::default();
    let inbox = Arc::new(Inbox::default());
    let index = Arc::new(GlyphIndex::default());
    let entry = frames.find(
        Config::Screen(
            Default::default(),
            Default::default(),
            RenderBudget::default(),
        ),
        keyed("a", 1).view,
    );
    let mut waiting = Vec::new();
    // Hold the actual result slot so the worker cannot finish between joins.
    let result = entry.result.get_or_init(|| {
        waiting.push(
            frames
                .defer(&index, &entry, &inbox, Key::Page(PageId(1)))
                .unwrap(),
        );
        for id in 2..=500 {
            waiting.push(entry.join(Key::Page(PageId(id))).unwrap());
        }
        drop(waiting.pop());
        for _ in 0..10 {
            assert!(inbox.due(Instant::now()).is_empty());
        }
        Err(EngineError::InvalidState("failed test frame"))
    });
    assert!(result.is_err());
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut ready = Vec::new();
    while ready.is_empty() && Instant::now() < deadline {
        ready = inbox.due(Instant::now());
        thread::yield_now();
    }
    ready.sort_unstable();
    let expected: Vec<_> = (1..500)
        .map(|id| (Key::Page(PageId(id)), Task::Render))
        .collect();
    assert_eq!(ready, expected);
    frames.shutdown();
    assert!(inbox.due(Instant::now()).is_empty());
    drop(waiting);
    assert!(entry.queued.get().unwrap().upgrade().is_none());
}

#[test]
fn a_full_queue_wakes_the_waiting_mount_when_a_slot_opens() {
    let frames = Frames::default();
    let inbox = Arc::new(Inbox::default());
    let index = Arc::new(GlyphIndex::default());
    let entry = |name: &str| {
        frames.find(
            Config::Screen(
                Default::default(),
                Default::default(),
                RenderBudget::default(),
            ),
            keyed(name, 1).view,
        )
    };
    let blocker = entry("hold");
    let extra = entry("waiting");
    let key = Key::Page(PageId(100));
    let mut waiting = Vec::new();
    let mut queued = Vec::new();
    let _ = blocker.result.get_or_init(|| {
        waiting.push(
            frames
                .defer(&index, &blocker, &inbox, Key::Page(PageId(1)))
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while Arc::strong_count(&blocker) == 1 && Instant::now() < deadline {
            thread::yield_now();
        }
        assert!(Arc::strong_count(&blocker) > 1);
        for id in 2..=9 {
            let job = entry(&id.to_string());
            waiting.push(
                frames
                    .defer(&index, &job, &inbox, Key::Page(PageId(id)))
                    .unwrap(),
            );
            queued.push(job);
        }
        waiting.push(frames.defer(&index, &extra, &inbox, key).unwrap());
        assert!(
            queued
                .iter()
                .all(|job| job.queued.get().is_some() && !job.ready())
        );
        assert!(extra.queued.get().is_none());
        assert!(inbox.due(Instant::now()).is_empty());
        Ok(Frame::NativeForm)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !inbox.due(Instant::now()).contains(&(key, Task::Render)) {
        assert!(Instant::now() < deadline, "no queue capacity notification");
        thread::yield_now();
    }
    drop(waiting.pop());
    let _retry = frames.defer(&index, &extra, &inbox, key);
    assert!(extra.queued.get().is_some());
    frames.shutdown();
}

#[test]
fn ordinary_and_shared_huds_prepare_one_frame_per_group() {
    for shared in [false, true] {
        let count = Arc::new(AtomicUsize::new(0));
        let builds = Arc::clone(&count);
        let id = if shared {
            SurfaceSpec::memoized("hud")
        } else {
            SurfaceSpec::from("hud")
        };
        let program =
            Program::new(|| (), |_, (), _| ()).hud(id, HudPlacement::default(), move |_| {
                builds.fetch_add(1, Ordering::Relaxed);
                Visual::from_node(
                    Node::text("label", "Shared")
                        .font(forma_model::Font::Native)
                        .size(120, 20),
                )
            });
        let host = ProgramHost::new(program, |_, never| match never {}).unwrap();
        let index = GlyphIndex::default();
        let inbox = Arc::new(Inbox::default());
        let frames = Frames::default();
        let mut live = Vec::new();
        for id in 1..=500 {
            let (surface, feed) = host
                .hud("hud")
                .unwrap()
                .prepare(Key::Hud(HudId(id)), &inbox)
                .unwrap();
            let entry = frames.find(Config::from(&surface), feed.initial.view);
            if let Some(first) = live.first() {
                assert!(Arc::ptr_eq(first, &entry));
            }
            entry.finish(&index, &[], None).unwrap();
            live.push(entry);
        }
        assert_eq!(count.load(Ordering::Relaxed), if shared { 1 } else { 500 });
        let last = Arc::downgrade(&live[0]);
        drop(live);
        assert!(last.upgrade().is_none());
    }
}

#[test]
fn hud_cache_shares_content_dependencies_but_keeps_individual_theme_dependencies() {
    use forma_runtime::{
        ConnectionId, MountId, PlayerId, SessionId, UpdateContext, UpdateSource, Viewer,
    };
    #[derive(Default, Clone, forma_runtime::Observable)]
    struct Game {
        points: u32,
        clock: u32,
        contrast: bool,
    }
    let program = Program::new(Game::default, |tx, msg: u8, _| {
        match msg {
            0 => tx.set_points(*tx.points() + 1),
            1 => tx.set_clock(*tx.clock() + 1),
            _ => tx.set_contrast(true),
        };
    })
    .screen("control", |_| forma_model::View::from("control"))
    .theme_for_viewer(|state, viewer| {
        let mut prefs = forma_model::ThemePreferences::default();
        if viewer.player == PlayerId(1) {
            prefs.accessibility.high_contrast = *state.contrast();
        }
        prefs
    })
    .hud(
        SurfaceSpec::memoized("score"),
        HudPlacement::default(),
        |state| {
            Visual::from_node(
                Node::text("score", state.points().to_string()).font(forma_model::Font::Native),
            )
        },
    )
    .hud(
        SurfaceSpec::memoized("clock"),
        HudPlacement::default(),
        |state| {
            Visual::from_node(
                Node::text("clock", state.clock().to_string()).font(forma_model::Font::Native),
            )
        },
    );
    let host = ProgramHost::new(program, |_, never| match never {}).unwrap();
    let inbox = Arc::new(Inbox::default());
    let viewer = |id| Viewer {
        player: PlayerId(id),
        connection: ConnectionId(id as u64),
    };
    let feeds: Vec<_> = (1..=1000)
        .map(|id| {
            let hud = host.hud(if id <= 500 { "score" } else { "clock" }).unwrap();
            hud.viewer.as_ref().unwrap().set(viewer(id.into())).unwrap();
            hud.prepare(Key::Hud(HudId(id)), &inbox).unwrap().1
        })
        .collect();
    assert!(Arc::ptr_eq(
        &feeds[0].initial.view,
        &feeds[499].initial.view
    ));
    let send = |msg| {
        let ctx = UpdateContext::Mounted {
            viewer: viewer(1),
            surface: "control".into(),
            mount: MountId(1),
            session: SessionId(1),
            source: UpdateSource::Input,
        };
        let _ = host.reduce(msg, ctx, |_| Ok(())).unwrap();
        inbox.due(Instant::now())
    };
    assert_eq!(send(2), [(Key::Hud(HudId(1)), Task::Render)]);
    let goals = send(0);
    assert_eq!(goals.len(), 500);
    assert!(
        goals
            .iter()
            .all(|(key, _)| matches!(key,Key::Hud(HudId(id)) if *id<=500))
    );
    let ticks = send(1);
    assert_eq!(ticks.len(), 500);
    assert!(
        ticks
            .iter()
            .all(|(key, _)| matches!(key,Key::Hud(HudId(id)) if *id>500))
    );
    drop(feeds);
    assert!(send(0).is_empty());
}

#[test]
fn mixed_public_and_private_mounts_refresh_only_their_own_subscribers() {
    let score = State::new(0_u32);
    let index = GlyphIndex::default();
    let inbox = Arc::new(Inbox::default());
    let frames = Frames::default();
    let mut viewers = Vec::new();
    let mut groups = HashMap::new();
    for id in 1..=500 {
        let (surface, hud) = Hud::new(
            score.bind(|n| Node::text("score", n.to_string()).font(forma_model::Font::Native)),
        )
        .prepare(Key::Hud(HudId(id)), &inbox)
        .unwrap();
        let public = frames.find(Config::from(&surface), Arc::clone(&hud.initial.view));
        public.finish(&index, &[], None).unwrap();
        let private = State::new(id);
        let (surface, menu) = Page::screen(private.bind(|value| {
            Node::text("tab", (value % 5).to_string())
                .font(forma_model::Font::Native)
                .size(80, 20)
                .on_click(*value)
        }))
        .on_action(|_, _| Ok(()))
        .prepare(Key::Page(PageId(id)), &inbox)
        .unwrap();
        let frame = frames.find(Config::from(&surface), Arc::clone(&menu.initial.view));
        frame.finish(&index, &[], None).unwrap();
        let group = groups.entry(id % 5).or_insert_with(|| Arc::clone(&frame));
        assert!(Arc::ptr_eq(group, &frame));
        viewers.push((hud, public, menu, private));
    }
    assert_eq!(groups.len(), 5);
    assert!(
        viewers
            .iter()
            .all(|(_, frame, _, _)| Arc::ptr_eq(frame, &viewers[0].1))
    );
    // The same score arrives twice. Only an unconditional write fans out.
    score.replace(0);
    assert_eq!(inbox.due(Instant::now()).len(), 500);
    assert!(!score.set(0));
    assert!(inbox.due(Instant::now()).is_empty());
    let (_, _, menu, private) = &viewers[0];
    // Change only the action value. This must not touch the other 499 menus,
    // and the original geometry is still valid.
    private.set(6);
    assert_eq!(
        inbox.due(Instant::now()),
        [(Key::Page(PageId(1)), Task::Render)]
    );
    let updated = menu.reader.as_ref().unwrap().read().0.unwrap();
    assert!(menu.initial.view.same(&updated.view));
    assert!(
        !menu
            .initial
            .actions
            .as_ref()
            .unwrap()
            .same(updated.actions.as_deref().unwrap())
    );
    for n in 1..=100 {
        assert!(score.set(n));
    }
    viewers.truncate(250);
    let tasks = inbox.due(Instant::now());
    assert_eq!(tasks.len(), 250);
    assert!(tasks.iter().all(|(key, task)| {
        matches!(key, Key::Hud(HudId(id)) if *id <= 250) && *task == Task::Render
    }));
    let old = Arc::downgrade(&viewers[0].1);
    drop(viewers);
    assert!(old.upgrade().is_none());
}

#[test]
fn host_reduced_motion_isolated_from_shared_tooltip_playback() {
    let frames = Frames::default();
    let mut atlas = forma_render::Atlas::default();
    let profile = Profile::new(96, 80);
    let panel = BoundView::new(
        Node::new("owner")
            .size(20, 20)
            .at(5, 40)
            .on_click(1usize)
            .tooltip(
                Node::new("hint")
                    .size(16, 12)
                    .bg_rgb(0x345678)
                    .animate(forma_model::Animation::fade_in().duration_ms(150)),
            ),
        None,
    )
    .unwrap();
    WorldPanelFrame::compile(
        &Engine::default(),
        &mut atlas,
        profile,
        panel.view.indexed.clone(),
    )
    .unwrap();
    atlas.seal();
    let index = atlas.index();
    let prepare = |reduced| {
        frames.find(
            Config::World {
                profile,
                palette: Default::default(),
                reduced,
            },
            Arc::clone(&panel.view),
        )
    };
    let normal = prepare(false);
    let reduced = prepare(true);
    assert!(!Arc::ptr_eq(&normal, &reduced));
    for (prepared, expected) in [(normal, Some(Duration::ZERO)), (reduced, None)] {
        let Frame::World(frame) = prepared.finish(index, &[], None).unwrap() else {
            unreachable!()
        };
        let shown = frame
            .with_hover(index, Some(frame.targets()[0].id.0))
            .unwrap()
            .unwrap();
        assert_eq!(shown.next_interaction_change(), expected);
        assert_eq!(frame.next_interaction_change(), None);
    }
}
