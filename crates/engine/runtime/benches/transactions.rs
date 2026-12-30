//! Run with cargo bench -p forma-runtime --bench transactions.
#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use criterion::Criterion;
    use forma_model::View;
    use forma_runtime::{
        Command, ConnectionId, Effects, MountId, Observable, PlayerId, Program, SessionId, Tracker,
        UpdateContext, UpdateSource, Viewer,
    };
    use std::{hint::black_box, sync::Arc};

    #[derive(Observable, Clone)]
    struct Game {
        score: u32,
        clock: u32,
        assets: Arc<[u8]>,
    }
    let program: Program<Game, (Option<u32>, bool)> = Program::new(
        || Game {
            score: 5,
            clock: 0,
            assets: vec![0; 1024 * 1024].into(),
        },
        |tx, (next, back), _| {
            if let Some(value) = next {
                tx.set_score(value);
            }
            if back {
                Effects::from(Command::Back)
            } else {
                Effects::none()
            }
        },
    )
    .screen("game", |_| View::from("game"));
    let store = program.store();
    let event = UpdateContext::Mounted {
        viewer: Viewer {
            player: PlayerId(1),
            connection: ConnectionId(1),
        },
        surface: "game".into(),
        mount: MountId(1),
        session: SessionId(1),
        source: UpdateSource::Input,
    };
    let mut criterion = Criterion::default().configure_from_args();
    for (name, msg) in [
        ("command", (None, true)),
        ("equal score", (Some(5), true)),
        ("changed score", (Some(6), true)),
        ("read only without commands", (None, false)),
        ("equal score without commands", (Some(5), false)),
        ("changed score without commands", (Some(6), false)),
    ] {
        criterion.bench_function(name, |b| {
            b.iter(|| black_box(store.stage(&program, black_box(msg), event.clone())))
        });
    }
    criterion.bench_function("track three fields", |b| {
        b.iter(|| {
            let tracker = Tracker::default();
            let state = tracker.read(black_box(store.model()));
            black_box((state.score(), state.clock(), state.assets().len()));
            black_box(tracker.finish())
        })
    });
    criterion.final_summary();
}

#[cfg(target_arch = "wasm32")]
fn main() {}
