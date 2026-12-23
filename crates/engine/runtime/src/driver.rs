//! Admission and ordered delivery shared by native and preview mounts.
use crate::{
    Command, Effects, MountId, Session, SessionId, Surface, SurfaceId, SurfaceKind, UpdateContext,
    UpdateSource, Viewer, WorldScope,
};
use forma_model::Input;
use std::{ops::ControlFlow, time::Duration};

/// Checks that depend on host state and must run before accepting a snapshot.
#[derive(Clone, Copy, Debug)]
pub enum Requirement {
    /// The originating mount is still active, even for a command-free update.
    Active,
    /// Space in the originating page history.
    Push,
    /// A representable deadline on this mount's clock.
    Delay(Duration),
}

/// Host operations left after interpreting the application's commands.
pub trait Host<M, E> {
    /// Host failure reported after acceptance.
    type Error;
    /// Apply a change to this opening's session.
    fn edit(&mut self, change: impl FnOnce(&mut Session));
    /// Change this login's language preference.
    /// # Errors
    /// Reports an expired login.
    fn locale(&mut self, preference: forma_i18n::LocalePreference) -> Result<(), Self::Error>;
    /// Open a validated page in this application.
    /// # Errors
    /// Reports page construction or installation failure.
    fn open(&mut self, id: SurfaceId) -> Result<(), Self::Error>;
    /// Return to the previous page.
    /// # Errors
    /// Reports failure restoring a page or closing its window.
    fn back(&mut self) -> Result<(), Self::Error>;
    /// Close the current page.
    /// # Errors
    /// Reports a failed close operation.
    fn close(&mut self) -> Result<(), Self::Error>;
    /// Schedule all adjacent timers, retaining declaration order for ties.
    /// # Errors
    /// Reports failure registering the next wakeup.
    fn schedule(&mut self, timers: impl Iterator<Item = (Duration, M)>) -> Result<(), Self::Error>;
    /// Stop delivery if the handler replaces or closes the originating mount.
    /// # Errors
    /// Propagates an application effect failure.
    fn external(&mut self, effect: E) -> Result<ControlFlow<()>, Self::Error>;
}

/// Shared policy for translating input and accepting a reducer's command batch.
pub struct AppDriver;
impl AppDriver {
    /// Associate an input with its login. A world timer survives page navigation.
    pub fn context<S, M: 'static>(
        surface: &Surface<S, M>,
        viewer: Viewer,
        mount: MountId,
        session: SessionId,
        input: &Input,
    ) -> UpdateContext {
        let source = UpdateSource::from(input);
        let id = surface.id().clone();
        if surface.kind() == SurfaceKind::World && source == UpdateSource::Timer {
            UpdateContext::World {
                surface: id,
                mount,
                source,
                scope: WorldScope::Personal(viewer),
            }
        } else {
            UpdateContext::Mounted {
                viewer,
                mount,
                session,
                surface: id,
                source,
            }
        }
    }

    /// Stage a reducer and check host constraints before returning a publishable update.
    /// The host must still compare its snapshot before committing the result.
    /// # Errors
    /// Returns the first reducer, mount, history or deadline error.
    pub fn stage<S: Clone + 'static, M: 'static, E, X>(
        store: &crate::Store<S>,
        program: &crate::Program<S, M, E>,
        message: M,
        context: UpdateContext,
        error: impl FnOnce(forma_model::EngineError) -> X,
        check: impl FnMut(Requirement) -> Result<(), X>,
    ) -> Result<crate::StagedUpdate<S, M, E>, X> {
        let update = store.stage(program, message, context).map_err(error)?;
        Self::preflight(&update.effects, check)?;
        Ok(update)
    }

    /// Check a batch prepared as part of a multi-binding gesture.
    /// # Errors
    /// Returns the first mount, history or deadline error.
    pub fn preflight<M, E, X>(
        effects: &Effects<M, E>,
        mut check: impl FnMut(Requirement) -> Result<(), X>,
    ) -> Result<(), X> {
        check(Requirement::Active)?;
        for command in effects.as_slice() {
            match command {
                Command::After(delay, _) => check(Requirement::Delay(*delay))?,
                Command::OpenPage(_) => check(Requirement::Push)?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Consume one accepted batch. A host failure ends the stream and retains
    /// the delivered prefix. A drawing retry never owns the batch.
    /// # Errors
    /// Propagates the first host failure.
    pub fn deliver<M, E, H: Host<M, E>>(
        effects: Effects<M, E>,
        host: &mut H,
    ) -> Result<(), H::Error> {
        let mut commands = effects.into_iter().peekable();
        while let Some(command) = commands.next() {
            match command {
                Command::SetLocale(pref) => host.locale(pref)?,
                Command::OpenPage(id) => return host.open(id),
                Command::Back => return host.back(),
                Command::ClosePage => return host.close(),
                Command::Focus(id) => host.edit(|session| session.request_focus(id)),
                Command::Animation(id, op) => host.edit(|session| session.animate(id, op)),
                Command::ScrollTo(id, target) => host.edit(|session| session.scroll_to(id, target)),
                Command::ScrollBy(id, delta) => host.edit(|session| session.scroll_by(id, delta)),
                Command::External(effect) => {
                    if host.external(effect)?.is_break() {
                        break;
                    }
                }
                Command::After(delay, message) => {
                    let rest = std::iter::from_fn(|| {
                        match commands.next_if(|c| matches!(c, Command::After(..))) {
                            Some(Command::After(d, m)) => Some((d, m)),
                            _ => None,
                        }
                    });
                    host.schedule(std::iter::once((delay, message)).chain(rest))?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Recorder {
        session: Session,
        batches: Vec<Vec<u32>>,
        calls: Vec<u32>,
    }
    impl Host<u32, u32> for Recorder {
        type Error = &'static str;
        fn edit(&mut self, change: impl FnOnce(&mut Session)) {
            change(&mut self.session)
        }
        fn locale(&mut self, _: forma_i18n::LocalePreference) -> Result<(), Self::Error> {
            Err("unexpected locale")
        }
        fn open(&mut self, _: SurfaceId) -> Result<(), Self::Error> {
            Err("unexpected open")
        }
        fn close(&mut self) -> Result<(), Self::Error> {
            Err("unexpected close")
        }
        fn back(&mut self) -> Result<(), Self::Error> {
            Err("unexpected back")
        }
        fn schedule(
            &mut self,
            timers: impl Iterator<Item = (Duration, u32)>,
        ) -> Result<(), Self::Error> {
            self.batches.push(timers.map(|(_, m)| m).collect());
            Ok(())
        }
        fn external(&mut self, n: u32) -> Result<ControlFlow<()>, Self::Error> {
            self.calls.push(n);
            match n {
                0 => Err("failed effect"),
                1 => Ok(ControlFlow::Break(())),
                _ => Ok(ControlFlow::Continue(())),
            }
        }
    }

    #[test]
    fn adjacent_timers_share_a_wakeup_without_crossing_an_external_effect() {
        let mut host = Recorder::default();
        let effects = (0..1024)
            .fold(Effects::none(), |e, i| {
                e.then(Command::After(Duration::ZERO, i))
            })
            .then(Command::External(2))
            .then(Command::After(Duration::ZERO, 1024))
            .then(Command::External(1))
            .then(Command::External(3));
        AppDriver::deliver(effects, &mut host).unwrap();
        assert_eq!(host.batches, [(0..1024).collect::<Vec<_>>(), vec![1024]]);
        assert_eq!(host.calls, [2, 1]);
    }

    #[test]
    fn failure_stops_delivery_and_keeps_the_accepted_prefix() {
        let mut host = Recorder::default();
        let effects = Effects::from(Command::Focus(forma_model::NodeId::new("first")))
            .then(Command::External(0))
            .then(Command::After(Duration::ZERO, 5));
        assert_eq!(AppDriver::deliver(effects, &mut host), Err("failed effect"));
        assert!(host.session.has_pending_requests());
        assert_eq!(host.calls, [0]);
        assert!(host.batches.is_empty());
    }
}
