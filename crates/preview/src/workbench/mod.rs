//! Register views and resources shared by compilation and live sessions.
mod build;
pub use build::Coverage;
mod drawing;
mod program;
mod runtime;

use crate::PreviewEntry;
use drawing::{DrawingBuilder, drawing, raw_drawing};
use forma_assets::{Image, Mask, PixelRegistration, VectorSupport};
use forma_model::{EngineError, FormValues, ImageRef, Input, NativeForm, Node};
use forma_render::{CustomLayout, Engine, HudPlacement, NativeDialogSpec, motion::Tracks};
use std::{
    collections::BTreeMap,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

// Keep staged frames isolated while sharing unchanged entries across snapshots.
#[derive(Default)]
struct Worlds(Mutex<BTreeMap<usize, Arc<crate::world::Retained>>>);
impl Clone for Worlds {
    fn clone(&self) -> Self {
        let entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Self(Mutex::new(entries.clone()))
    }
}

#[derive(Clone)]
struct Snapshot {
    mounts: Arc<Mounts>,
    batch: Option<Arc<WorldBatch>>,
    observer_theme: Option<Arc<Appearance>>,
    observer_catalog: Option<&'static forma_i18n::Catalog>,
    world_clock: Duration,
    worlds: Worlds,
    client_locale: String,
    preference: forma_i18n::LocalePreference,
    sample_preferences: Option<forma_model::ThemePreferences>,
    environment: crate::PreviewEnvironment,
    resolved: std::sync::OnceLock<(usize, forma_model::Theme)>,
    // Only the immutable model and the viewer participate in the selector.
    preferences: std::sync::OnceLock<forma_model::ThemePreferences>,
    viewer: forma_runtime::Viewer,
    mount: forma_runtime::MountId,
    store: Arc<dyn std::any::Any + Send + Sync>,
    session: Arc<forma_runtime::Session>,
}

impl Snapshot {
    fn configure_observer(&mut self, registry: &Registry) {
        self.observer_theme = registry.observer_theme.clone();
        self.observer_catalog = registry.catalog;
    }
    fn direct_theme(&self) -> forma_model::Theme {
        self.observer_theme
            .as_ref()
            .and_then(|f| f(self))
            .unwrap_or_default()
            .accessible(&forma_model::Accessibility {
                reduced_motion: self.environment.reduced_motion,
                ..Default::default()
            })
    }
    fn set_viewer(&mut self, viewer: forma_runtime::Viewer) {
        self.worlds = Default::default();
        self.viewer = viewer;
        self.preferences.take();
        self.resolved.take();
    }

    fn set_store(&mut self, store: Arc<dyn std::any::Any + Send + Sync>) {
        if !Arc::ptr_eq(&self.store, &store) {
            self.preferences.take();
            self.resolved.take();
            self.store = store;
        }
    }

    fn new(store: impl Send + Sync + 'static) -> Self {
        Self {
            mounts: Default::default(),
            batch: None,
            observer_theme: None,
            observer_catalog: None,
            world_clock: Duration::ZERO,
            worlds: Default::default(),
            client_locale: String::new(),
            preference: Default::default(),
            sample_preferences: None,
            preferences: Default::default(),
            resolved: Default::default(),
            environment: Default::default(),
            viewer: forma_runtime::Viewer {
                player: forma_runtime::PlayerId(1),
                connection: forma_runtime::ConnectionId(1),
            },
            mount: Default::default(),
            store: Arc::new(store),
            session: Arc::default(),
        }
    }
}

enum Navigation {
    OpenPage(String),
    Back,
    ClosePage,
}

/// Context passed into `Workbench` interaction and form callbacks.
pub struct ActionContext {
    input: Input,
    state: Snapshot,
    elapsed: Duration,
    push_check: Result<(), EngineError>,
    scheduled: Vec<(Duration, Scheduled)>,
    batch: Option<Vec<PendingCommands>>,
    navigating: bool,
    navigation: Option<Navigation>,
    status: Option<String>,
}

impl ActionContext {
    fn new(input: Input, local: &WorkbenchLocal) -> Self {
        Self {
            input,
            state: local.state.clone(),
            elapsed: local.elapsed,
            push_check: local.history.check_push(),
            scheduled: Vec::new(),
            batch: None,
            navigating: false,
            navigation: None,
            status: None,
        }
    }

    /// Pointer or world hit coordinates relative to the activated control, when available.
    pub fn local(&self) -> Option<[i32; 2]> {
        self.input.local()
    }

    /// The complete logical input, including modifiers and shortcuts.
    pub fn input(&self) -> &Input {
        &self.input
    }

    /// Open a screen, native dialog or native form by ID. HUDs and world panels are sidebar entries only.
    pub fn open_page(&mut self, entry_id: impl Into<String>) {
        self.navigation = Some(Navigation::OpenPage(entry_id.into()));
    }
    /// Return to the previous foreground page, or close the page if history is empty.
    pub fn back(&mut self) {
        self.navigation = Some(Navigation::Back);
    }
    /// Close the foreground page and discard pending callbacks and navigation history.
    pub fn close_page(&mut self) {
        self.navigation = Some(Navigation::ClosePage);
    }

    /// Display a short status message in the workbench inspector.
    pub fn status(&mut self, message: impl Into<String>) {
        self.status = Some(message.into());
    }
}

// Only held on the dispatch stack. An external effect need not be Clone or Send.
type PendingCommands = Box<dyn FnOnce(&mut ActionContext) -> Result<(), String>>;
type Scheduled = Box<dyn FnOnce(&mut ActionContext) -> Result<(), String> + Send>;
type ActionCallback = Arc<dyn Fn(&mut ActionContext) -> Result<(), String> + Send + Sync>;
type ActionHandler<A> = Arc<dyn Fn(&mut ActionContext, &A) -> Result<(), String> + Send + Sync>;

/// Type-erased action callback stored inside `Workbench` surfaces.
#[derive(Clone)]
pub struct WorkbenchAction(ActionCallback);

impl WorkbenchAction {
    fn from_infallible(action: Infallible) -> Self {
        match action {}
    }

    fn bind<A: Send + Sync + 'static>(handler: &ActionHandler<A>, action: A) -> Self {
        let handler = Arc::clone(handler);
        Self(Arc::new(move |ctx| handler(ctx, &action)))
    }
}

type Builder<T> = Arc<dyn Fn(&Snapshot) -> Result<T, EngineError> + Send + Sync>;
type DialogBuilder = Builder<NativeDialogSpec<WorkbenchAction>>;
type FormBuilder = Builder<NativeForm>;
type FormSubmit =
    Arc<dyn Fn(&mut ActionContext, Option<FormValues>) -> Result<(), String> + Send + Sync>;
type AtlasHook = Arc<dyn Fn(&mut forma_assets::Atlas) -> Result<(), EngineError> + Send + Sync>;
type PrecompileHook =
    Arc<dyn Fn(&Engine<'_>, &mut forma_assets::Atlas) -> Result<(), EngineError> + Send + Sync>;
type ResetHook = Arc<dyn Fn() + Send + Sync>;
type TickHook = Arc<dyn Fn(Duration) + Send + Sync>;

#[derive(Clone)]
enum EntryKind {
    Screen(DrawingBuilder),
    Hud(DrawingBuilder),
    NativeDialog(DialogBuilder),
    World(drawing::WorldBuilder),
    NativeForm(FormBuilder, FormSubmit),
}

impl EntryKind {
    fn is_page(&self) -> bool {
        matches!(
            self,
            Self::Screen(_) | Self::NativeDialog(_) | Self::NativeForm(..)
        )
    }
}
#[derive(Clone)]
struct WorkbenchEntry {
    meta: PreviewEntry,
    kind: EntryKind,
    // Only program declarations with fully tracked inputs can reuse a frame.
    delta: Option<ModelDelta>,
    appearance: Option<Arc<Appearance>>,
    post_effects: Option<Arc<ScreenEffects>>,
    personal: bool,
    world_motion: forma_render::motion::MotionPolicy,
}

// A staged render must never update the running session's animation tracks.
#[derive(Default)]
struct Motion(Mutex<MotionState>);

impl Clone for Motion {
    fn clone(&self) -> Self {
        let state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Self(Mutex::new(state.clone()))
    }
}

#[derive(Default, Clone)]
struct MotionState {
    observed: Option<Observed>,
    events: Vec<(WorkbenchAction, forma_model::AnimationOutcome)>,
    checkpoint: Option<(Arc<Tracks>, Option<Duration>)>,
    tracks: Arc<Tracks>,
    next_motion: Option<Duration>,
}

#[derive(Clone)]
struct Observed {
    revision: u64,
    fields: forma_runtime::Dependencies,
    locale: forma_i18n::Localizer,
    environment: crate::PreviewEnvironment,
}

type ModelDelta = fn(&Snapshot) -> Option<(u64, &forma_runtime::ChangeSet)>;
type ScreenEffects = dyn Fn(&Snapshot) -> forma_runtime::PostEffects + Send + Sync;
type Appearance = dyn Fn(&Snapshot) -> Option<forma_model::Theme> + Send + Sync;

// Cloning a workbench starts a staged update. Only builder calls edit the registry.
#[derive(Clone, Default)]
struct Registry {
    observer_theme: Option<Arc<Appearance>>,
    catalog: Option<&'static forma_i18n::Catalog>,
    samples: Vec<Snapshot>,
    viewport_samples: Vec<(String, Snapshot)>,
    post_resources: Vec<forma_post::PostEffect>,
    theme_samples: Vec<(String, forma_model::ThemePreferences)>,
    cursor_style: Option<forma_model::CursorStyle>,
    title: String,
    locale: String,
    fonts: Vec<Vec<u8>>,
    native_fonts: forma_assets::NativeFonts,
    sprites: Vec<(String, PixelRegistration<Mask>)>,
    layers: Vec<(
        forma_model::StaticLayerRef,
        forma_runtime::StaticVisual,
        Arc<forma_model::Theme>,
    )>,
    images: Vec<(String, PixelRegistration<Image>)>,
    vector_support: VectorSupport,
    atlas_hooks: Vec<AtlasHook>,
    precompile_hooks: Vec<PrecompileHook>,
    reset_hooks: Vec<ResetHook>,
    tick_hooks: Vec<(Duration, TickHook)>,
    layouts: BTreeMap<&'static str, &'static (dyn CustomLayout + Sync)>,
    entries: Vec<WorkbenchEntry>,
}

/// Composable workbench supporting passive `PassiveNode` surfaces, independent action types,
/// shared state, navigation via `ActionContext`, declarative `Tracks` transitions,
/// periodic ticks, HUD stacks, text inputs, and custom layouts/atlases.
#[must_use]
#[derive(Clone)]
pub struct Workbench {
    registry: Arc<Registry>,
    initial: Snapshot,
    players: usize,
    smooth_preview: bool,
}

type PanelSessions = Arc<BTreeMap<usize, Arc<forma_runtime::Session>>>;

trait WorldControl: std::any::Any + Send + Sync {
    fn revoke(&self, viewer: forma_runtime::Viewer);
    fn deadline(&self) -> Option<Duration>;
    fn advance(&self, shared: &mut WorkbenchShared) -> Result<(), EngineError>;
}
type Mounts = Mutex<BTreeMap<usize, Arc<dyn WorldControl>>>;

// Candidate frames may clone a login. Revoke only after the last owner drops,
// without making the application or its caches keep a connection alive.
struct WorldLogin {
    viewer: forma_runtime::Viewer,
    mounts: std::sync::OnceLock<std::sync::Weak<Mounts>>,
}
impl Drop for WorldLogin {
    fn drop(&mut self) {
        let Some(mounts) = self.mounts.get().and_then(std::sync::Weak::upgrade) else {
            return;
        };
        let owners: Vec<_> = mounts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for owner in owners {
            owner.revoke(self.viewer);
        }
    }
}

struct WorldBatch {
    observers: [Snapshot; 2],
    prepared: std::sync::OnceLock<()>,
}

/// One model and one clock for the workbench, independent of player count.
#[derive(Clone)]
pub struct WorkbenchShared {
    world_errors: BTreeMap<usize, String>,
    mounts: Arc<Mounts>,
    store: Arc<dyn std::any::Any + Send + Sync>,
    tick_times: Vec<(Duration, Duration)>,
    tick_clock: Duration,
}

/// Local navigation, pending callbacks and interaction state for one login.
#[derive(Clone)]
pub struct WorkbenchLocal {
    login: Arc<WorldLogin>,
    initial_store: Arc<dyn std::any::Any + Send + Sync>,
    registry: Arc<Registry>,
    state: Snapshot,
    scheduled: Arc<Mutex<forma_runtime::Timers<Scheduled>>>,
    closed: bool,
    revision: u64,
    active: usize,
    panels: PanelSessions,
    history: forma_runtime::Navigator<(usize, Arc<forma_runtime::Session>)>,
    status: Option<String>,
    elapsed: Duration,
    smooth_preview: bool,
    motion: Motion,
}

impl Workbench {
    /// Resources declared on all screens, including inactive effects.
    pub fn post_resources(&self) -> &[forma_post::PostEffect] {
        &self.registry.post_resources
    }

    /// Start an empty workbench to register individual views manually.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            registry: Arc::new(Registry {
                title: title.into(),
                locale: "en-US".into(),
                ..Registry::default()
            }),
            initial: Snapshot::new(()),
            players: 1,
            smooth_preview: false,
        }
    }

    /// Resolve the theme of direct world declarations for each login.
    pub fn theme_for_viewer(
        mut self,
        select: impl Fn(forma_runtime::Viewer) -> forma_model::Theme + Send + Sync + 'static,
    ) -> Self {
        self.registry_mut().observer_theme = Some(Arc::new(move |s| Some(select(s.viewer))));
        self
    }
    /// Negotiate the language of direct world views with each simulated client.
    pub fn localization(mut self, catalog: &'static forma_i18n::Catalog) -> Self {
        self.registry_mut().catalog = Some(catalog);
        self
    }
    /// Set the number of simulated player slots. Sessions are created on demand.
    pub fn players(mut self, count: usize) -> Self {
        self.players = count.max(1);
        self
    }
    /// Select the installed native fonts for this workbench's resource pack.
    pub fn native_fonts(mut self, fonts: forma_assets::NativeFonts) -> Self {
        self.registry_mut().native_fonts = fonts;
        self
    }
    fn registry_mut(&mut self) -> &mut Registry {
        Arc::make_mut(&mut self.registry)
    }

    /// Choose the locale for text preparation.
    pub fn locale(mut self, locale: impl Into<String>) -> Self {
        self.registry_mut().locale = locale.into();
        self
    }

    /// Register font bytes for baked text.
    pub fn font(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.registry_mut().fonts.push(bytes.into());
        self
    }

    /// Register a fixed visual with the default theme. Program layers inherit
    /// their program theme automatically.
    pub fn static_layer(
        mut self,
        target: &forma_model::StaticLayerRef,
        draw: forma_runtime::StaticVisual,
    ) -> Self {
        self.registry_mut().layers.push((
            target.clone(),
            draw,
            Arc::new(forma_model::Theme::dark()),
        ));
        self
    }

    /// Register a named alpha mask for use as a sprite.
    pub fn sprite(
        mut self,
        name: impl Into<String>,
        mask: impl Into<PixelRegistration<Mask>>,
    ) -> Self {
        self.registry_mut().sprites.push((name.into(), mask.into()));
        self
    }

    /// Register a bitmap at its declared logical size.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Layout`] if the image and reference dimensions differ.
    pub fn image(
        mut self,
        target: &ImageRef,
        image: impl Into<PixelRegistration<Image>>,
    ) -> Result<Self, EngineError> {
        let image = image.into();
        image.check(target)?;
        self.registry_mut()
            .images
            .push((target.name.to_string(), image));
        Ok(self)
    }
    /// Select the surfaces that need vector carrier resources.
    pub fn vectors(mut self, support: VectorSupport) -> Self {
        self.registry_mut().vector_support = support;
        self
    }

    /// Set the additional animation recipe budget per transaction.
    pub fn image_frame_budget(self, limit: usize) -> Self {
        self.configure_atlas(move |a| {
            a.set_image_frame_budget(limit);
            Ok(())
        })
    }
    /// Supply a mesh or a composition of meshes for an item model or block ID.
    pub fn preview_model(
        self,
        id: impl Into<String>,
        model: forma_assets::models::StaticModel,
    ) -> Self {
        let id = id.into();
        let model = Arc::new(model);
        self.configure_atlas(move |a| a.preview_model(id.clone(), Arc::clone(&model)))
    }

    /// Import a static GLB during native resource preparation.
    #[cfg(all(feature = "build", not(target_arch = "wasm32")))]
    pub fn preview_glb(self, id: impl Into<String>, path: impl Into<std::path::PathBuf>) -> Self {
        let id = id.into();
        let path = path.into();
        self.configure_atlas(move |a| {
            use std::io::Read;
            let error =
                |e: String| EngineError::Field(format!("model {id} ({}): {e}", path.display()));
            let mut bytes = Vec::new();
            std::fs::File::open(&path)
                .and_then(|file| file.take(128 * 1024 * 1024 + 1).read_to_end(&mut bytes))
                .map_err(|e| error(e.to_string()))?;
            let model = forma_assets::models::StaticModel::from_glb(&bytes).map_err(error)?;
            a.preview_model(id.clone(), Arc::new(model))
        })
    }

    /// Configure custom atlas assets before view compilation.
    pub fn configure_atlas(
        mut self,
        hook: impl Fn(&mut forma_assets::Atlas) -> Result<(), EngineError> + Send + Sync + 'static,
    ) -> Self {
        self.registry_mut().atlas_hooks.push(Arc::new(hook));
        self
    }

    /// Compile alternate interactive states (such as open modals or disabled controls) into the atlas.
    pub fn precompile(
        mut self,
        hook: impl Fn(&Engine<'_>, &mut forma_assets::Atlas) -> Result<(), EngineError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.registry_mut().precompile_hooks.push(Arc::new(hook));
        self
    }

    /// Reset external shared state (such as `Arc<Mutex<T>>`) when the user clicks Reset in the workbench.
    pub fn on_reset(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.registry_mut().reset_hooks.push(Arc::new(hook));
        self
    }

    /// Apply screen cursor size and the feedback palette for screens and world panels.
    pub fn cursor_style(mut self, style: forma_model::CursorStyle) -> Self {
        self.registry_mut().cursor_style = Some(style);
        self
    }

    /// Sample visual changes at up to 60 Hz without changing business deadlines.
    pub fn smooth_preview(mut self, enabled: bool) -> Self {
        self.smooth_preview = enabled;
        self
    }

    /// Advance time-driven state (such as progress bars or `FixedStep` simulations) on a fixed interval.
    pub fn on_tick(
        mut self,
        interval: Duration,
        hook: impl Fn(Duration) + Send + Sync + 'static,
    ) -> Self {
        let clamped = interval.max(Duration::from_millis(16));
        self.registry_mut()
            .tick_hooks
            .push((clamped, Arc::new(hook)));
        self
    }

    /// Register a named layout for both resource compilation and rendering.
    pub fn layout(
        mut self,
        name: &'static str,
        layout: &'static (dyn CustomLayout + Sync),
    ) -> Self {
        self.registry_mut().layouts.insert(name, layout);
        self
    }

    fn push_entry(
        mut self,
        id: impl Into<String>,
        title: impl Into<String>,
        group: &'static str,
        kind: EntryKind,
    ) -> Self {
        self.registry_mut().entries.push(WorkbenchEntry {
            meta: PreviewEntry {
                id: id.into(),
                title: title.into(),
                group: Some(group.into()),
                route: None,
            },
            kind,
            delta: None,
            appearance: None,
            post_effects: None,
            personal: false,
            world_motion: forma_render::motion::MotionPolicy::Economy,
        });
        self
    }

    /// Register an interactive foreground screen with its own action type.
    pub fn screen<A: Send + Sync + 'static>(
        self,
        id: impl Into<String>,
        title: impl Into<String>,
        builder: impl Fn(&crate::PreviewEnvironment) -> Node<A> + Send + Sync + 'static,
        on_action: impl Fn(&mut ActionContext, &A) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        let handler: ActionHandler<A> = Arc::new(on_action);
        let builder = raw_drawing(
            move |env| Ok(builder(env)),
            move |act| WorkbenchAction::bind(&handler, act),
        );
        self.push_entry(id, title, "Screens", EntryKind::Screen(builder))
    }

    /// Register a single passive viewport-anchored HUD layer (`PassiveNode`).
    pub fn hud(
        self,
        id: impl Into<String>,
        title: impl Into<String>,
        layout: HudPlacement,
        builder: impl Fn(&crate::PreviewEnvironment) -> Node<Infallible> + Send + Sync + 'static,
    ) -> Self {
        let builder = raw_drawing(
            move |env| layout.place(builder(env)),
            WorkbenchAction::from_infallible,
        );
        self.push_entry(id, title, "HUD", EntryKind::Hud(builder))
    }

    /// Register a stack of passive viewport-anchored HUD layers (`PassiveNode`).
    pub fn hud_stack(
        self,
        id: impl Into<String>,
        title: impl Into<String>,
        builder: impl Fn(&crate::PreviewEnvironment) -> Vec<(HudPlacement, Node<Infallible>)>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        let builder = raw_drawing(
            move |env| {
                let mut root = Node::stack("hud-stack");
                for (index, (layout, view)) in builder(env).into_iter().enumerate() {
                    let placed = layout.place(view)?;
                    root = root.child(placed.scoped(&format!("hud-{index}")));
                }
                Ok(root)
            },
            WorkbenchAction::from_infallible,
        );
        self.push_entry(id, title, "HUD", EntryKind::Hud(builder))
    }

    /// Register a passive native dialog (`NativeDialogSpec<Infallible>`).
    pub fn native_dialog(
        self,
        id: impl Into<String>,
        title: impl Into<String>,
        builder: impl Fn(&crate::PreviewEnvironment) -> NativeDialogSpec<Infallible>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        let builder = Arc::new(move |state: &Snapshot| {
            let mut spec = builder(&state.environment);
            if state.environment.reduced_motion {
                spec.root_mut().reduce_motion();
            }
            Ok(spec.map_actions(WorkbenchAction::from_infallible))
        });
        self.push_entry(
            id,
            title,
            "Native dialogs",
            EntryKind::NativeDialog(builder),
        )
    }

    /// Register an interactive native dialog with its own action type.
    pub fn interactive_native_dialog<A: Send + Sync + 'static>(
        self,
        id: impl Into<String>,
        title: impl Into<String>,
        builder: impl Fn(&crate::PreviewEnvironment) -> NativeDialogSpec<A> + Send + Sync + 'static,
        on_action: impl Fn(&mut ActionContext, &A) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        let handler: ActionHandler<A> = Arc::new(on_action);
        let builder = Arc::new(move |state: &Snapshot| {
            let mut spec = builder(&state.environment);
            if state.environment.reduced_motion {
                spec.root_mut().reduce_motion();
            }
            Ok(spec.map_actions(|act| WorkbenchAction::bind(&handler, act)))
        });
        self.push_entry(
            id,
            title,
            "Native dialogs",
            EntryKind::NativeDialog(builder),
        )
    }

    /// Register a native form. A canceled form supplies no values to the callback.
    pub fn native_form(
        self,
        id: impl Into<String>,
        title: impl Into<String>,
        builder: impl Fn() -> NativeForm + Send + Sync + 'static,
        on_submit: impl Fn(&mut ActionContext, Option<FormValues>) -> Result<(), String>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.push_entry(
            id,
            title,
            "Native forms",
            EntryKind::NativeForm(Arc::new(move |_| Ok(builder())), Arc::new(on_submit)),
        )
    }
}

impl Registry {
    fn engine<'a>(&self, text: &'a dyn forma_layout::TextProvider) -> Engine<'a> {
        let mut engine = Engine::new(text);
        for (&name, &layout) in &self.layouts {
            engine.custom.insert(name.into(), layout);
        }
        engine
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PreviewApp, PreviewState};

    #[test]
    fn scheduled_messages_belong_to_one_connection() {
        let app = Workbench::new("Timers");
        let mut live = app.connect(app.initial.viewer);
        let mut update = app.test_update();
        let delay = Duration::from_millis(20);
        live.input(
            &mut update,
            WorkbenchAction(Arc::new(move |ctx| {
                ctx.scheduled.push((
                    delay,
                    Box::new(|ctx| {
                        ctx.status("delivered");
                        Ok(())
                    }),
                ));
                Ok(())
            })),
            Input::Confirm,
        )
        .unwrap();
        let other = app.connect(app.initial.viewer);
        assert_eq!(other.next_timer(), None);
        assert_eq!(live.next_timer(), Some(delay));
        live.advance_local(&mut update, delay);
        assert_eq!(live.status.as_deref(), Some("delivered"));
        assert_eq!(live.next_timer(), None);
    }

    #[test]
    fn staging_shares_assets_but_a_new_registration_is_local_to_its_builder() {
        let app = Workbench::new("Shared").font(vec![0; 4096]).hud(
            "first",
            "First",
            Default::default(),
            |_| Node::new("a"),
        );
        let staged = app.clone();
        assert!(Arc::ptr_eq(&app.registry, &staged.registry));
        let extended = staged.hud("second", "Second", Default::default(), |_| Node::new("b"));
        assert_eq!(app.entries().len(), 1);
        assert_eq!(extended.entries().len(), 2);
    }
}
