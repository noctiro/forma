//! Application model and revision.
use super::{Effects, Program, UpdateContext};
use forma_model::EngineError;
use std::convert::Infallible;

use crate::{ChangeSet, Field};

/// A reducer's working snapshot. Reads see all earlier writes.
/// Only the first effective field mutation copies a staged model. A direct
/// store edits in place. Interior mutations shared with the original snapshot
/// cannot be observed or rolled back by the host.
pub struct Transaction<'a, S> {
    access: Access<'a, S>,
    // Direct writes and explicit invalidations survive even if a later
    // comparing setter restores the original value.
    changes: ChangeSet,
}

// Keep the transaction the same size even for a large S. Only a staged
// update needs space for a replacement or a way to clone its input.
enum Access<'a, S> {
    Direct(&'a mut S),
    Staged {
        original: &'a S,
        replacement: &'a mut Option<S>,
        copy: fn(&S) -> S,
        compared: Compared<S>,
    },
}

// A whole-model setter supplies equality without requiring every model to
// implement PartialEq. Only a subsequent field mutation needs a final check.
enum Compared<S> {
    Fields(ChangeSet),
    Whole(fn(&S, &S) -> bool),
    Mixed(fn(&S, &S) -> bool),
}

impl<S> Transaction<'_, S> {
    /// Inspect the working value without requesting a write.
    pub fn read(&self) -> &S {
        match &self.access {
            Access::Direct(value) => value,
            Access::Staged {
                original,
                replacement,
                ..
            } => replacement.as_ref().unwrap_or(original),
        }
    }
    fn working(&mut self) -> &mut S {
        match &mut self.access {
            Access::Direct(value) => value,
            Access::Staged {
                original,
                replacement,
                copy,
                compared,
            } => {
                if let Compared::Whole(eq) = *compared {
                    *compared = Compared::Mixed(eq);
                }
                replacement.get_or_insert_with(|| copy(original))
            }
        }
    }
    fn assign(&mut self, value: S) {
        match &mut self.access {
            Access::Direct(current) => **current = value,
            Access::Staged { replacement, .. } => **replacement = Some(value),
        }
    }
    fn finish(self) -> ChangeSet {
        let Access::Staged {
            original,
            replacement,
            compared,
            ..
        } = self.access
        else {
            return self.changes;
        };
        match compared {
            Compared::Fields(mut fields) => {
                fields.include(&self.changes);
                fields
            }
            Compared::Mixed(eq)
                if self.changes.is_all()
                    || replacement.as_ref().is_some_and(|v| eq(original, v)) =>
            {
                self.changes
            }
            Compared::Whole(_) | Compared::Mixed(_) => ChangeSet::all(),
        }
    }
    /// Read one field from the working snapshot.
    pub fn field<T>(&self, field: Field<S, T>) -> &T {
        (field.read)(self.read())
    }

    /// Compare a single field and skip redundant writes. Staged transactions
    /// discard comparing writes that restore the original value. Explicit
    /// invalidations from an edit or replacement still take effect.
    pub fn set_field<T: PartialEq>(&mut self, field: Field<S, T>, value: T) -> bool {
        if self.field(field) == &value {
            return false;
        }
        match &mut self.access {
            Access::Direct(_) => self.changes.mark(field.index),
            Access::Staged {
                original,
                compared: Compared::Fields(fields),
                ..
            } => {
                if fields.contains(field.index) && (field.read)(original) == &value {
                    fields.restore(field.index);
                } else {
                    fields.mark(field.index);
                }
            }
            Access::Staged { .. } => {}
        }
        *(field.write)(self.working()) = value;
        true
    }
    /// Replace a field without comparing values.
    pub fn replace_field<T>(&mut self, field: Field<S, T>, value: T) {
        self.edit_field(field, |slot| *slot = value);
    }
    /// Mutate a single field and invalidate its readers.
    pub fn edit_field<T, R>(&mut self, field: Field<S, T>, edit: impl FnOnce(&mut T) -> R) -> R {
        self.changes.mark(field.index);
        edit((field.write)(self.working()))
    }
    /// Move in an indivisible value when different. No clone is needed.
    pub fn set(&mut self, value: S) -> bool
    where
        S: PartialEq,
    {
        if self.read() == &value {
            return false;
        }
        match &mut self.access {
            Access::Direct(_) => self.changes = ChangeSet::all(),
            Access::Staged {
                original,
                replacement,
                compared,
                ..
            } => {
                *compared = if replacement.is_some() && **original == value {
                    Compared::Fields(ChangeSet::new())
                } else {
                    Compared::Whole(S::eq)
                };
            }
        }
        self.assign(value);
        true
    }
    /// Move in a new snapshot without equality and invalidate every reader.
    pub fn replace(&mut self, value: S) {
        self.changes = ChangeSet::all();
        self.assign(value);
    }
    /// Edit an indivisible value. Always invalidates the entire model.
    pub fn edit<R>(&mut self, edit: impl FnOnce(&mut S) -> R) -> R {
        self.changes = ChangeSet::all();
        edit(self.working())
    }
}

impl<T> Transaction<'_, crate::Atom<T>> {
    /// Borrow the current scalar in an atom.
    pub fn get(&self) -> &T {
        self.read().get()
    }
}

/// A validated update ready to be accepted by its host.
#[derive(Debug)]
#[must_use]
pub struct StagedUpdate<S, M, E = Infallible> {
    /// A new snapshot if a change or an explicit invalidation survived staging.
    pub store: Option<Store<S>>,
    /// Execute these commands in order after accepting the update.
    pub effects: Effects<M, E>,
}

/// One independently updatable application model.
#[derive(Debug, Clone)]
pub struct Store<S> {
    model: S,
    revision: u64,
    changes: ChangeSet,
}
impl<S> Store<S> {
    /// Start with the supplied model at revision zero.
    pub const fn new(model: S) -> Self {
        Self {
            model,
            revision: 0,
            changes: ChangeSet::new(),
        }
    }
    /// Borrow the latest model for view construction.
    pub const fn model(&self) -> &S {
        &self.model
    }
    /// Number of committed updates with at least one change.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Changes relative to the immediately preceding snapshot. This still
    /// describes the last commit after a read-only update. Compare revisions
    /// before using the change set to skip a declaration.
    pub fn changes(&self) -> &ChangeSet {
        &self.changes
    }

    /// Can a host reuse a declaration that read these fields at `revision`?
    ///
    /// Both revisions must belong to the same store history. A gap of two or
    /// more revisions always requires a fresh read. The caller must also check
    /// any external inputs such as the viewer, session and language.
    pub fn unchanged_since(&self, revision: u64, fields: &crate::Dependencies) -> bool {
        revision == self.revision
            || (revision.checked_add(1) == Some(self.revision) && !fields.intersects(&self.changes))
    }

    /// Include previous steps of a compound input before publishing the batch.
    pub fn include_changes(&mut self, earlier: &Self) {
        self.changes.include(&earlier.changes);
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
        let mut model = Transaction {
            access: Access::Direct(&mut self.model),
            changes: ChangeSet::default(),
        };
        let effects = (program.update)(&mut model, message, context);
        let changes = model.finish();
        if !changes.empty() {
            self.changes = changes;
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
        let (UpdateContext::Mounted {
            surface, source, ..
        }
        | UpdateContext::World {
            surface, source, ..
        }) = &context
        else {
            return Err(EngineError::InvalidState(
                "staging requires a mounted update",
            ));
        };
        let surface = program.surface(surface.as_str())?;
        if matches!(context, UpdateContext::World { .. })
            && surface.kind() != crate::SurfaceKind::World
        {
            return Err(EngineError::InvalidState(
                "world event requires a world surface",
            ));
        }
        if matches!(
            source,
            crate::UpdateSource::Input | crate::UpdateSource::NativeForm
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
        let mut model = Transaction {
            access: Access::Staged {
                original: &self.model,
                replacement: &mut replacement,
                copy: S::clone,
                compared: Compared::Fields(ChangeSet::new()),
            },
            changes: ChangeSet::default(),
        };
        let effects = (program.update)(&mut model, message, context);
        effects.validate_for(program, surface)?;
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
        let changes = model.finish();
        Ok(StagedUpdate {
            store: match replacement {
                Some(next) if !changes.empty() => Some(Self {
                    changes,
                    model: next,
                    revision: self.next_revision()?,
                }),
                _ => None,
            },
            effects,
        })
    }
}

#[test]
fn exhausted_revision_cannot_mutate_the_live_model() {
    let app = Program::new(
        || 0u8,
        |model, (), _| {
            model.set(*model.read() + 1);
            Effects::<()>::none()
        },
    );
    let mut store = Store {
        model: 0u8,
        revision: u64::MAX - 1,
        changes: ChangeSet::default(),
    };
    let _ = store.update(&app, ()).unwrap();
    assert!(store.update(&app, ()).is_err());
    assert_eq!(store.revision(), u64::MAX);
    assert_eq!(*store.model(), 1);
}
