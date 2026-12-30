use super::*;
use crate::{PageId, schedule::Task};
use std::time::Instant;

#[test]
fn a_rejected_frame_never_commits_a_model_replacement() {
    let state = State::new(Store::new(1));
    let result = state.try_update_checked(
        |_| Ok((Some(Store::new(2)), ())),
        || Err(crate::Error::Expired),
    );
    assert!(matches!(result, Err(crate::Error::Expired)));
    assert_eq!(state.read(|s| *s.model()), 1);
}

#[test]
fn concurrent_writes_reject_stale_commands_and_replacements() {
    for replacement in [None, Some(Store::new(2))] {
        let state = State::new(Store::new(1));
        let update = state.try_update_checked(
            |snapshot| {
                assert!(state.value.try_lock().is_ok());
                state.replace(Store::new(3));
                assert_eq!(*snapshot.model(), 1);
                Ok((replacement, "command based on 1"))
            },
            || panic!("stale update must not publish a frame"),
        );
        assert!(matches!(update, Err(crate::Error::Expired)));
        assert_eq!(state.read(|s| *s.model()), 3);
    }
}

#[test]
fn equal_publications_preserve_the_snapshot_and_replace_still_forces_a_refresh() {
    let inbox = Arc::new(Inbox::default());
    let key = Key::Page(PageId(1));
    let state = State::new(1);
    let view = state.bind(|_| Node::<()>::new("score"));
    let (initial, observed) = view.observe(None);
    initial.unwrap();
    let _subscription = observed.subscribe(key, &inbox).unwrap();
    let current = Arc::clone(&lock(&state.value));
    assert!(!state.set(1));
    assert!(Arc::ptr_eq(&current, &lock(&state.value)));
    assert!(inbox.due(Instant::now()).is_empty());
    assert!(state.set(2));
    assert!(!state.set(2));
    assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
    state.replace(2);
    assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
}

#[test]
fn a_publication_during_the_first_read_is_retried_without_a_temporary_subscription() {
    let inbox = Arc::new(Inbox::default());
    let key = Key::Page(PageId(1));
    let state = State::new(0_u32);
    let writer = state.clone();
    let view = state.bind(move |n| {
        writer.set(1);
        Node::<()>::new(n.to_string())
    });
    let (initial, observed) = view.observe(None);
    assert_eq!(initial.unwrap().view.key, "0");
    assert!(lock(&state.listeners.groups).is_empty());
    let mut watch = observed.subscribe(key, &inbox);
    assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
    let (next, observed) = view.observe(None);
    observed.install(key, &inbox, &mut watch);
    assert_eq!(next.unwrap().view.key, "1");
    assert!(inbox.due(Instant::now()).is_empty());
}

#[test]
fn a_branch_change_during_composition_cannot_miss_a_publication() {
    use forma_runtime::{Program, Tracker};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Clone, Default, forma_runtime::Observable)]
    struct Game {
        score: u32,
        clock: u32,
    }
    let program: Program<Game, bool> = Program::new(Game::default, |tx, score, _| {
        if score {
            tx.set_score(tx.score() + 1);
        } else {
            tx.set_clock(tx.clock() + 1);
        }
    });
    let state = State::new(program.store());
    let publish = |score| {
        state
            .try_update(|old| {
                let mut next = old.clone();
                let _ = next.update(&program, score)?;
                Ok((Some(next), ()))
            })
            .unwrap();
    };
    let inbox = Arc::new(Inbox::default());
    let key = Key::Page(PageId(1));
    let step = AtomicUsize::new(0);
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let during = Arc::clone(&barrier);
    let binding = state.bind_snapshot(move |store, placement| {
        let tracker = Tracker::default();
        let read = tracker.read(store.model());
        let value = match step.fetch_add(1, Ordering::Relaxed) {
            0 => read.score(),
            1 => {
                let _ = read.clock();
                return Err(EngineError::InvalidState("rejected branch"));
            }
            2 => {
                during.wait();
                during.wait();
                read.clock()
            }
            _ => read.clock(),
        };
        let mut view = BoundView::new(Node::<()>::text("value", value.to_string()), placement)?;
        view.dependencies = tracker.finish();
        Ok(view)
    });
    let read = || {
        let (view, observed) = binding.observe(None);
        view.unwrap();
        observed
    };
    let mut watch = read().subscribe(key, &inbox);
    // A discarded read, including a stale error, cannot change the subscription.
    assert!(binding.observe(None).0.is_err());
    publish(false);
    assert!(inbox.due(Instant::now()).is_empty());
    publish(true);
    assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
    std::thread::scope(|scope| {
        let reader = scope.spawn(read);
        barrier.wait();
        publish(false);
        barrier.wait();
        reader.join().unwrap().install(key, &inbox, &mut watch);
    });
    assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
    read().install(key, &inbox, &mut watch);
    publish(true);
    assert!(inbox.due(Instant::now()).is_empty());
    publish(false);
    assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
    drop(watch);
    publish(false);
    assert!(lock(&state.listeners.groups).is_empty());
    assert!(inbox.due(Instant::now()).is_empty());
}

#[test]
fn model_independent_branches_leave_the_group_and_can_rejoin_after_a_local_change() {
    use std::sync::atomic::AtomicBool;
    let show_value = Arc::new(AtomicBool::new(false));
    let local = Arc::clone(&show_value);
    let state = State::new(0_u32);
    let view = state.bind_snapshot(move |snapshot, placement| {
        let tracker = forma_runtime::Tracker::default();
        let model = tracker.read(snapshot.as_ref());
        let label = if local.load(Ordering::Relaxed) {
            model.model().to_string()
        } else {
            "hidden".into()
        };
        let mut view = BoundView::new(Node::<()>::new(label), placement)?;
        view.dependencies = tracker.finish();
        Ok(view)
    });
    let inbox = Arc::new(Inbox::default());
    let key = Key::Page(PageId(1));
    let observe = || {
        let (view, observed) = view.observe(None);
        view.unwrap();
        observed
    };
    let mut watch = observe().subscribe(key, &inbox);
    assert!(watch.is_none());
    assert!(lock(&state.listeners.groups).is_empty());
    state.set(1);
    assert!(inbox.due(Instant::now()).is_empty());
    show_value.store(true, Ordering::Relaxed);
    let starting = observe();
    state.set(2);
    starting.install(key, &inbox, &mut watch);
    assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
    state.set(3);
    show_value.store(false, Ordering::Relaxed);
    observe().install(key, &inbox, &mut watch);
    assert!(inbox.due(Instant::now()).is_empty());
    state.set(4);
    assert!(lock(&state.listeners.groups).is_empty());
    show_value.store(true, Ordering::Relaxed);
    observe().install(key, &inbox, &mut watch);
    state.set(5);
    assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
}

#[test]
fn competing_equal_writers_publish_once() {
    let state = State::new(0);
    let start = std::sync::Barrier::new(8);
    let writes = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    state.set(1)
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .filter(|changed| *changed)
            .count()
    });
    assert_eq!(writes, 1);
    assert_eq!(state.read(|n| *n), 1);
}

#[test]
fn writes_coalesce_per_inbox_and_private_refresh_stays_local() {
    let first = Arc::new(Inbox::default());
    let second = Arc::new(Inbox::default());
    let state = State::new(0_u32);
    let view = state.bind(|_| Node::<()>::new("demo"));
    let keys = (1..=500).map(|i| Key::Page(PageId(i))).collect::<Vec<_>>();
    let subscribers: Vec<_> = keys
        .iter()
        .map(|k| {
            let (view, observed) = view.observe(None);
            view.unwrap();
            observed.subscribe(*k, &first).unwrap()
        })
        .collect();
    assert!(
        subscribers
            .iter()
            .all(|sub| { std::ptr::eq(sub.fields(), subscribers[0].fields()) })
    );
    let (view, observed) = view.observe(None);
    view.unwrap();
    let _independent = observed.subscribe(keys[0], &second).unwrap();
    assert_eq!(lock(&state.listeners.groups).len(), 2);
    for i in 0..100 {
        state.set(i);
    }
    assert_eq!(first.due(Instant::now()).len(), 500);
    assert_eq!(second.due(Instant::now()), [(keys[0], Task::Render)]);
    first.schedule(keys[0], Task::Render, Instant::now());
    assert_eq!(first.due(Instant::now()), [(keys[0], Task::Render)]);
    assert!(second.due(Instant::now()).is_empty());
    state.set(101);
    drop(subscribers);
    assert!(first.due(Instant::now()).is_empty());
}
