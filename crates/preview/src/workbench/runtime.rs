//! Dispatch actions, sample motion and render the active entry.
use super::drawing::{Draw, Drawing};
use super::{
    ActionContext, EntryKind, Workbench, WorkbenchAction, WorkbenchEntry, WorkbenchLocal,
    WorkbenchShared,
};
use crate::{
    PreviewApp, PreviewContext, PreviewEntry, PreviewMeta, PreviewState, PreviewSurface,
    PreviewUpdate,
};
use forma_assets::GlyphIndex;
use forma_model::{EngineError, FormValues, Input, Node};
use forma_render::{
    CanvasFrame, Damage, NativeDialogFrame, WorldPanelFrame,
    motion::{MotionPolicy, Tracks},
};
use forma_runtime::Session;
use std::{sync::Arc, time::Duration};

type Update<'a> = PreviewUpdate<'a, WorkbenchShared>;
type Context<'a> = PreviewContext<'a, WorkbenchShared>;

impl WorkbenchLocal {
    fn apply_context(&mut self, ctx: ActionContext, update: &mut Update<'_>) -> Result<(), String> {
        match ctx.navigation {
            None => {
                self.state.session = ctx.state.session;
                self.state.worlds = ctx.state.worlds;
                if !ctx.scheduled.is_empty() {
                    let mut queue = self.scheduled.lock().map_err(|_| "timer queue poisoned")?;
                    for (delay, action) in ctx.scheduled {
                        queue.schedule(self.elapsed, delay, action);
                    }
                }
            }
            Some(super::Navigation::OpenPage(id)) => {
                let next = self
                    .registry
                    .entries
                    .iter()
                    .position(|entry| entry.meta.id == id)
                    .ok_or_else(|| format!("unknown entry '{id}'"))?;
                if !self.registry.entries[next].kind.is_page() {
                    return Err(format!("'{id}' is not a foreground page"));
                }
                self.enter(next, ctx.state.session, update)?;
            }
            Some(super::Navigation::Back | super::Navigation::ClosePage)
                if !self.registry.entries[self.active].kind.is_page() =>
            {
                return Err("navigation requires a foreground page".into());
            }
            Some(super::Navigation::Back) => {
                let previous = self.history.pop();
                self.remount(previous);
                update.remount();
            }
            Some(super::Navigation::ClosePage) => {
                self.history.close();
                self.remount(None);
                update.remount();
            }
        }
        self.state.preference = ctx.state.preference;
        if !Arc::ptr_eq(&self.state.store, &ctx.state.store) {
            update.shared_mut().store = Arc::clone(&ctx.state.store);
            self.state.set_store(ctx.state.store);
        }
        self.revision = self.revision.saturating_add(1);
        if let Some(status) = ctx.status {
            self.status = Some(status);
        }
        Ok(())
    }

    fn enter(
        &mut self,
        entry: usize,
        previous: Arc<Session>,
        update: &mut Update<'_>,
    ) -> Result<(), String> {
        if entry >= self.registry.entries.len() {
            return Err(format!("unknown entry {entry}"));
        }
        let world = matches!(self.registry.entries[entry].kind, EntryKind::World(..));
        let leaving_world = matches!(
            self.registry.entries[self.active].kind,
            EntryKind::World(..)
        );
        if !self.closed
            && self.registry.entries[entry].kind.is_page()
            && self.registry.entries[self.active].kind.is_page()
        {
            self.history
                .push((self.active, previous))
                .map_err(|e| e.to_string())?;
        } else {
            self.history.close();
            if !self.closed && leaving_world {
                let panels = &mut self.panels;
                Arc::make_mut(panels).insert(self.active, previous);
            }
        }
        let next = if world {
            Arc::make_mut(&mut self.panels)
                .remove(&entry)
                .unwrap_or_default()
        } else {
            Arc::default()
        };
        self.remount(Some((entry, next)));
        update.remount();
        Ok(())
    }

    // History restores only local view state. Timers and animation tracks never cross mounts.
    fn remount(&mut self, next: Option<(usize, Arc<Session>)>) {
        let previous = self
            .state
            .worlds
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&self.active)
            .cloned();
        if let Some(world) = previous {
            (world.cancel_capture)();
        }
        // Release the previous mount's queue, including any drained capacity.
        self.scheduled = Default::default();
        self.elapsed = Duration::ZERO;

        self.closed = next.is_none();
        (self.active, self.state.session) = next.unwrap_or_else(|| (self.active, Arc::default()));
        self.state.resolved.take();
        self.motion = super::Motion::default();
    }

    fn appearance(&self) -> Option<forma_model::Theme> {
        self.registry
            .entries
            .get(self.active)?
            .appearance
            .as_ref()
            .and_then(|select| select(&self.state))
    }
    fn effective_cursor(&self, theme: Option<&forma_model::Theme>) -> forma_model::CursorStyle {
        let Some(theme) = theme else {
            return self.registry.cursor_style.unwrap_or_default();
        };
        let mut cursor = self.registry.cursor_style.unwrap_or(theme.cursor);
        if theme.accessibility().high_contrast {
            cursor.palette = forma_model::CursorPalette::HighContrast;
        }
        cursor
    }
    fn motion_policy(&self) -> MotionPolicy {
        if self
            .appearance()
            .map_or(self.state.environment.reduced_motion, |theme| {
                theme.motion.reduced
            })
        {
            return MotionPolicy::Reduced;
        }
        match self
            .registry
            .entries
            .get(self.active)
            .map(|entry| &entry.kind)
        {
            Some(EntryKind::World(..)) => self.registry.entries[self.active].world_motion,
            Some(EntryKind::NativeDialog(..)) => MotionPolicy::NativeDialog,
            _ => MotionPolicy::Tick,
        }
    }

    fn frame_interval(&self, policy: MotionPolicy) -> Option<Duration> {
        if self.smooth_preview && policy != MotionPolicy::Reduced {
            Some(Duration::from_nanos(16_666_667))
        } else {
            policy.next(true, None)
        }
    }

    pub(super) fn retarget_view<A>(
        &self,
        view: &mut Node<A>,
        scope: &forma_render::motion::MotionLayout,
    ) -> Result<(Tracks, Option<Duration>), EngineError> {
        let prev_tracks = self
            .motion
            .0
            .lock()
            .ok()
            .map(|state| Arc::clone(&state.tracks))
            .unwrap_or_default();
        self.retarget_from(view, scope, &prev_tracks)
    }
    fn retarget_from<A>(
        &self,
        view: &mut Node<A>,
        scope: &forma_render::motion::MotionLayout,
        prev_tracks: &Tracks,
    ) -> Result<(Tracks, Option<Duration>), EngineError> {
        let policy = self.motion_policy();
        let reduced = policy == MotionPolicy::Reduced;
        let plan = forma_render::motion::MotionPlan::new(view, scope);
        let next_tracks = prev_tracks.retarget_in(view, self.elapsed, reduced, scope)?;
        let change = next_tracks.next_change(self.elapsed);
        let playing = change.is_some();
        if playing || next_tracks.retains_sample() {
            next_tracks.sample(view, self.elapsed)?;
        }
        let image_delay = plan
            .next_image(self.elapsed)
            .into_iter()
            .chain(change)
            .min();
        let active = plan.client_motion();
        let delay = if reduced {
            change
        } else {
            self.frame_interval(policy).and_then(|interval| {
                if active {
                    Some(interval)
                } else {
                    image_delay.map(|d| d.max(interval))
                }
            })
        };
        view.sample_images(if reduced {
            Duration::ZERO
        } else {
            self.elapsed
        });

        Ok((next_tracks, delay))
    }

    fn commit_tracks(
        &self,
        mut tracks: Tracks,
        next_motion: Option<Duration>,
        events: Vec<(WorkbenchAction, forma_model::AnimationOutcome)>,
        observed: Option<super::Observed>,
    ) {
        let next_motion = if tracks.needs_layout() && tracks.playing(self.elapsed) {
            let delay = self.frame_interval(self.motion_policy());
            delay.into_iter().chain(next_motion).min()
        } else {
            next_motion
        };
        tracks.settle(self.elapsed);
        // Pausing a clip can stop its clock without discarding the last sample.
        // Keep the observation only for a fully idle, published declaration.
        let observed = observed
            .filter(|_| events.is_empty() && next_motion.is_none() && !tracks.retains_sample());
        if let Ok(mut state) = self.motion.0.lock() {
            state.observed = observed;
            state.tracks = Arc::new(tracks);
            state.next_motion = if events.is_empty() {
                next_motion
            } else {
                Some(Duration::ZERO)
            };
            state.events = events;
        }
    }
}

impl WorkbenchLocal {
    pub(super) fn next_timer(&self) -> Option<Duration> {
        if self.closed {
            None
        } else {
            self.scheduled
                .lock()
                .ok()
                .and_then(|q| q.next_due())
                .map(|t| t.saturating_sub(self.elapsed))
        }
    }
}

impl PreviewApp for Workbench {
    type Action = WorkbenchAction;
    type Shared = WorkbenchShared;
    type Local = WorkbenchLocal;

    fn create_shared(&self) -> WorkbenchShared {
        WorkbenchShared {
            world_errors: Default::default(),
            mounts: Default::default(),
            store: Arc::clone(&self.initial.store),
            tick_times: self
                .registry
                .tick_hooks
                .iter()
                .map(|(interval, _)| (*interval, Duration::ZERO))
                .collect(),
            tick_clock: Duration::ZERO,
        }
    }

    fn connect(&self, viewer: forma_runtime::Viewer) -> WorkbenchLocal {
        let mut state = self.initial.clone();
        state.set_viewer(viewer);
        state.configure_observer(&self.registry);
        state.session = Arc::default();
        WorkbenchLocal {
            login: Arc::new(super::WorldLogin {
                viewer,
                mounts: Default::default(),
            }),
            initial_store: Arc::clone(&self.initial.store),
            registry: Arc::clone(&self.registry),
            state,
            scheduled: Default::default(),
            closed: false,
            revision: 0,
            active: 0,
            panels: Default::default(),
            history: Default::default(),
            status: None,
            elapsed: Duration::ZERO,
            smooth_preview: self.smooth_preview,
            motion: Default::default(),
        }
    }

    fn player_count(&self) -> usize {
        self.players
    }

    fn title(&self) -> &str {
        &self.registry.title
    }

    fn entries(&self) -> Vec<PreviewEntry> {
        self.registry
            .entries
            .iter()
            .map(|entry| entry.meta.clone())
            .collect()
    }

    fn advance_shared(&self, shared: &mut WorkbenchShared, delta: Duration) {
        shared.tick_clock = shared.tick_clock.saturating_add(delta);
        let worlds: Vec<_> = shared
            .mounts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(&index, owner)| (index, Arc::clone(owner)))
            .collect();
        shared.world_errors.clear();
        for (index, owner) in worlds {
            if let Err(error) = owner.advance(shared) {
                shared.world_errors.insert(index, error.to_string());
            }
        }
        for ((interval, hook), (due, last)) in
            self.registry.tick_hooks.iter().zip(&mut shared.tick_times)
        {
            if shared.tick_clock >= *due {
                let remainder = shared.tick_clock.as_nanos() % interval.as_nanos();
                let rem = Duration::new(
                    (remainder / 1_000_000_000) as u64,
                    (remainder % 1_000_000_000) as u32,
                );
                *due = shared
                    .tick_clock
                    .saturating_sub(rem)
                    .saturating_add(*interval);
                hook(shared.tick_clock.saturating_sub(*last));
                *last = shared.tick_clock;
            }
        }
    }

    fn shared_deadline(&self, shared: &WorkbenchShared) -> Option<Duration> {
        let mounts = shared
            .mounts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        shared
            .tick_times
            .iter()
            .map(|(due, _)| *due)
            .chain(mounts.values().filter_map(|owner| owner.deadline()))
            .min()
    }

    fn on_reset(&self) {
        for hook in &self.registry.reset_hooks {
            hook();
        }
    }
}

impl PreviewState<Workbench> for WorkbenchLocal {
    fn prepare_visible(&mut self, other: Option<&mut Self>) {
        self.state.batch = None;
        let Some(other) = other else {
            return;
        };
        other.state.batch = None;
        if self.active != other.active
            || self.closed
            || other.closed
            || !matches!(
                self.registry.entries[self.active].kind,
                EntryKind::World(..)
            )
        {
            return;
        }
        let mut observers = [self.state.clone(), other.state.clone()];
        for observer in &mut observers {
            observer.worlds = Default::default();
        }
        observers.sort_unstable_by_key(|o| o.viewer);
        let batch = Arc::new(super::WorldBatch {
            observers,
            prepared: Default::default(),
        });
        self.state.batch = Some(Arc::clone(&batch));
        other.state.batch = Some(batch);
    }

    fn begin_frame(&self) {
        if let Ok(mut state) = self.motion.0.lock() {
            state.checkpoint = Some((Arc::clone(&state.tracks), state.next_motion));
        }
    }

    fn end_frame(&self, published: bool) {
        if let Ok(mut state) = self.motion.0.lock() {
            if let Some((tracks, next)) = state.checkpoint.take()
                && !published
            {
                state.tracks = tracks;
                state.next_motion = next;
            }
            if !published {
                state.observed = None;
            }
            let events = std::mem::take(&mut state.events);
            drop(state);
            if published
                && !events.is_empty()
                && let Ok(mut queue) = self.scheduled.lock()
            {
                for (action, outcome) in events {
                    queue.schedule(
                        self.elapsed,
                        Duration::ZERO,
                        Box::new(move |ctx| {
                            ctx.input = Input::Animation(outcome);
                            (action.0)(ctx)
                        }),
                    );
                }
            }
        }
    }

    fn catalog(&self) -> Option<&'static forma_i18n::Catalog> {
        self.registry.catalog
    }
    fn content_locale(&self) -> forma_i18n::Localizer {
        let Some(c) = self.catalog() else {
            return Default::default();
        };
        c.select(&self.state.preference, &self.state.client_locale)
    }
    fn client_locale(&self) -> forma_i18n::Localizer {
        self.catalog()
            .map_or_else(Default::default, |c| c.resolve(&self.state.client_locale))
    }
    fn set_client_locale(&mut self, tag: &str) {
        let before = self.content_locale();
        self.state.client_locale = tag.to_owned();
        if before != self.content_locale() {
            self.revision = self.revision.saturating_add(1)
        }
    }
    fn resume(&mut self, ctx: Context<'_>) {
        self.login
            .mounts
            .get_or_init(|| Arc::downgrade(&ctx.shared().mounts));
        self.state.mounts = Arc::clone(&ctx.shared().mounts);
        self.state.world_clock = ctx.now;
        self.state.mount = ctx.window.mount;
        if !Arc::ptr_eq(&self.state.store, &ctx.shared().store) {
            self.state.set_store(Arc::clone(&ctx.shared().store));
            self.revision = self.revision.saturating_add(1);
        }
    }
    fn suspend(&mut self, _ctx: &mut Update<'_>) {
        self.state.batch = None;
        // The application already owns this initial snapshot. Drop any later revision.
        self.state.set_store(Arc::clone(&self.initial_store));
    }

    fn active_entry(&self) -> usize {
        self.active
    }

    fn open(&mut self, update: &mut Update<'_>, index: usize) -> Result<(), String> {
        self.enter(index, Arc::clone(&self.state.session), update)
    }

    fn session(&self) -> Option<&Session> {
        Some(&self.state.session)
    }
    fn session_mut(&mut self) -> Option<&mut Session> {
        Some(Arc::make_mut(&mut self.state.session))
    }
    fn exit_native_dialog(&mut self, _update: &mut Update<'_>) -> Result<(), String> {
        self.history.close();
        self.remount(None);
        Ok(())
    }

    fn interaction_revision(&self) -> u64 {
        self.revision
    }

    fn render(
        &self,
        _ctx: Context<'_>,
        previous: Option<&PreviewSurface<WorkbenchAction>>,
        index: &GlyphIndex,
    ) -> Result<(PreviewSurface<WorkbenchAction>, Damage), EngineError> {
        if let Some(error) = _ctx.shared().world_errors.get(&self.active) {
            return Err(EngineError::Field(error.clone()));
        }
        if self.closed {
            let frame = CanvasFrame::render(
                &self.registry.engine(index.text()),
                index,
                Node::new("closed"),
            )?;
            return Ok((PreviewSurface::Screen(frame), Damage::Full));
        }
        let entry = self
            .registry
            .entries
            .get(self.active)
            .ok_or(EngineError::InvalidState("preview has no entries"))?;
        let engine = self.registry.engine(index.text());
        match &entry.kind {
            EntryKind::Screen(view_fn) | EntryKind::Hud(view_fn) => {
                // Only reuse a published, idle declaration on an adjacent commit.
                // Local state, themes and effects have their own invalidation sources.
                let delta = entry
                    .delta
                    .filter(|_| !self.state.session.has_view_inputs())
                    .and_then(|read| read(&self.state));
                let locale = self.content_locale();
                if let (Some(previous), Some((revision, changes))) = (previous, delta)
                    && let Ok(mut state) = self.motion.0.lock()
                    && let Some(observed) = &mut state.observed
                    && observed.revision.checked_add(1) == Some(revision)
                    && observed.locale == locale
                    && observed.environment == self.state.environment
                    && !observed.fields.intersects(changes)
                {
                    observed.revision = revision;
                    return Ok((previous.clone(), Damage::None));
                }
                let Drawing {
                    fields,
                    view,
                    tracks: mut next_tracks,
                    next: playing,
                    ..
                } = view_fn(Draw::Live(
                    self,
                    &engine.with_resources(index.layers(), index.native_fonts()),
                ))?;
                let mut events = Vec::new();
                next_tracks.collect_events(view.tree(), self.elapsed, |id, outcome| {
                    if let Some(action) = view.bindings().get(*id) {
                        events.push((action.clone(), outcome));
                    }
                });
                let same_entry = match previous {
                    Some(PreviewSurface::Screen(frame) | PreviewSurface::Hud(frame)) => Some(frame),
                    _ => None,
                };
                let mut frame = match same_entry {
                    Some(prev_frame) => prev_frame.reconcile(&engine, index, view)?,
                    None => CanvasFrame::render(&engine, index, view)?,
                };
                let theme = self.appearance();
                frame.cursor_style = self.effective_cursor(theme.as_ref());
                if let Some(theme) = theme {
                    frame.motion = theme.motion.into();
                } else if frame.motion.reduced != self.state.environment.reduced_motion {
                    Arc::make_mut(&mut frame.motion).reduced =
                        self.state.environment.reduced_motion;
                }
                frame.bind_layout(index, &mut next_tracks, self.elapsed)?;
                let damage = same_entry.map_or(Damage::Full, |prev| frame.damage_since(prev));
                let observed = delta.map(|(revision, _)| super::Observed {
                    revision,
                    fields,
                    locale,
                    environment: self.state.environment,
                });
                self.commit_tracks(next_tracks, playing, events, observed);
                Ok((
                    if matches!(entry.kind, EntryKind::Hud(_)) {
                        PreviewSurface::Hud(frame)
                    } else {
                        PreviewSurface::Screen(frame)
                    },
                    damage,
                ))
            }
            EntryKind::NativeDialog(spec_fn) => {
                let mut spec = spec_fn(&self.state)?;
                let (mut next_tracks, playing) = if spec.is_live() {
                    let profile = spec.profile();
                    let layout = if forma_render::motion::MotionLayout::required(spec.root_mut()) {
                        let root = forma_model::Resolved::from(spec.root_mut().clone());
                        forma_render::motion::MotionLayout::measure(
                            &engine.with_resources(index.layers(), index.native_fonts()),
                            root.tree(),
                            profile,
                        )?
                    } else {
                        Default::default()
                    };
                    self.retarget_view(spec.root_mut(), &layout)?
                } else {
                    (Tracks::default(), None)
                };
                let mut events = Vec::new();
                next_tracks.collect_events(spec.root_mut(), self.elapsed, |action, outcome| {
                    events.push((action.clone(), outcome))
                });
                let frame = NativeDialogFrame::render(&engine, index, spec)?;
                self.commit_tracks(next_tracks, playing, events, None);
                Ok((PreviewSurface::NativeDialog(frame), Damage::Full))
            }
            EntryKind::World(view_fn) => {
                let resources = engine.with_resources(index.layers(), index.native_fonts());
                let panels = view_fn(Draw::Live(self, &resources))?;
                let world = self
                    .state
                    .worlds
                    .0
                    .lock()
                    .map_err(|_| EngineError::InvalidState("world cache unavailable"))?
                    .get(&self.active)
                    .cloned()
                    .ok_or(EngineError::InvalidState("missing world publication"))?;
                let mut events = Vec::new();
                let mut next = world.active.then_some(Duration::from_millis(16));
                let palette = self.effective_cursor(self.appearance().as_ref()).palette;
                if world.drawing.get().is_none() {
                    let keys = world.slots.names.iter().map(String::as_str);
                    let mut tracks = std::collections::HashMap::new();
                    let mut pages = Vec::with_capacity(panels.len() + world.previous_pages.len());
                    let mut stable = Vec::with_capacity(pages.capacity());
                    let mut panels = panels.into_iter();
                    for (i, key) in keys.enumerate() {
                        if let Some(page) = world.previous_pages.get(&i) {
                            pages.push(page.clone());
                            stable.push(true);
                            if let Some(previous) = world.previous_tracks.get(key) {
                                tracks.insert(key.to_owned(), Arc::clone(previous));
                            }
                            continue;
                        }
                        let (size, mut panel) = panels
                            .next()
                            .ok_or(EngineError::InvalidState("missing panel document"))?;
                        let event_start = events.len();
                        let layout = forma_render::motion::MotionLayout::measure(
                            &resources,
                            panel.tree(),
                            size,
                        )?;
                        let previous = world.previous_tracks.get(key).cloned().unwrap_or_default();
                        let (mut motion, playing) =
                            self.retarget_from(panel.tree_mut(), &layout, &previous)?;
                        next = next.into_iter().chain(playing).min();
                        motion.collect_events(panel.tree(), self.elapsed, |id, outcome| {
                            if let Some(action) = panel.bindings().get(*id) {
                                events.push((action.clone(), outcome));
                            }
                        });
                        let mut frame = WorldPanelFrame::render(&engine, index, size, panel)?;
                        frame.cursor_palette = palette;
                        frame.bind_layout(index, &mut motion, self.elapsed)?;
                        if motion.needs_layout() && motion.playing(self.elapsed) {
                            next = next
                                .into_iter()
                                .chain(self.frame_interval(self.motion_policy()))
                                .min();
                        }
                        stable.push(
                            playing.is_none()
                                && !motion.needs_layout()
                                && !motion.retains_sample()
                                && events.len() == event_start,
                        );
                        motion.settle(self.elapsed);
                        tracks.insert(key.to_owned(), Arc::new(motion));
                        pages.push(frame);
                    }
                    let _ = world.tracks.set(Arc::new(tracks));
                    let _ = world.drawing.set(pages);
                    let _ = world.reusable.set(stable);
                } else {
                    let _ = world.tracks.set(Arc::clone(&world.previous_tracks));
                    let _ = world
                        .reusable
                        .set(vec![true; world.drawing.get().map_or(0, Vec::len)]);
                }
                let pages = world
                    .drawing
                    .get()
                    .ok_or(EngineError::InvalidState("missing world drawing"))?;
                let frame = crate::WorldFrame::from_slots(
                    &world.slots,
                    pages.clone(),
                    world.selected.load(std::sync::atomic::Ordering::Relaxed),
                )?;
                let damage = match previous {
                    Some(PreviewSurface::World(old)) => frame.damage_from(old),
                    _ => Damage::Full,
                };
                self.commit_tracks(Tracks::default(), next, events, None);
                Ok((PreviewSurface::World(frame), damage))
            }
            EntryKind::NativeForm(builder, _) => {
                let form = builder(&self.state)?;
                form.validate()?;
                self.commit_tracks(Tracks::default(), None, Vec::new(), None);
                Ok((PreviewSurface::NativeForm(form), Damage::Full))
            }
        }
    }

    fn input(
        &mut self,
        update: &mut Update<'_>,
        action: WorkbenchAction,
        input: Input,
    ) -> Result<(), String> {
        let mut ctx = ActionContext::new(input, self);
        (action.0)(&mut ctx)?;
        self.apply_context(ctx, update)
    }

    fn scroll_batch(
        &mut self,
        update: &mut Update<'_>,
        actions: Vec<(WorkbenchAction, forma_model::ScrollInput)>,
    ) -> Result<(), String> {
        let mut ctx = ActionContext::new(Input::Confirm, self);
        ctx.batch = Some(Vec::with_capacity(actions.len()));
        for (action, scroll) in actions {
            ctx.input = Input::Scroll(scroll);
            (action.0)(&mut ctx)?;
            if ctx.navigating || ctx.navigation.is_some() {
                break;
            }
        }
        for deliver in ctx.batch.take().into_iter().flatten() {
            if let Err(error) = deliver(&mut ctx) {
                ctx.status(error);
                break;
            }
            if ctx.navigation.is_some() {
                break;
            }
        }
        self.apply_context(ctx, update)
    }

    fn submit_form(
        &mut self,
        update: &mut Update<'_>,
        values: Option<FormValues>,
    ) -> Result<(), String> {
        let Some(WorkbenchEntry {
            kind: EntryKind::NativeForm(_, on_submit),
            ..
        }) = self.registry.entries.get(self.active)
        else {
            return Err("active entry is not a form".into());
        };
        let handler = Arc::clone(on_submit);
        let mut ctx = ActionContext::new(Input::form(values.clone()), self);
        handler(&mut ctx, values)?;
        self.apply_context(ctx, update)
    }

    fn advance_local(&mut self, update: &mut Update<'_>, delta: Duration) {
        if self.closed {
            return;
        }
        self.state.world_clock = self.state.world_clock.saturating_add(delta);
        self.elapsed = self.elapsed.saturating_add(delta);
        let due = self
            .scheduled
            .lock()
            .map(|mut q| q.take_due(self.elapsed))
            .unwrap_or_default();
        for callback in due {
            if update.remount {
                return;
            }
            let mut ctx = ActionContext::new(Input::Timer, self);
            if let Err(error) = callback(&mut ctx).and_then(|()| self.apply_context(ctx, update)) {
                self.status = Some(error);
            }
        }
    }

    fn set_environment(&mut self, environment: crate::PreviewEnvironment) {
        if self.state.environment != environment {
            self.state.environment = environment;
            self.state.resolved.take();
            self.revision = self.revision.saturating_add(1);
        }
    }

    fn elapsed(&self) -> Duration {
        self.elapsed
    }

    fn post_effects(&self) -> forma_runtime::PostEffects {
        if self.closed {
            return Default::default();
        }
        self.registry
            .entries
            .get(self.active)
            .and_then(|entry| entry.post_effects.as_ref())
            .map_or_else(Default::default, |select| select(&self.state))
    }

    fn select_panel(&mut self, n: usize) {
        if let Ok(m) = self.state.worlds.0.lock()
            && let Some(w) = m.get(&self.active)
        {
            w.selected.store(n, std::sync::atomic::Ordering::Relaxed);
        }
    }
    fn world_input(&self) -> Option<forma_runtime::world::WorldInput> {
        self.state
            .worlds
            .0
            .lock()
            .ok()?
            .get(&self.active)
            .map(|w| w.ticket)
    }
    fn world_scene(&self) -> Option<crate::WorldScene> {
        self.shared_world_scene().map(|scene| (*scene).clone())
    }
    fn shared_world_scene(&self) -> Option<Arc<crate::WorldScene>> {
        self.state
            .worlds
            .0
            .lock()
            .ok()?
            .get(&self.active)
            .map(|w| Arc::clone(&w.scene))
    }
    fn world_inspection(&self, ray: forma_runtime::world::Ray) -> Option<String> {
        let inspect = Arc::clone(&self.state.worlds.0.lock().ok()?.get(&self.active)?.inspect);
        inspect(ray)
    }
    fn world_target(
        &self,
        ray: forma_runtime::world::Ray,
    ) -> Option<crate::WorldTarget<WorkbenchAction>> {
        let pick = Arc::clone(&self.state.worlds.0.lock().ok()?.get(&self.active)?.pick);
        pick(ray)
    }
    fn timing(&self, ctx: Context<'_>) -> crate::PreviewTiming {
        let local_deadline = self
            .next_timer()
            .map(|delay| ctx.advanced_at.saturating_add(delay));
        if ctx.background() || self.closed || self.registry.entries.is_empty() {
            return crate::PreviewTiming {
                local_deadline,
                reduced_motion: self.state.environment.reduced_motion,
                ..Default::default()
            };
        }
        let policy = self.motion_policy();
        crate::PreviewTiming {
            local_deadline,
            frame_update: self.motion.0.lock().ok().and_then(|m| m.next_motion),
            frame_interval: self.frame_interval(policy),
            reduced_motion: policy == MotionPolicy::Reduced,
        }
    }

    fn meta(&self, _ctx: Context<'_>) -> PreviewMeta {
        PreviewMeta {
            status: if self.closed {
                Some("Closed".into())
            } else {
                self.status.clone()
            },
            ..Default::default()
        }
    }
}

#[cfg(test)]
impl Workbench {
    pub(super) fn test_update(&self) -> Update<'static> {
        PreviewUpdate {
            now: Duration::ZERO,
            window: self.initial.viewer.window(forma_runtime::MountId(1)),
            shared: std::borrow::Cow::Owned(self.create_shared()),
            remount: false,
        }
    }
}

#[test]
fn business_hooks_ignore_visual_and_background_wakes() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = Arc::clone(&calls);
    let ms = Duration::from_millis;
    let app = Workbench::new("clock").on_tick(ms(120), move |dt| log.lock().unwrap().push(dt));
    let mut shared = app.create_shared();
    for _ in 0..5 {
        app.advance_shared(&mut shared, ms(50));
    }
    assert_eq!(*calls.lock().unwrap(), [ms(150), ms(100)]);
    assert_eq!(app.shared_deadline(&shared), Some(ms(360)));
}

#[test]
fn world_scroll_and_animation_use_the_same_reduced_policy() {
    let mut app = Workbench::new("world").world(
        "page",
        "Page",
        |_| {
            forma_runtime::world::panel_with(
                forma_model::View::from_node(Node::new("root")),
                forma_runtime::world::PanelOptions::new().resolution([120, 80]),
            )
        },
        |_, (): ()| Ok(()),
    );
    app.registry_mut().entries[0].world_motion = MotionPolicy::Reduced;
    let reduced = |app: &Workbench, value| {
        let mut local = app.connect(app.initial.viewer);
        local.set_environment(crate::PreviewEnvironment {
            reduced_motion: value,
        });
        local.motion_policy() == MotionPolicy::Reduced
    };
    assert!(reduced(&app, false));
    app.registry_mut().entries[0].world_motion = MotionPolicy::Tick;
    assert!(!reduced(&app, false));
    assert!(reduced(&app, true));
}

#[test]
fn action_navigation_only_targets_pages_but_the_sidebar_can_inspect_any_entry() {
    let config = Workbench::new("navigation")
        .screen("home", "Home", |_| Node::new("home"), |_, _: &()| Ok(()))
        .hud("status", "Status", Default::default(), |_| {
            Node::new("status")
        })
        .world(
            "board",
            "Board",
            |_| {
                forma_runtime::world::panel_with(
                    forma_model::View::from_node(Node::new("board")),
                    forma_runtime::world::PanelOptions::new().resolution([120, 80]),
                )
            },
            |_, (): ()| Ok(()),
        );
    let mut app = config.connect(config.initial.viewer);
    let mut update = config.test_update();
    for (index, id) in [(1, "status"), (2, "board")] {
        let mut ctx = ActionContext::new(Input::Confirm, &app);
        ctx.open_page(id);
        assert!(
            app.apply_context(ctx, &mut update)
                .unwrap_err()
                .contains("not a foreground page")
        );
        assert_eq!(app.active_entry(), 0);
        app.open(&mut update, index).unwrap();
        for nav in [ActionContext::back, ActionContext::close_page] {
            let mut ctx = ActionContext::new(Input::Confirm, &app);
            nav(&mut ctx);
            assert!(app.apply_context(ctx, &mut update).is_err());
            assert_eq!(app.active_entry(), index);
            assert!(!app.closed);
        }
        app.open(&mut update, 0).unwrap();
    }
}

#[cfg(all(feature = "server", feature = "build", not(target_arch = "wasm32")))]
#[test]
fn input_between_ticks_arms_new_work_from_the_input_time() {
    let ms = Duration::from_millis;
    let mut session = Workbench::new("clock")
        .on_tick(ms(1000), |delta| assert_eq!(delta, Duration::from_secs(1)))
        .screen(
            "clock",
            "Clock",
            |_| Node::new("set").size(20, 20).on_click(()),
            |ctx, ()| {
                ctx.scheduled.push((
                    Duration::from_millis(25),
                    Box::new(|ctx| {
                        ctx.status("fired");
                        Ok(())
                    }),
                ));
                Ok(())
            },
        )
        .into_session()
        .unwrap();
    session.render().unwrap();
    assert_eq!(session.wake_in(), Some(ms(1000)));
    assert!(session.sample_input_time(500).unwrap().is_none());
    assert_eq!(session.wake_in(), Some(ms(500)));
    session
        .dispatch(session.generation().try_into().unwrap(), 0)
        .unwrap();
    session.render().unwrap();
    assert_eq!(session.wake_in(), Some(ms(25)));
    assert!(session.sample_input_time(24).unwrap().is_none());
    assert_eq!(session.wake_in(), Some(ms(1)));
    let fired = session.sample_input_time(1).unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&fired).unwrap()["status"],
        "fired"
    );
    assert_eq!(session.wake_in(), Some(ms(475)));
    session.advance(475).unwrap();
    session.render().unwrap();
    assert_eq!(session.wake_in(), Some(ms(1000)));
}
