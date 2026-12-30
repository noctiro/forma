//! A wheel gesture is one admission decision, including any retained ancestor.
use super::{Binding, Error, EventContext, Input, Program, ProgramMount, Session, Store, lock};
use forma_model::ScrollInput;
use forma_runtime::{Effects, UpdateContext};
use std::sync::Arc;

struct ScrollBatch<M, E> {
    session: Arc<Session>,
    commands: Vec<(ScrollInput, Effects<M, E>)>,
}

impl<M: 'static, E> ScrollBatch<M, E> {
    fn stage<S: Clone + 'static>(
        &mut self,
        base: &Store<S>,
        program: &Program<S, M, E>,
        context: &UpdateContext,
        bindings: &[Binding<M>],
        actions: &[(usize, ScrollInput)],
        allow: impl Fn(&Input, &M) -> bool,
    ) -> Result<Option<Store<S>>, Error> {
        let mut next = None;
        for &(index, movement) in actions {
            let input = Input::Scroll(movement);
            let binding = bindings.get(index).ok_or(Error::Expired)?;
            let response = binding.dispatch_in(&input, self.session.viewports(), self.session.id());
            if let Some(message) = Session::apply_shared(&mut self.session, response)
                && allow(&input, &message)
            {
                let update =
                    next.as_ref()
                        .unwrap_or(base)
                        .stage(program, message, context.clone())?;
                if let Some(mut store) = update.store {
                    if let Some(previous) = &next {
                        store.include_changes(previous);
                    }
                    next = Some(store);
                }
                let navigate = update.effects.navigates();
                if !update.effects.as_slice().is_empty() {
                    self.commands.push((movement, update.effects));
                }
                if navigate {
                    break;
                }
            }
        }
        Ok(next)
    }
}

impl<S: Clone + Send + Sync + 'static, M: Send + 'static, E: 'static> ProgramMount<S, M, E> {
    pub(super) fn scroll(
        self: &Arc<Self>,
        ctx: &EventContext<'_>,
        bindings: &[Binding<M>],
        wheel: &crate::api::WheelUpdate,
    ) -> Result<(), Error> {
        let mut session = Arc::clone(&lock(&self.session));
        let local = ctx.viewport_session(&mut session)?;
        if let Some(previous) = &local {
            session = Arc::clone(previous);
        }
        wheel.remember(&mut session);
        let context = self.context(ctx, session.id())?;
        let mut batch = ScrollBatch {
            session,
            commands: Vec::new(),
        };
        self.host.state.try_update_checked(
            |base| {
                let next = batch.stage(
                    base,
                    &self.host.program,
                    &context,
                    bindings,
                    &wheel.actions,
                    |input, message| {
                        self.host
                            .filter
                            .as_ref()
                            .is_none_or(|allow| allow(&ctx.with_input(input), message))
                    },
                )?;
                for (_, effects) in &batch.commands {
                    super::AppDriver::preflight(effects, |requirement| {
                        self.validate(ctx, requirement)
                    })?;
                }
                Ok((next, ()))
            },
            || wheel.commit(ctx, true),
        )?;

        // Execute only after every binding accepted the gesture. A later host
        // error stops the command stream but keeps the accepted state and prefix.
        let target = if let Some(previous) = &local {
            if batch.commands.is_empty() {
                return ctx.save_session(previous, batch.session);
            }
            self.host
                .mount(self.id.clone(), Default::default(), batch.session)
        } else {
            let mut session = lock(&self.session);
            if !Arc::ptr_eq(&session, &batch.session) {
                *session = batch.session;
                ctx.request_render();
            }
            Arc::clone(self)
        };
        let result = batch
            .commands
            .into_iter()
            .try_for_each(|(movement, commands)| {
                if ctx.is_open() {
                    target.execute(&ctx.with_input(&Input::Scroll(movement)), commands)?;
                }
                Ok(())
            });
        if let Some(previous) = local {
            return target.finish_viewer_update(ctx, &previous, result);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forma_model::{NodeId, Response, ScrollPosition};
    use forma_runtime::{Command, ConnectionId, MountId, PlayerId, UpdateSource, Viewer};
    use std::time::Duration;

    #[derive(Clone)]
    enum Message {
        Add,
        Invalid,
        Leave,
    }

    fn program() -> Program<u32, Message> {
        Program::new(
            || 0,
            |n, message, _| {
                n.set(*n.read() + 1);
                match message {
                    Message::Add => {
                        Effects::from(Command::After(Duration::from_secs(1), Message::Add))
                    }
                    Message::Invalid => Effects::from(Command::Back).then(Command::ClosePage),
                    Message::Leave => Effects::from(Command::Back),
                }
            },
        )
        .screen("sheet", |_| unreachable!())
    }

    fn context(session: &Session) -> UpdateContext {
        UpdateContext::Mounted {
            viewer: Viewer {
                player: PlayerId(1),
                connection: ConnectionId(2),
            },
            mount: MountId(3),
            session: session.id(),
            surface: "sheet".into(),
            source: UpdateSource::Input,
        }
    }

    const MOVEMENT: ScrollInput = ScrollInput {
        offset: [0; 2],
        delta: [0, 12],
    };

    #[test]
    fn rejected_ancestor_leaves_child_session_model_and_timer_unpublished() {
        let program = program();
        let state = crate::State::new(program.store());
        let original = Arc::new(Session::default());
        let bindings = [
            Binding::new(|_| Response::Scroll {
                viewport: NodeId::new("rows"),
                position: ScrollPosition::new([0, 12]),
                focus: None,
            }),
            Binding::constant(Message::Add),
            Binding::constant(Message::Invalid),
        ];
        let admitted = std::cell::Cell::new(false);
        let result = state.try_update_checked(
            |base| {
                let mut batch = ScrollBatch {
                    session: Arc::clone(&original),
                    commands: vec![],
                };
                let next = batch.stage(
                    base,
                    &program,
                    &context(&original),
                    &bindings,
                    &[(0, MOVEMENT), (1, MOVEMENT), (2, MOVEMENT)],
                    |_, _| true,
                )?;
                Ok((next, batch))
            },
            || {
                admitted.set(true);
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(!admitted.get());
        assert_eq!(state.read(|s| *s.model()), 0);
        assert!(original.viewports().is_empty());
    }

    #[test]
    fn a_wheel_batch_publishes_the_union_of_its_changed_fields() {
        #[derive(Clone, Default, forma_runtime::Observable)]
        struct Scroll {
            child: u32,
            parent: u32,
        }
        let app: Program<Scroll, bool> = Program::new(Scroll::default, |tx, parent, _| {
            if parent {
                tx.set_parent(1);
            } else {
                tx.set_child(1);
            }
        })
        .screen("sheet", |_| forma_model::View::from("sheet"));
        let mut batch = ScrollBatch {
            session: Arc::default(),
            commands: vec![],
        };
        let store = batch
            .stage(
                &app.store(),
                &app,
                &context(&batch.session),
                &[Binding::constant(false), Binding::constant(true)],
                &[(0, MOVEMENT), (1, MOVEMENT)],
                |_, _| true,
            )
            .unwrap()
            .unwrap();
        for key in [Scroll::CHILD, Scroll::PARENT] {
            let tracker = forma_runtime::Tracker::default();
            assert_eq!(*tracker.read(store.model()).field(key), 1);
            assert!(tracker.finish().intersects(store.changes()));
        }
    }

    #[test]
    fn navigation_ends_the_gesture_and_keeps_commands_in_order() {
        let program = program();
        let mut batch = ScrollBatch {
            session: Arc::default(),
            commands: vec![],
        };
        let next = batch
            .stage(
                &program.store(),
                &program,
                &context(&batch.session),
                &[
                    Binding::constant(Message::Add),
                    Binding::constant(Message::Leave),
                    Binding::constant(Message::Invalid),
                ],
                &[(0, MOVEMENT), (1, MOVEMENT), (2, MOVEMENT)],
                |_, _| true,
            )
            .unwrap()
            .unwrap();
        assert_eq!(*next.model(), 2);
        assert_eq!(batch.commands.len(), 2);
        assert!(matches!(
            batch.commands[0].1.as_slice(),
            [Command::After(..)]
        ));
        assert!(batch.commands[1].1.navigates());
    }
}
