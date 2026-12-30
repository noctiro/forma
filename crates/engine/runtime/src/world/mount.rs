use super::*;
use std::collections::HashSet;

/// Observation inputs negotiated by a host for one login.
pub struct Observer<'a> {
    /// Trusted connection.
    pub viewer: Viewer,
    /// Language selected for this login.
    pub locale: Option<forma_i18n::Localizer>,
    /// Host accessibility overrides.
    pub accessibility: forma_model::Accessibility,
    /// Per-connection panel state.
    pub session: &'a crate::Session,
}

#[derive(Clone)]
struct Appearance {
    preferences: forma_model::ThemePreferences,
    accessibility: forma_model::Accessibility,
    locale: Option<forma_i18n::Localizer>,
    session: crate::Session,
    // Scratch space for checking uniqueness. Order has no effect on styling.
    last_index: usize,
}
impl Appearance {
    fn same_style(&self, other: &Self) -> bool {
        self.preferences == other.preferences
            && self.locale == other.locale
            && self.accessibility == other.accessibility
            && self.session.sampling == other.session.sampling
    }
}
impl PartialEq for Appearance {
    fn eq(&self, other: &Self) -> bool {
        self.same_style(other) && self.session.same_view(&other.session)
    }
}

// Keep one change list per shared baseline, even across multiple late joins.
#[derive(Default)]
struct PendingSamples(HashMap<Viewer, Arc<[SpatialId]>>);
impl PendingSamples {
    fn record(&mut self, group: &[Viewer], dirty: &[SpatialId]) {
        let mut merged = HashMap::new();
        for &viewer in group {
            let prior = self.0.get(&viewer);
            let ids = merged.entry(prior.map(Arc::as_ptr)).or_insert_with(|| {
                let Some(prior) = prior else {
                    return Arc::from(dirty);
                };
                let mut joined = prior.to_vec();
                let mut seen: HashSet<_> = joined.iter().copied().collect();
                joined.extend(dirty.iter().copied().filter(|id| seen.insert(*id)));
                Arc::from(joined)
            });
            self.0.insert(viewer, Arc::clone(ids));
        }
    }
    fn flush(&mut self, mut visit: impl FnMut(&[Viewer], &[SpatialId])) {
        let mut groups = HashMap::new();
        for (viewer, ids) in self.0.drain() {
            groups
                .entry(Arc::as_ptr(&ids))
                .or_insert_with(|| (ids, Vec::new()))
                .1
                .push(viewer);
        }
        let mut groups: Vec<_> = groups.into_values().collect();
        for (_, viewers) in &mut groups {
            viewers.sort_unstable();
        }
        groups.sort_unstable_by_key(|(_, viewers)| viewers[0]);
        for (ids, viewers) in groups {
            visit(&viewers, &ids);
        }
    }
}

// A direct builder supplies its own revision. Only a registered program can
// establish which fields and theme choices a store revision represents.
struct Observed {
    content: Content,
    theme_fields: crate::Dependencies,
}

enum Content {
    Fields(crate::Dependencies),
    Key(ScopeKey),
}

/// One independently versioned mount. The caller supplies the complete authorized
/// audience and advances the revision whenever any declaration input changes.
///
/// ```compile_fail
/// let mount = forma_runtime::world::WorldMount::<()>::default();
/// let stale_authority = mount.clone();
/// ```
pub struct WorldMount<M> {
    timers: crate::Timers<(crate::WorldScope, M)>,
    panels: PanelKeys,
    clocks: scopes::Scopes,
    new_grants: bool,
    instances: HashMap<Viewer, WorldInstance<M>>,
    latest: Option<u64>,
    revision: Option<u64>,
    observed: Option<Observed>,
    grants: HashSet<Viewer>,
    contexts: HashMap<Viewer, Appearance>,
    dormant: HashMap<Viewer, WorldInstance<M>>,
    // Rebuild on a membership change, never on an animation tick.
    groups: Vec<Vec<Viewer>>,
    empty: Arc<SpatialInstance>,
    // A peer may have advanced while preparing a late joiner's presentation.
    pending_samples: PendingSamples,
}

impl<M> Default for WorldMount<M> {
    fn default() -> Self {
        Self {
            timers: Default::default(),
            panels: PanelKeys::default(),
            clocks: scopes::Scopes::default(),
            new_grants: false,
            instances: HashMap::new(),
            latest: None,
            revision: None,
            observed: None,
            grants: HashSet::new(),
            contexts: HashMap::new(),
            dormant: HashMap::new(),
            groups: Vec::new(),
            empty: Arc::default(),
            pending_samples: PendingSamples::default(),
        }
    }
}

impl<M: 'static> WorldMount<M> {
    /// Current per-login presentation and its binding version.
    pub fn presentation(&self, viewer: Viewer) -> Option<(WorldInput, &WorldInstance<M>)> {
        self.instances
            .get(&viewer)
            .map(|instance| (instance.version, instance))
    }
    /// Replace the set of visual origins omitted from this login's current output.
    /// Call after backend culling. A stale publication cannot alter newer history.
    pub fn record_culled(
        &mut self,
        viewer: Viewer,
        ticket: WorldInput,
        nodes: impl IntoIterator<Item = SpatialId>,
    ) {
        if let Some(instance) = self.instances.get_mut(&viewer)
            && instance.version == ticket
        {
            instance.culled.clear();
            instance.culled.extend(nodes);
        }
    }
    /// Patch culling history for a partial projection of this ticket.
    pub fn patch_culled(
        &mut self,
        viewer: Viewer,
        ticket: WorldInput,
        changed: impl IntoIterator<Item = SpatialId>,
        hidden: impl IntoIterator<Item = SpatialId>,
    ) {
        if let Some(instance) = self.instances.get_mut(&viewer)
            && instance.version == ticket
        {
            for id in changed {
                instance.culled.remove(&id);
            }
            instance.culled.extend(hidden);
        }
    }
    /// Authorize a login from the trusted host. A replacement login supersedes the old one.
    pub fn grant(&mut self, viewer: Viewer) {
        if self.grants.contains(&viewer) {
            return;
        }
        if let Some(old) = self
            .grants
            .iter()
            .find(|v| v.player == viewer.player && **v != viewer)
            .copied()
        {
            self.revoke(old);
        }
        self.new_grants |= self.grants.insert(viewer);
    }
    /// Expire the presentation and capture while retaining branch membership and clocks.
    /// The next presentation receives a new input ticket even if access was restored.
    pub fn invalidate_input(&mut self, viewer: Viewer) {
        self.pending_samples.0.remove(&viewer);
        if let Some(mut instance) = self.instances.remove(&viewer) {
            self.groups.clear();
            instance.suspend();
            self.dormant.insert(viewer, instance);
        }
    }

    // Compute a custom key once, before allocating the observer batch. The
    // same comparison governs input admission and the next presentation.
    fn check_content<S: 'static>(
        &self,
        surface: &crate::Surface<S, M>,
        store: &crate::Store<S>,
    ) -> (bool, Option<ScopeKey>) {
        let previous = if let Some((observed, revision)) = self.observed.as_ref().zip(self.revision)
        {
            // An equal key cannot authorize a discarded snapshot.
            if store.revision() < revision {
                return (false, None);
            }
            match &observed.content {
                Content::Fields(fields) => return (store.unchanged_since(revision, fields), None),
                Content::Key(key) if revision == store.revision() => {
                    return (true, Some(key.clone()));
                }
                Content::Key(key) => Some(key),
            }
        } else {
            None
        };
        let Some(key) = surface.world_dependency() else {
            return (false, None);
        };
        match key(store.model(), previous) {
            Some(next) => (false, Some(next)),
            None => (true, previous.cloned()),
        }
    }
    fn same_themes<S>(&self, store: &crate::Store<S>) -> bool {
        self.observed
            .as_ref()
            .zip(self.revision)
            .is_some_and(|(observed, revision)| {
                observed.theme_fields.is_empty()
                    || store.unchanged_since(revision, &observed.theme_fields)
            })
    }

    fn same_observers(&mut self, observers: &[Observer<'_>]) -> bool {
        if observers.len() != self.instances.len() {
            return false;
        }
        for (i, observer) in observers.iter().enumerate() {
            let Some(ctx) = self.contexts.get_mut(&observer.viewer) else {
                return false;
            };
            // The first visit records the index. A second visit must point
            // into the prefix already checked. Verify against this slice so
            // stale indices from a reordered or failed pass are harmless.
            if ctx.last_index < i && observers[ctx.last_index].viewer == observer.viewer {
                return false;
            }
            ctx.last_index = i;
            if !self.instances.contains_key(&observer.viewer)
                || ctx.locale != observer.locale
                || ctx.accessibility != observer.accessibility
                || ctx.session.sampling != observer.session.sampling
                || !ctx.session.same_view(observer.session)
            {
                return false;
            }
        }
        true
    }

    /// Check that the published binding inputs are still current for this store.
    /// An adjacent change outside both the declaration and viewer theme
    /// dependencies can leave a ticket valid before the next presentation.
    pub fn matches_store<S: 'static>(
        &self,
        surface: &crate::Surface<S, M>,
        store: &crate::Store<S>,
    ) -> bool {
        self.revision == self.latest
            && self.same_themes(store)
            && self.check_content(surface, store).0
    }

    /// Remove all display and input state for a departing login.
    pub fn revoke(&mut self, viewer: Viewer) {
        if self.instances.remove(&viewer).is_some() {
            self.groups.clear();
        }
        self.grants.remove(&viewer);
        self.clocks.revoke(viewer, |scope| {
            self.panels.live.retain(|p| p.scope.as_ref() != scope);
        });
        self.prune_timers();
        self.pending_samples.0.remove(&viewer);
        self.contexts.remove(&viewer);
        self.dormant.remove(&viewer);
    }
    fn prune_timers(&mut self) {
        use crate::WorldScope;
        self.timers.retain(|(scope, _)| match scope {
            WorldScope::Shared => true,
            WorldScope::Personal(viewer) => self.grants.contains(viewer),
            WorldScope::Group(id) => self.clocks.contains_group(*id),
        });
    }
    /// Resolve a registered world once per equivalent observer context.
    /// Use a separate mount per surface and store, including across resets.
    /// # Errors
    /// Rejects unauthorized viewers and invalid declarations.
    pub fn present<S: 'static, E>(
        &mut self,
        program: &crate::Program<S, M, E>,
        id: &str,
        store: &crate::Store<S>,
        observers: &[Observer<'_>],
        now: Duration,
    ) -> Result<bool, EngineError> {
        self.present_in(
            program,
            id,
            store,
            observers,
            now,
            &forma_render::Engine::default(),
        )
    }
    /// Resolve with the host text provider for intrinsic panel measurement.
    /// # Errors
    /// Returns declaration, measurement and authorization errors.
    pub fn present_in<S: 'static, E>(
        &mut self,
        program: &crate::Program<S, M, E>,
        id: &str,
        store: &crate::Store<S>,
        observers: &[Observer<'_>],
        now: Duration,
        engine: &forma_render::Engine<'_>,
    ) -> Result<bool, EngineError> {
        let surface = program.surface(id)?;
        if surface.kind() != crate::SurfaceKind::World {
            return Err(EngineError::InvalidState("expected world"));
        }
        // Do not clone session history or allocate a batch on an idle tick.
        // Only the last commit carries a delta. Across a revision gap, rebuild
        // conservatively. An explicit world key retains its own semantics.
        let (unchanged, key) = self.check_content(surface, store);
        if unchanged
            && self.same_themes(store)
            && self.latest == self.revision
            && !self.new_grants
            && self.same_observers(observers)
        {
            self.revision = Some(store.revision());
            self.latest = self.revision;
            return Ok(false);
        }
        // Theme selection can change for one viewer without invalidating
        // other bindings. Rebuild the mask from the complete current audience.
        let themes = crate::Tracker::default();
        let mut contexts = HashMap::with_capacity(observers.len());
        let mut viewers = Vec::with_capacity(observers.len());
        for (index, observer) in observers.iter().enumerate() {
            let viewer = observer.viewer;
            if !self.grants.contains(&viewer) {
                return Err(EngineError::InvalidState("unauthorized world observer"));
            }
            viewers.push(viewer);
            contexts.insert(
                viewer,
                Appearance {
                    last_index: index,
                    preferences: program.preferences(
                        surface,
                        themes.read(store.model()),
                        Some(viewer),
                    ),
                    locale: observer.locale,
                    accessibility: observer.accessibility,
                    session: observer.session.clone(),
                },
            );
        }
        let tracker = crate::Tracker::default();
        let model = if key.is_some() {
            store.model().into()
        } else {
            tracker.read(store.model())
        };
        let all_visible = viewers.len() == self.grants.len();
        let mut rebuilt = false;
        let changed = self.reconcile(
            store.revision(),
            !unchanged,
            &viewers,
            now,
            &contexts,
            |needed, mut plan, panels, history| {
                // A plan visits all authorized branches, including the clocks
                // of hidden logins. A style-only pass can omit these reads.
                rebuilt = needed.len() == viewers.len() && (plan.is_some() || all_visible);
                let mut groups: Vec<(&Appearance, Vec<Viewer>)> = Vec::new();
                for v in needed {
                    let ctx = &contexts[v];
                    if let Some((_, group)) = groups.iter_mut().find(|(a, _)| *a == ctx) {
                        group.push(*v)
                    } else {
                        groups.push((ctx, vec![*v]));
                    }
                }
                let mut batch = Batch::new();
                let empty = groups.is_empty();
                for (ctx, group) in groups {
                    let theme = program.surface_theme(surface, &ctx.preferences, ctx.accessibility);
                    let view = surface.world_view_for(model, &theme)?;
                    batch.extend(view.resolve_scoped(
                        &group,
                        ResolveContext {
                            history: Some(history),
                            boundaries: 0,
                            theme: &theme,
                            session: &ctx.session,
                            locale: ctx.locale,
                            engine,
                            panels,
                            plan: if batch.is_empty() {
                                plan.as_mut()
                            } else {
                                None
                            },
                        },
                    )?);
                }
                if empty {
                    let view = surface.world_view_for(model, program.appearance())?;
                    view.resolve_scoped(
                        &[],
                        ResolveContext {
                            history: Some(history),
                            boundaries: 0,
                            theme: program.appearance(),
                            session: &crate::Session::default(),
                            locale: None,
                            engine,
                            panels,
                            plan: plan.as_mut(),
                        },
                    )?;
                }
                Ok((batch, plan))
            },
        )?;
        let content = if let Some(key) = key {
            Content::Key(key)
        } else {
            let mut fields = tracker.finish();
            if !rebuilt
                && let Some(Content::Fields(previous)) = self.observed.as_ref().map(|o| &o.content)
            {
                fields.include(previous);
            }
            Content::Fields(fields)
        };
        self.observed = Some(Observed {
            content,
            theme_fields: themes.finish(),
        });
        self.contexts = contexts;
        Ok(changed)
    }

    /// Reconcile one immutable snapshot, skipping idle batches. Returns true if
    /// the backend needs to refresh its display membership or contents.
    /// # Errors
    /// Rejects stale revisions, duplicate logins and invalid declarations.
    /// Revocations take effect even when preparing the replacement fails.
    pub fn update<'a>(
        &mut self,
        revision: u64,
        viewers: &[Viewer],
        theme: &Theme,
        now: Duration,
        build: impl FnOnce() -> Result<WorldView<'a, M>, EngineError>,
    ) -> Result<bool, EngineError> {
        let engine = &forma_render::Engine::default();
        let result = self.reconcile(
            revision,
            self.observed.is_some() || self.revision != Some(revision),
            viewers,
            now,
            &HashMap::new(),
            |needed, mut plan, panels, history| {
                let view = build()?;
                Ok((
                    view.resolve_scoped(
                        needed,
                        ResolveContext {
                            history: Some(history),
                            boundaries: 0,
                            theme,
                            session: &crate::Session::default(),
                            locale: None,
                            engine,
                            panels,
                            plan: plan.as_mut(),
                        },
                    )?,
                    plan,
                ))
            },
        )?;
        self.observed = None;
        self.contexts.clear();
        Ok(result)
    }
    /// Present the complete visible audience of a direct declaration. The
    /// factory may adapt layout or motion to the supplied observer.
    /// Callers advance the revision when any direct dependency changes.
    /// With no visible audience, the shared declaration still advances.
    /// # Errors
    /// Rejects stale revisions, duplicate logins and invalid declarations.
    pub fn present_views<'a>(
        &mut self,
        revision: u64,
        observers: &[(Observer<'_>, &Theme)],
        now: Duration,
        build: impl FnMut(Option<Viewer>) -> Result<WorldView<'a, M>, EngineError>,
    ) -> Result<bool, EngineError> {
        self.present_views_in(
            revision,
            observers,
            now,
            build,
            &forma_render::Engine::default(),
        )
    }
    /// Resolve with the host text provider for intrinsic panel measurement.
    /// # Errors
    /// Returns declaration, measurement and authorization errors.
    pub fn present_views_in<'a>(
        &mut self,
        revision: u64,
        observers: &[(Observer<'_>, &Theme)],
        now: Duration,
        mut build: impl FnMut(Option<Viewer>) -> Result<WorldView<'a, M>, EngineError>,
        engine: &forma_render::Engine<'_>,
    ) -> Result<bool, EngineError> {
        let viewers: Vec<_> = observers.iter().map(|(o, _)| o.viewer).collect();
        let contexts = observers
            .iter()
            .enumerate()
            .map(|(i, (o, _))| {
                (
                    o.viewer,
                    Appearance {
                        last_index: i,
                        preferences: Default::default(),
                        locale: o.locale,
                        accessibility: o.accessibility,
                        session: o.session.clone(),
                    },
                )
            })
            .collect();
        let changed = self.reconcile(
            revision,
            self.observed.is_some() || self.revision != Some(revision),
            &viewers,
            now,
            &contexts,
            |needed, mut plan, panels, _| {
                let mut batch = Batch::new();
                if plan.is_some() {
                    build(None)?.resolve_scoped(
                        &[],
                        ResolveContext {
                            history: None,
                            boundaries: 0,
                            theme: &Theme::default(),
                            session: &crate::Session::default(),
                            locale: None,
                            engine,
                            panels,
                            plan: plan.as_mut(),
                        },
                    )?;
                }
                for (observer, theme) in observers {
                    if !needed.contains(&observer.viewer) {
                        continue;
                    }
                    let theme = (*theme).clone().accessible(&observer.accessibility);
                    batch.extend(build(Some(observer.viewer))?.resolve_scoped(
                        &[observer.viewer],
                        ResolveContext {
                            history: None,
                            boundaries: 0,
                            theme: &theme,
                            session: observer.session,
                            locale: observer.locale,
                            engine,
                            panels,
                            plan: None,
                        },
                    )?);
                }
                Ok((batch, plan))
            },
        )?;
        self.observed = None;
        self.contexts = contexts;
        Ok(changed)
    }

    fn reconcile(
        &mut self,
        revision: u64,
        changed: bool,
        viewers: &[Viewer],
        now: Duration,
        contexts: &HashMap<Viewer, Appearance>,
        resolve: impl FnOnce(
            &[Viewer],
            Option<scopes::Plan>,
            &mut PanelKeys,
            &HashMap<Viewer, WorldInstance<M>>,
        ) -> Result<(Batch<M>, Option<scopes::Plan>), EngineError>,
    ) -> Result<bool, EngineError> {
        if self.latest.is_some_and(|last| revision < last) {
            return Err(EngineError::InvalidState("stale world revision"));
        }
        // Small audiences are common for physical displays. Bound linear
        // membership checks and use an index for larger gatherings.
        let audience =
            (viewers.len() > 16).then(|| viewers.iter().copied().collect::<HashSet<_>>());
        let valid = match &audience {
            Some(set) => set.len() == viewers.len() && set.is_subset(&self.grants),
            None => viewers
                .iter()
                .enumerate()
                .all(|(i, viewer)| self.grants.contains(viewer) && !viewers[..i].contains(viewer)),
        };
        if !valid {
            return Err(EngineError::InvalidState(
                "duplicate or unauthorized world viewer",
            ));
        }
        self.latest = Some(revision);
        let before = self.instances.len();
        let visible = |v: &Viewer| {
            audience
                .as_ref()
                .map_or_else(|| viewers.contains(v), |set| set.contains(v))
        };
        if self.instances.keys().any(|v| !visible(v)) {
            self.groups.clear();
            for (viewer, mut instance) in self.instances.extract_if(|v, _| !visible(v)) {
                self.pending_samples.0.remove(&viewer);
                instance.suspend();
                self.dormant.insert(viewer, instance);
            }
        }
        let needed: Vec<_> = viewers
            .iter()
            .copied()
            .filter(|v| {
                changed
                    || !self.instances.contains_key(v)
                    || self.contexts.get(v) != contexts.get(v)
            })
            .collect();
        if needed.is_empty() && !changed && !self.new_grants {
            self.revision = Some(revision);
            return Ok(before != viewers.len());
        }
        // Superseded tickets are invalid immediately. Keep the original history
        // until every replacement has been built successfully, including on error.
        if !needed.is_empty() {
            self.groups.clear();
            for v in &needed {
                self.pending_samples.0.remove(v);
                if let Some(mut instance) = self.instances.remove(v) {
                    if self.contexts.get(v) != contexts.get(v) {
                        match (self.contexts.get(v), contexts.get(v)) {
                            (Some(a), Some(b)) if a.same_style(b) => {
                                instance.tree.retain_panels(&a.session, &b.session)
                            }
                            _ => instance.tree.memos.clear(),
                        }
                    }
                    self.dormant.insert(*v, instance);
                }
            }
        }
        let attempt = self.prepare(revision, &needed, changed, now, resolve);
        if attempt.is_err() {
            for v in &needed {
                if let Some(old) = self.dormant.get_mut(v) {
                    old.suspend();
                }
            }
        }
        attempt
    }

    fn prepare(
        &mut self,
        revision: u64,
        needed: &[Viewer],
        changed: bool,
        now: Duration,
        resolve: impl FnOnce(
            &[Viewer],
            Option<scopes::Plan>,
            &mut PanelKeys,
            &HashMap<Viewer, WorldInstance<M>>,
        ) -> Result<(Batch<M>, Option<scopes::Plan>), EngineError>,
    ) -> Result<bool, EngineError> {
        let mut panels = self.panels.clone();
        let plan = (changed || self.new_grants).then(|| scopes::Plan::new(&self.grants));
        let (batch, plan) = resolve(needed, plan, &mut panels, &self.dormant)?;
        if plan.is_some() {
            panels.live.retain(|p| panels.seen.contains(&p.id));
        }
        panels.seen.clear();
        let staged = plan.map(|plan| plan.stage(&self.clocks, now)).transpose()?;
        // An unchanged peer may provide the shared placement for a new login.
        // Bring retained peers to this publication time before cloning their poses.
        if !batch.is_empty() && !self.instances.is_empty() {
            self.queue_samples(now)?;
        }
        let clocks = staged.as_ref().unwrap_or(&self.clocks);
        let mut ready: HashMap<Viewer, WorldInstance<M>> = HashMap::with_capacity(needed.len());
        let mut origins: Vec<(Arc<SpatialInstance>, Viewer)> = Vec::new();
        // Establish continuing timelines before late joiners, even when a new
        // revision and a membership change arrive in the same publication.
        let mut batch: Vec<_> = batch.into_iter().collect();
        batch.sort_by_key(|(v, _)| !self.dormant.contains_key(v));
        for (viewer, tree) in batch {
            let mut instance = self
                .dormant
                .get(&viewer)
                .map(WorldInstance::stage)
                .unwrap_or_else(|| WorldInstance::new(viewer));
            let fresh = instance.version.0 == 0;
            // A panel-only edit can reuse the previous settled placement.
            let shared = self
                .dormant
                .get(&viewer)
                .filter(|old| {
                    staged.is_none()
                        && !old.is_active()
                        && old.entrance_until <= now
                        && old.tree.same_placement(&tree)
                })
                .or_else(|| {
                    origins
                        .iter()
                        .find_map(|(origin, owner)| {
                            let peer = &ready[owner];
                            ((fresh || Arc::ptr_eq(origin, &instance.spatial))
                                && peer.entrance_until <= now
                                && instance.entrance_until <= now
                                && peer.tree.same_placement(&tree))
                            .then_some(peer)
                        })
                        .or_else(|| {
                            self.instances.values().find(|peer| {
                                (fresh || Arc::ptr_eq(&peer.spatial, &instance.spatial))
                                    && peer.entrance_until <= now
                                    && instance.entrance_until <= now
                                    && peer.tree.same_placement(&tree)
                            })
                        })
                });
            if shared.is_none() {
                origins.push((Arc::clone(&instance.spatial), viewer));
            }
            instance.publish_with(tree, now, shared, clocks.available())?;
            instance.enter(
                self.dormant
                    .get(&viewer)
                    .filter(|v| !v.tree.nodes.is_empty()),
                now,
            )?;
            ready.insert(viewer, instance);
        }
        if let Some(staged) = staged {
            self.clocks = staged;
            self.prune_timers();
        }
        self.panels = panels;
        self.new_grants = false;
        for viewer in ready.keys() {
            self.dormant.remove(viewer);
        }
        self.instances.extend(ready);
        self.groups.clear();
        self.revision = Some(revision);
        Ok(true)
    }
    /// Route primary input only to a currently authorized login.
    pub fn activate(
        &mut self,
        viewer: Viewer,
        version: WorldInput,
        ray: Ray,
    ) -> Option<Activation<M>> {
        self.instances
            .get_mut(&viewer)?
            .activate(viewer, version, ray)
    }
    /// Dispatch a gesture and retain its capture change only if the reducer accepts it.
    /// No user code runs under a runtime lock.
    /// # Errors
    /// Propagates a rejected activation without releasing a pending pickup.
    pub fn try_activate<E>(
        &mut self,
        viewer: Viewer,
        version: WorldInput,
        ray: Ray,
        accept: impl FnOnce(Activation<M>) -> Result<(), E>,
    ) -> Result<bool, E> {
        let Some(instance) = self.instances.get_mut(&viewer) else {
            return Ok(false);
        };
        let before = (instance.capture.clone(), instance.released.clone());
        let Some(event) = instance.activate(viewer, version, ray) else {
            return Ok(false);
        };
        if let Err(error) = accept(event) {
            (instance.capture, instance.released) = before;
            return Err(error);
        }
        Ok(true)
    }
    /// Release a single login's preview when a page takes over input.
    pub fn cancel_capture(&mut self, viewer: Viewer) {
        if let Some(instance) = self.instances.get_mut(&viewer) {
            instance.cancel_capture()
        }
    }
    /// Change an explicit clip by node identity. With no scope filter every
    /// matching logical branch receives the command once. Returns the number
    /// of affected logical clips. A command preserves bindings and layout.
    /// # Errors
    /// Invalid playback leaves all presentations and clocks untouched.
    pub fn control(
        &mut self,
        scope: Option<&crate::WorldScope>,
        identity: &str,
        command: forma_model::AnimationCommand,
        now: Duration,
    ) -> Result<usize, EngineError> {
        self.control_matching(
            |owner, name, _| scope.is_none_or(|s| s == owner) && name == identity,
            command,
            now,
        )
    }

    /// Control one named clip. A removed node or a handle from another mount matches nothing.
    /// # Errors
    /// Rejects an invalid playback change without publishing any partial poses.
    pub fn control_node(
        &mut self,
        node: WorldNodeId,
        command: forma_model::AnimationCommand,
        now: Duration,
    ) -> Result<bool, EngineError> {
        self.control_matching(|_, _, id| id == node, command, now)
            .map(|count| count != 0)
    }

    fn control_matching(
        &mut self,
        matches: impl Fn(&crate::WorldScope, &str, WorldNodeId) -> bool,
        command: forma_model::AnimationCommand,
        now: Duration,
    ) -> Result<usize, EngineError> {
        let mut clocks = self.clocks.clone();
        let count = clocks.control(matches, command, now)?;
        if count == 0 {
            return Ok(0);
        }
        let mut staged = HashMap::new();
        for instance in self.instances.values() {
            let key = Arc::as_ptr(&instance.spatial);
            if let std::collections::hash_map::Entry::Vacant(entry) = staged.entry(key) {
                let mut poses =
                    clocks.project(&instance.tree, (*instance.spatial).clone(), None, now)?;
                if instance.tree.reduced {
                    poses.sample_changed(Duration::MAX).map_err(invalid)?;
                }
                entry.insert(Arc::new(poses));
            }
        }
        for instance in self.instances.values_mut() {
            instance.indices = Default::default();
            instance.visibility.take();
            // Playback can replace all poses without issuing a binding ticket.
            // Skip a revision so a consumer cannot apply just the final sample.
            instance.sample_revision = instance.sample_revision.wrapping_add(2);
            instance.spatial = Arc::clone(&staged[&Arc::as_ptr(&instance.spatial)]);
        }
        self.clocks = clocks;
        self.groups.clear();
        Ok(count)
    }
    /// Earliest pending logical completion across named clips.
    pub fn next_animation_deadline(&self) -> Option<Duration> {
        self.clocks
            .deadline()
            .into_iter()
            .chain(self.timers.next_due())
            .min()
    }
    /// Run mapped outcomes and due timers on the owning model. Messages scheduled
    /// while processing this batch are eligible on the next host turn.
    /// # Errors
    /// Reports rejected updates and errors from external effects.
    pub fn advance_program<S: 'static, E, Err: From<EngineError>>(
        &mut self,
        program: &crate::Program<S, M, E>,
        surface: &crate::SurfaceId,
        mount: crate::MountId,
        now: Duration,
        mut apply: impl FnMut(M, crate::UpdateContext) -> Result<crate::Effects<M, E>, Err>,
    ) -> Result<(), Err> {
        let Some(map) = &program.world_animation else {
            return Ok(());
        };
        let mut due = self.timers.take_due(now);
        let timers = due.len();
        for event in self.take_animation_events(now) {
            let scope = event.scope.clone();
            if let Some(message) = map(surface, event) {
                due.push((scope, message));
            }
        }
        let mut result = Ok(());
        for (i, (scope, message)) in due.into_iter().enumerate() {
            let source = if i < timers {
                crate::UpdateSource::AnimationTimer
            } else {
                crate::UpdateSource::Animation
            };
            let context = crate::UpdateContext::World {
                source,
                surface: surface.clone(),
                mount,
                scope: scope.clone(),
            };
            // The batch has already been drained. Failures are local to one message.
            let delivered = (|| -> Result<(), Err> {
                for command in apply(message, context.clone())? {
                    match command {
                        crate::Command::After(delay, message) => {
                            self.timers.schedule(now, delay, (scope.clone(), message))
                        }
                        crate::Command::External(effect) => program
                            .world_effect
                            .as_ref()
                            .ok_or(EngineError::InvalidState("missing world effect handler"))?(
                            &context, effect,
                        )?,
                        _ => {
                            return Err(EngineError::InvalidState(
                                "command requires a foreground session",
                            )
                            .into());
                        }
                    }
                }
                Ok(())
            })();
            result = result.and(delivered);
        }
        result
    }
    /// Consume due events in declaration order. Logical completion remains
    /// available while no presentation is visible and requires no pose sample.
    pub fn take_animation_events(&mut self, now: Duration) -> Vec<AnimationEvent> {
        let mut events = Vec::new();
        self.clocks.drain(now, &mut events);
        events
    }

    /// Number of current presentations, excluding suspended logins.
    pub fn presentation_count(&self) -> usize {
        self.instances.len()
    }

    /// Number of distinct spatial timelines currently presented.
    pub fn spatial_count(&self) -> usize {
        self.instances
            .values()
            .map(|i| Arc::as_ptr(&i.spatial))
            .collect::<HashSet<_>>()
            .len()
    }
    /// Sample only mounted presentations. Hosts can skip calls while unobserved.
    /// # Errors
    /// Propagates invalid animation samples.
    pub fn sample(&mut self, now: Duration) -> Result<Vec<(Viewer, Vec<SpatialId>)>, EngineError> {
        let mut changes = Vec::new();
        self.sample_groups(now, |group, dirty| {
            changes.extend(group.iter().map(|&v| (v, dirty.to_vec())));
        })?;
        Ok(changes)
    }

    /// Sample each shared timeline once. The callback borrows the changes for
    /// the entire group without allocating a copy for every recipient.
    /// # Errors
    /// Returns an error for invalid transforms.
    pub fn sample_groups(
        &mut self,
        now: Duration,
        visit: impl FnMut(&[Viewer], &[SpatialId]),
    ) -> Result<(), EngineError> {
        if self.pending_samples.0.is_empty() {
            return self.sample_current(now, visit);
        }
        self.queue_samples(now)?;
        self.pending_samples.flush(visit);
        Ok(())
    }
    fn queue_samples(&mut self, now: Duration) -> Result<(), EngineError> {
        let mut pending = std::mem::take(&mut self.pending_samples);
        let result = self.sample_current(now, |group, dirty| pending.record(group, dirty));
        self.pending_samples = pending;
        result
    }
    fn sample_current(
        &mut self,
        now: Duration,
        mut visit: impl FnMut(&[Viewer], &[SpatialId]),
    ) -> Result<(), EngineError> {
        if self.groups.is_empty() {
            // Only use the pointer while all presentations retain their Arc.
            let mut timelines = HashMap::new();
            for (&v, instance) in &self.instances {
                if !instance.spatial.is_active() {
                    continue;
                }
                let group = *timelines
                    .entry(Arc::as_ptr(&instance.spatial))
                    .or_insert_with(|| {
                        self.groups.push(Vec::new());
                        self.groups.len() - 1
                    });
                self.groups[group].push(v);
            }
            for group in &mut self.groups {
                group.sort_unstable();
            }
            self.groups.sort_unstable_by_key(|g| g[0]);
        }
        for group in &self.groups {
            let (&leader, followers) = group
                .split_first()
                .ok_or(EngineError::InvalidState("empty world sampling group"))?;
            if !self.instances[&leader].is_active() {
                continue;
            }
            for v in followers {
                if let Some(i) = self.instances.get_mut(v) {
                    i.spatial = Arc::clone(&self.empty);
                }
            }
            let instance = self
                .instances
                .get_mut(&leader)
                .ok_or(EngineError::InvalidState("lost world sampling leader"))?;
            let result = Arc::make_mut(&mut instance.spatial)
                .sample_changed(now)
                .map(|_| ())
                .map_err(invalid);
            let spatial = Arc::clone(&instance.spatial);
            for v in followers {
                if let Some(i) = self.instances.get_mut(v) {
                    i.spatial = Arc::clone(&spatial);
                }
            }
            result?;
            let dirty = spatial.changed();
            if !dirty.is_empty() {
                for viewer in group {
                    if let Some(instance) = self.instances.get_mut(viewer) {
                        instance.refit_indices(dirty);
                    }
                }
                visit(group, dirty);
            }
        }
        Ok(())
    }
}

#[test]
fn idle_revoke_failed_build_and_rejoin() {
    use crate::{ConnectionId, PlayerId};
    let mut mount = WorldMount::<()>::default();
    let viewer = Viewer {
        player: PlayerId(1),
        connection: ConnectionId(1),
    };
    let other = Viewer {
        player: PlayerId(2),
        connection: ConnectionId(2),
    };
    mount.grant(viewer);
    mount.grant(other);
    let theme = Theme::dark();
    let now = Duration::ZERO;
    let build = || Ok(item("stone"));
    let fail = || Err(EngineError::InvalidState("unexpected build"));
    assert!(mount.update(1, &[viewer], &theme, now, build).unwrap());
    let version = mount.presentation(viewer).unwrap().0;
    assert!(!mount.update(1, &[viewer], &theme, now, fail).unwrap());
    assert!(mount.update(2, &[other], &theme, now, fail).is_err());
    assert!(mount.presentation(viewer).is_none());
    assert!(mount.presentation(other).is_none());
    mount.update(3, &[], &theme, now, build).unwrap();
    mount.update(3, &[], &theme, now, fail).unwrap();
    assert!(mount.update(2, &[viewer], &theme, now, build).is_err());
    mount.update(3, &[viewer], &theme, now, build).unwrap();
    assert_ne!(mount.presentation(viewer).unwrap().0, version);
}

#[test]
fn group_timers_end_with_their_last_member_or_declaration() {
    use crate::{ConnectionId, PlayerId, WorldScope};
    let login = |n| Viewer {
        player: PlayerId(n),
        connection: ConnectionId(1),
    };
    let (a, b) = (login(1), login(2));
    let mut mount = WorldMount::<()>::default();
    let theme = Theme::dark();
    let ms = Duration::from_millis;
    let build = || {
        Ok(variant(
            |_| (),
            |_| {
                item("a")
                    .identity("clip")
                    .animation(scale_by(2.).motion(Motion::ease_out_ms(10)))
            },
        ))
    };
    for viewer in [a, b] {
        mount.grant(viewer);
    }
    mount.update(1, &[a, b], &theme, ms(0), build).unwrap();
    let group = mount.take_animation_events(ms(10)).pop().unwrap().scope;
    assert!(matches!(group, WorldScope::Group(_)));
    mount.timers.schedule(ms(10), ms(10), (group, ()));
    mount.revoke(a);
    assert_eq!(mount.next_animation_deadline(), Some(ms(20)));
    mount.revoke(b);
    assert_eq!(mount.next_animation_deadline(), None);

    mount.grant(b);
    mount.update(2, &[b], &theme, ms(20), build).unwrap();
    let group = mount.take_animation_events(ms(30)).pop().unwrap().scope;
    mount.timers.schedule(ms(30), ms(10), (group, ()));
    mount
        .timers
        .schedule(ms(30), ms(20), (WorldScope::Shared, ()));
    mount
        .update(3, &[b], &theme, ms(31), || Ok(item("b")))
        .unwrap();
    assert_eq!(mount.next_animation_deadline(), Some(ms(50)));
}
