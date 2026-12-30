//! Adapt a typed canvas or world declaration once, after sampling its motion.
use super::{Snapshot, WorkbenchAction, WorkbenchLocal};
use forma_model::{EngineError, Node, Resolved};
use forma_render::motion::Tracks;
use std::{sync::Arc, time::Duration};

#[derive(Clone, Copy)]
pub(super) enum Draw<'a> {
    Sample(&'a Snapshot),
    Live(&'a WorkbenchLocal, &'a forma_render::Engine<'a>),
}

pub(super) struct Drawing {
    pub view: Resolved<WorkbenchAction>,
    pub fields: forma_runtime::Dependencies,
    pub tracks: Tracks,
    pub next: Option<Duration>,
}

pub(super) type DrawingBuilder =
    Arc<dyn Fn(Draw<'_>) -> Result<Drawing, EngineError> + Send + Sync>;

/// Raw builders can adapt layout first. Normalize any remaining effects before measurement.
pub(super) fn raw_drawing<A: 'static>(
    build: impl Fn(&crate::PreviewEnvironment) -> Result<Node<A>, EngineError> + Send + Sync + 'static,
    bind: impl Fn(A) -> WorkbenchAction + Send + Sync + 'static,
) -> DrawingBuilder {
    drawing(
        move |state, _, _| {
            let mut tree = build(&state.environment)?;
            if state.environment.reduced_motion {
                tree.reduce_motion();
            }
            Ok(tree)
        },
        bind,
    )
}

pub(super) fn drawing<A>(
    build: impl Fn(
        &Snapshot,
        &forma_render::Engine<'_>,
        &forma_runtime::Tracker,
    ) -> Result<Node<A>, EngineError>
    + Send
    + Sync
    + 'static,
    bind: impl Fn(A) -> WorkbenchAction + Send + Sync + 'static,
) -> DrawingBuilder {
    Arc::new(move |pass| {
        // Resource discovery needs the original animation and all sprite frames.
        // Only a live presentation samples the clock.
        let fallback = forma_render::Engine::default();
        let (state, engine) = match pass {
            Draw::Sample(state) => (state, &fallback),
            Draw::Live(host, engine) => (&host.state, engine),
        };
        let tracker = forma_runtime::Tracker::default();
        let mut view = Resolved::bind(build(state, engine, &tracker)?, &bind);
        let (tracks, next) = match pass {
            Draw::Sample(_) => (Tracks::default(), None),
            Draw::Live(host, engine) => {
                let size = forma_model::Profile::new(
                    forma_model::CANVAS_WIDTH,
                    forma_model::CANVAS_HEIGHT,
                );
                let layout =
                    forma_render::motion::MotionLayout::measure(engine, view.tree(), size)?;
                host.retarget_view(view.tree_mut(), &layout)?
            }
        };
        Ok(Drawing {
            view,
            tracks,
            next,
            fields: tracker.finish(),
        })
    })
}

pub(super) type Panels<A> = Vec<(forma_model::Profile, A)>;
pub(super) type WorldBuilder =
    Arc<dyn Fn(Draw<'_>) -> Result<Panels<Resolved<WorkbenchAction>>, EngineError> + Send + Sync>;

pub(super) fn world_drawing<A>(
    build: impl Fn(&Snapshot, &forma_render::Engine<'_>) -> Result<Panels<Node<A>>, EngineError>
    + Send
    + Sync
    + 'static,
    bind: impl Fn(A) -> WorkbenchAction + Send + Sync + 'static,
) -> WorldBuilder {
    Arc::new(move |pass| {
        let fallback = forma_render::Engine::default();
        let (state, engine) = match pass {
            Draw::Sample(state) => (state, &fallback),
            Draw::Live(host, engine) => (&host.state, engine),
        };
        Ok(build(state, engine)?
            .into_iter()
            .map(|(size, root)| (size, Resolved::bind(root, &bind)))
            .collect())
    })
}
