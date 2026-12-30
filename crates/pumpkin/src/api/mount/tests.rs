use super::*;
use crate::{
    Hud, HudId,
    api::{prepare::Frames, spec::Document},
    lock,
    schedule::Inbox,
};
use forma_model::Node;
use forma_render::GlyphIndex;
use std::sync::Mutex;

fn live_mount(inbox: &Arc<Inbox>) -> Mount {
    let key = Key::Hud(HudId(1));
    let (surface, feed) = Hud::new(Node::new("hud")).prepare(key, inbox).unwrap();
    let mut mount = Mount::new(key, surface, feed, None).unwrap();
    mount.phase.begin(Instant::now()).unwrap();
    mount.phase.presented().unwrap();
    mount
}

fn view(width: u16) -> Arc<Declaration> {
    Arc::new(Declaration::new(Node::new("panel").size(width, 20).into()))
}

#[test]
fn a_reentrant_handle_can_invalidate_a_reader_before_layout() {
    let inbox = Arc::new(Inbox::default());
    let slot = Arc::new(Mutex::new(live_mount(&inbox)));
    let weak = Arc::downgrade(&slot);
    let interrupted = Arc::clone(&inbox);
    lock(&slot).reader = Some(Arc::new(move || {
        let slot = weak.upgrade().unwrap();
        slot.try_lock().unwrap().interrupt(&interrupted);
        Ok(Document {
            post_effects: Default::default(),
            publication: None,
            view: view(10),
            actions: None,
        })
    }));
    assert!(matches!(
        Mount::read(&slot, lock(&slot), &inbox),
        Err(Error::Expired)
    ));
    lock(&slot).reader = Some(Arc::new(|| {
        Ok(Document {
            post_effects: Default::default(),
            publication: None,
            view: view(20),
            actions: None,
        })
    }));
    let (_guard, doc) = Mount::read(&slot, lock(&slot), &inbox).unwrap();
    assert!(doc.unwrap().view.same(&view(20)));
}

#[test]
fn a_fixed_binding_keeps_its_subscription_across_repeated_reads() {
    use crate::{State, schedule::Task};
    let state = State::new(0_u32);
    let hud = Hud::new(state.bind(|n| Node::new(n.to_string())));
    let inbox = Arc::new(Inbox::default());
    let key = Key::Hud(HudId(7));
    let (surface, feed) = hud.prepare(key, &inbox).unwrap();
    let slot = Mutex::new(Mount::new(key, surface, feed, None).unwrap());
    for value in 1..=4 {
        assert!(state.set(value));
        assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
        let (mount, doc) = Mount::read(&slot, lock(&slot), &inbox).unwrap();
        assert_eq!(doc.unwrap().view.children[0].key, value.to_string());
        assert!(mount.subscription.is_some());
        assert!(inbox.due(Instant::now()).is_empty());
    }
    drop(slot);
    assert!(state.set(5));
    assert!(inbox.due(Instant::now()).is_empty());
}

#[test]
fn a_failed_branch_can_recover_when_only_the_new_field_changes() {
    use crate::{State, declaration::BoundView};
    use forma_runtime::{Program, Tracker};

    #[derive(Clone, Default, forma_runtime::Observable)]
    struct Game {
        show_clock: bool,
        score: u32,
        clock: u32,
    }
    enum Change {
        Switch,
        Score,
        Tick,
    }
    let app = Arc::new(Program::new(Game::default, |tx, change, _| {
        match change {
            Change::Switch => tx.set_show_clock(true),
            Change::Score => tx.set_score(tx.score() + 1),
            Change::Tick => tx.set_clock(tx.clock() + 1),
        };
    }));
    for concurrent in [false, true] {
        let state = State::new(app.store());
        let publish = {
            let state = state.clone();
            let app = Arc::clone(&app);
            move |change| {
                state
                    .try_update(|previous| {
                        let mut next = previous.clone();
                        let _ = next.update(&app, change)?;
                        Ok((Some(next), ()))
                    })
                    .unwrap();
            }
        };
        let repair = publish.clone();
        let hud = Hud::new(state.bind_snapshot(move |store, placement| {
            let tracker = Tracker::default();
            let game = tracker.read(store.model());
            let value = if *game.show_clock() {
                if *game.clock() == 0 {
                    if concurrent {
                        repair(Change::Tick);
                    }
                    return Err(forma_model::EngineError::InvalidState("clock not ready"));
                }
                game.clock()
            } else {
                game.score()
            };
            let mut view = BoundView::new(Node::new(value.to_string()), placement)?;
            view.dependencies = tracker.finish();
            Ok(view)
        }));
        let key = Key::Hud(HudId(1));
        let inbox = Arc::new(Inbox::default());
        let (surface, feed) = hud.prepare(key, &inbox).unwrap();
        let slot = Mutex::new(Mount::new(key, surface, feed, None).unwrap());
        let due = || inbox.due(Instant::now());
        publish(Change::Switch);
        assert_eq!(due(), [(key, Task::Render)]);
        assert!(matches!(
            Mount::read(&slot, lock(&slot), &inbox),
            Err(Error::Engine(forma_model::EngineError::InvalidState(
                "clock not ready"
            )))
        ));
        if !concurrent {
            assert!(due().is_empty());
            publish(Change::Tick);
        }
        assert_eq!(due(), [(key, Task::Render)]);
        let (guard, doc) = Mount::read(&slot, lock(&slot), &inbox).unwrap();
        drop(guard);
        assert_eq!(doc.unwrap().view.children[0].key, "1");
        publish(Change::Score);
        assert!(due().is_empty());
        publish(Change::Tick);
        assert_eq!(due(), [(key, Task::Render)]);
    }
}

#[test]
fn a_late_read_of_the_same_snapshot_cannot_revert_the_newer_subscription() {
    use crate::{State, declaration::BoundView};
    use forma_runtime::{Program, Tracker};
    use std::sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Default, Clone, forma_runtime::Observable)]
    struct Game {
        score: u32,
        clock: u32,
    }
    let app: Program<Game, bool> = Program::new(Game::default, |tx, tick, _| {
        if tick {
            tx.set_clock(tx.clock() + 1);
        } else {
            tx.set_score(tx.score() + 1);
        }
    });
    let state = State::new(app.store());
    let calls = AtomicUsize::new(0);
    let gate = Arc::new(Barrier::new(2));
    let delayed = Arc::clone(&gate);
    let hud = Hud::new(state.bind_snapshot(move |store, placement| {
        let tracker = Tracker::default();
        let model = tracker.read(store.model());
        // Two local presentations can select different fields without a model write.
        let value = match calls.fetch_add(1, Ordering::Relaxed) {
            0 => model.score(),
            late @ (1 | 3) => {
                delayed.wait();
                delayed.wait();
                if late == 3 {
                    return Err(forma_model::EngineError::InvalidState("stale failure"));
                }
                model.score()
            }
            _ => model.clock(),
        };
        let mut view = BoundView::new(Node::text("value", value.to_string()), placement)?;
        view.dependencies = tracker.finish();
        Ok(view)
    }));
    let key = Key::Hud(HudId(1));
    let inbox = Arc::new(Inbox::default());
    let (surface, feed) = hud.prepare(key, &inbox).unwrap();
    let slot = Mutex::new(Mount::new(key, surface, feed, None).unwrap());
    let send = |tick| {
        state
            .try_update(|previous| {
                let mut next = previous.clone();
                let _ = next.update(&app, tick)?;
                Ok((Some(next), ()))
            })
            .unwrap();
        inbox.due(Instant::now())
    };
    // Neither an old value nor a late failure can widen the clock subscription.
    for _ in 0..2 {
        std::thread::scope(|scope| {
            let late = scope.spawn(|| Mount::read(&slot, lock(&slot), &inbox).map(drop));
            gate.wait();
            let current = Mount::read(&slot, lock(&slot), &inbox).map(drop);
            gate.wait();
            current.unwrap();
            assert!(matches!(late.join().unwrap(), Err(Error::Expired)));
        });
        assert!(send(false).is_empty());
    }
    assert_eq!(send(true), [(key, Task::Render)]);
}

#[test]
fn a_pending_frame_survives_directory_eviction_but_not_a_new_declaration() {
    let inbox = Arc::new(Inbox::default());
    let mut mount = live_mount(&inbox);
    let config = Config::from(&mount.surface);
    let frames = Frames::default();
    let original = view(10);
    let frame = frames.find(config.clone(), Arc::clone(&original));
    frame.finish(&GlyphIndex::default(), &[], None).unwrap();
    mount.pending = Some(Pending {
        frame: Arc::clone(&frame),
        _actions: None,
        _completion: Arc::new(crate::schedule::Subscribers::new(&inbox)).subscribe(mount.key),
    });
    // Fill the same bucket with unequal declarations and keep them live.
    let _other_frames: Vec<_> = (11..20)
        .map(|width| {
            let mut other = view(width);
            Arc::get_mut(&mut other).unwrap().fingerprint = original.fingerprint;
            frames.find(config.clone(), other)
        })
        .collect();
    assert!(!Arc::ptr_eq(&frame, &frames.find(config.clone(), view(10))));
    let selected = mount.select_frame(&frames, &config, &view(10));
    assert!(Arc::ptr_eq(&frame, &selected));
    assert!(selected.ready());
    assert_eq!(mount.superseded, 0);
    mount.pending = Some(Pending {
        frame: selected,
        _actions: None,
        _completion: Arc::new(crate::schedule::Subscribers::new(&inbox)).subscribe(mount.key),
    });
    let changed = mount.select_frame(&frames, &config, &view(25));
    assert!(!Arc::ptr_eq(&changed, &frame));
    assert_eq!(mount.superseded, 1);
    assert!(mount.pending.is_none());
}

#[test]
fn waiting_for_a_static_frame_cancels_only_the_old_animation() {
    let inbox = Arc::new(Inbox::default());
    let mut mount = live_mount(&inbox);
    mount.target = Some(view(10));
    let now = Instant::now();
    inbox.schedule(mount.key, Task::Animation, now);
    inbox.schedule(mount.key, Task::Wake, now);
    let frame = Frames::default().find(Config::from(&mount.surface), view(20));
    let group = Arc::new(crate::schedule::Subscribers::new(&inbox));
    let pending = Pending {
        frame,
        _actions: None,
        _completion: group.subscribe(mount.key),
    };
    mount.wait_for_frame(&inbox, pending);
    assert!(mount.target.is_none());
    assert_eq!(inbox.due(now), [(mount.key, Task::Wake)]);
    group.wake();
    assert_eq!(inbox.due(now), [(mount.key, Task::Render)]);
    mount.suspend();
    group.wake();
    assert!(inbox.due(now).is_empty());
}

#[test]
fn interrupt_releases_the_deferred_frame_and_preserves_the_wake_timer() {
    let inbox = Arc::new(Inbox::default());
    let mut mount = live_mount(&inbox);
    let frames = Frames::default();
    let frame = frames.find(Config::from(&mount.surface), view(10));
    let weak = Arc::downgrade(&frame);
    mount.pending = Some(Pending {
        frame,
        _actions: None,
        _completion: Arc::new(crate::schedule::Subscribers::new(&inbox)).subscribe(mount.key),
    });
    mount.superseded = 1;
    let now = Instant::now();
    for task in [Task::Render, Task::Animation, Task::Wake] {
        inbox.schedule(mount.key, task, now);
    }
    mount.interrupt(&inbox);
    assert!(weak.upgrade().is_none());
    assert_eq!(mount.superseded, 0);
    assert_eq!(inbox.due(now), [(mount.key, Task::Wake)]);
}

#[test]
fn snapshot_dialog_reads_the_latest_content_once_after_waiting_for_resources() {
    use crate::{Page, PageId, State};
    let inbox = Arc::new(Inbox::default());
    let key = Key::Page(PageId(4));
    let state = State::new(1_u8);
    let page = Page::native_dialog(
        forma_model::NativeDialogMode::Snapshot,
        state.bind(|n| Node::new(n.to_string()).on_click(*n)).once(),
    )
    .on_action(|_, _| Ok(()));
    let (surface, feed) = page.prepare(key, &inbox).unwrap();
    assert_eq!(feed.initial.view.key, "1");
    let slot = Mutex::new(Mount::new(key, surface, feed, None).unwrap());
    state.set(2);
    let (mount, latest) = Mount::read(&slot, lock(&slot), &inbox).unwrap();
    let mount = Mount::freeze_native(&slot, mount).unwrap();
    assert_eq!(latest.unwrap().view.key, "2");
    assert!(mount.reader.is_none());
    state.set(3);
    assert!(inbox.due(Instant::now()).is_empty());
}

#[test]
fn form_builder_is_validated_once_when_the_mount_is_ready() {
    use crate::{Page, PageId};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let key = Key::Page(PageId(5));
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    let fields = move || {
        count.fetch_add(1, Ordering::Relaxed);
        Ok(forma_model::NativeForm::new("Ready").toggle("enabled", "Enable", true))
    };
    let page = Page::deferred_form(fields, true, false).on_action(|_, _| Ok(()));
    let (surface, feed) = page.prepare(key, &Arc::default()).unwrap();
    let slot = Mutex::new(Mount::new(key, surface, feed, None).unwrap());
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let mount = Mount::freeze_native(&slot, lock(&slot)).unwrap();
    let mount = Mount::freeze_native(&slot, mount).unwrap();
    assert!(matches!(
        mount.surface,
        Surface::NativeForm(crate::api::spec::FormSource::Ready(_))
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}
