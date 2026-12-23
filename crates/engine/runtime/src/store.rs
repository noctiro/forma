//! Application model and revision.
use super::{Effects, Program, UpdateContext};
use forma_model::EngineError;
use std::convert::Infallible;

/// Access to one reducer's model. A read observes earlier writes in this update.
///
/// Mutate application data through [`Self::write`]. Interior mutations shared
/// with the original snapshot cannot be rolled back or observed by the host.
#[derive(Debug)]
pub struct Model<'a, S>(Access<'a, S>);

// Only staged updates require S: Clone. Carry that operation with the
// borrowed snapshot so in-place stores can also hold non-cloneable models.
#[derive(Debug)]
enum Access<'a, S> {
    Direct {
        value: &'a mut S,
        written: &'a mut bool,
    },
    Staged {
        original: &'a S,
        replacement: &'a mut Option<S>,
        copy: fn(&S) -> S,
    },
}

impl<S> Model<'_, S> {
    /// Inspect the current value without creating a new snapshot.
    pub fn read(&self) -> &S {
        match &self.0 {
            Access::Direct { value, .. } => value,
            Access::Staged {
                original,
                replacement,
                ..
            } => replacement.as_ref().unwrap_or(original),
        }
    }

    /// Request writable state, copying a staged snapshot at most once.
    pub fn write(&mut self) -> &mut S {
        match &mut self.0 {
            Access::Direct { value, written } => {
                **written = true;
                value
            }
            Access::Staged {
                original,
                replacement,
                copy,
            } => replacement.get_or_insert_with(|| copy(original)),
        }
    }
}

/// A validated update ready to be accepted by its host.
#[derive(Debug)]
#[must_use]
pub struct StagedUpdate<S, M, E = Infallible> {
    /// Replace the current snapshot only when the reducer requested a write.
    pub store: Option<Store<S>>,
    /// Execute these commands in order after accepting the update.
    pub effects: Effects<M, E>,
}

/// One independently updatable application model.
#[derive(Debug, Clone)]
pub struct Store<S> {
    model: S,
    revision: u64,
}
impl<S> Store<S> {
    /// Start with the supplied model at revision zero.
    pub const fn new(model: S) -> Self {
        Self { model, revision: 0 }
    }
    /// Borrow the latest model for view construction.
    pub const fn model(&self) -> &S {
        &self.model
    }
    /// Number of accepted updates that requested a write.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Apply one message synchronously. The caller executes any returned commands.
    /// # Errors
    /// Fails before invoking the reducer when no more revisions are available.
    pub fn update<M, E>(
        &mut self,
        program: &Program<S, M, E>,
        message: M,
    ) -> Result<Effects<M, E>, EngineError> {
        self.update_with(program, message, UpdateContext::Direct)
    }
    /// Update in place without validation. Use [`Self::stage`] for mounted input.
    /// # Errors
    /// Fails before invoking the reducer when no more revisions are available.
    pub fn update_with<M, E>(
        &mut self,
        program: &Program<S, M, E>,
        message: M,
        context: UpdateContext,
    ) -> Result<Effects<M, E>, EngineError> {
        let next = self.next_revision()?;
        let mut written = false;
        let mut model = Model(Access::Direct {
            value: &mut self.model,
            written: &mut written,
        });
        let effects = (program.update)(&mut model, message, context);
        if written {
            self.revision = next;
        }
        Ok(effects)
    }
    fn next_revision(&self) -> Result<u64, EngineError> {
        self.revision
            .checked_add(1)
            .ok_or(EngineError::InvalidState("model revision exhausted"))
    }
}

impl<S: Clone + 'static> Store<S> {
    /// Evaluate a mounted message against this snapshot and validate all commands.
    ///
    /// The original store remains valid even when validation fails. A host with
    /// concurrent writers must check that the original snapshot is still current
    /// before accepting either a read-only batch or a replacement.
    ///
    /// # Errors
    ///
    /// Rejects direct calls, unknown source surfaces and invalid [`Effects`].
    pub fn stage<M: 'static, E>(
        &self,
        program: &Program<S, M, E>,
        message: M,
        context: UpdateContext,
    ) -> Result<StagedUpdate<S, M, E>, EngineError> {
        let (UpdateContext::Mounted { surface, .. } | UpdateContext::World { surface, .. }) =
            &context
        else {
            return Err(EngineError::InvalidState(
                "staging requires a mounted update",
            ));
        };
        let source = program.surface(surface.as_str())?;
        if matches!(context, UpdateContext::World { .. })
            && source.kind() != crate::SurfaceKind::World
        {
            return Err(EngineError::InvalidState(
                "world event requires a world surface",
            ));
        }
        if matches!(
            context,
            UpdateContext::Mounted {
                source: crate::UpdateSource::Input | crate::UpdateSource::NativeForm,
                ..
            }
        ) && let Some(allow) = &program.admission
            && !allow(self.model(), &context, &message)
        {
            return Err(EngineError::InvalidState("input rejected by application"));
        }
        let scheduled = program.handles_world_animation()
            && matches!(
                context,
                UpdateContext::World {
                    source: crate::UpdateSource::Animation | crate::UpdateSource::AnimationTimer,
                    ..
                }
            );
        let actor = context.viewer();
        let mut replacement = None;
        let mut model = Model(Access::Staged {
            original: &self.model,
            replacement: &mut replacement,
            copy: S::clone,
        });
        let effects = (program.update)(&mut model, message, context);
        effects.validate_for(program, source)?;
        if scheduled
            && program.world_effect.is_none()
            && effects
                .as_slice()
                .iter()
                .any(|cmd| matches!(cmd, crate::Command::External(_)))
        {
            return Err(EngineError::InvalidState("missing world effect handler"));
        }
        if (scheduled || actor.is_none())
            && effects
                .as_slice()
                .iter()
                .any(|c| !matches!(c, crate::Command::After(..) | crate::Command::External(_)))
        {
            return Err(EngineError::InvalidState(
                "command requires an initiating viewer",
            ));
        }
        Ok(StagedUpdate {
            store: match replacement {
                Some(model) => Some(Self {
                    model,
                    revision: self.next_revision()?,
                }),
                None => None,
            },
            effects,
        })
    }
}

#[test]
fn exhausted_revision_cannot_mutate_the_live_model() {
    let app = Program::with_model(
        || 0u8,
        |model, (), _| {
            *model.write() += 1;
            Effects::<()>::none()
        },
    );
    let mut store = Store {
        model: 0u8,
        revision: u64::MAX - 1,
    };
    let _ = store.update(&app, ()).unwrap();
    assert!(store.update(&app, ()).is_err());
    assert_eq!(store.revision(), u64::MAX);
    assert_eq!(*store.model(), 1);
}
