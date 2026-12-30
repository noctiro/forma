//! Manual scheduling measurements. Assert counts separately from elapsed time.
use super::*;
use crate::PageId;
use forma_runtime::{
    ConnectionId, MountId, PlayerId, Program, SessionId, Tracker, UpdateContext, UpdateSource,
    Viewer,
};
use std::time::Instant;

fn measure(label: &str, inbox: &Inbox, expected: usize, mut publish: impl FnMut(u32)) {
    let mut times = Vec::with_capacity(2000);
    for i in 1..=2100 {
        let start = Instant::now();
        publish(i);
        let mut count = 0;
        inbox.dispatch_due(Instant::now(), |tasks| {
            count = std::hint::black_box(tasks).len();
        });
        let elapsed = start.elapsed();
        assert_eq!(count, expected);
        if i > 100 {
            times.push(elapsed.as_nanos());
        }
    }
    times.sort_unstable();
    eprintln!("{label}: p50={}ns p95={}ns", times[1000], times[1900]);
}

#[test]
#[ignore = "manual timing reference for a single value"]
fn measure_full_fanout() {
    for count in [1, 50, 500, 1000] {
        let inbox = Arc::new(Inbox::default());
        let state = State::new(0_u32);
        let view = state.bind(|_| Node::<()>::new("label"));
        let live: Vec<_> = (1..=count)
            .map(|id| {
                let (view, observed) = view.observe(None);
                view.unwrap();
                observed.subscribe(Key::Page(PageId(id)), &inbox).unwrap()
            })
            .collect();
        measure(&format!("{count} live mounts"), &inbox, live.len(), |i| {
            state.set(i);
        });
        measure(
            &format!("{count} live replacements"),
            &inbox,
            live.len(),
            |i| state.replace(i),
        );
    }
}

#[test]
#[ignore = "manual timing reference for staged updates and selective dispatch"]
fn measure_program_fanout() {
    #[derive(Default, Clone, forma_runtime::Observable)]
    struct Game {
        score: u32,
        clock: u32,
        hidden: u32,
    }
    #[derive(Clone, Copy)]
    enum Change {
        Hidden,
        Score,
        Both,
    }
    let app: Program<Game, Change> = Program::new(Game::default, |tx, msg, _| match msg {
        Change::Hidden => {
            tx.set_hidden(tx.hidden() + 1);
        }
        Change::Score => {
            tx.set_score(tx.score() + 1);
        }
        Change::Both => {
            tx.set_score(tx.score() + 1);
            tx.set_clock(tx.clock() + 1);
        }
    })
    .screen("game", |_| forma_model::View::from("game"));
    let inbox = Arc::new(Inbox::default());
    let state = State::new(app.store());
    let live: Vec<_> = (1..=1000)
        .map(|id| {
            let view = state.bind_snapshot(move |store, placement| {
                let tracker = Tracker::default();
                let model = tracker.read(store.model());
                let value = if id <= 500 {
                    model.score()
                } else {
                    model.clock()
                };
                let mut view =
                    BoundView::new(Node::<()>::text("value", value.to_string()), placement)?;
                view.dependencies = tracker.finish();
                Ok(view)
            });
            let (view, observed) = view.observe(None);
            view.unwrap();
            observed.subscribe(Key::Page(PageId(id)), &inbox).unwrap()
        })
        .collect();
    let context = UpdateContext::Mounted {
        viewer: Viewer {
            player: PlayerId(1),
            connection: ConnectionId(1),
        },
        surface: "game".into(),
        session: SessionId(1),
        mount: MountId(1),
        source: UpdateSource::Input,
    };
    for (label, change, count) in [
        ("unobserved", Change::Hidden, 0),
        ("one group", Change::Score, live.len() / 2),
        ("both groups", Change::Both, live.len()),
    ] {
        measure(label, &inbox, count, |_| {
            state
                .try_update(|store| Ok((store.stage(&app, change, context.clone())?.store, ())))
                .unwrap();
        });
    }
}
