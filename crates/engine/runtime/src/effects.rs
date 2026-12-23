//! Host-independent effects and their surface requirements.
use super::{Program, SurfaceId, SurfaceKind};
use forma_model::EngineError;
use std::{convert::Infallible, time::Duration};

/// Work that runs outside the reducer, in declaration order.
/// A navigation command ends the batch for the originating mount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command<M, E = Infallible> {
    /// Change this application’s language for the current login.
    SetLocale(forma_i18n::LocalePreference),
    /// Push a screen, native dialog or native form onto the foreground navigation stack.
    OpenPage(SurfaceId),
    /// Restore the previous page, or close the mount if there is no history.
    Back,
    /// Close the originating mount and discard its history.
    ClosePage,
    /// Request keyboard focus once using a screen control's full path.
    Focus(forma_model::NodeId),
    /// Set a managed viewport's pixel position or keyed row.
    ScrollTo(forma_model::NodeId, forma_model::ScrollTarget),
    /// Move a managed viewport in logical pixels.
    ScrollBy(forma_model::NodeId, [i32; 2]),
    /// Control a mounted animation by its scoped node path.
    Animation(forma_model::AnimationId, forma_model::AnimationCommand),
    /// Deliver a message after a delay while the screen, world or live native dialog remains mounted.
    After(Duration, M),
    /// Ask the host's effect handler to perform application-specific work.
    External(E),
}

impl<M, E> Command<M, E> {
    /// Move a managed viewport to a logical destination.
    pub fn scroll_to(
        id: &forma_model::NodeId,
        target: impl Into<forma_model::ScrollTarget>,
    ) -> Self {
        Self::ScrollTo(id.clone(), target.into())
    }
    /// Move relative to the previous operation in this batch.
    pub fn scroll_by(id: &forma_model::NodeId, delta: [i32; 2]) -> Self {
        Self::ScrollBy(id.clone(), delta)
    }
}
/// Commands returned by a model update.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Effects<M, E = Infallible>(Vec<Command<M, E>>);

impl<M, E> Effects<M, E> {
    /// Check navigation and scheduling before the host publishes a pending model.
    ///
    /// # Errors
    ///
    /// Rejects invalid destinations, unsupported effects and commands after navigation.
    pub fn validate<S: 'static>(
        &self,
        program: &Program<S, M, E>,
        source: &SurfaceId,
    ) -> Result<(), EngineError>
    where
        M: 'static,
    {
        self.validate_for(program, program.surface(source.as_str())?)
    }

    pub(crate) fn validate_for<S: 'static>(
        &self,
        program: &Program<S, M, E>,
        surface: &crate::Surface<S, M>,
    ) -> Result<(), EngineError>
    where
        M: 'static,
    {
        let kind = surface.kind();
        for (index, command) in self.0.iter().enumerate() {
            if index + 1 < self.0.len()
                && matches!(
                    command,
                    Command::OpenPage(_) | Command::Back | Command::ClosePage
                )
            {
                return Err(EngineError::InvalidState(
                    "navigation must be the last command in an update",
                ));
            }
            match command {
                Command::SetLocale(_) if program.catalog().is_none() => {
                    return Err(EngineError::InvalidState(
                        "locale changes require a program catalog",
                    ));
                }
                Command::OpenPage(id) => {
                    let target = program.surface(id.as_str())?;
                    if !target.kind().is_page() {
                        return Err(EngineError::Field(format!(
                            "'{id}' is not a foreground page"
                        )));
                    }
                }
                Command::ScrollTo(id, _) | Command::ScrollBy(id, _)
                    if !kind.capabilities().scroll =>
                {
                    return Err(EngineError::Unsupported {
                        feature: "scroll",
                        surface: kind.capabilities().name,
                        node: id.to_string(),
                    });
                }
                Command::Focus(id) if kind != SurfaceKind::Screen => {
                    return Err(EngineError::Unsupported {
                        feature: "focus",
                        surface: kind.capabilities().name,
                        node: id.to_string(),
                    });
                }
                Command::Back | Command::ClosePage if !kind.is_page() => {
                    return Err(EngineError::InvalidState(
                        "navigation requires a foreground page",
                    ));
                }
                Command::Animation(id, _)
                    if matches!(
                        kind,
                        SurfaceKind::NativeForm
                            | SurfaceKind::NativeDialog(crate::NativeDialogMode::Snapshot)
                    ) =>
                {
                    return Err(EngineError::Unsupported {
                        feature: "animation",
                        surface: kind.capabilities().name,
                        node: id.0.to_string(),
                    });
                }
                Command::After(..)
                    if !matches!(
                        kind,
                        SurfaceKind::Screen
                            | SurfaceKind::World
                            | SurfaceKind::NativeDialog(crate::NativeDialogMode::Live { exit: _ })
                    ) =>
                {
                    return Err(EngineError::Unsupported {
                        feature: "delayed messages",
                        surface: kind.capabilities().name,
                        node: surface.id().to_string(),
                    });
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Borrow the commands in execution order for host-specific validation.
    pub fn as_slice(&self) -> &[Command<M, E>] {
        &self.0
    }

    /// Whether successful delivery leaves the originating page. Once validated,
    /// only the final command can navigate.
    pub fn navigates(&self) -> bool {
        matches!(
            self.0.last(),
            Some(Command::OpenPage(_) | Command::Back | Command::ClosePage)
        )
    }

    /// Return an empty batch for a model-only update.
    pub const fn none() -> Self {
        Self(Vec::new())
    }
    /// Append a command. Navigation must come last, as checked by [`Self::validate`].
    pub fn then(mut self, command: Command<M, E>) -> Self {
        self.0.push(command);
        self
    }
}
impl<M, E> From<Command<M, E>> for Effects<M, E> {
    fn from(command: Command<M, E>) -> Self {
        Self(vec![command])
    }
}
impl<M> From<()> for Effects<M, Infallible> {
    fn from((): ()) -> Self {
        Self::none()
    }
}
impl<M, E> IntoIterator for Effects<M, E> {
    type Item = Command<M, E>;
    type IntoIter = std::vec::IntoIter<Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}
