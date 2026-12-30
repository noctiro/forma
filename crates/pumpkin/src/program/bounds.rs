//! Geometry used while one login is waiting for a resource pack.
use forma_model::EngineError;
use forma_runtime::{Dependencies, Read, Store, Tracker, world::WorldBounds};

#[derive(Default)]
pub(super) struct PendingBounds {
    revision: Option<u64>,
    fields: Dependencies,
    geometry: WorldBounds,
}

impl PendingBounds {
    pub(super) fn resolve<S>(
        &mut self,
        store: &Store<S>,
        build: impl FnOnce(Read<'_, S>) -> Result<WorldBounds, EngineError>,
    ) -> Result<&WorldBounds, EngineError> {
        if self
            .revision
            .is_none_or(|r| !store.unchanged_since(r, &self.fields))
        {
            let tracker = Tracker::default();
            self.geometry = build(tracker.read(store.model()))?;
            self.fields = tracker.finish();
        }
        self.revision = Some(store.revision());
        Ok(&self.geometry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forma_runtime::{ConnectionId, Observable, PlayerId, Program, Viewer, world};
    use std::cell::Cell;

    #[test]
    fn only_geometry_changes_and_gaps_rebuild_pending_bounds() {
        #[derive(Default, Observable)]
        struct Game {
            distance: u32,
            score: u32,
        }
        let app: Program<Game, Option<u32>> = Program::new(Game::default, |tx, distance, _| {
            if let Some(next) = distance {
                tx.set_distance(next);
            } else {
                tx.set_score(tx.score() + 1);
            }
        });
        let mut store = app.store();
        let mut pending = PendingBounds::default();
        let builds = Cell::new(0);
        let viewer = Viewer {
            player: PlayerId(1),
            connection: ConnectionId(2),
        };
        let build = |state: Read<'_, Game>| {
            builds.set(builds.get() + 1);
            Ok(world::item::<()>("stone")
                .position([f64::from(*state.distance()), 0., 0.])
                .bounds_for(viewer))
        };
        for (updates, expected, near) in [
            (&[][..], 1, true),
            (&[None], 1, true),
            (&[None], 1, true),
            (&[Some(10)], 2, false),
            (&[Some(1), None], 3, true),
        ] {
            for &message in updates {
                let _ = store.update(&app, message).unwrap();
            }
            let bounds = pending.resolve(&store, build).unwrap();
            assert_eq!(bounds.near([0.; 3], 3.), near);
            assert_eq!(builds.get(), expected);
        }
        let _ = store.update(&app, Some(20)).unwrap();
        assert!(
            pending
                .resolve(&store, |_| Err(EngineError::InvalidState("retry")))
                .is_err()
        );
        assert!(!pending.resolve(&store, build).unwrap().near([0.; 3], 3.));
        assert_eq!(builds.get(), 4);
    }
}
