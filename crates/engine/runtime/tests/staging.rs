//! A custom host can stage messages using only public runtime APIs.
use forma_model::{EngineError, Node, View};
use forma_runtime::{
    Command, ConnectionId, Effects, MountId, PlayerId, Program, SessionId, UpdateContext,
    UpdateSource, Viewer,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn event(connection: u64, mount: u64) -> UpdateContext {
    UpdateContext::Mounted {
        viewer: Viewer {
            player: PlayerId(1),
            connection: ConnectionId(connection),
        },
        surface: "lobby".into(),
        session: SessionId(3),
        mount: MountId(mount),
        source: UpdateSource::Input,
    }
}

#[test]
fn identity_changes_on_reopen_and_reconnect_even_when_restoring_one_session() {
    let original = event(1, 1).window().unwrap();
    assert_eq!(original, event(1, 1).window().unwrap());
    assert_ne!(original, event(1, 2).window().unwrap());
    assert_ne!(original, event(2, 1).window().unwrap());
    assert!(UpdateContext::Direct.window().is_none());
}

struct Counted {
    copies: Arc<AtomicUsize>,
    total: u32,
}

impl PartialEq for Counted {
    fn eq(&self, other: &Self) -> bool {
        self.total == other.total
    }
}

impl Clone for Counted {
    fn clone(&self) -> Self {
        self.copies.fetch_add(1, Ordering::Relaxed);
        Self {
            copies: Arc::clone(&self.copies),
            total: self.total,
        }
    }
}

#[test]
fn conditional_replacement_preserves_commands_and_moves_the_new_model() {
    let app: Program<Counted, u32, bool> = Program::new(
        || Counted {
            copies: Arc::default(),
            total: 5,
        },
        |model, total, _| {
            let next = Counted {
                copies: Arc::clone(&model.read().copies),
                total,
            };
            Command::External(model.set(next))
        },
    )
    .screen("lobby", |_| View::from_node(Node::new("panel")));
    let mut current = app.store();
    let same = current.stage(&app, 5, event(1, 1)).unwrap();
    assert!(same.store.is_none());
    assert!(matches!(
        same.effects.into_iter().next(),
        Some(Command::External(false))
    ));
    let changed = current.stage(&app, 6, event(1, 1)).unwrap();
    let next = changed.store.unwrap();
    assert_eq!((next.model().total, next.revision()), (6, 1));
    assert_eq!((current.model().total, current.revision()), (5, 0));
    assert_eq!(current.model().copies.load(Ordering::Relaxed), 0);
    let _ = current.update(&app, 6).unwrap();
    let _ = current.update(&app, 6).unwrap();
    assert_eq!((current.model().total, current.revision()), (6, 1));
}

#[test]
fn conditional_replacement_compares_against_earlier_writes_in_the_batch() {
    let app = Program::<u32, ()>::new(
        || 1,
        |model, (), _| {
            model.set(2);
            assert!(!model.set(2));
            assert!(model.set(3));
            model.set(*model.read() + 1);
        },
    )
    .screen("lobby", |_| View::from("lobby"));
    let store = app.store();
    let next = store.stage(&app, (), event(1, 1)).unwrap().store.unwrap();
    assert_eq!((*next.model(), next.revision()), (4, 1));
}

#[test]
fn read_only_commands_keep_the_snapshot_and_writes_detach_once() {
    #[derive(Clone)]
    enum Msg {
        Inspect,
        Add,
        Invalid,
    }
    let app: Program<Counted, Msg, u32> = Program::new(
        || Counted {
            copies: Arc::default(),
            total: 5,
        },
        |model, msg, _| {
            match msg {
                Msg::Inspect => {}
                Msg::Add => {
                    model.edit(|s| s.total += 1);
                    model.edit(|s| s.total += 2);
                }
                Msg::Invalid => {
                    model.edit(|s| s.total = 100);
                    return Effects::from(Command::External(100))
                        .then(Command::Back)
                        .then(Command::ClosePage);
                }
            }
            Effects::from(Command::External(model.read().total))
        },
    )
    .screen("lobby", |_| View::from_node(Node::new("panel")));

    let mut current = app.store();
    let read = current.stage(&app, Msg::Inspect, event(1, 1)).unwrap();
    assert!(read.store.is_none());
    assert!(matches!(
        read.effects.into_iter().next(),
        Some(Command::External(5))
    ));
    assert_eq!(current.model().copies.load(Ordering::Relaxed), 0);

    let write = current.stage(&app, Msg::Add, event(1, 1)).unwrap();
    let next = write.store.unwrap();
    assert_eq!(next.model().total, 8);
    assert_eq!(next.revision(), 1);
    assert_eq!(current.model().copies.load(Ordering::Relaxed), 1);
    assert!(matches!(
        write.effects.into_iter().next(),
        Some(Command::External(8))
    ));

    assert!(matches!(
        current.stage(&app, Msg::Invalid, event(1, 1)),
        Err(EngineError::InvalidState(_))
    ));
    assert_eq!((current.model().total, current.revision()), (5, 0));
    let _ = current.update(&app, Msg::Inspect).unwrap();
    assert_eq!(current.revision(), 0);
    let _ = current.update(&app, Msg::Add).unwrap();
    assert_eq!((current.model().total, current.revision()), (8, 1));
    assert_eq!(current.model().copies.load(Ordering::Relaxed), 2);
}

#[test]
fn commands_preserve_the_revision_and_direct_stores_support_non_clone_models() {
    let app = Program::<u32, ()>::new(|| 0, |_, (), _| Command::Back)
        .screen("lobby", |_| View::from_node(Node::new("panel")));
    let store = app.store();
    assert!(store.stage(&app, (), UpdateContext::Direct).is_err());
    assert!(store.stage(&app, (), event(1, 1)).unwrap().store.is_none());

    struct Local(u32);
    let local = Program::<Local, ()>::new(|| Local(0), |s, (), _| s.edit(|v| v.0 += 1));
    let mut store = local.store();
    let _ = store.update(&local, ()).unwrap();
    assert_eq!(store.model().0, 1);
}

#[test]
fn shared_world_event_cannot_open_a_personal_page() {
    use forma_runtime::{WorldScope, world};
    let app: Program<u32, ()> = Program::new(
        || 0,
        |n, (), _| {
            n.set(*n.read() + 1);
            Effects::from(Command::OpenPage("settings".into()))
        },
    )
    .world("shop", |_| world::item("diamond"))
    .screen("settings", |_| View::from("settings"));
    let store = app.store();
    let event = |scope| UpdateContext::World {
        surface: "shop".into(),
        mount: MountId(1),
        source: UpdateSource::Animation,
        scope,
    };
    assert!(store.stage(&app, (), event(WorldScope::Shared)).is_err());
    assert!(store.stage(&app, (), event(WorldScope::Group(2))).is_err());
    assert_eq!(*store.model(), 0);
    let viewer = Viewer {
        player: PlayerId(3),
        connection: ConnectionId(4),
    };
    assert!(
        store
            .stage(&app, (), event(WorldScope::Personal(viewer)))
            .is_ok()
    );
    let app = app.on_world_animation(|_, _| Some(()));
    for (source, accepted) in [
        (UpdateSource::AnimationTimer, false),
        (UpdateSource::Timer, true),
    ] {
        let context = UpdateContext::World {
            surface: "shop".into(),
            mount: MountId(1),
            scope: WorldScope::Personal(viewer),
            source,
        };
        assert_eq!(store.stage(&app, (), context).is_ok(), accepted);
    }
}

#[test]
fn actorless_events_cannot_modify_an_observers_animation_requests() {
    use forma_runtime::{WorldScope, world};
    let app: Program<u32, ()> = Program::new(
        || 0,
        |value, (), _| {
            value.set(*value.read() + 1);
            Command::Animation(
                forma_model::AnimationId(forma_model::NodeId::new("row")),
                forma_model::AnimationCommand::Replay,
            )
        },
    )
    .world("shop", |_| world::item("diamond"));
    let store = app.store();
    for scope in [WorldScope::Shared, WorldScope::Group(1)] {
        let context = UpdateContext::World {
            surface: "shop".into(),
            mount: MountId(42),
            scope,
            source: UpdateSource::Animation,
        };
        assert!(store.stage(&app, (), context).is_err());
    }
    assert_eq!(*store.model(), 0);
}

#[test]
fn input_admission_follows_the_event_source_for_world_hosts() {
    use forma_runtime::{WorldScope, world};
    let app = Program::new(
        || 0,
        |tx, n: u32, _| {
            tx.set(n);
        },
    )
    .world("board", |_| world::item("stone").on_press(1))
    .admit_input(|_, ctx, _| ctx.viewer().is_some_and(|v| v.player == PlayerId(2)));
    let store = app.store();
    let viewer = event(1, 1).viewer().unwrap();
    let scoped = |source| UpdateContext::World {
        surface: "board".into(),
        mount: MountId(1),
        source,
        scope: WorldScope::Personal(viewer),
    };
    let mounted = UpdateContext::Mounted {
        viewer,
        surface: "board".into(),
        mount: MountId(1),
        session: SessionId(1),
        source: UpdateSource::Input,
    };
    for context in [mounted, scoped(UpdateSource::Input)] {
        assert!(matches!(
            store.stage(&app, 1, context),
            Err(EngineError::InvalidState("input rejected by application"))
        ));
    }
    for source in [
        UpdateSource::Timer,
        UpdateSource::Animation,
        UpdateSource::AnimationTimer,
    ] {
        let next = store.stage(&app, 2, scoped(source)).unwrap().store.unwrap();
        assert_eq!(*next.model(), 2);
    }
}

#[test]
fn admission_precedes_the_reducer_and_reads_the_latest_model() {
    let program: Program<u32, u32> = Program::new(
        || 0,
        |state, value, _| {
            state.set(*state.read() + value);
        },
    )
    .screen("lobby", |_| View::from("lobby"))
    .admit_input(|state, _, value| *state + *value <= 1);
    let store = program.store();
    let next = store
        .stage(&program, 1, event(1, 1))
        .unwrap()
        .store
        .unwrap();
    assert!(next.stage(&program, 1, event(2, 1)).is_err());
    assert_eq!(*next.model(), 1);
}

#[derive(Clone, Default, forma_runtime::Observable)]
struct Match {
    north: u32,
    south: u32,
    #[observable(replace)]
    payload: Payload,
}

#[derive(Clone, Default)]
struct Payload;

#[test]
fn transaction_size_is_independent_of_the_model() {
    use forma_runtime::Transaction;
    assert_eq!(
        size_of::<Transaction<'_, u8>>(),
        size_of::<Transaction<'_, [u8; 1024 * 1024]>>()
    );
}

#[test]
fn derived_fields_across_the_inline_boundary_remain_independent() {
    macro_rules! wide_model {
        ($($field:ident),*) => {
            #[derive(Clone, Default, forma_runtime::Observable)]
            struct Wide {
                $($field: u8,)*
                extra: u8,
            }
            fn check_inline(state: forma_runtime::Read<'_, Wide>) {
                $(assert_eq!(*state.$field(), 0);)*
            }
        };
    }
    wide_model!(
        f00, f01, f02, f03, f04, f05, f06, f07, f08, f09, f10, f11, f12, f13, f14, f15, f16, f17,
        f18, f19, f20, f21, f22, f23, f24, f25, f26, f27, f28, f29, f30, f31, f32, f33, f34, f35,
        f36, f37, f38, f39, f40, f41, f42, f43, f44, f45, f46, f47, f48, f49, f50, f51, f52, f53,
        f54, f55, f56, f57, f58, f59, f60, f61, f62, f63
    );
    let app: Program<Wide, bool> = Program::new(Wide::default, |tx, restore, _| {
        tx.set_extra(1);
        if restore {
            tx.set_extra(0);
            tx.set_f63(1);
        }
    })
    .screen("lobby", |_| View::from("lobby"));
    let store = app.store();
    let tracker = forma_runtime::Tracker::default();
    let _ = tracker.read(store.model()).extra();
    let extra = tracker.finish();
    let tracker = forma_runtime::Tracker::default();
    check_inline(tracker.read(store.model()));
    let inline = tracker.finish();
    for restore in [false, true] {
        let next = store
            .stage(&app, restore, event(1, 1))
            .unwrap()
            .store
            .unwrap();
        assert_eq!(next.unchanged_since(0, &extra), restore);
        assert_eq!(next.unchanged_since(0, &inline), !restore);
        assert!(next.unchanged_since(1, &extra));
        assert!(!next.unchanged_since(u64::MAX, &extra));
    }
}

#[test]
fn surface_helpers_forward_the_tracker_through_deferred_builders() {
    use forma_runtime::{Session, Tracker, world};
    #[derive(Default, forma_runtime::Observable)]
    struct Board {
        open: bool,
        clock: u32,
    }
    let app = Program::new(Board::default, |tx, open: bool, _| {
        if open {
            tx.set_open(true);
        } else {
            tx.set_clock(tx.clock() + 1);
        }
    })
    .screen("panel", |state| {
        View::compose(move |ctx| Ok(ctx.node().enabled(*state.open())))
    })
    .world("board", |state| {
        world::for_viewer(move |_| world::item("stone").visible(*state.open()))
    })
    .native_form(
        "form",
        |state| forma_model::NativeForm::new("Board").toggle("open", "Open", *state.open()),
        |_| true,
    );
    let mut store = app.store();
    let session = Session::default();
    let viewer = event(1, 1).viewer().unwrap();
    let panel = app.surface("panel").unwrap();
    let world = app.surface("board").unwrap();
    let form = app.surface("form").unwrap();
    let screen_reads = Tracker::default();
    let _ = panel
        .resolve(screen_reads.read(store.model()), app.appearance(), &session)
        .unwrap();
    let world_reads = Tracker::default();
    let _ = world
        .world_view(world_reads.read(store.model()))
        .unwrap()
        .bounds_for(viewer);
    let form_reads = Tracker::default();
    let closed = form.fields(form_reads.read(store.model())).unwrap();
    let reads = [screen_reads, world_reads, form_reads].map(Tracker::finish);
    for open in [false, true] {
        let _ = store.update(&app, open).unwrap();
        for fields in &reads {
            assert_eq!(fields.intersects(store.changes()), open);
        }
    }
    let _ = panel
        .compose(store.model(), app.appearance(), &session)
        .unwrap();
    assert_ne!(
        closed,
        form.fields_for(store.model(), Some(viewer)).unwrap()
    );
}

#[test]
fn whole_model_reads_subscribe_to_all_changes_but_unused_handles_stay_idle() {
    use forma_runtime::Tracker;
    let app: Program<Match, ()> = Program::new(Match::default, |tx, (), _| {
        tx.set_south(1);
    });
    let mut store = app.store();
    let all = Tracker::default();
    let direct = Tracker::default();
    let unused = Tracker::default();
    let _ = unused.read(store.model());
    let read = all.read(store.model());
    let _ = read.north();
    assert_eq!(read.model().north, 0);
    let _ = read.north();
    assert_eq!(direct.read(store.model()).north, 0);
    let _ = store.update(&app, ()).unwrap();
    assert!(all.finish().intersects(store.changes()));
    assert!(direct.finish().intersects(store.changes()));
    assert!(unused.finish().is_empty());
}

#[test]
fn restoring_a_comparing_setter_never_cancels_an_explicit_invalidation() {
    #[derive(Clone, Default, PartialEq, forma_runtime::Observable)]
    struct Score {
        value: u32,
        time: u32,
    }
    let app: Program<Score, bool> = Program::new(Score::default, |tx, whole, _| {
        if whole {
            tx.edit(|state| state.value = 1);
            tx.set(Score::default());
        } else {
            tx.replace_field(Score::VALUE, 1);
            tx.set_value(0);
            tx.set_time(10);
            tx.set_time(0);
        }
    })
    .screen("lobby", |_| View::from("lobby"));
    let store = app.store();
    for whole in [false, true] {
        let next = store
            .stage(&app, whole, event(1, 1))
            .unwrap()
            .store
            .unwrap();
        assert_eq!(next.revision(), 1);
        let clock = forma_runtime::Tracker::default();
        let _ = clock.read(next.model()).time();
        assert_eq!(clock.finish().intersects(next.changes()), whole);
    }
}

#[test]
fn staged_whole_and_field_setters_can_restore_the_same_snapshot() {
    #[derive(Clone, Default, PartialEq, forma_runtime::Observable)]
    struct Game {
        score: u32,
        clock: u32,
    }
    let app: Program<Game, bool> = Program::new(Game::default, |tx, force_clock, _| {
        tx.set(Game { score: 4, clock: 7 });
        tx.set_score(0);
        tx.set_clock(0);
        if force_clock {
            tx.replace_field(Game::CLOCK, 0);
        }
        Command::Back
    })
    .screen("lobby", |_| View::from("lobby"));
    let store = app.store();
    let restored = store.stage(&app, false, event(1, 1)).unwrap();
    assert!(restored.store.is_none());
    assert!(matches!(restored.effects.as_slice(), [Command::Back]));

    let forced = store.stage(&app, true, event(1, 1)).unwrap().store.unwrap();
    let score = forma_runtime::Tracker::default();
    let clock = forma_runtime::Tracker::default();
    let _ = score.read(forced.model()).score();
    let _ = clock.read(forced.model()).clock();
    assert!(!score.finish().intersects(forced.changes()));
    assert!(clock.finish().intersects(forced.changes()));
}

#[test]
fn whole_model_comparison_is_rechecked_only_after_effective_field_changes() {
    #[derive(Clone, Default, forma_runtime::Observable)]
    struct Game {
        score: u32,
        #[observable(replace)]
        comparisons: Arc<AtomicUsize>,
    }
    impl PartialEq for Game {
        fn eq(&self, other: &Self) -> bool {
            self.comparisons.fetch_add(1, Ordering::Relaxed);
            self.score == other.score
        }
    }
    let app: Program<Game, (bool, u32)> = Program::new(Game::default, |tx, (whole, count), _| {
        if whole {
            tx.set(Game {
                score: 1,
                comparisons: Arc::clone(tx.comparisons()),
            });
        }
        for value in 1..=count {
            tx.set_score(value);
        }
    })
    .screen("lobby", |_| View::from("lobby"));
    for (whole, count, expected) in [(false, 5, 0), (true, 0, 1), (true, 1, 1), (true, 5, 2)] {
        let original = app.store();
        let next = original
            .stage(&app, (whole, count), event(1, 1))
            .unwrap()
            .store
            .unwrap();
        assert_eq!(next.model().score, count.max(1));
        assert_eq!(
            original.model().comparisons.load(Ordering::Relaxed),
            expected
        );
    }
}

#[test]
fn typed_fields_skip_restored_values_and_keep_independent_commands() {
    let app: Program<Match, bool> = Program::new(Match::default, |tx, change, _| {
        assert!(tx.set_north(1));
        assert_eq!(*tx.north(), 1);
        assert!(!tx.set_north(1));
        assert!(tx.set_north(0));
        if change {
            tx.set_south(*tx.south() + 2);
            tx.replace_payload(Payload);
        }
        Command::Back
    })
    .screen("lobby", |_| View::from("lobby"));
    let store = app.store();
    let same = store.stage(&app, false, event(1, 1)).unwrap();
    assert!(same.store.is_none());
    assert!(matches!(same.effects.as_slice(), [Command::Back]));
    let next = store.stage(&app, true, event(1, 1)).unwrap().store.unwrap();
    assert_eq!(next.model().south, 2);
    let fields = forma_runtime::Tracker::default();
    let _ = fields.read(store.model()).north();
    assert!(!fields.finish().intersects(next.changes()));
    let fields = forma_runtime::Tracker::default();
    assert_eq!(*fields.read(next.model()).field(Match::SOUTH), 2);
    assert!(fields.finish().intersects(next.changes()));
    let fields = forma_runtime::Tracker::default();
    let _ = fields.read(next.model()).payload();
    assert!(fields.finish().intersects(next.changes()));
}

#[test]
fn public_generic_accessors_work_outside_the_defining_module() {
    mod domain {
        #[derive(Default, Clone, forma_runtime::Observable)]
        pub struct Counter<T> {
            pub value: T,
            _internal: bool,
        }
    }
    use domain::{Counter, CounterRead, CounterWrite};
    let program: Program<Counter<u32>, u32> = Program::new(Counter::default, |tx, n, _| {
        tx.set_value(n);
    });
    let mut store = program.store();
    let _ = store.update(&program, 7).unwrap();
    let fields = forma_runtime::Tracker::default();
    assert_eq!(*fields.read(store.model()).value(), 7);
    assert!(fields.finish().intersects(store.changes()));
}

#[test]
fn observable_preserves_lifetimes_and_const_parameters_declared_by_the_model() {
    #[derive(forma_runtime::Observable)]
    struct Borrowed<'__read, '__tx, const N: usize> {
        r#type: &'__read str,
        pixels: &'__tx [u8; N],
    }
    let app = Program::new(
        || Borrowed {
            r#type: "day",
            pixels: &[1, 2],
        },
        |tx, (), _| {
            assert_eq!(*tx.r#type(), "day");
            tx.set_type("night");
            tx.set_pixels(&[3, 4]);
        },
    );
    let mut store = app.store();
    let _ = store.update(&app, ()).unwrap();
    let tracker = forma_runtime::Tracker::default();
    let image = tracker.read(store.model());
    assert_eq!(*image.r#type(), "night");
    assert_eq!(*image.pixels(), &[3, 4]);
    assert!(tracker.finish().intersects(store.changes()));
}

#[test]
fn recursive_fields_refer_to_the_generic_model_in_both_accessor_traits() {
    mod menu {
        #[derive(Default, Clone, PartialEq, forma_runtime::Observable)]
        pub struct Row<T> {
            pub label: T,
            pub children: Vec<Self>,
        }
    }
    use menu::{Row, RowRead, RowWrite};
    let app: Program<Row<String>, String> = Program::new(Row::default, |tx, label, _| {
        tx.set_children(vec![Row {
            label,
            children: vec![],
        }]);
        assert_eq!(tx.children().len(), 1);
    });
    let mut store = app.store();
    let _ = store.update(&app, "Audio".into()).unwrap();
    let fields = forma_runtime::Tracker::default();
    assert_eq!(fields.read(store.model()).children()[0].label, "Audio");
    assert!(fields.finish().intersects(store.changes()));
    let _ = store.update(&app, "Audio".into()).unwrap();
    assert_eq!(store.revision(), 1);
}

#[test]
fn atom_reads_can_lend_text_to_the_returned_declaration() {
    use forma_runtime::{Atom, Read, Tracker};
    fn title(state: Read<'_, Atom<String>>) -> View<'_, ()> {
        let text = state.get().as_str();
        View::compose(move |_| Ok(Node::text("title", text)))
    }
    let app = Program::new(
        || Atom(String::from("Day")),
        |tx, (), _| {
            tx.set(Atom(String::from("Night")));
        },
    )
    .screen("clock", title);
    let mut store = app.store();
    let tracker = Tracker::default();
    let _ = title(tracker.read(store.model()))
        .resolve(app.appearance())
        .unwrap();
    let _ = store.update(&app, ()).unwrap();
    assert!(tracker.finish().intersects(store.changes()));
}

#[test]
fn scalar_atoms_suppress_equal_writes() {
    use forma_runtime::Atom;
    let app: Program<Atom<u32>, u32> = Program::new(
        || Atom(4),
        |state, value, _| {
            let previous = *state.get();
            assert_eq!(state.set(Atom(value)), previous != value);
        },
    )
    .screen("lobby", |state| {
        View::from_node(Node::text("count", state.get().to_string()))
    });
    let mut store = app.store();
    let _ = store.update(&app, 4).unwrap();
    let _ = store.update(&app, 5).unwrap();
    assert_eq!(store.revision(), 1);
    assert_eq!(*store.model().get(), 5);
}

#[test]
fn private_struct_with_mixed_visibility_and_reserved_field_names() {
    #[derive(Default, Clone, forma_runtime::Observable)]
    struct Device {
        pub model: String,
        read: bool,
        field: u8,
        r#type: u32,
    }
    let program: Program<Device, ()> = Program::new(Device::default, |tx, (), _| {
        tx.set_model(String::from("portable"));
        tx.set_read(!*tx.get_read());
        tx.set_field_value(7);
        tx.set_type(12);
    });
    let mut store = program.store();
    let _ = store.update(&program, ()).unwrap();
    let tracker = forma_runtime::Tracker::default();
    let device = tracker.read(store.model());
    assert_eq!(device.get_model(), "portable");
    assert!(*device.get_read());
    assert_eq!(*device.get_field(), 7);
    assert_eq!(*device.r#type(), 12);
}

#[test]
fn conversion_field_names_leave_the_standard_conversion_traits_available() {
    #[derive(Default, forma_runtime::Observable)]
    struct Route {
        from: u8,
        into: u8,
        try_from: u8,
        try_into: u8,
    }
    let app = Program::new(Route::default, |tx, (), _| {
        tx.set_from(tx.get_from() + 1);
        tx.set_into(tx.get_into() + 2);
        tx.set_try_from(tx.get_try_from() + 3);
        tx.set_try_into(tx.get_try_into() + 4);
    });
    let mut store = app.store();
    let _ = store.update(&app, ()).unwrap();
    let route = forma_runtime::Read::from(store.model());
    assert_eq!((*route.get_from(), *route.get_into()), (1, 2));
    assert_eq!((*route.get_try_from(), *route.get_try_into()), (3, 4));
}

#[test]
fn equivalent_field_visibilities_share_accessor_traits() {
    mod domain {
        // Keep both spellings. Rustfmt normally rewrites them to the same tokens.
        #[rustfmt::skip]
        #[derive(Default, forma_runtime::Observable)]
        pub struct Board {
            pub score: u8,
            pub(crate) clock: u32,
            pub(in crate) elapsed: u32,
            pub(super) online: bool,
            pub(in super) ready: bool,
        }
    }
    use domain::{
        Board, BoardRead, BoardReadCrate, BoardReadSuper, BoardWrite, BoardWriteCrate,
        BoardWriteSuper,
    };
    let app = Program::new(Board::default, |tx, (), _| {
        tx.set_score(1);
        tx.set_clock(10);
        tx.set_elapsed(tx.clock() + 2);
        tx.set_online(true);
        tx.set_ready(*tx.online());
    });
    let mut store = app.store();
    let _ = store.update(&app, ()).unwrap();
    let board = forma_runtime::Read::from(store.model());
    assert_eq!(*board.score(), 1);
    assert_eq!(*board.elapsed(), 12);
    assert!(*board.ready());
}

#[test]
fn crate_visible_traits_and_unconditional_replacements_need_no_equality() {
    mod domain {
        #[derive(Default, forma_runtime::Observable)]
        pub(crate) struct Packet<T> {
            #[observable(replace)]
            pub(crate) field: T,
            _private: bool,
        }
    }
    use domain::{Packet, PacketRead, PacketWrite};
    #[derive(Default)]
    struct Data(u8);
    let app: Program<Packet<Data>, ()> = Program::new(Packet::default, |tx, (), _| {
        tx.replace_field_value(Data(42));
    });
    let mut store = app.store();
    let _ = store.update(&app, ()).unwrap();
    let tracker = forma_runtime::Tracker::default();
    assert_eq!(tracker.read(store.model()).get_field().0, 42);
    assert!(tracker.finish().intersects(store.changes()));
}
