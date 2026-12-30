//! Adapter between a shared program and Pumpkin mount lifetimes.
mod bounds;
mod scroll;
mod shared;
mod timers;
use crate::{
    Error, EventContext, Forma, Hud, Page, State, WorldPlacement, declaration::BoundView, lock,
};
use forma_model::{Binding, EngineError, Input, Response};
use forma_runtime::{
    Program, Session, Store, SurfaceId, SurfaceKind, Timers,
    driver::{AppDriver, Host, Requirement},
};
use pumpkin::world::World;
use std::{
    convert::Infallible,
    sync::{Arc, Mutex},
};
use timers::{deliver_due, enqueue_timers};

type MessageFilter<M> = dyn Fn(&EventContext<'_>, &M) -> bool + Send + Sync;
type External<E> = dyn Fn(&EventContext<'_>, E) -> Result<(), Error> + Send + Sync;

/// One shared model. Mounts created from the host have independent input state.
///
/// Reading the model preserves the snapshot and its memoized
/// views. A write schedules subscribed mounts after command validation.
/// Reducers run outside the lock. A competing write invalidates the pending
/// result, including commands that depended on the earlier snapshot.
pub struct ProgramHost<S, M, E = Infallible> {
    program: Arc<Program<S, M, E>>,
    state: State<Store<S>>,
    external: Arc<External<E>>,
    filter: Option<Arc<MessageFilter<M>>>,
    views: Arc<shared::Views<S, Binding<M>>>,
    hud_layers: Arc<shared::Views<S, Infallible>>,
    locales: Arc<crate::api::locale::ProgramLocales>,
    paging_keys: bool,
    initial: Arc<Session>,
}
impl<S, M, E> Clone for ProgramHost<S, M, E> {
    fn clone(&self) -> Self {
        Self {
            program: Arc::clone(&self.program),
            state: self.state.clone(),
            external: Arc::clone(&self.external),
            filter: self.filter.clone(),
            views: Arc::clone(&self.views),
            hud_layers: Arc::clone(&self.hud_layers),
            locales: Arc::clone(&self.locales),
            paging_keys: self.paging_keys,
            initial: Arc::clone(&self.initial),
        }
    }
}
impl Forma {
    /// Attach a program and initialize its model exactly once.
    ///
    /// # Errors
    ///
    /// Rejects invalid surface identifiers.
    pub fn program<S: 'static, M: 'static>(
        &self,
        program: Program<S, M>,
    ) -> Result<ProgramHost<S, M>, Error> {
        self.program_with(program, |_, never| match never {})
    }

    /// Attach a program with an explicit handler for server-specific effects.
    ///
    /// # Errors
    ///
    /// Rejects invalid surface identifiers.
    pub fn program_with<S: 'static, M: 'static, E>(
        &self,
        program: Program<S, M, E>,
        external: impl Fn(&EventContext<'_>, E) -> Result<(), Error> + Send + Sync + 'static,
    ) -> Result<ProgramHost<S, M, E>, Error> {
        let mut host = ProgramHost::new(program, external)?;
        host.locales = self.program_locales();
        Ok(host)
    }
}

impl<S: 'static, M: 'static, E> ProgramHost<S, M, E> {
    /// Check each message before accessing the shared model, including messages
    /// from world panels and timers. Returning false drops the message and its effects.
    /// Configure the host before cloning it or creating mounts.
    #[must_use]
    pub fn filter_messages(
        mut self,
        allow: impl Fn(&EventContext<'_>, &M) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.filter = Some(Arc::new(allow));
        self
    }

    /// Map Shift+W/S to ProgramMount Up/Down and Shift+A/D to Home/End.
    /// Explicit Shift shortcuts take precedence. Disabled by default.
    #[must_use]
    pub fn paging_keys(mut self, enabled: bool) -> Self {
        self.paging_keys = enabled;
        self
    }
    pub(crate) fn new(
        program: Program<S, M, E>,
        external: impl Fn(&EventContext<'_>, E) -> Result<(), Error> + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        program.validate()?;
        Ok(ProgramHost {
            state: State::new(program.store()),
            program: Arc::new(program),
            external: Arc::new(external),
            filter: None,
            views: Arc::default(),
            hud_layers: Arc::default(),
            locales: Arc::default(),
            paging_keys: false,
            initial: Arc::default(),
        })
    }
}
struct ProgramMount<S, M, E> {
    host: ProgramHost<S, M, E>,
    id: SurfaceId,
    history: forma_runtime::Navigator<(SurfaceId, Arc<Session>)>,
    session: Arc<Mutex<Arc<Session>>>,
    viewer: std::sync::OnceLock<forma_runtime::Viewer>,
    timers: Mutex<Timers<M>>,
}

impl<S: Clone + Send + Sync + 'static, M: Send + 'static, E: 'static> ProgramHost<S, M, E> {
    /// Read the current model outside the state lock.
    pub fn read<R>(&self, read: impl FnOnce(&S) -> R) -> R {
        self.state.read(|state| read(state.model()))
    }

    pub(crate) fn reduce(
        &self,
        message: M,
        context: forma_runtime::UpdateContext,
        validate: impl FnMut(Requirement) -> Result<(), Error>,
    ) -> Result<forma_runtime::Effects<M, E>, Error> {
        self.state.try_update(|store| {
            let update = AppDriver::stage(
                store,
                &self.program,
                message,
                context,
                Error::from,
                validate,
            )?;
            Ok((update.store, update.effects))
        })
    }

    fn mount(
        &self,
        id: SurfaceId,
        history: forma_runtime::Navigator<(SurfaceId, Arc<Session>)>,
        session: Arc<Session>,
    ) -> Arc<ProgramMount<S, M, E>> {
        Arc::new(ProgramMount {
            host: self.clone(),
            id,
            history,
            session: Arc::new(Mutex::new(if Arc::ptr_eq(&session, &self.initial) {
                Arc::default()
            } else {
                session
            })),
            viewer: Default::default(),
            timers: Mutex::default(),
        })
    }

    /// Build a screen, native dialog or native form.
    ///
    /// # Errors
    ///
    /// Rejects other surface kinds and invalid form or dialog content.
    pub fn page(&self, id: impl Into<SurfaceId>) -> Result<Page<Binding<M>>, Error> {
        self.mount(
            id.into(),
            forma_runtime::Navigator::default(),
            Arc::clone(&self.initial),
        )
        .page()
    }

    /// Bind a passive HUD to this model.
    ///
    /// # Errors
    ///
    /// Rejects unknown identifiers and non-HUD surfaces.
    pub fn hud(&self, id: &str) -> Result<Hud, Error> {
        // The host validated unique IDs before mounting. Its program is
        // immutable, so resolve the HUD once, even for a long surface list.
        let (index, surface) = self
            .program
            .surfaces()
            .iter()
            .enumerate()
            .find(|(_, surface)| surface.id().as_str() == id)
            .ok_or_else(|| EngineError::Field(format!("expected one surface named '{id}'")))?;
        let SurfaceKind::Hud(layout) = surface.kind() else {
            return Err(Error::InvalidInput("expected a HUD"));
        };
        let program = Arc::clone(&self.program);
        let initial = Arc::clone(&self.initial);
        let views = Arc::clone(&self.hud_layers);
        let viewer = Arc::new(std::sync::OnceLock::new());
        let locales = Arc::clone(&self.locales);
        let slot = Arc::clone(&viewer);
        let content = self.state.bind_snapshot(move |store, placement| {
            let surface = &program.surfaces()[index];
            let viewer = slot.get().copied();
            let locale = locales.resolve(program.catalog(), viewer);
            let personal = forma_runtime::Tracker::default();
            let prefs = viewer
                .filter(|_| program.uses_viewer_theme(surface))
                .map(|viewer| program.viewer_preferences(personal.read(store.model()), viewer));
            let build = || {
                let tracker = forma_runtime::Tracker::default();
                let defaults = Default::default();
                let theme = program.surface_theme(
                    surface,
                    prefs.as_ref().unwrap_or(&defaults),
                    Default::default(),
                );
                let root = surface.compose_localized(
                    tracker.read(store.model()),
                    &theme,
                    &initial,
                    viewer,
                    locale,
                )?;
                let bound = BoundView::themed(root, placement, &theme)?;
                if bound.values.is_some() {
                    return Err(EngineError::InvalidState("hud must be passive"));
                }
                Ok(BoundView {
                    dependencies: tracker.finish(),
                    post_effects: Default::default(),
                    publication: None,
                    view: bound.view,
                    values: None,
                })
            };
            let resolved = if surface.is_memoized() {
                views.resolve(
                    surface.id(),
                    (prefs.as_ref(), locale),
                    store,
                    &initial,
                    placement,
                    build,
                )
            } else {
                build()
            };
            if prefs.is_none() {
                return resolved;
            }
            let mut bound = resolved?;
            bound.dependencies.include(&personal.finish());
            Ok(bound)
        });
        let mut hud = Hud::new(content).placement(layout);
        hud.viewer = Some(viewer);
        Ok(hud)
    }

    /// Create a retained world placement with one batch per model snapshot.
    /// # Errors
    /// Rejects unknown entries and declarations of another surface kind.
    pub fn world(&self, id: &str, world: &Arc<World>) -> Result<WorldPlacement, Error> {
        self.world_with(id, world, None)
    }

    pub(crate) fn world_with(
        &self,
        id: &str,
        world: &Arc<World>,
        declaration: Option<Box<dyn Fn() -> forma_runtime::WorldView<'static, M> + Send + Sync>>,
    ) -> Result<WorldPlacement, Error> {
        if self.program.surface(id)?.kind() != SurfaceKind::World {
            return Err(Error::InvalidInput("expected world surface"));
        }
        let owner = self.mount(id.into(), Default::default(), Arc::clone(&self.initial));
        let host = self.clone();
        let id = owner.id.clone();
        let mut mount = forma_runtime::world::WorldMount::default();
        let mut grants = std::collections::HashSet::new();
        let mut bounds = std::collections::HashMap::<_, bounds::PendingBounds>::new();
        let mut visible_models = std::collections::HashMap::new();
        let build: crate::api::scene::Build = Box::new(move |request| {
            let (inputs, now, force, commands, engine) = match request {
                crate::api::scene::Request::Present(
                    inputs,
                    now,
                    force,
                    commands,
                    engine,
                    revoked,
                    invalidated,
                    mount_id,
                    context,
                ) => {
                    for user in invalidated {
                        mount.invalidate_input(user.viewer());
                    }
                    for user in revoked {
                        let viewer = user.viewer();
                        grants.remove(&viewer);
                        mount.revoke(viewer);
                    }
                    let audience: std::collections::HashSet<_> =
                        inputs.iter().map(|i| i.user.viewer()).collect();
                    bounds.retain(|viewer, _| audience.contains(viewer));
                    grants.retain(|viewer| {
                        let keep = audience.contains(viewer);
                        if !keep {
                            mount.revoke(*viewer);
                        }
                        keep
                    });
                    if let Err(error) =
                        mount.advance_program(&host.program, &id, mount_id, now, |msg, ctx| {
                            host.reduce(msg, ctx, |_| Ok(()))
                        })
                    {
                        crate::report(context, "world animation", &error);
                    }
                    (inputs, now, force, commands, engine)
                }
                crate::api::scene::Request::Outcomes(now, events) => {
                    if host.program.handles_world_animation() {
                        return Err(Error::InvalidInput("program owns animation outcomes"));
                    }
                    *events = mount.take_animation_events(now);
                    return Ok(None);
                }
                crate::api::scene::Request::Cancel(user, ticket) => {
                    if mount
                        .presentation(user.viewer())
                        .is_some_and(|(t, _)| t == ticket)
                    {
                        mount.cancel_capture(user.viewer());
                    }
                    return Ok(None);
                }
                crate::api::scene::Request::Activate(gesture) => {
                    let surface = host.program.surface(id.as_str())?;
                    let revision = host
                        .state
                        .read(|store| {
                            (declaration.is_some() || mount.matches_store(surface, store))
                                .then_some(store.revision())
                        })
                        .ok_or(Error::Expired)?;
                    gesture.dispatch(&mut mount, |ctx, previous, msg| {
                        let actor =
                            host.mount(id.clone(), Default::default(), Arc::clone(&previous));
                        if !actor.accepts(ctx, &msg) {
                            return Err(Error::InvalidInput("world action denied"));
                        }
                        let context = actor.context(ctx, previous.id())?;
                        let effects = host.state.try_update(|store| {
                            if store.revision() != revision {
                                return Err(Error::Expired);
                            }
                            let staged = AppDriver::stage(
                                store,
                                &host.program,
                                msg,
                                context,
                                Error::from,
                                |r| actor.validate(ctx, r),
                            )?;
                            Ok((staged.store, staged.effects))
                        })?;
                        // Delivery errors occur after the model has accepted the pickup.
                        let result = actor.execute(ctx, effects);
                        Ok(crate::api::scene::Committed(
                            actor.finish_viewer_update(ctx, &previous, result),
                        ))
                    })?;
                    return Ok(None);
                }
            };
            host.state.read(|store| {
                let surface = host.program.surface(id.as_str())?;
                let mut observers = Vec::with_capacity(inputs.len());
                for login in inputs {
                    let viewer = login.user.viewer();
                    if let Some(offer) = &login.offer {
                        let geometry =
                            bounds.entry(viewer).or_default().resolve(store, |model| {
                                if let Some(build) = &declaration {
                                    return Ok(build().bounds_for(viewer));
                                }
                                let prefs = host.program.preferences(surface, model, Some(viewer));
                                let theme =
                                    host.program
                                        .surface_theme(surface, &prefs, Default::default());
                                Ok(surface.world_view_for(model, &theme)?.bounds_for(viewer))
                            })?;
                        offer.set(login.near(geometry));
                    } else if !bounds.is_empty() {
                        bounds.remove(&viewer);
                    }
                    if grants.insert(viewer) {
                        mount.grant(viewer);
                    }
                    if !login.focused {
                        mount.cancel_capture(viewer);
                    }
                    if login.visible {
                        observers.push(forma_runtime::world::Observer {
                            viewer,
                            session: &login.session,
                            locale: host.locales.resolve(host.program.catalog(), Some(viewer)),
                            accessibility: Default::default(),
                        });
                    }
                }
                let _changed = if let Some(build) = &declaration {
                    let audience: Vec<_> = observers
                        .into_iter()
                        .map(|o| (o, host.program.appearance()))
                        .collect();
                    mount.present_views_in(0, &audience, now, |_| Ok(build()), engine)?
                } else {
                    mount.present_in(&host.program, id.as_str(), store, &observers, now, engine)?
                };
                let mut moved = false;
                for command in commands {
                    use crate::api::scene::Playback;
                    moved |= match command {
                        Playback::Named(scope, identity, action) => {
                            mount.control(scope.as_ref(), identity, *action, now)? > 0
                        }
                        Playback::Node(node, action) => mount.control_node(*node, *action, now)?,
                    };
                }
                let invalidate = moved || force;
                mount.sample_groups(now, |viewers, dirty| {
                    let motion = Arc::new(dirty.iter().copied().collect());
                    for viewer in viewers {
                        visible_models
                            .entry(*viewer)
                            .or_insert_with(crate::api::scene::Visibility::default)
                            .motion = Some(Arc::clone(&motion));
                    }
                })?;
                visible_models.retain(|user, _| mount.presentation(*user).is_some());
                let mut output = Vec::new();
                for input in inputs.iter().filter(|l| l.visible) {
                    let viewer = input.user.viewer();
                    let (ticket, instance) = mount.presentation(viewer).ok_or(Error::Expired)?;
                    let visibility = visible_models.entry(viewer).or_default();
                    // Reconciliation can advance retained peers before the regular sample.
                    if !visibility.needs_projection(input, ticket, instance, invalidate) {
                        continue;
                    }
                    let prefs = host
                        .program
                        .preferences(surface, store.model(), Some(viewer));
                    let theme = host
                        .program
                        .surface_theme(surface, &prefs, Default::default());
                    let callback = Arc::clone(&owner);
                    let mut projected = crate::api::scene::project(
                        input,
                        ticket,
                        instance,
                        &theme,
                        visibility.motion.take(),
                        move |ctx, event| callback.dispatch(ctx, &event),
                    )?;
                    let hidden = std::mem::take(&mut projected.culled);
                    if let Some(ids) = &projected.motion {
                        mount.patch_culled(viewer, ticket, ids.iter().copied(), hidden);
                    } else {
                        mount.record_culled(viewer, ticket, hidden);
                    }
                    output.push(projected);
                }
                Ok((!output.is_empty()).then_some(output))
            })
        });
        Ok(WorldPlacement::spatial(world, build)
            .cursor_palette(self.program.appearance().cursor.palette))
    }
}

impl<S: Clone + Send + Sync + 'static, M: Send + 'static, E: 'static> ProgramMount<S, M, E> {
    fn content(self: &Arc<Self>) -> crate::Binding<Binding<M>> {
        let mount = Arc::clone(self);
        self.host.state.bind_snapshot(move |store, placement| {
            let session = Arc::clone(&lock(&mount.session));
            let surface = mount.host.program.surface(mount.id.as_str())?;
            let locale = mount
                .host
                .locales
                .resolve(mount.host.program.catalog(), mount.viewer.get().copied());
            let personal = forma_runtime::Tracker::default();
            let prefs = mount.host.program.preferences(
                surface,
                personal.read(store.model()),
                mount.viewer.get().copied(),
            );
            let build = || {
                let tracker = forma_runtime::Tracker::default();
                let theme = mount
                    .host
                    .program
                    .surface_theme(surface, &prefs, Default::default());
                let root = surface.compose_localized(
                    tracker.read(store.model()),
                    &theme,
                    &session,
                    mount.viewer.get().copied(),
                    locale,
                )?;
                let mut bound = BoundView::themed(root, placement, &theme)?;
                bound.dependencies = tracker.finish();
                Ok(bound)
            };
            let mut bound = if surface.is_memoized() {
                mount.host.views.resolve(
                    &mount.id,
                    (Some(&prefs), locale),
                    store,
                    &session,
                    placement,
                    build,
                )?
            } else {
                build()?
            };
            if matches!(
                surface.kind(),
                SurfaceKind::Screen
                    | SurfaceKind::NativeDialog(forma_runtime::NativeDialogMode::Live { .. })
                    | SurfaceKind::World
            ) {
                bound.publication = Some(crate::declaration::Publication {
                    session: Arc::clone(&mount.session),
                    sample: session.sample_requests(),
                });
            }
            if let Some(&viewer) = mount.viewer.get() {
                bound.post_effects = Some(
                    surface.post_effects(
                        personal.read(store.model()),
                        forma_runtime::ScreenContext {
                            viewer,
                            preferences: &prefs,
                            accessibility: bound
                                .view
                                .presentation
                                .ok_or(EngineError::InvalidState("missing program presentation"))?
                                .accessibility,
                        },
                    ),
                );
            }
            bound.dependencies.include(&personal.finish());
            Ok(bound)
        })
    }
    fn page(self: Arc<Self>) -> Result<Page<Binding<M>>, Error> {
        let surface = self.host.program.surface(self.id.as_str())?;
        let kind = surface.kind();
        if !kind.is_page() {
            return Err(Error::InvalidInput("expected a foreground page"));
        }
        if self.viewer.get().is_none()
            && (self.host.program.catalog().is_some()
                || surface.is_personal()
                || surface.has_post_effects()
                || self.host.program.uses_viewer_theme(surface)
                || matches!(kind, SurfaceKind::NativeForm))
        {
            return Ok(Page::deferred(move |viewer| {
                self.viewer.set(viewer).map_err(|_| Error::Expired)?;
                self.page()
            }));
        }
        let page: Page<Binding<M>> = match kind {
            SurfaceKind::Screen => Page::screen(self.content())
                .paging_keys(self.host.paging_keys)
                .pointer(self.host.program.pointer_settings())
                .cursor_style(self.host.program.appearance().cursor)
                .motion(self.host.program.appearance().motion)
                .into(),
            SurfaceKind::NativeDialog(mode) => match mode {
                forma_runtime::NativeDialogMode::Snapshot => {
                    Page::native_dialog(mode, self.content().once()).into()
                }
                forma_runtime::NativeDialogMode::Live { .. } => {
                    Page::native_dialog(mode, self.content()).into()
                }
            },
            SurfaceKind::NativeForm => {
                let owner = Arc::clone(&self);
                let fields = move || {
                    let surface = owner.host.program.surface(owner.id.as_str())?;
                    let viewer = owner.viewer.get().copied();
                    let locale = owner
                        .host
                        .locales
                        .resolve(owner.host.program.catalog(), viewer)
                        .unwrap_or_default();
                    owner
                        .host
                        .read(|state| surface.fields_localized(state, viewer, locale))
                        .ok_or(Error::InvalidInput("missing form"))
                };
                let bind = |submit| {
                    let mount = Arc::clone(&self);
                    Binding::new(move |input| {
                        let values = match input {
                            Input::Submit(values) if submit => Some(values.clone()),
                            Input::Cancel if !submit => None,
                            _ => return Response::Ignored,
                        };
                        mount
                            .host
                            .program
                            .surface(mount.id.as_str())
                            .ok()
                            .and_then(|s| s.submit(values))
                            .map_or(Response::Ignored, Response::Message)
                    })
                };
                Page::deferred_form(fields, bind(true), bind(false))
            }
            SurfaceKind::Hud(_) | SurfaceKind::World => {
                unreachable!("checked page kind")
            }
        };
        Ok(page.on_dispatch(Arc::new(move |ctx, event| self.dispatch(ctx, &event))))
    }

    fn finish_viewer_update(
        &self,
        ctx: &EventContext<'_>,
        previous: &Arc<Session>,
        result: Result<(), Error>,
    ) -> Result<(), Error> {
        // Preserve commands delivered before a host error and report the first failure.
        let next = Arc::clone(&lock(&self.session));
        let saved = ctx.save_session(previous, next);
        result.and(saved)
    }

    fn dispatch(
        self: &Arc<Self>,
        ctx: &EventContext<'_>,
        event: &crate::api::Dispatch<'_, Binding<M>>,
    ) -> Result<(), Error> {
        let binding = match event {
            crate::api::Dispatch::Action(binding) => binding,
            crate::api::Dispatch::Wheel(bindings, wheel) => {
                return self.scroll(ctx, bindings, wheel);
            }
        };
        let local = ctx.viewport_session(&mut lock(&self.session))?;
        let response = {
            let session = local
                .clone()
                .unwrap_or_else(|| Arc::clone(&lock(&self.session)));
            binding.dispatch_in(ctx.input(), session.viewports(), session.id())
        };
        if matches!(response, Response::Ignored) {
            return Ok(());
        }
        if let Some(previous) = local {
            let mut next = Arc::clone(&previous);
            let Some(message) = Session::apply_shared(&mut next, response) else {
                return ctx.save_session(&previous, next);
            };
            let viewer = self.host.mount(self.id.clone(), Default::default(), next);
            let result = viewer.update(ctx, message);
            viewer.finish_viewer_update(ctx, &previous, result)
        } else {
            if let Response::Message(message) = response {
                return self.update(ctx, message);
            }
            let message = Session::apply_shared(&mut lock(&self.session), response);
            ctx.request_render();
            match message {
                Some(message) => self.update(ctx, message),
                None => Ok(()),
            }
        }
    }
    fn accepts(&self, ctx: &EventContext<'_>, message: &M) -> bool {
        self.host
            .filter
            .as_ref()
            .is_none_or(|allow| allow(ctx, message))
    }
    fn update(self: &Arc<Self>, ctx: &EventContext<'_>, message: M) -> Result<(), Error> {
        if !self.accepts(ctx, &message) {
            return Ok(());
        }
        self.update_accepted(ctx, message)
    }
    fn update_accepted(self: &Arc<Self>, ctx: &EventContext<'_>, message: M) -> Result<(), Error> {
        let context = self.context(ctx, lock(&self.session).id())?;
        let effects = self.host.reduce(message, context, |requirement| {
            self.validate(ctx, requirement)
        })?;
        self.execute(ctx, effects)
    }

    fn context(
        &self,
        ctx: &EventContext<'_>,
        session: forma_runtime::SessionId,
    ) -> Result<forma_runtime::UpdateContext, Error> {
        let viewer = crate::Connection::of(ctx.player)?.viewer();
        let mount = forma_runtime::MountId(match ctx.application_key()? {
            crate::Key::Page(id) => id.0,
            crate::Key::World(id) => id.0,
            crate::Key::Hud(id) => id.0,
        });
        Ok(AppDriver::context(
            self.host.program.surface(self.id.as_str())?,
            viewer,
            mount,
            session,
            ctx.input(),
        ))
    }

    fn validate(&self, ctx: &EventContext<'_>, requirement: Requirement) -> Result<(), Error> {
        match requirement {
            Requirement::Active if !ctx.is_open() => Err(Error::Expired),
            Requirement::Delay(delay) => ctx.check_delay(delay),
            Requirement::Push if ctx.page().is_some() => Ok(self.history.check_push()?),
            Requirement::Active | Requirement::Push => Ok(()),
        }
    }

    fn execute(
        self: &Arc<Self>,
        ctx: &EventContext<'_>,
        effects: forma_runtime::Effects<M, E>,
    ) -> Result<(), Error> {
        AppDriver::deliver(effects, &mut PumpkinHost { mount: self, ctx })
    }
    fn schedule(self: &Arc<Self>, ctx: &EventContext<'_>) -> Result<(), Error> {
        let next = lock(&self.timers).next_due();
        let Some(next) = next else {
            return Ok(());
        };
        let handle = ctx.page().ok_or(Error::Unavailable(
            "delayed messages require a screen or live native dialog",
        ))?;
        let mount = Arc::clone(self);
        let owner = handle.clone();
        handle.wake_at(next, move |ctx| {
            let result = deliver_due(
                &mount.timers,
                ctx.elapsed,
                || owner.is_open(),
                |message| mount.update(ctx, message),
            );
            if owner.is_open() {
                // Future deadlines remain valid even if one message failed.
                let scheduled = mount.schedule(ctx);
                result.and(scheduled)
            } else {
                result
            }
        })
    }
}

struct PumpkinHost<'a, 'b, S, M, E> {
    mount: &'a Arc<ProgramMount<S, M, E>>,
    ctx: &'a EventContext<'b>,
}
impl<S: Clone + Send + Sync + 'static, M: Send + 'static, E: 'static> Host<M, E>
    for PumpkinHost<'_, '_, S, M, E>
{
    type Error = Error;
    fn edit(&mut self, change: impl FnOnce(&mut Session)) {
        change(Arc::make_mut(&mut lock(&self.mount.session)));
        self.ctx.request_render();
    }
    fn locale(&mut self, pref: forma_i18n::LocalePreference) -> Result<(), Error> {
        self.mount
            .host
            .locales
            .set(&self.ctx.ui(), self.ctx.player, pref)
    }
    fn open(&mut self, id: SurfaceId) -> Result<(), Error> {
        let m = self.mount;
        let mut history = m.history.clone();
        if self.ctx.page().is_some() {
            history.push((m.id.clone(), Arc::clone(&lock(&m.session))))?;
        }
        self.ctx.open_page(
            m.host
                .mount(id, history, Arc::clone(&m.host.initial))
                .page()?,
        )?;
        Ok(())
    }
    fn back(&mut self) -> Result<(), Error> {
        let mut history = self.mount.history.clone();
        if let Some((id, session)) = history.pop() {
            self.ctx
                .open_page(self.mount.host.mount(id, history, session).page()?)?;
        } else {
            self.ctx.close()?;
        }
        Ok(())
    }
    fn close(&mut self) -> Result<(), Error> {
        self.ctx.close()
    }
    fn external(&mut self, effect: E) -> Result<std::ops::ControlFlow<()>, Error> {
        (self.mount.host.external)(self.ctx, effect)?;
        Ok(if self.ctx.is_open() {
            std::ops::ControlFlow::Continue(())
        } else {
            std::ops::ControlFlow::Break(())
        })
    }
    fn schedule(
        &mut self,
        timers: impl Iterator<Item = (std::time::Duration, M)>,
    ) -> Result<(), Error> {
        if matches!(self.ctx.key, crate::Key::World(_)) {
            for (delay, message) in timers {
                let host = self.mount.host.clone();
                let id = self.mount.id.clone();
                let session = lock(&self.mount.session).id();
                self.ctx.world_after(delay, session, move |ctx, previous| {
                    let viewer = host.mount(id, Default::default(), Arc::clone(&previous));
                    let result = viewer.update(ctx, message);
                    viewer.finish_viewer_update(ctx, &previous, result)
                })?;
            }
        } else if enqueue_timers(&self.mount.timers, self.ctx.elapsed, timers) {
            self.mount.schedule(self.ctx)?;
        }
        Ok(())
    }
}
