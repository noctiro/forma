//! Exercise the path from a validated update through frame preparation.
//! The test stops before publishing to Minecraft and excludes network I/O.
use super::*;
use crate::{
    HudId, ProgramHost,
    api::{prepare::Frames, spec::Document},
    lock,
};
use forma_model::{Font, Node, View, Visual};
use forma_render::GlyphIndex;
use forma_runtime::{
    ConnectionId, MountId, Observable, PlayerId, Program, SessionId, SurfaceSpec, UpdateContext,
    UpdateSource, Viewer,
};
use std::{hint::black_box, sync::Mutex};

#[derive(Clone, Default, Observable)]
struct Game {
    score: u32,
    clock: u32,
    hidden: u32,
}

#[derive(Clone, Copy)]
enum Change {
    Score,
    Both,
    Hidden,
}

fn viewer(id: u64) -> Viewer {
    Viewer {
        player: PlayerId(id.into()),
        connection: ConnectionId(id),
    }
}

fn label(key: &'static str, value: u32) -> Visual<'static> {
    Visual::from_node(
        Node::text(key, value.to_string())
            .font(Font::Native)
            .size(96, 20),
    )
}

#[test]
#[ignore = "manual timing of selective refresh through HUD frame preparation"]
fn measure_shared_hud_refresh() {
    let program = Program::new(Game::default, |tx, change, _| match change {
        Change::Score => {
            tx.set_score(tx.score() + 1);
        }
        Change::Both => {
            tx.set_score(tx.score() + 1);
            tx.set_clock(tx.clock() + 1);
        }
        Change::Hidden => {
            tx.set_hidden(tx.hidden() + 1);
        }
    })
    .screen("control", |_| View::from("menu"))
    .hud(SurfaceSpec::memoized("score"), Default::default(), |game| {
        label("score", *game.score())
    })
    .hud(SurfaceSpec::memoized("clock"), Default::default(), |game| {
        label("clock", *game.clock())
    });
    let host = ProgramHost::new(program, |_, never| match never {}).unwrap();
    let inbox = Arc::new(Inbox::default());
    let frames = Frames::default();
    let glyphs = GlyphIndex::default();
    let prepare = |mount: &mut Mount, doc: Document| {
        let config = Config::from(&mount.surface);
        let frame = mount.select_frame(&frames, &config, &doc.view);
        black_box(frame.finish(&glyphs, &[], None).unwrap());
        mount.source = Some(doc.view);
        mount.latest = Some(frame);
    };
    let mounts: Vec<_> = (1..=1000)
        .map(|id| {
            let key = Key::Hud(HudId(id));
            let hud = host.hud(if id <= 500 { "score" } else { "clock" }).unwrap();
            hud.viewer.as_ref().unwrap().set(viewer(id)).unwrap();
            let (surface, feed) = hud.prepare(key, &inbox).unwrap();
            let mut mount = Mount::new(key, surface, feed, None).unwrap();
            let doc = mount.phase.begin(Instant::now()).unwrap();
            prepare(&mut mount, doc);
            mount.phase.presented().unwrap();
            Mutex::new(mount)
        })
        .collect();
    let context = UpdateContext::Mounted {
        viewer: viewer(1),
        surface: "control".into(),
        session: SessionId(1),
        mount: MountId(1),
        source: UpdateSource::Input,
    };
    for (change, expected) in [
        (Change::Score, 500),
        (Change::Both, 1000),
        (Change::Hidden, 0),
    ] {
        let mut times = Vec::with_capacity(250);
        for i in 0..275 {
            let start = Instant::now();
            let _ = host.reduce(change, context.clone(), |_| Ok(())).unwrap();
            let mut count = 0;
            inbox.dispatch_due(Instant::now(), |tasks| {
                for &(key, task) in tasks {
                    let (Key::Hud(HudId(id)), Task::Render) = (key, task) else {
                        panic!("unexpected scheduled task")
                    };
                    let slot = &mounts[usize::try_from(id - 1).unwrap()];
                    let (mut mount, doc) = Mount::read(slot, lock(slot), &inbox).unwrap();
                    prepare(&mut mount, doc.unwrap());
                    count += 1;
                }
            });
            let elapsed = start.elapsed();
            assert_eq!(count, expected);
            if i >= 25 {
                times.push(elapsed.as_nanos());
            }
        }
        times.sort_unstable();
        eprintln!(
            "{expected} HUDs prepared: p50={}ns p95={}ns",
            times[125], times[237]
        );
    }
    assert_eq!(host.read(|s| (s.score, s.clock, s.hidden)), (550, 275, 275));
}
