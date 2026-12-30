//! Application state, surface registration and input routing shared by Forma hosts.
//!
//! [`Program`] holds the initializer, update function and surface declarations.
//! Each call to [`Program::store`] creates an independent model. Use one store
//! for shared data or separate stores for personal settings. Each mounted
//! surface has a [`Session`] for its own focus requests and scroll positions.
//!
//! # Observe fields independently
//!
//! When only the clock changes, a host can reuse a display that read the score.
//!
//! ```
//! use forma_runtime::{Observable, Program, Tracker};
//!
//! #[derive(Default, Observable)]
//! struct Game {
//!     score: u32,
//!     seconds: u32,
//! }
//! let app = Program::new(Game::default, |tx, seconds, _| {
//!     tx.set_seconds(seconds);
//! });
//! let mut store = app.store();
//! let tracker = Tracker::default();
//! let revision = store.revision();
//! assert_eq!(*tracker.read(store.model()).score(), 0);
//! let fields = tracker.finish();
//! let _ = store.update(&app, 1).unwrap();
//! assert!(store.unchanged_since(revision, &fields));
//! ```
//!
//! # Processing a message
//!
//! For mounted events, [`Store::stage`] validates an entire batch against its
//! originating surface before returning it. Accept the optional replacement
//! store, then execute the [`Command`]s in order. [`Store::update`] provides
//! direct, in-place updates without a host.
//!
//! ```
//! use forma_runtime::{
//!     Command, ConnectionId, Effects, MountId, PlayerId, Program, SessionId,
//!     UpdateContext, UpdateSource, Viewer,
//! };
//! use forma_model::{EngineError, NativeForm};
//!
//! let app: Program<String, Option<String>> = Program::new(String::new, |name, value, _| {
//!     if let Some(value) = value {
//!         name.set(value);
//!     }
//!     Effects::none().then(Command::Back)
//! }).native_form("edit",
//!     |name| NativeForm::new("Profile").text("name", "Name", name.model(), 24),
//!     |values| values.and_then(|v| v.text("name").ok().map(str::to_owned)),
//! );
//! app.validate()?;
//! let mut store = app.store();
//! let event = UpdateContext::Mounted {
//!     viewer: Viewer { player: PlayerId(1), connection: ConnectionId(7) },
//!     surface: "edit".into(), mount: MountId(2), session: SessionId(3),
//!     source: UpdateSource::NativeForm,
//! };
//! let update = store.stage(&app, Some("Alex".into()), event)?;
//! if let Some(next) = update.store {
//!     store = next;
//! }
//! assert!(matches!(update.effects.into_iter().next(), Some(Command::Back)));
//! assert_eq!(store.model(), "Alex");
//! # Ok::<(), EngineError>(())
//! ```
//!
//! See [`Navigator`] for page history and [`Timers`] for delayed messages.

// Observable uses the same absolute path here and in other package targets.
extern crate self as forma_runtime;

mod context;
pub mod driver;
pub use context::{
    ConnectionId, PlayerId, UpdateContext, UpdateSource, Viewer, WindowId, WorldScope,
};
pub use forma_model::SessionId;
mod effects;
pub mod input;
mod navigation;
mod observe;
pub mod pointer;
mod screen;
pub use screen::{ActiveEffect, PostEffects, ScreenContext, ScreenSpec};
mod session;
mod store;
mod surface;
mod timers;
pub mod world;
pub use world::WorldView;

pub use effects::{Command, Effects};
pub use forma_runtime_macros::Observable;
pub use navigation::Navigator;
pub use observe::{Atom, ChangeSet, Dependencies, Field, Read, Tracker};
pub use session::{
    FocusMemory, FocusState, MountId, Revision, Session, SessionDiagnostic, SessionSample,
};
pub use store::{StagedUpdate, Store, Transaction};
pub use surface::{NativeDialogMode, Surface, SurfaceId, SurfaceKind, SurfaceSpec};
pub use timers::Timers;

use forma_model::{EngineError, FormValues, NativeForm, Theme, View, Visual};
use forma_render::HudPlacement;
use std::{convert::Infallible, sync::Arc};

/// A non-capturing factory evaluated only when preparing a pack.
pub type StaticVisual = fn() -> Visual<'static>;

/// Pack resources installed by a design, including inactive presets.
pub type ResourceHook = fn(&mut forma_render::Atlas) -> Result<(), EngineError>;

use forma_model::DesignIndex;
pub(crate) fn design_index(theme: &Theme) -> usize {
    theme.style::<DesignIndex>(Default::default(), false).0
}

type Update<S, M, E> =
    dyn Fn(&mut Transaction<'_, S>, M, UpdateContext) -> Effects<M, E> + Send + Sync;

/// A specific state and scroll position to exercise during resource checks.
pub struct ViewportSample<S> {
    /// Surface containing the viewport.
    pub surface: SurfaceId,
    /// Snapshot for this scenario.
    pub model: S,
    /// Encoded path including ancestor keys.
    pub viewport: forma_model::NodeId,
    /// Document position or keyed row.
    pub position: forma_model::ScrollTarget,
}

type Admission<S, M> = dyn Fn(&S, &UpdateContext, &M) -> bool + Send + Sync;
type WorldAnimation<M> = dyn Fn(&SurfaceId, world::AnimationEvent) -> Option<M> + Send + Sync;
type WorldEffect<E> = dyn Fn(&UpdateContext, E) -> Result<(), EngineError> + Send + Sync;
type Preferences<S> = dyn Fn(Read<'_, S>, Viewer) -> forma_model::ThemePreferences + Send + Sync;

/// An immutable application description shared by one or more hosts.
///
/// `S` is the model, `M` is the message type and `E` is the optional external
/// effect type. Return `()` for a model-only update or [`Effects`] to ask the
/// host to act. Surface names must be unique across all registrations.
///
/// | Method | Content | Input |
/// | --- | --- | --- |
/// | [`Self::screen`] | [`View`] | Pointer, keyboard, drag and scroll |
/// | [`Self::hud`] | [`Visual`] | Passive HUD |
/// | [`Self::world`] | [`WorldView`] | Spatial objects, embedded panels and interaction regions |
/// | [`Self::native_dialog`] | [`View`] | Primary activation |
/// | [`Self::native_form`] | [`NativeForm`] | Native fields, submission and cancellation |
///
/// Register alternate resource states with [`Self::sample`]. Use
/// [`SurfaceSpec::memoized`] for a pure view that a host may reuse across mounts.
#[must_use]
pub struct Program<S, M, E = Infallible> {
    init: Arc<dyn Fn() -> S + Send + Sync>,
    update: Arc<Update<S, M, E>>,
    admission: Option<Arc<Admission<S, M>>>,
    world_animation: Option<Arc<WorldAnimation<M>>>,
    world_effect: Option<Arc<WorldEffect<E>>>,
    surfaces: Vec<Surface<S, M>>,
    resources: Vec<ResourceHook>,
    localization: Option<&'static forma_i18n::Catalog>,
    theme: Theme,
    presets: Vec<(forma_model::ThemeId, Theme)>,
    preferences: Option<Arc<Preferences<S>>>,
    pointer: forma_model::PointerSettings,
    samples: Vec<S>,
    viewport_samples: Vec<ViewportSample<S>>,
    layers: Vec<(forma_model::StaticLayerRef, StaticVisual)>,
}

impl<S: 'static, M: 'static, E> Program<S, M, E> {
    /// Check input against the current model before staging an update.
    /// Both mounted and world contexts check control input and native form
    /// responses. Timers and animation events skip this predicate.
    /// Returning false rejects the action and preserves any valid pickup.
    pub fn admit_input(
        mut self,
        allow: impl Fn(&S, &UpdateContext, &M) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.admission = Some(Arc::new(allow));
        self
    }

    /// Deliver terminal events once per world scope, including while a page is open.
    pub fn on_world_animation(
        mut self,
        handler: impl Fn(&SurfaceId, world::AnimationEvent) -> Option<M> + Send + Sync + 'static,
    ) -> Self {
        self.world_animation = Some(Arc::new(handler));
        self
    }
    /// Handle external effects produced by scheduled world messages without a page.
    pub fn on_world_effect(
        mut self,
        handler: impl Fn(&UpdateContext, E) -> Result<(), EngineError> + Send + Sync + 'static,
    ) -> Self {
        self.world_effect = Some(Arc::new(handler));
        self
    }
    /// Whether the program consumes terminal world events.
    pub fn handles_world_animation(&self) -> bool {
        self.world_animation.is_some()
    }

    /// Connect an initial model to a reducer. A staged update copies the model
    /// only on the first effective in-place write. Whole-model replacements
    /// move the new value directly into the transaction.
    ///
    /// # Examples
    ///
    /// ```
    /// use forma_runtime::{Command, Effects, Program};
    /// enum Msg { Back, Add }
    /// let app: Program<u32, Msg> = Program::new(
    ///     || 0,
    ///     |model, msg, _| match msg {
    ///         Msg::Back => Effects::from(Command::Back),
    ///         Msg::Add => {
    ///             model.set(*model.read() + 1);
    ///             Effects::none()
    ///         }
    ///     },
    /// );
    /// let mut store = app.store();
    /// let _ = store.update(&app, Msg::Back).expect("model update");
    /// assert_eq!(store.revision(), 0);
    /// let _ = store.update(&app, Msg::Add).expect("model update");
    /// assert_eq!(*store.model(), 1);
    /// ```
    pub fn new<R: Into<Effects<M, E>>>(
        init: impl Fn() -> S + Send + Sync + 'static,
        update: impl Fn(&mut Transaction<'_, S>, M, UpdateContext) -> R + Send + Sync + 'static,
    ) -> Self {
        Self::empty(
            Arc::new(init),
            Arc::new(move |s, m, ctx| update(s, m, ctx).into()),
        )
    }

    fn empty(init: Arc<dyn Fn() -> S + Send + Sync>, update: Arc<Update<S, M, E>>) -> Self {
        Self {
            init,
            admission: None,
            world_animation: None,
            world_effect: None,
            update,
            surfaces: Vec::new(),
            resources: Vec::new(),
            localization: None,
            theme: Theme::dark(),
            presets: Vec::new(),
            preferences: None,
            pointer: Default::default(),
            samples: Vec::new(),
            viewport_samples: Vec::new(),
            layers: Vec::new(),
        }
    }

    /// Enable per-connection locale negotiation and sample every declared resource.
    pub fn localization(mut self, catalog: &'static forma_i18n::Catalog) -> Self {
        self.localization = Some(catalog);
        self
    }
    /// The catalog selected for this application.
    pub fn catalog(&self) -> Option<&'static forma_i18n::Catalog> {
        self.localization
    }
    /// Negotiate language for every presentation, including shared world content.
    pub fn localizer(
        &self,
        _surface: &Surface<S, M>,
        preference: &forma_i18n::LocalePreference,
        client: &str,
    ) -> Option<forma_i18n::Localizer> {
        self.localization
            .map(|catalog| catalog.select(preference, client))
    }
    /// Register a fixed decorative subtree for ahead-of-time layout.
    /// The factory uses the final program theme and never runs on player mounts.
    pub fn static_layer(
        mut self,
        target: &forma_model::StaticLayerRef,
        draw: StaticVisual,
    ) -> Self {
        self.layers.push((target.clone(), draw));
        self
    }

    /// Build-time resources in registration order.
    pub fn static_layers(&self) -> &[(forma_model::StaticLayerRef, StaticVisual)] {
        &self.layers
    }

    /// Set the rotation sensitivity for screen pointers.
    pub fn pointer(mut self, settings: forma_model::PointerSettings) -> Self {
        self.pointer = settings;
        self
    }

    /// Input defaults used by screen hosts.
    pub fn pointer_settings(&self) -> forma_model::PointerSettings {
        self.pointer
    }

    /// Register pack artwork. The same hook may be shared by several variants.
    pub fn resources(mut self, hooks: impl IntoIterator<Item = ResourceHook>) -> Self {
        for hook in hooks {
            if !self
                .resources
                .iter()
                .any(|f| std::ptr::fn_addr_eq(*f, hook))
            {
                self.resources.push(hook);
            }
        }
        self
    }
    /// Borrow the resource declarations for this program.
    pub fn resource_hooks(&self) -> &[ResourceHook] {
        &self.resources
    }

    /// Attach an alternate set of view builders in declaration order.
    /// # Errors
    /// Rejects variants that change route metadata or the number of surfaces.
    #[doc(hidden)]
    pub fn bind_design(
        mut self,
        first: usize,
        register: impl FnOnce(Self) -> Self,
    ) -> Result<Self, EngineError> {
        // Only collect routes. A second registration must never install a second
        // set of samples, preferences or other application-wide configuration.
        let alternate = register(Self::empty(
            Arc::clone(&self.init),
            Arc::clone(&self.update),
        ))
        .surfaces;
        if self.surfaces.len().checked_sub(first) != Some(alternate.len()) {
            return Err(EngineError::InvalidState(
                "designs must register the same surfaces",
            ));
        }
        for (route, other) in self.surfaces[first..].iter_mut().zip(alternate) {
            route.add_variant(other)?;
        }
        Ok(self)
    }

    /// Associate an already bound set of builders with an appearance preset.
    #[doc(hidden)]
    pub fn design_preset(self, name: forma_model::ThemeId, index: usize, theme: Theme) -> Self {
        self.theme_preset(name, theme.with_style(DesignIndex(index)))
    }

    /// Register an alternate theme for resource discovery and live selection.
    pub fn theme_preset(mut self, id: impl Into<forma_model::ThemeId>, theme: Theme) -> Self {
        self.presets.push((id.into(), theme));
        self
    }
    /// Select preferences independently for each observer.
    ///
    /// Keep this function pure. Hosts can reuse its result for the same viewer
    /// until a model field it read changes. Store changing preferences in the
    /// model so a transaction can invalidate the affected views.
    pub fn theme_for_viewer(
        mut self,
        choose: impl Fn(Read<'_, S>, Viewer) -> forma_model::ThemePreferences + Send + Sync + 'static,
    ) -> Self {
        self.preferences = Some(Arc::new(choose));
        self
    }
    /// Select observer preferences independently of a registered surface.
    pub fn viewer_preferences<'a>(
        &self,
        model: impl Into<Read<'a, S>>,
        viewer: Viewer,
    ) -> forma_model::ThemePreferences {
        self.preferences
            .as_ref()
            .map(|choose| choose(model.into(), viewer))
            .unwrap_or_default()
    }
    /// Whether this surface needs an identity to select its theme.
    pub fn uses_viewer_theme(&self, surface: &Surface<S, M>) -> bool {
        self.preferences.is_some() && !matches!(surface.kind(), SurfaceKind::NativeForm)
    }
    /// Pure theme inputs, suitable for a declaration cache key.
    pub fn preferences<'a>(
        &self,
        surface: &Surface<S, M>,
        model: impl Into<Read<'a, S>>,
        viewer: Option<Viewer>,
    ) -> forma_model::ThemePreferences {
        if self.uses_viewer_theme(surface)
            && let Some(viewer) = viewer
        {
            return self.viewer_preferences(model, viewer);
        }
        Default::default()
    }
    /// Resolve the root theme including host and surface constraints.
    pub fn surface_theme(
        &self,
        _surface: &Surface<S, M>,
        prefs: &forma_model::ThemePreferences,
        host: forma_model::Accessibility,
    ) -> Theme {
        self.resolve_theme(prefs).accessible(&host)
    }

    /// Registered preset names and themes in declaration order.
    pub fn theme_presets(&self) -> &[(forma_model::ThemeId, Theme)] {
        &self.presets
    }
    /// Look up a named preset. This also lets callers diagnose stale saved names.
    pub fn preset(&self, id: &forma_model::ThemeId) -> Option<&Theme> {
        self.presets
            .iter()
            .find(|(name, _)| name == id)
            .map(|(_, theme)| theme)
    }
    /// Check saved player choices before applying them.
    ///
    /// # Errors
    ///
    /// Identifies a missing preset by name. Hosts use [`Self::resolve_theme`]
    /// to keep a stale preference from preventing a surface from opening.
    pub fn try_resolve_theme(
        &self,
        p: &forma_model::ThemePreferences,
    ) -> Result<Theme, EngineError> {
        let base = match &p.preset {
            Some(id) => self
                .preset(id)
                .ok_or_else(|| EngineError::Field(format!("unknown theme preset '{}'", id.0)))?,
            None => &self.theme,
        };
        Ok(base.clone().with_preferences(p))
    }
    /// Resolve player preferences, falling back to the default for a removed preset.
    pub fn resolve_theme(&self, p: &forma_model::ThemePreferences) -> Theme {
        self.try_resolve_theme(p)
            .unwrap_or_else(|_| self.theme.clone().with_preferences(p))
    }
    /// Set the root theme for all surfaces.
    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = theme;
        self
    }

    /// Add an alternate state for resource discovery without running the reducer.
    pub fn sample(mut self, state: S) -> Self {
        self.samples.push(state);
        self
    }

    /// Include one explicit viewport scenario in both quick and full resource checks.
    pub fn sample_viewport(
        mut self,
        surface: impl Into<SurfaceId>,
        model: S,
        viewport: forma_model::NodeId,
        position: forma_model::ScrollTarget,
    ) -> Self {
        self.viewport_samples.push(ViewportSample {
            surface: surface.into(),
            model,
            viewport,
            position,
        });
        self
    }
    /// Surface-specific resource samples.
    pub fn viewport_samples(&self) -> &[ViewportSample<S>] {
        &self.viewport_samples
    }

    /// Resource states beyond the initial state.
    pub fn samples(&self) -> &[S] {
        &self.samples
    }

    /// Create a fresh model at revision zero using this program's initializer.
    ///
    /// Keep one store per player for personal settings. Share one store across
    /// mounts when changes should be visible to every viewer.
    ///
    /// # Examples
    ///
    /// ```
    /// use forma_runtime::Program;
    ///
    /// let app: Program<bool, bool> = Program::new(|| false, |muted, value, _| { muted.set(value); });
    /// let mut alex = app.store();
    /// let steve = app.store();
    /// let _ = alex.update(&app, true).expect("model update");
    /// assert!(*alex.model());
    /// assert!(!*steve.model());
    /// assert_eq!((alex.revision(), steve.revision()), (1, 0));
    /// ```
    pub fn store(&self) -> Store<S> {
        Store::new((self.init)())
    }

    /// Declare a full-screen interactive page.
    pub fn screen(
        mut self,
        spec: impl Into<ScreenSpec<S>>,
        view: impl for<'a> Fn(Read<'a, S>) -> View<'a, M> + Send + Sync + 'static,
    ) -> Self {
        let spec = spec.into();
        self.surfaces.push(
            Surface::view(spec.surface, SurfaceKind::Screen, view).with_effects(spec.effects),
        );
        self
    }

    /// Register a spatial hierarchy built from a single model snapshot.
    pub fn world(
        mut self,
        id: impl Into<world::WorldSpec<S>>,
        build: impl for<'a> Fn(Read<'a, S>) -> WorldView<'a, M> + Send + Sync + 'static,
    ) -> Self {
        self.surfaces
            .push(Surface::world(id.into(), Arc::new(build)));
        self
    }

    /// Declare a passive viewport-anchored layer.
    pub fn hud(
        mut self,
        id: impl Into<SurfaceSpec>,
        layout: HudPlacement,
        view: impl for<'a> Fn(Read<'a, S>) -> Visual<'a> + Send + Sync + 'static,
    ) -> Self {
        self.surfaces.push(Surface::view(
            id.into(),
            SurfaceKind::Hud(layout),
            move |s| view(s).into_view(),
        ));
        self
    }

    /// Declare a native dialog with an explicit snapshot or live mode.
    pub fn native_dialog(
        mut self,
        id: impl Into<SurfaceSpec>,
        mode: NativeDialogMode,
        view: impl for<'a> Fn(Read<'a, S>) -> View<'a, M> + Send + Sync + 'static,
    ) -> Self {
        self.surfaces.push(Surface::view(
            id.into(),
            SurfaceKind::NativeDialog(mode),
            view,
        ));
        self
    }

    /// Register typed submission and cancellation for native fields.
    ///
    /// `build` reads the current model when the form opens. The host calls
    /// `submit` with validated values on confirmation or `None` on cancellation.
    /// Both paths produce a message for the update function.
    pub fn native_form(
        mut self,
        id: impl Into<SurfaceId>,
        build: impl Fn(Read<'_, S>) -> NativeForm + Send + Sync + 'static,
        submit: impl Fn(Option<FormValues>) -> M + Send + Sync + 'static,
    ) -> Self {
        self.surfaces
            .push(Surface::form(id.into(), move |s, _| build(s), submit));
        self
    }

    /// Build an immutable native form snapshot in the language active when opened.
    pub fn native_form_localized(
        mut self,
        id: impl Into<SurfaceId>,
        build: impl Fn(Read<'_, S>, forma_i18n::Localizer) -> NativeForm + Send + Sync + 'static,
        submit: impl Fn(Option<FormValues>) -> M + Send + Sync + 'static,
    ) -> Self {
        self.surfaces.push(Surface::form(id.into(), build, submit));
        self
    }
    /// Build viewer-specific native form fields with a resolved localizer.
    pub fn native_form_localized_for_viewer(
        mut self,
        id: impl Into<SurfaceId>,
        build: impl Fn(Read<'_, S>, Viewer, forma_i18n::Localizer) -> NativeForm + Send + Sync + 'static,
        submit: impl Fn(Option<FormValues>) -> M + Send + Sync + 'static,
    ) -> Self {
        self.surfaces
            .push(Surface::personal_form(id.into(), build, submit));
        self
    }
    /// Declare a viewer-specific full-screen interactive page.
    pub fn screen_for_viewer(
        mut self,
        spec: impl Into<ScreenSpec<S>>,
        view: impl for<'a> Fn(Read<'a, S>, Viewer) -> View<'a, M> + Send + Sync + 'static,
    ) -> Self {
        let spec = spec.into();
        self.surfaces.push(
            Surface::personal(spec.surface, SurfaceKind::Screen, view).with_effects(spec.effects),
        );
        self
    }

    /// Declare a viewer-specific passive viewport-anchored layer.
    pub fn hud_for_viewer(
        mut self,
        id: impl Into<SurfaceSpec>,
        layout: HudPlacement,
        view: impl for<'a> Fn(Read<'a, S>, Viewer) -> Visual<'a> + Send + Sync + 'static,
    ) -> Self {
        self.surfaces.push(Surface::personal(
            id.into(),
            SurfaceKind::Hud(layout),
            move |s, v| view(s, v).into_view(),
        ));
        self
    }

    /// Declare a viewer-specific native dialog with an explicit snapshot or live mode.
    pub fn native_dialog_for_viewer(
        mut self,
        id: impl Into<SurfaceSpec>,
        mode: NativeDialogMode,
        view: impl for<'a> Fn(Read<'a, S>, Viewer) -> View<'a, M> + Send + Sync + 'static,
    ) -> Self {
        self.surfaces.push(Surface::personal(
            id.into(),
            SurfaceKind::NativeDialog(mode),
            view,
        ));
        self
    }

    /// Register viewer-specific fields with typed submission and cancellation for native fields.
    ///
    /// `build` reads the current model when the form opens. The host calls
    /// `submit` with validated values on confirmation or `None` on cancellation.
    /// Both paths produce a message for the update function.
    pub fn native_form_for_viewer(
        mut self,
        id: impl Into<SurfaceId>,
        build: impl Fn(Read<'_, S>, Viewer) -> NativeForm + Send + Sync + 'static,
        submit: impl Fn(Option<FormValues>) -> M + Send + Sync + 'static,
    ) -> Self {
        self.surfaces.push(Surface::personal_form(
            id.into(),
            move |s, v, _| build(s, v),
            submit,
        ));
        self
    }

    /// Root appearance used when resolving this program.
    pub fn appearance(&self) -> &Theme {
        &self.theme
    }

    /// Registered surfaces in declaration order.
    pub fn surfaces(&self) -> &[Surface<S, M>] {
        &self.surfaces
    }

    /// Find a unique surface by its public identifier.
    ///
    /// # Errors
    ///
    /// Returns an error for ambiguous, empty or unknown identifiers.
    pub fn surface(&self, id: &str) -> Result<&Surface<S, M>, EngineError> {
        let mut found = self.surfaces.iter().filter(|s| s.id().as_str() == id);
        match (found.next(), found.next()) {
            (Some(surface), None) if !id.trim().is_empty() => Ok(surface),
            _ => Err(EngineError::Field(format!(
                "expected one surface named '{id}'"
            ))),
        }
    }

    /// Check surface names and static layers before attaching a host.
    ///
    /// This check leaves the model uninitialized. A host checks each view or
    /// form against the current model when it builds that surface.
    ///
    /// # Errors
    ///
    /// Rejects empty programs, blank or duplicate surface names, invalid static
    /// layer declarations and duplicate layer names.
    pub fn validate(&self) -> Result<(), EngineError> {
        for (i, (name, _)) in self.presets.iter().enumerate() {
            if name.0.trim().is_empty() || self.presets[..i].iter().any(|(id, _)| id == name) {
                return Err(EngineError::Field(format!(
                    "blank or duplicate theme preset '{}'",
                    name.0
                )));
            }
        }
        if self.surfaces.is_empty() {
            return Err(EngineError::InvalidState("program has no surfaces"));
        }
        for (i, (target, _)) in self.layers.iter().enumerate() {
            target.validate()?;
            if self.layers[..i]
                .iter()
                .any(|(other, _)| other.name == target.name)
            {
                return Err(EngineError::Field(format!(
                    "duplicate static layer '{}'",
                    target.name
                )));
            }
        }
        for sample in &self.viewport_samples {
            if !self
                .surface(sample.surface.as_str())?
                .kind()
                .capabilities()
                .scroll
            {
                return Err(EngineError::Field(format!(
                    "{} does not support viewport samples",
                    sample.surface
                )));
            }
        }
        for surface in &self.surfaces {
            self.surface(surface.id().as_str())?;
        }
        Ok(())
    }
}
