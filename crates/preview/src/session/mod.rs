//! The simulation commits actions once. Publication can be retried independently.

mod background;
mod comparison;
use comparison::Companion;
mod frame;
mod input;
mod pixels;
#[cfg(all(
    test,
    feature = "build",
    feature = "server",
    not(target_arch = "wasm32")
))]
mod tests;

pub use pixels::PreviewRasterOptions;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub(crate) use pixels::{PixelRequest, PixelSource};

use crate::{
    PreviewApp, PreviewBundle, PreviewContext, PreviewEntry, PreviewState, PreviewSurface,
    PreviewUpdate,
};
use forma_assets::Atlas;
use forma_runtime::{ConnectionId, MountId, PlayerId, Viewer, WindowId};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::{sync::Arc, time::Duration};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionInfo<Title> {
    #[serde(default)]
    pub models: Arc<forma_assets::models::ModelCatalog>,
    pub post: Arc<crate::post::Resources>,
    pub players: usize,
    pub title: Title,
    pub entries: Vec<PreviewEntry>,
}

/// Local input changes commit together with the candidate application.
enum Change {
    Feedback,
    Environment,
    Refresh,
    Activate(usize),
    Remount,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlayerChange {
    Switch,
    Reconnect,
    Disconnect,
}

struct Capture {
    generation: u32,
    index: usize,
    drag: forma_runtime::input::DragCapture,
    start: [i32; 2],
}

impl Capture {
    fn matches(&self, generation: u32, index: usize, start: [i32; 2]) -> bool {
        self.generation == generation && self.index == index && self.start == start
    }
}

struct PublishedDownloads<L> {
    items: Vec<crate::PreviewDownload>,
    local: L,
}

/// A frame is sampled at publication time, even when a later application update fails.
struct PublishedFrame<A: PreviewApp> {
    surface: PreviewSurface<A::Action>,
    window: WindowId,
    interaction_revision: u64,
    world_input: Option<forma_runtime::world::WorldInput>,
    downloads: Option<Box<PublishedDownloads<A::Local>>>,
    elapsed: Duration,
    locale: forma_i18n::Localizer,
    world_hover: Option<crate::WorldHover>,
}

impl<A: PreviewApp> PublishedFrame<A> {
    fn snapshot(&self) -> bool {
        matches!(&self.surface, PreviewSurface::NativeForm(_))
            || matches!(&self.surface, PreviewSurface::NativeDialog(f) if f.exit().is_none())
    }
}

struct Connection<A: PreviewApp> {
    local: A::Local,
    viewer: Viewer,
    mount: MountId,
    advanced: Duration,
    deadline: Option<Duration>,
    frame: Option<Box<PublishedFrame<A>>>,
    pointer: Option<[i32; 2]>,
    hover: Option<String>,
}
impl<A: PreviewApp> Connection<A> {
    fn new(app: &A, viewer: Viewer, environment: crate::PreviewEnvironment, now: Duration) -> Self {
        let mut local = app.connect(viewer);
        local.set_environment(environment);
        Self {
            local,
            viewer,
            mount: MountId(1),
            advanced: now,
            deadline: None,
            frame: None,
            pointer: None,
            hover: None,
        }
    }

    fn window(&self) -> WindowId {
        self.viewer.window(self.mount)
    }
    fn context<'a>(&self, shared: &'a A::Shared) -> PreviewContext<'a, A::Shared> {
        PreviewContext {
            window: self.window(),
            now: self.advanced,
            advanced_at: self.advanced,
            shared,
            observed: None,
        }
    }
    fn resume(&mut self, shared: &A::Shared, now: Duration) {
        self.local.resume(PreviewContext {
            now,
            ..self.context(shared)
        });
    }
    fn remount(&mut self, shared: &A::Shared) {
        self.mount.0 += 1;
        self.pointer = None;
        self.hover = None;
        self.resume(shared, self.advanced);
    }
    fn advance(&mut self, now: Duration, shared: &mut A::Shared) -> bool {
        let delta = now.saturating_sub(self.advanced);
        self.advanced = now;
        self.apply(shared, |local, ctx| local.advance_local(ctx, delta))
    }

    fn suspend(&mut self, shared: &mut A::Shared) -> bool {
        self.apply(shared, PreviewState::suspend)
    }

    // Infallible clock and lifecycle steps can mutate the local state in place.
    // The result tells the scheduler whether a shared write occurred.
    fn apply(
        &mut self,
        shared: &mut A::Shared,
        update: impl FnOnce(&mut A::Local, &mut PreviewUpdate<'_, A::Shared>),
    ) -> bool {
        let mut ctx = PreviewUpdate {
            window: self.window(),
            now: self.advanced,
            shared: Cow::Borrowed(shared),
            remount: false,
        };
        update(&mut self.local, &mut ctx);
        let remount = ctx.remount;
        let changed = if let Cow::Owned(next) = ctx.shared {
            *shared = next;
            true
        } else {
            false
        };
        if remount {
            self.remount(shared);
        }
        changed
    }

    fn surface(&self) -> Option<&PreviewSurface<A::Action>> {
        self.frame.as_ref().map(|f| &f.surface)
    }
    fn surface_mut(&mut self) -> Option<&mut PreviewSurface<A::Action>> {
        self.frame.as_mut().map(|f| &mut f.surface)
    }
    fn park(&mut self, hover: Option<crate::WorldHover>) {
        if let Some(frame) = self.surface().and_then(PreviewSurface::panel) {
            self.hover = hover
                .and_then(crate::WorldHover::control)
                .and_then(|id| frame.target(id))
                .map(|hit| hit.area.key.to_string());
        }
        if self
            .frame
            .as_ref()
            .is_some_and(|f| !f.snapshot() || f.window != self.window())
        {
            self.frame = None;
        } else if let Some(frame) = &mut self.frame {
            frame.downloads = None;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Publication {
    Initial,
    Restoring,
    Ready,
    Retry,
}

/// Interactive preview session managing state transitions, damage tracking, and pixel output.
pub struct PreviewSession<A: PreviewApp> {
    visual_time: Duration,
    shared_advanced: Duration,
    background: background::Background<A>,
    companion: Option<Box<Companion<A>>>,
    rendering_peer: bool,
    capture: Option<Capture>,
    pressed: Option<usize>,
    player: usize,
    connection: u64,
    environment: crate::PreviewEnvironment,
    app: A,
    shared: A::Shared,
    active: Connection<A>,
    pending: Option<Change>,
    // Only a failed mixed wheel publication needs to retain its motion source.
    retry_scroll: Option<Box<PreviewSurface<A::Action>>>,
    publication: Publication,
    bundle: Arc<PreviewBundle>,
    revision: forma_runtime::Revision,
    encoder: crate::snapshot::Encoder,
    next_delay: Option<Duration>,
    focus: Option<usize>,
    memory: forma_runtime::FocusMemory,
    world_hover: Option<crate::WorldHover>,
    pub(crate) paused: bool,
    pub(crate) gesture_owner: Option<u64>,
    pub(crate) wheel_chain: Option<crate::protocol::WheelChain>,
}

impl<A: PreviewApp + Default> PreviewSession<A> {
    /// Decode bundled resources and start with the default application.
    ///
    /// # Errors
    ///
    /// Returns the decoding error if the bundle is invalid.
    pub fn from_bundle_bytes(bytes: &[u8]) -> Result<Self, String> {
        let bundle = PreviewBundle::decode(bytes).map_err(|error| error.to_string())?;
        Ok(Self::from_bundle(bundle))
    }

    /// Start with the default application and a decoded bundle.
    pub fn from_bundle(bundle: PreviewBundle) -> Self {
        Self::with_app(A::default(), bundle)
    }

    /// Prepare preview resources from an atlas and use the default application.
    ///
    /// # Errors
    ///
    /// Reports failures while preparing the glyph index or drawing resources.
    pub fn from_atlas(atlas: &Atlas) -> Result<Self, String> {
        let bundle = PreviewBundle::from_atlas(atlas).map_err(|error| error.to_string())?;
        Ok(Self::from_bundle(bundle))
    }
}

impl<A: PreviewApp> PreviewSession<A> {
    /// Pair an immutable configuration with its resources.
    pub fn with_app(app: A, bundle: PreviewBundle) -> Self {
        let environment = crate::PreviewEnvironment::default();
        let shared = app.create_shared();
        let viewer = Viewer {
            player: PlayerId(1),
            connection: ConnectionId(1),
        };
        let mut active = Connection::new(&app, viewer, environment, Duration::ZERO);
        active.resume(&shared, Duration::ZERO);
        Self {
            visual_time: Duration::ZERO,
            shared_advanced: Duration::ZERO,
            background: background::Background::new(),
            companion: None,
            rendering_peer: false,
            capture: None,
            pressed: None,
            player: 0,
            connection: 1,
            environment,
            app,
            shared,
            active,
            pending: None,
            retry_scroll: None,
            publication: Publication::Initial,
            bundle: Arc::new(bundle),
            revision: forma_runtime::Revision::default(),
            encoder: crate::snapshot::Encoder::default(),
            next_delay: None,
            focus: None,
            memory: forma_runtime::FocusMemory::default(),
            world_hover: None,
            paused: false,
            gesture_owner: None,
            wheel_chain: None,
        }
    }

    /// Active zero-based player slot.
    pub fn player(&self) -> usize {
        self.player
    }
    /// Switch a live or offline workbench to another independent connection.
    ///
    /// # Errors
    /// Rejects unknown players, outstanding staged frames or a failed drag cancellation.
    pub fn switch_player(&mut self, slot: usize) -> Result<(), String> {
        if self.compared_player() == Some(slot) {
            return self.focus_companion();
        }
        self.select_player(slot, PlayerChange::Switch)
    }
    /// End a connection and discard its local navigation and timers. If this
    /// is the active player, move to another slot first.
    ///
    /// # Errors
    /// Rejects unknown slots, pending updates and disconnecting the only slot.
    pub fn disconnect(&mut self, slot: usize) -> Result<(), String> {
        if self.has_pending_action() || slot >= self.app.player_count() {
            return Err("invalid player disconnect".into());
        }
        if self.compared_player() == Some(slot) {
            self.companion = None;
            return Ok(());
        }
        if slot == self.player && self.companion.is_some() {
            self.focus_companion()?;
            self.companion = None;
            return Ok(());
        }
        if slot == self.player {
            let next = self
                .background
                .first_slot()
                .or_else(|| (0..self.app.player_count()).find(|&s| s != slot))
                .ok_or("no other player slot")?;
            return self.select_player(next, PlayerChange::Disconnect);
        }
        self.background.remove(slot);
        Ok(())
    }

    /// Discard a player's local state and start a new connection.
    ///
    /// # Errors
    /// Rejects unknown players, outstanding staged frames or a failed drag cancellation.
    pub fn reconnect(&mut self, slot: usize) -> Result<(), String> {
        if self.compared_player() == Some(slot) {
            self.focus_companion()?;
        }
        self.select_player(slot, PlayerChange::Reconnect)
    }
    fn has_pending_action(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| !matches!(p, Change::Environment))
    }
    fn select_player(&mut self, slot: usize, change: PlayerChange) -> Result<(), String> {
        if self.has_pending_action() || slot >= self.app.player_count() {
            return Err("invalid player switch".into());
        }
        if slot == self.player && change == PlayerChange::Switch {
            return Ok(());
        }
        let park = slot != self.player && change != PlayerChange::Disconnect;
        if park {
            self.cancel_drag()?;
        }
        self.pending = None;
        let shared_was_idle = self.app.shared_deadline(&self.shared).is_none();
        let mut changed = self.active.suspend(&mut self.shared);
        let saved = self
            .background
            .remove(slot)
            .filter(|_| change != PlayerChange::Reconnect);
        let mut next = saved.unwrap_or_else(|| self.connect(slot));
        next.resume(&self.shared, self.visual_time);
        let mut old = std::mem::replace(&mut self.active, next);
        if park {
            old.park(self.world_hover);
            self.background
                .insert(self.player, old, &self.shared, self.visual_time);
        }
        self.player = slot;
        self.clear_input();
        self.publication = Publication::Restoring;
        if self.active.advanced < self.visual_time {
            changed |= self.active.advance(self.visual_time, &mut self.shared);
        }
        if changed {
            if shared_was_idle {
                self.shared_advanced = self.visual_time;
            }
            self.background
                .shared_changed(&self.shared, self.visual_time);
        }
        Ok(())
    }

    fn clear_input(&mut self) {
        self.retry_scroll = None;
        self.wheel_chain = None;
        self.gesture_owner = None;
        self.capture = None;
        self.pressed = None;
        self.world_hover = None;
        self.focus = None;
        self.memory = Default::default();
    }

    fn connect(&mut self, slot: usize) -> Connection<A> {
        self.connection += 1;
        let viewer = Viewer {
            player: PlayerId(slot as u128 + 1),
            connection: ConnectionId(self.connection),
        };
        Connection::new(&self.app, viewer, self.environment, self.visual_time)
    }

    /// Application configuration.
    pub fn app(&self) -> &A {
        &self.app
    }
    /// Active player's accepted local state.
    pub fn local(&self) -> &A::Local {
        &self.active.local
    }
    /// The sole shared model for all connected players.
    pub fn shared(&self) -> &A::Shared {
        &self.shared
    }
    /// Identity assigned at login.
    pub fn viewer(&self) -> Viewer {
        self.active.viewer
    }
    /// Current window, including any accepted navigation awaiting publication.
    pub fn window(&self) -> WindowId {
        self.active.window()
    }
    pub(crate) fn wheel_target(&self, point: [i32; 2]) -> Option<&str> {
        let region = match self.active.surface()? {
            PreviewSurface::Screen(frame) => frame.scroll_region_at(point)?,
            PreviewSurface::World(frame) => frame.active()?.scroll_region_at(point)?,
            _ => return None,
        };
        Some(&region.key)
    }

    /// Interaction state, when the application uses the program runtime.
    pub fn session(&self) -> Option<&forma_runtime::Session> {
        self.local().session()
    }
    /// Current foreground deadlines and motion preference.
    pub fn timing(&self) -> crate::PreviewTiming {
        self.local().timing(self.active.context(&self.shared))
    }

    /// Time remaining until the shared clock next needs to advance.
    pub fn shared_due(&self) -> Option<Duration> {
        self.app
            .shared_deadline(&self.shared)
            .map(|due| due.saturating_sub(self.visual_time))
    }

    fn update(
        &mut self,
        change: Change,
        apply: impl FnOnce(&mut A::Local, &mut PreviewUpdate<'_, A::Shared>) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut local = self.active.local.clone();
        let mut ctx = PreviewUpdate {
            window: self.window(),
            now: self.visual_time,
            shared: Cow::Borrowed(&self.shared),
            remount: false,
        };
        apply(&mut local, &mut ctx)?;
        self.active.local = local;
        let remount = ctx.remount || matches!(change, Change::Remount);
        if let Cow::Owned(shared) = ctx.shared {
            if self.app.shared_deadline(&self.shared).is_none() {
                self.shared_advanced = self.visual_time;
            }
            self.shared = shared;
            self.background
                .shared_changed(&self.shared, self.visual_time);
        }
        self.pending = Some(if remount {
            self.active.remount(&self.shared);
            Change::Remount
        } else {
            change
        });
        Ok(())
    }

    /// Serialize the application title and selectable entries as JSON.
    ///
    /// # Errors
    ///
    /// Reports failure to encode the application metadata.
    pub fn info(&self) -> Result<String, String> {
        serde_json::to_string(&self.describe::<&str>()).map_err(|error| error.to_string())
    }

    // The wire encoder borrows the title. A local workbench owns it for its lifetime.
    pub(crate) fn describe<'a, Title: From<&'a str>>(&'a self) -> SessionInfo<Title> {
        SessionInfo {
            post: Arc::clone(&self.bundle.post),
            models: Arc::clone(&self.bundle.models),
            players: self.app.player_count(),
            title: self.app.title().into(),
            entries: self.app.entries(),
        }
    }

    /// Open a fresh sidebar mount and mark it for publication.
    ///
    /// # Errors
    ///
    /// Propagates the application's error if the entry cannot be opened.
    pub fn open(&mut self, index: usize) -> Result<(), String> {
        self.update(Change::Remount, |local, ctx| local.open(ctx, index))
    }

    /// Stage a clock advance in milliseconds for the next [`Self::render`].
    ///
    /// # Errors
    ///
    /// Rejects a second advance while a frame is pending.
    pub fn advance(&mut self, millis: u32) -> Result<(), String> {
        if self.has_pending_action() {
            return Err("pending frame".into());
        }
        self.step(millis);
        Ok(())
    }

    // Input can arrive partway through a long sleep. Charge visible time to
    // the old tasks before the action establishes new deadlines. Between
    // deadlines an unchanged input map needs no intermediate publication.
    #[cfg(any(
        all(feature = "server", not(target_arch = "wasm32")),
        all(feature = "wasm", target_arch = "wasm32")
    ))]
    pub(crate) fn sample_input_time(&mut self, millis: u32) -> Result<Option<String>, String> {
        let Some(delay) = self.next_delay else {
            return Ok(None);
        };
        if millis == 0 || self.paused || !self.ready() {
            return Ok(None);
        }
        let elapsed = Duration::from_millis(millis.into());
        let changed = self.step(millis);
        if elapsed >= delay || changed {
            return self.render().map(Some);
        }
        self.pending = None;
        self.next_delay = Some(delay.saturating_sub(elapsed));
        Ok(None)
    }

    // Returns whether an input queued against the previous map needs revalidation.
    fn step(&mut self, millis: u32) -> bool {
        let before = self.timing();
        let previous = self.active.local.interaction_revision();
        self.visual_time = self
            .visual_time
            .saturating_add(Duration::from_millis(millis.into()));
        let now = self.visual_time;
        let window = self.window();
        let shared_was_idle = self.app.shared_deadline(&self.shared).is_none();
        let mut shared_changed = self.active.advance(now, &mut self.shared);
        if let Some(peer) = &mut self.companion {
            if shared_changed {
                peer.active.resume(&self.shared, now);
            }
            shared_changed |= peer.active.advance(now, &mut self.shared);
        }
        let elapsed = now.saturating_sub(self.shared_advanced);
        if !shared_was_idle
            && self
                .app
                .shared_deadline(&self.shared)
                .is_some_and(|d| d <= now)
        {
            self.app.advance_shared(&mut self.shared, elapsed);
            self.shared_advanced = now;
            shared_changed = true;
        }
        if shared_changed {
            self.background.shared_changed(&self.shared, now);
        }
        let background_due = self.background.next_due().is_some_and(|d| d <= now);
        if background_due {
            shared_changed |= self.background.advance(now, &mut self.shared);
        }
        if shared_changed {
            if shared_was_idle {
                self.shared_advanced = now;
            }
            self.active.resume(&self.shared, self.visual_time);
        }
        let bindings_changed = previous != self.active.local.interaction_revision();
        let feedback = self.active.surface().is_some_and(|s| match s {
            PreviewSurface::Screen(frame) => frame.next_interaction_change().is_some(),
            PreviewSurface::World(world) => world
                .panels
                .iter()
                .any(|(_, p)| p.next_interaction_change().is_some()),
            _ => false,
        });
        self.pending = Some(if self.window() != window {
            Change::Remount
        } else if self.pending.is_none()
            && !shared_changed
            && (feedback || background_due)
            && !bindings_changed
            && before.next_update(now).is_none()
            && self.timing().next_update(now).is_none()
        {
            Change::Feedback
        } else {
            Change::Refresh
        });
        shared_changed || self.window() != window || bindings_changed
    }

    /// Change the local client's language without resetting the mounted state.
    ///
    /// # Errors
    /// Rejects malformed requests. Native snapshots retain their opening language.
    pub fn set_client_locale(&mut self, tag: &str) -> Result<(), String> {
        if tag.len() > 128 || !tag.is_ascii() {
            return Err("invalid language tag".into());
        }
        if matches!(
            self.pending,
            None | Some(Change::Feedback | Change::Environment)
        ) {
            self.pending = Some(Change::Refresh);
        }
        self.active.local.set_client_locale(tag);
        Ok(())
    }
    /// Stage the reduced-motion preference for the next render.
    pub fn reduce_motion(&mut self, reduced: bool) {
        if self.environment.reduced_motion == reduced {
            return;
        }
        self.environment.reduced_motion = reduced;
        self.background
            .set_environment(self.environment, &self.shared, self.visual_time);
        self.active.local.set_environment(self.environment);
        match self.pending {
            None => self.pending = Some(Change::Environment),
            Some(Change::Feedback) => self.pending = Some(Change::Refresh),
            _ => {}
        }
    }

    /// Read only an advertised download from the current, fully published window.
    ///
    /// # Errors
    ///
    /// Rejects stale or uncommitted state and propagates application export errors.
    pub fn export_rgba(
        &self,
        download_id: &str,
        window: WindowId,
        visual_revision: u64,
    ) -> Result<Option<(u16, u16, Vec<u8>)>, String> {
        if !self.is_current(window, visual_revision) {
            return Err("stale download".into());
        }
        let Some(downloads) = self
            .published()
            .and_then(|frame| frame.downloads.as_deref())
        else {
            return Ok(None);
        };
        if !downloads.items.iter().any(|d| d.id == download_id) {
            return Ok(None);
        }
        downloads.local.export_rgba(download_id)
    }

    pub(crate) fn is_current(&self, window: WindowId, visual_revision: u64) -> bool {
        self.publication == Publication::Ready
            && self.pending.is_none()
            && window == self.window()
            && visual_revision == self.revision.visual
    }

    pub(crate) fn ready(&self) -> bool {
        self.publication == Publication::Ready && self.pending.is_none()
    }

    pub(crate) fn generation(&self) -> u64 {
        self.revision.interaction
    }

    pub(crate) fn captured_drag(&self, generation: u32, index: usize, start: [i32; 2]) -> bool {
        self.capture
            .as_ref()
            .is_some_and(|capture| capture.matches(generation, index, start))
    }

    pub(crate) fn track_gesture(&mut self, client: u64) {
        self.gesture_owner = (self.pressed.is_some() || self.capture.is_some()).then_some(client);
    }

    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(crate) fn wake_in(&self) -> Option<Duration> {
        self.ready()
            .then_some(self.next_delay)
            .flatten()
            .filter(|_| !self.paused)
    }

    pub(crate) fn recover(&mut self, client: u64) -> Result<String, String> {
        if self.gesture_owner.is_none_or(|owner| owner == client) {
            self.cancel_drag()?;
            self.gesture_owner = None;
            self.pressed = None;
            self.capture = None;
            self.active.pointer = None;
            self.active.hover = None;
            self.world_hover = None;
        }
        self.render()
    }

    /// Stage the original application state and invoke [`PreviewApp::on_reset`].
    pub fn reset(&mut self) {
        self.companion = None;
        self.background = background::Background::new();
        self.clear_input();
        self.player = 0;
        self.visual_time = Duration::ZERO;
        self.shared_advanced = Duration::ZERO;
        self.app.on_reset();
        self.shared = self.app.create_shared();
        self.active = self.connect(0);
        self.active.resume(&self.shared, self.visual_time);
        self.publication = Publication::Initial;
        self.pending = Some(Change::Remount);
    }
}
