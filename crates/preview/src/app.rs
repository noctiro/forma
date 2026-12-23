use forma_assets::GlyphIndex;
use forma_model::{EngineError, FormValues, Input, MouseButton, NativeForm};
use forma_render::{
    CANVAS_HEIGHT, CANVAS_WIDTH, CanvasFrame, Damage, NativeDialogFrame, PointerHit,
    WorldPanelFrame,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Host settings shared by every player in a preview session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewEnvironment {
    /// Force reduced motion without changing the player's own preference.
    pub reduced_motion: bool,
}

/// One selectable view in the workbench sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewEntry {
    /// Stable identifier for this entry.
    pub id: String,
    /// Human-readable name shown in the sidebar.
    pub title: String,
    /// Optional heading shared with related entries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Optional application route for this entry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
}

/// An image the current preview can export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewDownload {
    /// Key passed to [`PreviewState::export_rgba`].
    pub id: String,
    /// Action label shown in the workbench.
    pub label: String,
    /// Suggested filename for the downloaded image.
    pub filename: String,
}

/// A short chord for a browser preview. The player sounds it once per ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewNotes {
    /// A new value retriggers the notes even if their pitches are unchanged.
    pub id: u64,
    /// Output level as a percentage, clamped to 100 by the player.
    pub volume: u8,
    /// MIDI pitches from 0 through 127, with middle C at 60.
    pub pitches: Vec<u8>,
}

/// Business deadlines are absolute simulation times. Visual intervals are relative.
/// Hidden players wake only for business deadlines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewTiming {
    /// Business deadline for this connection, including when another player is visible.
    pub local_deadline: Option<Duration>,
    /// Visible content, including terminal animation events.
    pub frame_update: Option<Duration>,
    /// Minimum interval for interaction and scrolling feedback.
    pub frame_interval: Option<Duration>,
    /// Effective motion preference after combining host and player constraints.
    pub reduced_motion: bool,
}

impl PreviewTiming {
    pub(crate) fn next_update(self, now: Duration) -> Option<Duration> {
        [
            self.local_deadline.map(|due| due.saturating_sub(now)),
            self.frame_update,
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

/// Inspector data for the current view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreviewMeta {
    /// Optional human-readable status of the current view.
    pub status: Option<String>,
    /// Name and value pairs displayed by the inspector.
    pub properties: Vec<(String, String)>,
    /// Image exports available in the current state.
    pub downloads: Vec<PreviewDownload>,
}

/// One publication of all independent canvases for an observer. A model-only
/// scene has zero panels and requires no drawing or synthetic profile.
#[derive(Debug, Clone)]
pub struct WorldFrame<A> {
    pub(crate) namespaces: std::sync::Arc<[String]>,
    pub(crate) panels: Vec<([i32; 4], WorldPanelFrame<A>)>,
    pub(crate) selected: usize,
}
impl<A> WorldFrame<A> {
    /// Bind each panel to its projected rectangle in traversal order.
    /// # Errors
    /// Rejects missing or extra drawings and invalid panel selections.
    pub fn new(
        scene: &crate::WorldScene,
        frames: Vec<WorldPanelFrame<A>>,
        selected: usize,
    ) -> Result<Self, EngineError> {
        if scene.panels().count() != frames.len() || selected >= frames.len().max(1) {
            return Err(EngineError::InvalidState("invalid world panel set"));
        }
        let panels = scene.panels().zip(frames).collect();
        let namespaces = scene
            .objects
            .iter()
            .filter(|o| o.panel.is_some())
            .map(|o| o.name.clone())
            .collect();
        Ok(Self {
            panels,
            selected,
            namespaces,
        })
    }

    pub(crate) fn from_slots(
        slots: &crate::world::ObjectSlots,
        frames: Vec<WorldPanelFrame<A>>,
        selected: usize,
    ) -> Result<Self, EngineError> {
        if slots.rects.len() != frames.len() || selected >= frames.len().max(1) {
            return Err(EngineError::InvalidState("invalid world panel set"));
        }
        Ok(Self {
            panels: slots.rects.iter().copied().zip(frames).collect(),
            selected,
            namespaces: std::sync::Arc::clone(&slots.names),
        })
    }

    pub(crate) fn damage_from(&self, old: &Self) -> forma_render::Damage {
        use forma_render::Damage;
        if self.namespaces != old.namespaces {
            return Damage::Full;
        }
        let mut dirty = Vec::new();
        for ((area, frame), (previous, source)) in self.panels.iter().zip(&old.panels) {
            if previous != area {
                return Damage::Full;
            }
            if frame.cursor_palette != source.cursor_palette
                || !std::sync::Arc::ptr_eq(&frame.shared_planes(), &source.shared_planes())
            {
                let [x, y, w, h] = *area;
                dirty.push(forma_model::Rect::new(x, y, w, h));
            }
        }
        if dirty.is_empty() {
            Damage::None
        } else if dirty.len() == self.panels.len() {
            Damage::Full
        } else {
            Damage::Regions(dirty)
        }
    }

    pub(crate) fn predecessors<'a>(
        &'a mut self,
        old: &'a Self,
    ) -> impl Iterator<Item = (&'a WorldPanelFrame<A>, &'a mut WorldPanelFrame<A>)> {
        let positions = (self.namespaces != old.namespaces).then(|| {
            old.namespaces
                .iter()
                .enumerate()
                .map(|(i, name)| (name, i))
                .collect::<std::collections::HashMap<_, _>>()
        });
        self.namespaces
            .iter()
            .zip(&mut self.panels)
            .enumerate()
            .filter_map(move |(i, (name, (_, next)))| {
                let j = match &positions {
                    Some(map) => *map.get(name)?,
                    None => i,
                };
                Some((&old.panels[j].1, next))
            })
    }
    pub(crate) fn active(&self) -> Option<&WorldPanelFrame<A>> {
        Some(&self.panels.get(self.selected)?.1)
    }
    pub(crate) fn active_mut(&mut self) -> Option<&mut WorldPanelFrame<A>> {
        Some(&mut self.panels.get_mut(self.selected)?.1)
    }
}

/// A rendered surface or a native field description ready for preview.
#[derive(Debug, Clone)]
pub enum PreviewSurface<Action> {
    /// Interactive screen with a captured pointer.
    Screen(CanvasFrame<Action>),
    /// Passive viewport layer.
    Hud(CanvasFrame<Action>),
    /// Rendered dialog with clickable hotspots.
    NativeDialog(NativeDialogFrame<Action>),
    /// Spatial scene with independent panel canvases.
    World(WorldFrame<Action>),
    /// Native fields awaiting submission or cancellation.
    NativeForm(NativeForm),
}

impl<Action> PreviewSurface<Action> {
    pub(crate) fn panel(&self) -> Option<&WorldPanelFrame<Action>> {
        if let Self::World(world) = self {
            world.active()
        } else {
            None
        }
    }
    pub(crate) fn panel_mut(&mut self) -> Option<&mut WorldPanelFrame<Action>> {
        if let Self::World(world) = self {
            world.active_mut()
        } else {
            None
        }
    }
    pub(crate) fn pick_pixel(
        &self,
        left: i32,
        top: i32,
        button: MouseButton,
    ) -> Option<PointerHit<'_, Action>> {
        let x = f64::from(left) + 0.5;
        let y = f64::from(top) + 0.5;
        match self {
            Self::Screen(frame) => frame.pick_for(x, y, button),
            Self::World(frame) => frame.active()?.pick_for(x, y, button),
            Self::Hud(_) | Self::NativeDialog(_) | Self::NativeForm(_) => None,
        }
    }

    pub(crate) fn action_for(&self, index: usize, button: MouseButton) -> Option<&Action> {
        match self {
            Self::Screen(frame) => frame.action_for(index, button),
            Self::World(frame) => frame.active()?.action_for(index, button),
            Self::NativeDialog(frame) if button == MouseButton::Primary => frame.action(index),
            Self::Hud(_) | Self::NativeDialog(_) | Self::NativeForm(_) => None,
        }
    }

    pub(crate) fn dimensions(&self) -> Option<(u16, u16)> {
        match self {
            Self::Screen(_) | Self::Hud(_) => Some((CANVAS_WIDTH, CANVAS_HEIGHT)),
            Self::NativeDialog(frame) => Some((frame.width(), frame.height())),
            Self::World(frame) => {
                let profile = frame.active()?.profile();
                Some((profile.width, profile.height))
            }
            Self::NativeForm(_) => None,
        }
    }
}

/// Immutable application configuration. The host owns one shared model and one
/// local state per connection. Neither switching nor ticking clones the app.
pub trait PreviewApp: Sized + 'static {
    /// Payload attached to an interactive target.
    type Action: Clone;
    /// State owned by one connection.
    type Local: PreviewState<Self>;
    /// Shared state. Fallible updates clone it only on the first write.
    type Shared: Clone;

    /// Initialize the shared simulation, once per reset.
    fn create_shared(&self) -> Self::Shared;
    /// Initialize an independent connection.
    fn connect(&self, viewer: forma_runtime::Viewer) -> Self::Local;
    /// Number of simulated player slots.
    fn player_count(&self) -> usize {
        1
    }
    /// Application title.
    fn title(&self) -> &str;
    /// Selectable views in stable index order.
    fn entries(&self) -> Vec<PreviewEntry>;
    /// Absolute simulation time of the next shared task.
    fn shared_deadline(&self, _shared: &Self::Shared) -> Option<Duration> {
        None
    }
    /// Advance shared tasks once, with the accumulated time since their last step.
    fn advance_shared(&self, _shared: &mut Self::Shared, _delta: Duration) {}
    /// Release external resources on reset.
    fn on_reset(&self) {}
}

/// Read-only inputs supplied by the host for a specific mount.
pub struct PreviewContext<'a, S> {
    /// Identity assigned by the session.
    pub window: forma_runtime::WindowId,
    /// Time since the simulation began, excluding pauses.
    pub now: Duration,
    /// Time through which this connection's business state has advanced.
    pub advanced_at: Duration,
    pub(crate) shared: &'a S,
    pub(crate) observed: Option<&'a std::cell::Cell<bool>>,
}

impl<'a, S> PreviewContext<'a, S> {
    /// Read the current model. Hidden deadlines that read it are recalculated
    /// when the shared state changes.
    pub fn shared(&self) -> &'a S {
        if let Some(observed) = self.observed {
            observed.set(true);
        }
        self.shared
    }

    /// True when the scheduler only needs the background business deadline.
    pub fn background(&self) -> bool {
        self.observed.is_some()
    }
}

/// A local action can read shared data without copying it. A rejected action
/// discards writes to both the local state and the shared model.
pub struct PreviewUpdate<'a, S: Clone> {
    /// Identity of the window receiving the action.
    pub window: forma_runtime::WindowId,
    /// Time since the simulation began, excluding pauses.
    pub now: Duration,
    pub(crate) shared: std::borrow::Cow<'a, S>,
    pub(crate) remount: bool,
}

impl<S: Clone> PreviewUpdate<'_, S> {
    /// Read the latest shared state, including this update's own writes.
    pub fn shared(&self) -> &S {
        &self.shared
    }
    /// Request a writable snapshot.
    pub fn shared_mut(&mut self) -> &mut S {
        self.shared.to_mut()
    }
    /// Replace the current surface after successful navigation. Explicit
    /// sidebar opens and dialog dismissal already do this automatically.
    pub fn remount(&mut self) {
        self.remount = true;
    }
}

/// Per-connection behavior. Keep large local data behind copy-on-write handles
/// so a fallible input transaction can take a cheap checkpoint.
pub trait PreviewState<A: PreviewApp>: Clone {
    /// Attach the current model and identity before activation or a due task.
    fn resume(&mut self, _ctx: PreviewContext<'_, A::Shared>) {}
    /// Release borrowed snapshots and persist any shared panel state.
    fn suspend(&mut self, _ctx: &mut PreviewUpdate<'_, A::Shared>) {}
    /// Associate local inputs that share this clock and model before resolving a frame.
    fn prepare_visible(&mut self, _other: Option<&mut Self>) {}
    /// Checkpoint render-local state before a session attempts to encode a frame.
    fn begin_frame(&self) {}
    /// Commit render-local state on success or restore the checkpoint on failure.
    /// Accepted model changes survive either outcome.
    fn end_frame(&self, _published: bool) {}

    /// Return timing without building inspector data or drawing the application.
    fn timing(&self, _ctx: PreviewContext<'_, A::Shared>) -> PreviewTiming {
        PreviewTiming::default()
    }
    /// Available languages for simulated Minecraft clients.
    fn catalog(&self) -> Option<&'static forma_i18n::Catalog> {
        None
    }
    /// Selected language and direction for the current surface.
    fn content_locale(&self) -> forma_i18n::Localizer {
        self.catalog()
            .map_or_else(Default::default, forma_i18n::Catalog::default_locale)
    }
    /// Simulated client language before an application override.
    fn client_locale(&self) -> forma_i18n::Localizer {
        self.content_locale()
    }
    /// Change the simulated client setting without reconnecting the player.
    fn set_client_locale(&mut self, _tag: &str) {}
    /// Return the index of the selected view in [`PreviewApp::entries`].
    fn active_entry(&self) -> usize;
    /// Change this revision when an input would mean something different on the same
    /// target. Keep it stable for visual updates such as hover or animation.
    /// Return `0` for fixed bindings. The host also compares the rendered target map.
    fn interaction_revision(&self) -> u64;
    /// Local mount state, when the application uses the shared program runtime.
    fn session(&self) -> Option<&forma_runtime::Session> {
        None
    }
    /// Update local offsets and focus without copying the application model.
    fn session_mut(&mut self) -> Option<&mut forma_runtime::Session> {
        None
    }
    /// Dismiss a live native dialog without firing its exit button handler.
    ///
    /// # Errors
    ///
    /// Applications presenting live native dialogs must implement dismissal.
    fn exit_native_dialog(
        &mut self,
        _ctx: &mut PreviewUpdate<'_, A::Shared>,
    ) -> Result<(), String> {
        Err("native dialog dismissal is unavailable".into())
    }
    /// Select the entry at the given zero-based index.
    ///
    /// # Errors
    ///
    /// Return an error if the entry is unavailable or cannot be initialized.
    fn open(&mut self, ctx: &mut PreviewUpdate<'_, A::Shared>, index: usize) -> Result<(), String>;

    /// Draw this state and report damage relative to the previous surface on this mount.
    ///
    /// # Errors
    ///
    /// Return an [`EngineError`] when layout, resource lookup or rendering fails.
    fn render(
        &self,
        ctx: PreviewContext<'_, A::Shared>,
        previous: Option<&PreviewSurface<A::Action>>,
        index: &GlyphIndex,
    ) -> Result<(PreviewSurface<A::Action>, Damage), EngineError>;

    /// Handle an action and the logical input that triggered it.
    ///
    /// Use [`Input::local`] when only the activation point matters.
    ///
    /// # Errors
    ///
    /// Return an error to discard the staged update and keep the current frame.
    fn input(
        &mut self,
        ctx: &mut PreviewUpdate<'_, A::Shared>,
        action: A::Action,
        input: Input,
    ) -> Result<(), String>;

    /// Process the inner and outer actions generated by one wheel event.
    /// A remount ends delivery, including for custom preview applications.
    ///
    /// # Errors
    ///
    /// A rejected action discards all staged changes for this event.
    fn scroll_batch(
        &mut self,
        ctx: &mut PreviewUpdate<'_, A::Shared>,
        actions: Vec<(A::Action, forma_model::ScrollInput)>,
    ) -> Result<(), String> {
        for (action, scroll) in actions {
            self.input(ctx, action, Input::Scroll(scroll))?;
            if ctx.remount {
                break;
            }
        }
        Ok(())
    }

    /// Receive submitted values or `None` on cancellation. The default does nothing.
    ///
    /// # Errors
    ///
    /// Return an error to reject the staged form update.
    fn submit_form(
        &mut self,
        _ctx: &mut PreviewUpdate<'_, A::Shared>,
        _values: Option<FormValues>,
    ) -> Result<(), String> {
        Ok(())
    }

    /// Advance the visible connection, or a hidden connection with due local work.
    /// Hidden steps receive the accumulated elapsed time. Do not draw here.
    fn advance_local(&mut self, _ctx: &mut PreviewUpdate<'_, A::Shared>, _delta: Duration) {}

    /// Apply host settings independently of application and player preferences.
    fn set_environment(&mut self, _environment: PreviewEnvironment) {}

    /// Return time used for local effects, defaulting to zero.
    fn elapsed(&self) -> Duration {
        Duration::ZERO
    }

    /// Move the local control focus without changing the world camera.
    fn select_panel(&mut self, _index: usize) {}
    /// Revision of the active spatial hit map.
    fn world_input(&self) -> Option<forma_runtime::world::WorldInput> {
        None
    }
    /// Spatial objects and panel atlas for the current observer.
    fn world_scene(&self) -> Option<crate::WorldScene> {
        None
    }
    /// Share a retained scene across frame sizing and serialization.
    fn shared_world_scene(&self) -> Option<std::sync::Arc<crate::WorldScene>> {
        self.world_scene().map(std::sync::Arc::new)
    }
    /// Inspect the published geometry without activating a target.
    fn world_inspection(&self, _ray: forma_runtime::world::Ray) -> Option<String> {
        None
    }
    /// Resolve a world ray against the currently published scene.
    fn world_target(
        &self,
        _ray: forma_runtime::world::Ray,
    ) -> Option<crate::WorldTarget<A::Action>> {
        None
    }
    /// Extra documentation for the current presentation.
    fn notes(&self) -> Option<PreviewNotes> {
        None
    }

    /// Select scene effects when publishing a screen snapshot.
    fn post_effects(&self) -> forma_runtime::PostEffects {
        Default::default()
    }

    /// Describe the current view for the inspector. The default supplies no extra data.
    fn meta(&self, _ctx: PreviewContext<'_, A::Shared>) -> PreviewMeta {
        PreviewMeta::default()
    }

    /// Return width, height and RGBA bytes, or `None` for an unavailable download.
    /// The host calls this on a clone taken when the download was advertised.
    /// Keep export data owned or copy-on-write so later updates cannot change it.
    ///
    /// # Errors
    ///
    /// Return an error if generating the requested image fails.
    fn export_rgba(&self, _download_id: &str) -> Result<Option<(u16, u16, Vec<u8>)>, String> {
        Ok(None)
    }

    /// Describe a binding for the inspector, or return `None` to omit details.
    fn debug_action(&self, _action: &A::Action) -> Option<serde_json::Value> {
        None
    }
}
