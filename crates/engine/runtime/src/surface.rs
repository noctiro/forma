//! Typed surface declarations.
use super::{Read, Session, Viewer};
use forma_model::{
    Binding, Capabilities, EngineError, FormValues, NativeForm, Resolved, Theme, View,
};
use forma_render::HudPlacement;
use smol_str::SmolStr;
use std::{fmt, sync::Arc};

/// The stable name used by hosts, routes and navigation.
/// Short names live inline. Cloning a longer name shares its storage.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SurfaceId(SmolStr);
impl SurfaceId {
    /// Borrow the name used for lookup in [`crate::Program::surface`].
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl From<String> for SurfaceId {
    fn from(s: String) -> Self {
        Self(s.into())
    }
}
impl From<&str> for SurfaceId {
    fn from(s: &str) -> Self {
        Self(s.into())
    }
}
impl fmt::Display for SurfaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Options attached to a view declaration. A plain name resolves per mount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceSpec {
    id: SurfaceId,
    memoized: bool,
}
impl<T: Into<SurfaceId>> From<T> for SurfaceSpec {
    fn from(id: T) -> Self {
        Self {
            id: id.into(),
            memoized: false,
        }
    }
}
impl SurfaceSpec {
    /// Reuse one declaration for equivalent inputs on one program host.
    ///
    /// The view and its message bindings must depend only on the immutable model,
    /// theme and session. Read clocks, external state and player identity in the
    /// update or effect handler. A shared view may be evaluated fewer times.
    pub fn memoized(id: impl Into<SurfaceId>) -> Self {
        Self {
            id: id.into(),
            memoized: true,
        }
    }
}

pub use forma_model::NativeDialogMode;

/// The transport required to present this surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceKind {
    /// A foreground view with pointer, keyboard, drag and scroll input.
    Screen,
    /// A passive HUD with viewport-relative placement.
    Hud(HudPlacement),
    /// A spatial hierarchy with embedded views.
    World,
    /// A native dialog with primary actions.
    NativeDialog(NativeDialogMode),
    /// Native fields with submit and cancel callbacks.
    NativeForm,
}

impl SurfaceKind {
    /// Whether this surface occupies the foreground navigation slot.
    pub const fn is_page(&self) -> bool {
        matches!(
            self,
            Self::Screen | Self::NativeDialog(_) | Self::NativeForm
        )
    }

    /// Return the input and drawing features allowed on this surface.
    pub const fn capabilities(&self) -> Capabilities {
        match self {
            Self::Screen => Capabilities::SCREEN,
            Self::World => Capabilities::WORLD_PANEL,
            Self::Hud(_) => Capabilities::HUD,
            Self::NativeDialog(NativeDialogMode::Snapshot) => Capabilities::NATIVE_DIALOG,
            Self::NativeDialog(NativeDialogMode::Live { exit: _ }) => {
                Capabilities::LIVE_NATIVE_DIALOG
            }
            Self::NativeForm => Capabilities::NATIVE_FORM,
        }
    }
}

type WorldBuilder<S, M> = dyn for<'a> Fn(Read<'a, S>) -> crate::WorldView<'a, M> + Send + Sync;
type Build<S, M> = dyn for<'a> Fn(Read<'a, S>) -> View<'a, M> + Send + Sync;
type PersonalView<S, M> = dyn for<'a> Fn(Read<'a, S>, Viewer) -> View<'a, M> + Send + Sync;
type FormBuilder<S> = dyn Fn(Read<'_, S>, forma_i18n::Localizer) -> NativeForm + Send + Sync;
type PersonalForm<S> =
    dyn Fn(Read<'_, S>, Viewer, forma_i18n::Localizer) -> NativeForm + Send + Sync;
enum Body<S, M> {
    World(Arc<WorldBuilder<S, M>>, Option<crate::world::Dependency<S>>),
    View(Arc<Build<S, M>>),
    Personal(Arc<PersonalView<S, M>>),
    PersonalForm(
        Arc<PersonalForm<S>>,
        Arc<dyn Fn(Option<FormValues>) -> M + Send + Sync>,
    ),
    NativeForm(
        Arc<FormBuilder<S>>,
        Arc<dyn Fn(Option<FormValues>) -> M + Send + Sync>,
    ),
}
/// A registered screen, HUD, world panel, native dialog or native form.
///
/// Pass a borrowed model for a one-off build or a [`Read`] from
/// [`crate::Tracker::read`] to observe the fields used by the declaration.
/// Finish the tracker after resolving deferred views and world branches.
pub struct Surface<S, M> {
    spec: SurfaceSpec,
    kind: SurfaceKind,
    body: Body<S, M>,
    variants: Vec<Body<S, M>>,
    effects: Option<Box<crate::screen::EffectSelection<S>>>,
}
impl<S, M: 'static> Surface<S, M> {
    pub(crate) fn add_variant(&mut self, other: Self) -> Result<(), EngineError> {
        if self.spec != other.spec
            || self.kind != other.kind
            || std::mem::discriminant(&self.body) != std::mem::discriminant(&other.body)
            || !self
                .post_resources()
                .map(|effect| effect.id())
                .eq(other.post_resources().map(|effect| effect.id()))
        {
            return Err(EngineError::Field(format!(
                "inconsistent design declaration for '{}'",
                self.id()
            )));
        }
        self.variants.push(other.body);
        Ok(())
    }
    fn implementation(&self, theme: &Theme) -> &Body<S, M> {
        if self.variants.is_empty() {
            return &self.body;
        }
        let index = super::design_index(theme);
        index
            .checked_sub(1)
            .and_then(|i| self.variants.get(i))
            .unwrap_or(&self.body)
    }

    pub(crate) fn world(spec: crate::world::WorldSpec<S>, build: Arc<WorldBuilder<S, M>>) -> Self {
        Self {
            spec: spec.spec,
            kind: SurfaceKind::World,
            effects: None,
            variants: Vec::new(),
            body: Body::World(build, spec.dependency),
        }
    }
    pub(crate) fn world_dependency(&self) -> Option<&crate::world::Dependency<S>> {
        match &self.body {
            Body::World(_, key) => key.as_ref(),
            _ => None,
        }
    }
    /// Build a world for immediate batch resolution.
    /// # Errors
    /// Rejects non-world surfaces.
    pub fn world_view<'a>(
        &self,
        model: impl Into<Read<'a, S>>,
    ) -> Result<crate::WorldView<'a, M>, EngineError>
    where
        S: 'a,
    {
        Self::build_world(&self.body, model)
    }
    /// Build the spatial hierarchy for the observer's effective preset.
    /// # Errors
    /// Rejects non-world surfaces.
    pub fn world_view_for<'a>(
        &self,
        model: impl Into<Read<'a, S>>,
        theme: &Theme,
    ) -> Result<crate::WorldView<'a, M>, EngineError>
    where
        S: 'a,
    {
        Self::build_world(self.implementation(theme), model)
    }
    fn build_world<'a>(
        body: &Body<S, M>,
        model: impl Into<Read<'a, S>>,
    ) -> Result<crate::WorldView<'a, M>, EngineError>
    where
        S: 'a,
    {
        match body {
            Body::World(build, _) => Ok(build(model.into())),
            _ => Err(EngineError::InvalidState("expected a world surface")),
        }
    }
    pub(crate) fn personal(
        spec: SurfaceSpec,
        kind: SurfaceKind,
        build: impl for<'a> Fn(Read<'a, S>, Viewer) -> View<'a, M> + Send + Sync + 'static,
    ) -> Self {
        Self {
            spec,
            kind,
            effects: None,
            variants: Vec::new(),
            body: Body::Personal(Arc::new(build)),
        }
    }
    pub(crate) fn personal_form(
        id: SurfaceId,
        build: impl Fn(Read<'_, S>, Viewer, forma_i18n::Localizer) -> NativeForm + Send + Sync + 'static,
        submit: impl Fn(Option<FormValues>) -> M + Send + Sync + 'static,
    ) -> Self {
        Self {
            spec: id.into(),
            kind: SurfaceKind::NativeForm,
            effects: None,
            variants: Vec::new(),
            body: Body::PersonalForm(Arc::new(build), Arc::new(submit)),
        }
    }
    pub(crate) fn with_effects(
        mut self,
        effects: Option<Box<crate::screen::EffectSelection<S>>>,
    ) -> Self {
        self.effects = effects;
        self
    }

    /// All effect declarations, independent of the current viewer and model.
    pub fn post_resources(&self) -> impl Iterator<Item = &forma_post::PostEffect> {
        self.effects
            .iter()
            .flat_map(|s| s.layers.iter().map(|(effect, _)| effect))
    }
    /// Whether the surface has a post effect selector.
    pub fn has_post_effects(&self) -> bool {
        self.effects.is_some()
    }

    /// Resolve presentation outside the shared view cache.
    pub fn post_effects<'a>(
        &self,
        model: impl Into<Read<'a, S>>,
        context: crate::ScreenContext<'_>,
    ) -> crate::PostEffects
    where
        S: 'a,
    {
        self.effects
            .as_ref()
            .map_or_else(Default::default, |effects| {
                effects.resolve(model.into(), context)
            })
    }

    /// Whether rendering requires a specific connection.
    pub fn is_personal(&self) -> bool {
        matches!(self.body, Body::Personal(_) | Body::PersonalForm(..))
    }
    pub(crate) fn view(
        spec: SurfaceSpec,
        kind: SurfaceKind,
        f: impl for<'a> Fn(Read<'a, S>) -> View<'a, M> + Send + Sync + 'static,
    ) -> Self {
        Self {
            spec,
            kind,
            effects: None,
            variants: Vec::new(),
            body: Body::View(Arc::new(f)),
        }
    }
    pub(crate) fn form(
        id: SurfaceId,
        build: impl Fn(Read<'_, S>, forma_i18n::Localizer) -> NativeForm + Send + Sync + 'static,
        submit: impl Fn(Option<FormValues>) -> M + Send + Sync + 'static,
    ) -> Self {
        Self {
            spec: id.into(),
            kind: SurfaceKind::NativeForm,
            effects: None,
            variants: Vec::new(),
            body: Body::NativeForm(Arc::new(build), Arc::new(submit)),
        }
    }
    /// Borrow the name used to mount or navigate to this surface.
    pub const fn id(&self) -> &SurfaceId {
        &self.spec.id
    }
    /// Whether the host may memoize this view and its message bindings.
    pub const fn is_memoized(&self) -> bool {
        self.spec.memoized && !matches!(self.body, Body::Personal(_) | Body::PersonalForm(..))
    }
    /// Return the presentation mode and any placement or sizing data.
    pub fn kind(&self) -> SurfaceKind {
        self.kind.clone()
    }

    /// Resolve the local content. The host positions HUD layers.
    ///
    /// # Errors
    ///
    /// Rejects form surfaces and invalid declarations.
    pub fn resolve<'a>(
        &self,
        model: impl Into<Read<'a, S>>,
        theme: &Theme,
        session: &Session,
    ) -> Result<Resolved<Binding<M>>, EngineError>
    where
        S: 'a,
    {
        self.compose(model, theme, session).map(Into::into)
    }
    /// Resolve a mounted subtree before wrapping it in host-specific layers.
    ///
    /// # Errors
    ///
    /// Rejects form surfaces and invalid view declarations, including unsupported surface
    /// features.
    pub fn compose<'a>(
        &self,
        model: impl Into<Read<'a, S>>,
        theme: &Theme,
        session: &Session,
    ) -> Result<forma_model::Node<Binding<M>>, EngineError>
    where
        S: 'a,
    {
        self.compose_for(model, theme, session, None)
    }
    /// Resolve the presentation for a particular connection.
    ///
    /// # Errors
    /// Returns an error for personal content without a viewer or for forms.
    pub fn compose_for<'a>(
        &self,
        model: impl Into<Read<'a, S>>,
        theme: &Theme,
        session: &Session,
        viewer: Option<Viewer>,
    ) -> Result<forma_model::Node<Binding<M>>, EngineError>
    where
        S: 'a,
    {
        self.compose_localized(model, theme, session, viewer, None)
    }
    /// Resolve a surface using the host's negotiated locale.
    ///
    /// # Errors
    /// Returns an error for personal content without a viewer or for forms.
    pub fn compose_localized<'a>(
        &self,
        model: impl Into<Read<'a, S>>,
        theme: &Theme,
        session: &Session,
        viewer: Option<Viewer>,
        locale: Option<forma_i18n::Localizer>,
    ) -> Result<forma_model::Node<Binding<M>>, EngineError>
    where
        S: 'a,
    {
        let view = match self.implementation(theme) {
            Body::View(build) => build(model.into()),
            Body::World(..) => return Err(EngineError::InvalidState("use world_view for a world")),
            Body::Personal(build) => build(
                model.into(),
                viewer.ok_or(EngineError::InvalidState("personal view requires a viewer"))?,
            ),
            _ => return Err(EngineError::InvalidState("use fields for a native form")),
        };
        self.finish(view, theme, session, locale)
    }

    fn finish(
        &self,
        view: View<'_, M>,
        theme: &Theme,
        session: &Session,
        locale: Option<forma_i18n::Localizer>,
    ) -> Result<forma_model::Node<Binding<M>>, EngineError> {
        let view = if let Some(locale) = locale {
            view.localized(locale)
        } else {
            view
        };
        let mut tree = view.compose_mounted(
            theme,
            &session.viewports,
            self.kind.capabilities(),
            session.sampling,
            Default::default(),
            Some(session.locals()),
        )?;
        session.prepare(&mut tree);
        Ok(tree)
    }
    /// Produce native form fields for the current model.
    pub fn fields<'a>(&self, model: impl Into<Read<'a, S>>) -> Option<NativeForm>
    where
        S: 'a,
    {
        self.fields_for(model, None)
    }
    /// Build form fields after resolving the connection.
    pub fn fields_for<'a>(
        &self,
        model: impl Into<Read<'a, S>>,
        viewer: Option<Viewer>,
    ) -> Option<NativeForm>
    where
        S: 'a,
    {
        self.fields_localized(model, viewer, Default::default())
    }
    /// Resolve native fields once. A later language change never rewrites submitted IDs.
    pub fn fields_localized<'a>(
        &self,
        model: impl Into<Read<'a, S>>,
        viewer: Option<Viewer>,
        locale: forma_i18n::Localizer,
    ) -> Option<NativeForm>
    where
        S: 'a,
    {
        match &self.body {
            Body::NativeForm(build, _) => Some(build(model.into(), locale)),
            Body::PersonalForm(build, _) => Some(build(model.into(), viewer?, locale)),
            _ => None,
        }
    }
    /// Turn a validated submission or cancellation into a model message.
    ///
    /// Hosts should check submitted data with [`NativeForm::validate_values`] first.
    /// Pass `None` when the player cancels. Returns `None` for other surface kinds.
    pub fn submit(&self, values: Option<FormValues>) -> Option<M> {
        if let Body::NativeForm(_, submit) | Body::PersonalForm(_, submit) = &self.body {
            Some(submit(values))
        } else {
            None
        }
    }
}
