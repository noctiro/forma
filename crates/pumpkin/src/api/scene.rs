//! The plugin owns the typed world. Only individual drawings, model metadata
//! and numeric interaction routes cross into the shared display service.
use super::{
    Client, Connection, Dispatch, Error, EventContext, Key, Mount, Player, WorldId, lock, spec,
};
use crate::{
    declaration::BoundView,
    world::{DisplayModel, Model, Native, Options, Point},
};
use forma_model::{Binding, Profile, Theme};
use forma_render::FramePatch;
use forma_runtime::{
    Session,
    world::{Shape, SpatialId, Transform3, Visual, WorldInput, WorldInstance},
};
use pumpkin::server::Server;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(crate) struct Login {
    pub user: Connection,
    pub visible: bool,
    pub offer: Option<std::cell::Cell<bool>>,
    pub focused: bool,
    sight: Option<forma_runtime::world::Ray>,
    distance: f64,
    pub session: Session,
    previous: Option<WorldInput>,
}
fn separation(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// A static scene keeps its previous membership until the eye crosses the
/// nearest visibility boundary. Rotation alone cannot change this set.
#[derive(Default)]
pub(crate) struct Visibility {
    eye: Option<[f64; 3]>,
    margin: f64,
    pub(crate) motion: Option<Arc<HashSet<SpatialId>>>,
    ticket: Option<WorldInput>,
    previewing: Option<SpatialId>,
}
impl Visibility {
    pub(crate) fn needs_projection<M>(
        &mut self,
        login: &Login,
        ticket: WorldInput,
        instance: &WorldInstance<M>,
        force: bool,
    ) -> bool {
        let rebound = self.ticket.replace(ticket) != Some(ticket);
        let held = instance.captured();
        let previous = std::mem::replace(&mut self.previewing, held);
        if force || rebound {
            self.motion = None;
            self.refresh(login, instance, true);
            return true;
        }
        if held.is_some() || previous.is_some() {
            let dirty = Arc::make_mut(self.motion.get_or_insert_with(Arc::default));
            dirty.extend(instance.held_nodes());
            if previous != held {
                if let Some(ids) = previous.and_then(|id| instance.subtree_ids(id)) {
                    dirty.extend(ids);
                }
                // Capture suppresses panel controls throughout this login.
                if previous.is_some() != held.is_some() {
                    dirty.extend(instance.panels().map(|(id, _)| id));
                }
            }
        }
        let moved = self.motion.is_some();
        let membership = self.refresh(login, instance, false);
        moved || membership
    }

    pub(crate) fn refresh<M>(
        &mut self,
        login: &Login,
        instance: &WorldInstance<M>,
        invalidate: bool,
    ) -> bool {
        let Some(ray) = login.sight else { return false };
        let eye = ray.origin();
        if invalidate || self.eye.is_none() {
            self.eye = Some(eye);
            self.margin = f64::INFINITY;
            for (_, pose, node) in instance.nodes() {
                self.margin = self.margin.min(login.clearance(pose, node).abs());
            }
            return true;
        }
        let last = self.eye.replace(eye).unwrap_or(eye);
        let travel = separation(last, eye);
        let mut crossed = false;
        if travel >= self.margin && last != eye {
            instance.visibility_changes(last, eye, login.distance, |id| {
                crossed = true;
                Arc::make_mut(self.motion.get_or_insert_with(Arc::default)).insert(id);
            });
        }
        self.margin = (self.margin - travel).max(0.);
        if let Some(dirty) = &self.motion {
            for &id in dirty.iter() {
                if let Some((pose, node)) = instance.node(id) {
                    self.margin = self.margin.min(login.clearance(pose, node).abs());
                }
            }
        }
        crossed
    }
}
impl Login {
    pub fn near(&self, bounds: &forma_runtime::world::WorldBounds) -> bool {
        self.sight
            .is_some_and(|ray| bounds.near(ray.origin(), self.distance))
    }
    fn clearance<M>(&self, pose: Transform3, node: &forma_runtime::world::Node<M>) -> f64 {
        let Some(ray) = self.sight else { return 0. };
        let (center, radius) = node.bounding_sphere(pose);
        let [x, y, z] = ray.origin();
        (center[0] - x).hypot(center[1] - y).hypot(center[2] - z) - self.distance - radius
    }
}
mod input;
use input::Target;
pub(crate) use input::{Committed, Gesture};
pub(crate) enum Playback {
    Named(
        Option<forma_runtime::WorldScope>,
        String,
        forma_model::AnimationCommand,
    ),
    Node(
        forma_runtime::world::WorldNodeId,
        forma_model::AnimationCommand,
    ),
}
pub(crate) enum Request<'a> {
    Present(
        &'a [Login],
        Duration,
        bool,
        &'a [Playback],
        &'a forma_render::Engine<'a>,
        &'a HashSet<Connection>,
        &'a HashSet<Connection>,
        forma_runtime::MountId,
        &'a std::sync::Weak<pumpkin::plugin::Context>,
    ),
    Outcomes(Duration, &'a mut Vec<forma_runtime::world::AnimationEvent>),
    Activate(Gesture<'a>),
    Cancel(Connection, WorldInput),
}
pub(crate) type Build = Box<dyn FnMut(Request<'_>) -> Result<Option<Vec<Output>>, Error> + Send>;

pub(crate) struct Output {
    // With stable membership, only sampled native objects and targets change.
    pub(crate) motion: Option<Arc<HashSet<SpatialId>>>,
    picker: Option<Arc<forma_runtime::world::WorldPicker>>,
    pub(crate) culled: Vec<SpatialId>,
    user: Connection,
    ticket: WorldInput,
    captured: bool,
    panels: Vec<Canvas>,
    targets: Vec<(SpatialId, Transform3, Shape)>,
    models: Vec<(SpatialId, DisplayModel)>,
}
struct Canvas {
    identity: Option<String>,
    node: SpatialId,
    captured: bool,
    id: forma_model::NodeId,
    local: Transform3,
    width: f64,
    size: [u16; 2],
    facing: crate::Facing,
    document: Option<spec::Document>,
}

pub(crate) fn project<M: Send + 'static>(
    login: &Login,
    ticket: WorldInput,
    instance: &WorldInstance<M>,
    theme: &Theme,
    motion: Option<Arc<HashSet<SpatialId>>>,
    dispatch: impl Fn(&EventContext<'_>, Dispatch<'_, Binding<M>>) -> Result<(), Error>
    + Send
    + Sync
    + 'static,
) -> Result<Output, Error> {
    let mut out = Output {
        motion,
        picker: (instance.panels().len() != 0).then(|| Arc::new(instance.picker())),
        culled: vec![],
        user: login.user,
        ticket,
        captured: instance.captured().is_some(),
        panels: vec![],
        targets: vec![],
        models: vec![],
    };
    let callback: Option<spec::Handler<Binding<M>>> =
        (login.previous != Some(ticket)).then(|| Arc::new(dispatch) as _);
    let preview = if instance.captured().is_some()
        && let Some(ray) = login.sight
    {
        let distance = instance
            .pick(login.user.viewer(), ticket, ray)
            .map(|(_, h, _)| h.distance.min(login.distance + 0.15));
        let position = forma_runtime::world::preview_position(ray, distance);
        Transform3::new(position, [0.; 3], 1., [0.; 3]).map_err(|_| Error::Expired)?
    } else {
        Transform3::IDENTITY
    };
    let partial = out.motion.as_deref();
    let changed = partial
        .into_iter()
        .flatten()
        .filter_map(|&id| instance.display_node(id));
    let all = partial
        .is_none()
        .then(|| instance.display_nodes())
        .into_iter()
        .flatten();
    for (id, local, node, captured) in changed.chain(all) {
        let local = if captured {
            preview.compose(local).map_err(|_| Error::Expired)?
        } else {
            local
        };
        if !captured && login.clearance(local, node) > 0. {
            if node.has_shared_element() {
                out.culled.push(id);
            }
            if node.panel_size().is_none() {
                continue;
            }
        }
        if !captured
            && (node.accepts_press() || node.accepts_secondary() || node.accepts_drop())
            && let Some(shape) = node.shape()
        {
            out.targets.push((id, local, shape));
        }
        match &node.visual {
            Some(Visual::Item(spec)) => out
                .models
                .push((id, DisplayModel::Item(local, spec.clone(), node.size()))),
            Some(Visual::Block(spec)) => out
                .models
                .push((id, DisplayModel::Block(local, spec.clone(), node.size()))),
            Some(Visual::Panel(panel, billboard)) => {
                let (width, [w, h]) = node.panel_size().ok_or(Error::Expired)?;
                let dim = |n| {
                    u16::try_from(n)
                        .map_err(|_| Error::InvalidInput("unsupported panel resolution"))
                };
                let document = if callback.is_some() {
                    let root = panel.tree().clone().try_map_actions(|i| {
                        panel
                            .bindings()
                            .get(i)
                            .cloned()
                            .ok_or(Error::InvalidInput("missing panel binding"))
                    })?;
                    Some(spec::bind(
                        BoundView::themed(root, None, theme)?,
                        &callback,
                    )?)
                } else {
                    None
                };
                out.panels.push(Canvas {
                    identity: node.identity().map(str::to_owned),
                    node: id,
                    captured: instance.captured().is_some(),
                    id: node.panel_namespace().ok_or(Error::Expired)?.clone(),
                    local,
                    width,
                    size: [dim(w)?, dim(h)?],
                    facing: *billboard,
                    document,
                });
            }
            None => {}
        }
    }
    Ok(out)
}

pub(super) fn origin(options: &Options) -> Result<Transform3, Error> {
    let p = options.position;
    Transform3::new(
        [p.x, p.y, p.z],
        [
            options.yaw.into(),
            options.pitch.into(),
            options.roll.into(),
        ],
        options.width,
        [0.; 3],
    )
    .map_err(|_| Error::InvalidInput("invalid world origin"))
}

struct Child {
    identity: Option<String>,
    key: Key,
    ticket: WorldInput,
    profile: Profile,
    shown: bool,
}
type ChildId = (Connection, forma_model::NodeId);
// Spatial IDs are local to each presentation. They only narrow the search.
// Never pair by ID alone. Both the full visual and current audience matter.
type Groups<T> = HashMap<SpatialId, Vec<Group<T>>>;
struct Group<T> {
    members: Vec<Connection>,
    spec: DisplayModel,
    entity: T,
}
impl Group<Native> {
    fn retain_members(&mut self, keep: impl Fn(&Connection) -> bool) {
        self.members.retain(|user| {
            if keep(user) {
                return true;
            }
            self.entity.unpair(user.player);
            false
        });
    }
}

// A missing login in a partial batch retains its installed resources.
fn merge_members<T>(
    previous: &[Group<T>],
    replaced: impl Fn(&Connection) -> bool,
    next: &mut Vec<Group<()>>,
) {
    for old in previous {
        let mut unchanged = old
            .members
            .iter()
            .filter(|user| !replaced(user))
            .copied()
            .peekable();
        if unchanged.peek().is_none() {
            continue;
        }
        if let Some(group) = next.iter_mut().find(|g| g.spec == old.spec) {
            group.members.extend(unchanged);
            group.members.sort_unstable_by_key(|u| u.viewer());
        } else {
            next.push(Group {
                members: unchanged.collect(),
                spec: old.spec.clone(),
                entity: (),
            });
        }
    }
}
fn collect_models(
    groups: &mut Groups<()>,
    user: Connection,
    models: Vec<(SpatialId, DisplayModel)>,
) {
    for (id, spec) in models {
        let variants = groups.entry(id).or_default();
        if let Some(group) = variants.iter_mut().find(|g| g.spec == spec) {
            group.members.push(user);
        } else {
            variants.push(Group {
                members: vec![user],
                spec,
                entity: (),
            });
        }
    }
}
struct Installed {
    ticket: WorldInput,
    input: crate::world::InputSnapshot,
    models: HashSet<SpatialId>,
}
impl Drop for Installed {
    fn drop(&mut self) {
        // Physical panel gates may outlive a revoked or failed installation.
        *lock(&self.input) = None;
    }
}
struct State {
    authorized: HashSet<Connection>,
    revoked: HashSet<Connection>,
    invalidated: HashSet<Connection>,
    key: Key,
    targets: input::Targets,
    installed: HashMap<Connection, Installed>,
    commands: Vec<Playback>,
    sessions: HashMap<Connection, Arc<Session>>,
    timers: forma_runtime::Timers<input::WorldTimer>,
    options: Options,
    profile: Profile,
    build: Option<Build>,
    children: HashMap<ChildId, Child>,
    groups: Groups<Native>,
    models_changed: bool,
    dirty: bool,
    closed: bool,
}
pub(super) struct Slot(Mutex<State>);

impl Slot {
    pub fn new(key: Key, options: Options, profile: Profile, build: Build) -> Result<Self, Error> {
        validate(&options)?;
        Ok(Self(Mutex::new(State {
            authorized: HashSet::new(),
            revoked: HashSet::new(),
            invalidated: HashSet::new(),
            key,
            targets: Default::default(),
            installed: Default::default(),
            commands: vec![],
            sessions: HashMap::new(),
            timers: Default::default(),
            options,
            profile,
            build: Some(build),
            children: Default::default(),
            groups: HashMap::new(),
            models_changed: false,
            dirty: true,
            closed: false,
        })))
    }
    pub fn playback(&self, request: Playback) -> Result<(), Error> {
        let mut state = lock(&self.0);
        if state.closed {
            return Err(Error::Expired);
        }
        state.commands.push(request);
        Ok(())
    }
    pub fn outcomes(
        &self,
        now: Duration,
    ) -> Result<Vec<forma_runtime::world::AnimationEvent>, Error> {
        let mut result = vec![];
        let mut state = lock(&self.0);
        let build = state.build.as_mut().ok_or(Error::Expired)?;
        build(Request::Outcomes(now, &mut result))?;
        Ok(result)
    }
    pub fn options(&self) -> Options {
        lock(&self.0).options.clone()
    }

    pub fn panel_namespace(&self, identity: &str) -> Result<forma_model::NodeId, Error> {
        let state = lock(&self.0);
        let mut ids = state.children.iter().filter_map(|((_, id), child)| {
            (child.identity.as_deref() == Some(identity)).then_some(id)
        });
        let first = ids.next().ok_or(Error::Expired)?;
        if ids.any(|id| id != first) {
            return Err(Error::InvalidInput("ambiguous panel identity"));
        }
        Ok(first.clone())
    }
    pub fn patch(
        &self,
        client: &Client,
        panel: Option<&forma_model::NodeId>,
        patch: &FramePatch,
    ) -> Result<(), Error> {
        let state = lock(&self.0);
        let mut selected = panel;
        let mut children = Vec::new();
        for ((_, id), child) in &state.children {
            if panel.is_some_and(|key| key != id) {
                continue;
            }
            if selected.is_some_and(|key| key != id) {
                return Err(Error::InvalidInput("select a panel for this scene"));
            }
            selected = Some(id);
            children.push(child.key);
        }
        drop(state);
        if children.is_empty() {
            return Err(Error::Expired);
        }
        for key in children {
            let slot = client.get(key)?;
            lock(&slot).patch(client, patch.clone())?;
        }
        Ok(())
    }
    pub fn configure(
        &self,
        client: &Client,
        change: impl FnOnce(&mut Options),
    ) -> Result<(), Error> {
        let mut state = lock(&self.0);
        if state.closed {
            return Err(Error::Expired);
        }
        let mut next = state.options.clone();
        change(&mut next);
        validate(&next)?;
        // Remember losses even if permissions are restored before the next tick.
        let lost: Vec<_> = state
            .authorized
            .iter()
            .copied()
            .filter(|u| {
                !next.audience.allows(u.player)
                    || !next.shown
                    || (state.options.operators.allows(u.player)
                        && !next.operators.allows(u.player))
            })
            .collect();
        for user in lost {
            if let Some(installed) = state.installed.get(&user) {
                *lock(&installed.input) = None;
            }
            if !next.audience.allows(user.player) {
                state.revoked.insert(user);
            }
            state.invalidated.insert(user);
        }
        if !next.shown {
            state.installed.clear();
            state.groups.clear();
            state.targets.clear();
        } else if next.audience != state.options.audience {
            state.groups.retain(|_, variants| {
                variants.retain_mut(|group| {
                    group.retain_members(|user| next.audience.allows(user.player));
                    !group.members.is_empty()
                });
                !variants.is_empty()
            });
        }
        let mut removed = vec![];
        let rt = client.runtime()?;
        let revoked = state.revoked.clone();
        lock(&rt.captures).retain(|u, c| c.key != state.key || !state.invalidated.contains(u));
        for ((user, _), child) in &mut state.children {
            if revoked.contains(user) || !next.audience.allows(user.player) {
                removed.push(child.key);
            } else if let Key::World(id) = child.key {
                child.shown &= next.shown;
                rt.panels.configure(id, |o| {
                    o.shown = child.shown;
                    o.audience.clone_from(&next.audience);
                    o.operators.clone_from(&next.operators);
                    o.reach = next.reach;
                })?;
            }
        }
        state
            .children
            .retain(|(user, _), _| !revoked.contains(user) && next.audience.allows(user.player));
        state
            .installed
            .retain(|u, _| !revoked.contains(u) && next.audience.allows(u.player));
        state
            .targets
            .retain(|u| next.audience.allows(u.player) && next.operators.allows(u.player));
        state
            .sessions
            .retain(|u, _| next.audience.allows(u.player) && !revoked.contains(u));
        state.timers.retain(|timer| {
            next.audience.allows(timer.user.player) && next.operators.allows(timer.user.player)
        });
        state
            .options
            .sessions
            .retain(|user, _| !revoked.contains(&user) && next.audience.allows(user.player));
        state.models_changed = true;
        state.options = next;
        state.dirty = true;
        drop(state);
        for key in removed {
            client.close(key)?;
        }
        Ok(())
    }
    pub fn close(&self, client: &Client) -> Result<(), Error> {
        let mut state = lock(&self.0);
        state.closed = true;
        state.installed.clear();
        if let Ok(rt) = client.runtime() {
            lock(&rt.captures).retain(|_, c| c.key != state.key);
        }
        state.groups.clear();
        state.targets.clear();
        let children = std::mem::take(&mut state.children);
        drop(state);
        let mut result = Ok(());
        for child in children.into_values() {
            let closed = client.close(child.key);
            result = result.and(closed);
        }
        result
    }

    fn drive(&self, client: &Arc<Client>, players: &[Arc<Player>]) -> Result<(), Error> {
        let rt = client.runtime()?;
        if let Err(error) = self.deliver_timers(client) {
            crate::report(&client.context, "world timer", &error);
        }
        let mut state = lock(&self.0);
        let Some(world) = state.options.world.upgrade() else {
            return Err(Error::Expired);
        };
        let basis = origin(&state.options)?;
        let mut logins = Vec::new();
        let mut visible = HashMap::new();
        let mut pending = HashMap::new();
        let mut authorized = HashSet::new();
        for player in players {
            let Ok(user) = Connection::of(player) else {
                continue;
            };
            if player.client.closed()
                || !state.options.audience.allows(user.player)
                || !Arc::ptr_eq(&world, &player.world())
            {
                continue;
            }
            authorized.insert(user);
            // Walking past a placement never opts a local player into a pack.
            // Only eligible clients can be offered the remote bundle.
            // The root is a coordinate origin. A translated subtree can be
            // within range of a player far from that point.
            let ready = state.options.shown
                && !player.living_entity.is_dead_or_dying()
                && player.has_client_loaded()
                && match rt.packs.world_access(user) {
                    Some(true) => true,
                    Some(false) => {
                        pending.insert(user, player);
                        false
                    }
                    None => false,
                };
            let previous = state.installed.get(&user).map(|entry| entry.ticket);
            let session = state.options.sessions.snapshot(user);
            if ready {
                client
                    .locales
                    .ensure(user, || Some(player.config.load().locale.clone()));
                visible.insert(user, player);
            }
            logins.push(Login {
                user,
                visible: ready,
                offer: pending.contains_key(&user).then(std::cell::Cell::default),
                sight: (ready || pending.contains_key(&user))
                    .then(|| crate::world::local_ray(basis, player))
                    .transpose()?,
                distance: state.options.distance / basis.scale(),
                focused: ready
                    && state.options.operators.allows(user.player)
                    && rt.pages.with_frame(user, |_| Ok(())).is_err()
                    && rt.compositor.visible(user, crate::DuringScreen::Hide),
                session,
                previous,
            });
        }
        lock(&rt.captures).retain(|user, c| {
            c.key != state.key || logins.iter().any(|l| l.focused && l.user == *user)
        });
        logins.sort_unstable_by_key(|i| i.user.viewer());
        let mut removed = Vec::new();
        let lost: Vec<_> = state
            .installed
            .keys()
            .filter(|u| !visible.contains_key(u))
            .copied()
            .collect();
        if !lost.is_empty() || state.authorized != authorized {
            state.children.retain(|(owner, _), child| {
                if authorized.contains(owner) {
                    return true;
                }
                removed.push(child.key);
                false
            });
            for ((user, _), child) in &mut state.children {
                if child.shown
                    && !visible.contains_key(user)
                    && let Key::World(id) = child.key
                {
                    rt.panels.configure(id, |o| o.shown = false)?;
                    child.shown = false;
                }
            }
            state.sessions.retain(|u, _| authorized.contains(u));
            state
                .options
                .sessions
                .retain(|user, _| authorized.contains(&user));
            state.targets.retain(|u| visible.contains_key(u));
            for user in lost {
                if let Some(mut installed) = state.installed.remove(&user) {
                    let models = std::mem::take(&mut installed.models);
                    drop(installed);
                    for id in models {
                        if let Some(variants) = state.groups.get_mut(&id) {
                            variants.retain_mut(|group| {
                                group.retain_members(|u| *u != user);
                                !group.members.is_empty()
                            });
                            if variants.is_empty() {
                                state.groups.remove(&id);
                            }
                        }
                    }
                }
            }
            state.timers.retain(|task| authorized.contains(&task.user));
        }
        let force = std::mem::take(&mut state.dirty);
        let commands = std::mem::take(&mut state.commands);
        let Key::World(id) = state.key else {
            return Err(Error::Expired);
        };
        state.authorized = authorized;
        let revoked = std::mem::take(&mut state.revoked);
        let invalidated = std::mem::take(&mut state.invalidated);
        let mut build = state.build.take().ok_or(Error::Expired)?;
        drop(state);
        for key in removed {
            let _ = client.close(key);
        }
        // No plugin, model, scene, or runtime guard is held across application code.
        let result = build(Request::Present(
            &logins,
            client.start.elapsed(),
            force,
            &commands,
            &forma_render::Engine::new(rt.index.text())
                .with_resources(rt.index.layers(), rt.index.native_fonts()),
            &revoked,
            &invalidated,
            forma_runtime::MountId(id.0),
            &client.context,
        ));
        let mut state = lock(&self.0);
        state.build = Some(build);
        if state.closed || state.dirty {
            state.invalidated.extend(visible.keys().copied());
            return Ok(());
        }
        drop(state);
        let result = result.and_then(|batch| {
            for login in &logins {
                if login.offer.as_ref().is_some_and(std::cell::Cell::get) {
                    rt.packs.offer(pending[&login.user], login.user)?;
                }
            }
            if let Some(batch) = batch {
                self.install(client, &visible, batch, &logins)?;
            }
            Ok(())
        });
        let mut state = lock(&self.0);
        if state.closed || state.dirty {
            return Ok(());
        }
        if result.is_err() {
            state.invalidated.extend(visible.keys().copied());
            state.dirty = true;
            lock(&rt.captures).retain(|_, c| c.key != state.key);
            state.installed.clear();
            state.groups.clear();
            state.targets.clear();
            let children = std::mem::take(&mut state.children);
            drop(state);
            for child in children.into_values() {
                let _ = client.close(child.key);
            }
        }
        result
    }
}

fn validate(o: &Options) -> Result<(), Error> {
    let t = origin(o)?;
    if t.position().iter().any(|n| n.abs() > 30_000_000.)
        || ![o.width, o.distance]
            .into_iter()
            .chain(o.reach)
            .all(|v| v.is_finite() && v > 0. && v <= 512.)
    {
        return Err(Error::InvalidInput("invalid world dimensions"));
    }
    Ok(())
}

impl Slot {
    fn install(
        &self,
        client: &Client,
        visible: &HashMap<Connection, &Arc<Player>>,
        batch: Vec<Output>,
        logins: &[Login],
    ) -> Result<(), Error> {
        let rt = client.runtime()?;
        let (base, profile, scene_key) = {
            let state = lock(&self.0);
            (state.options.clone(), state.profile, state.key)
        };
        let basis = origin(&base)?;
        let mut groups = HashMap::new();
        let mut targets = Vec::new();
        let mut live = HashSet::new();
        let mut acknowledgements = Vec::new();
        let replaced: HashMap<_, _> = batch
            .iter()
            .map(|out| (out.user, out.motion.clone()))
            .collect();
        let replaces = |user: &Connection, node: SpatialId| {
            replaced
                .get(user)
                .is_some_and(|motion| motion.as_ref().is_none_or(|ids| ids.contains(&node)))
        };
        let full = |user: &Connection| replaced.get(user).is_some_and(Option::is_none);
        let has_full = replaced.values().any(Option::is_none);
        let mut snapshots = Vec::new();
        for out in batch {
            let input = {
                let mut state = lock(&self.0);
                if state.closed || state.dirty {
                    return Err(Error::Expired);
                }
                if out.motion.is_some()
                    && !state
                        .installed
                        .get(&out.user)
                        .is_some_and(|old| old.ticket == out.ticket)
                {
                    return Err(Error::Expired);
                }
                let old = state
                    .installed
                    .entry(out.user)
                    .or_insert_with(|| Installed {
                        ticket: out.ticket,
                        input: Default::default(),
                        models: HashSet::new(),
                    });
                old.ticket = out.ticket;
                if let Some(ids) = &out.motion {
                    for &id in ids.iter() {
                        if old.models.remove(&id) {
                            groups.entry(id).or_default();
                        }
                    }
                } else {
                    for id in old.models.drain() {
                        groups.entry(id).or_default();
                    }
                }
                old.models.extend(out.models.iter().map(|(id, _)| *id));
                Arc::clone(&old.input)
            };
            *lock(&input) = None;
            snapshots.push((Arc::clone(&input), out.picker));
            {
                let mut captures = lock(&rt.captures);
                if let Some(capture) = captures.get_mut(&out.user)
                    && capture.key == scene_key
                {
                    if !out.captured {
                        captures.remove(&out.user);
                    } else if capture.ticket != out.ticket {
                        // A retained source can outlive a binding revision. A queued
                        // cancellation belongs exclusively to the old publication.
                        Arc::make_mut(capture).ticket = out.ticket;
                    }
                }
            }
            if base.operators.allows(out.user.player) {
                for (node, local, shape) in out.targets {
                    let pose = basis
                        .compose(local)
                        .map_err(|_| Error::InvalidInput("invalid interaction pose"))?;
                    targets.push((out.user, out.ticket, node, pose, shape));
                }
            }
            collect_models(&mut groups, out.user, out.models);
            for canvas in out.panels {
                let id = (out.user, canvas.id);
                let mut options = base.clone();
                options.login = Some(out.user);
                options.sessions = base.sessions.scoped(id.1.clone());
                let pose = basis
                    .compose(canvas.local)
                    .map_err(|_| Error::InvalidInput("invalid child pose"))?;
                let [x, y, z] = pose.position();
                options.position = Point::new(x, y, z);
                [options.yaw, options.pitch, options.roll] = pose.angles().map(|v| v as f32);
                options.width = canvas.width * pose.scale();
                options.facing = canvas.facing;
                options.gate = Some(Arc::new(crate::world::PanelGate {
                    node: canvas.node,
                    basis,
                    input: Arc::clone(&input),
                }));
                options.interactive = !canvas.captured && options.facing == crate::Facing::Fixed;
                let [w, h] = canvas.size;
                let profile = profile.size(w, h);
                let mut state = lock(&self.0);
                if state.closed || state.dirty {
                    return Err(Error::Expired);
                }
                if state
                    .children
                    .get(&id)
                    .is_some_and(|c| c.profile != profile)
                    && let Some(old) = state.children.remove(&id)
                {
                    client.close(old.key)?;
                }
                if let Some(child) = state.children.get_mut(&id) {
                    let Key::World(index) = child.key else {
                        return Err(Error::Expired);
                    };
                    let redraw = child.ticket != out.ticket;
                    drop(state);
                    if redraw {
                        let slot = client.get(Key::World(index))?;
                        let mut mount = lock(&slot);
                        if let spec::Surface::World { options: old, .. } = &mut mount.surface {
                            old.clone_from(&options);
                        }
                        drop(Mount::render(
                            &slot,
                            mount,
                            client,
                            Some(canvas.document.ok_or(Error::Expired)?),
                            Instant::now(),
                            None,
                        )?);
                    }
                    state = lock(&self.0);
                    if state.closed || state.dirty {
                        return Err(Error::Expired);
                    }
                    let child = state.children.get_mut(&id).ok_or(Error::Expired)?;
                    rt.panels.configure(index, |old| *old = options)?;
                    child.shown = true;
                    child.ticket = out.ticket;
                    if redraw {
                        acknowledgements.push((id.clone(), index));
                    }
                } else {
                    drop(state);
                    let index = WorldId(rt.next()?);
                    let key = Key::World(index);
                    // Never expose a new child while its custom layout can re-enter the host.
                    options.shown = false;
                    let surface = spec::Surface::World { options, profile };
                    let feed = spec::Feed {
                        initial: canvas.document.ok_or(Error::Expired)?,
                        reader: None,
                        subscription: None,
                    };
                    let mut canvas_mount = Mount::new(key, surface, feed, None)?;
                    canvas_mount.owner = scene_key;
                    client.mount(canvas_mount, None)?;
                    state = lock(&self.0);
                    if state.closed || state.dirty {
                        drop(state);
                        client.close(key)?;
                        return Err(Error::Expired);
                    }
                    state.children.insert(
                        id.clone(),
                        Child {
                            identity: canvas.identity,
                            key,
                            ticket: out.ticket,
                            profile,
                            shown: true,
                        },
                    );
                    rt.panels.configure(index, |o| o.shown = true)?;
                    acknowledgements.push((id.clone(), index));
                }
                live.insert(id);
            }
        }
        let mut state = lock(&self.0);
        if state.closed || state.dirty {
            return Err(Error::Expired);
        }
        if has_full {
            for (_, child) in state
                .children
                .extract_if(|id, _| full(&id.0) && !live.contains(id))
            {
                client.close(child.key)?;
            }
        }
        for (id, mut variants) in groups {
            let mut old = state.groups.remove(&id).unwrap_or_default();
            merge_members(&old, |user| replaces(user, id), &mut variants);
            // Reserve exact matches first when a shared display splits.
            variants.sort_by_key(|g| !old.iter().any(|o| o.spec == g.spec));
            let mut pending = Vec::with_capacity(variants.len());
            for Group { members, spec, .. } in variants {
                let reusable = old.iter().position(|g| g.spec == spec).or_else(|| {
                    old.iter()
                        .position(|g| g.members == members && g.spec.same_resource(&spec))
                });
                let retained = reusable.map(|i| {
                    let mut retained = old.swap_remove(i);
                    retained.retain_members(|u| {
                        members
                            .binary_search_by_key(&u.viewer(), |m| m.viewer())
                            .is_ok()
                    });
                    retained
                });
                pending.push((members, spec, retained));
            }
            // Finish detaching obsolete memberships before publishing the replacements.
            drop(old);
            let mut next = Vec::with_capacity(pending.len());
            for (members, spec, retained) in pending {
                let entity = if let Some(mut retained) = retained {
                    if retained.spec != spec || state.models_changed {
                        retained.entity.configure(&base, spec.local())?;
                    }
                    for user in &members {
                        retained.entity.pair(visible[user]);
                    }
                    retained.entity
                } else {
                    let mut object = Model::resolve(&spec)?.spawn(
                        &rt.compositor.ids,
                        &visible[&members[0]].world(),
                        &base,
                    )?;
                    for user in &members {
                        object.pair(visible[user]);
                    }
                    object
                };
                next.push(Group {
                    members,
                    spec,
                    entity,
                });
            }
            if !next.is_empty() {
                state.groups.insert(id, next);
            }
        }
        state.models_changed = false;
        let key = state.key;
        let mut old = HashMap::new();
        for (&user, dirty) in &replaced {
            state.targets.take(user, dirty.as_deref(), &mut old);
        }
        for (user, ticket, node, pose, shape) in targets {
            let proxy = if let Some(retained) = old
                .remove(&(user, node))
                .filter(|target| target.ticket == ticket)
            {
                if retained.pose != pose || retained.shape != shape {
                    retained.proxy.configure(pose, shape)?;
                }
                retained.proxy
            } else {
                rt.panels.1.pair(
                    visible[&user],
                    &rt.compositor.ids,
                    &client.inbox,
                    key,
                    pose,
                    shape,
                )?
            };
            state.targets.insert(Target {
                user,
                ticket,
                node,
                pose,
                shape,
                proxy,
            });
        }
        if has_full {
            base.sessions.retain(|user, namespace| {
                !full(&user) || live.contains(&(user, namespace.clone()))
            });
            let State {
                timers, children, ..
            } = &mut *state;
            timers.retain(|timer| {
                timer
                    .panel
                    .as_ref()
                    .is_none_or(|id| children.contains_key(&(timer.user, id.clone())))
            });
        }
        for (input, picker) in snapshots {
            *lock(&input) = picker;
        }
        drop(state);
        if acknowledgements.is_empty() {
            return Ok(());
        }
        let samples: HashMap<_, _> = logins.iter().map(|l| (l.user, &l.session)).collect();
        for ((user, namespace), index) in acknowledgements {
            if let Some(panel) = samples.get(&user).and_then(|s| s.panel(&namespace)) {
                rt.panels
                    .acknowledge(index, user, panel.sample_requests())?;
            }
        }
        Ok(())
    }
}
impl Client {
    pub(super) fn scene(&self, key: Key) -> Option<Arc<Slot>> {
        lock(&self.scenes).get(&key).cloned()
    }
    pub(super) fn drive_scenes(self: &Arc<Self>, server: &Server) {
        let scenes: Vec<_> = lock(&self.scenes)
            .iter()
            .map(|(&k, v)| (k, Arc::clone(v)))
            .collect();
        if scenes.is_empty() {
            return;
        }
        let mut players = HashMap::new();
        for player in server.get_all_players() {
            players
                .entry(Arc::as_ptr(&player.world()))
                .or_insert_with(Vec::new)
                .push(player);
        }
        for (key, scene) in scenes {
            let Some(world) = scene.options().world.upgrade() else {
                let _ = self.close(key);
                continue;
            };
            let audience = players
                .get(&Arc::as_ptr(&world))
                .map_or(&[][..], Vec::as_slice);
            if let Err(error) = scene.drive(self, audience) {
                crate::report(&self.context, "world scene", &error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forma_model::{Motion, View};
    use forma_runtime::world::{self, WorldMount};

    fn login(id: u64) -> Login {
        Login {
            user: Connection {
                player: uuid::Uuid::from_u128(u128::from(id)),
                id,
            },
            visible: true,
            offer: None,
            focused: true,
            sight: None,
            distance: f64::INFINITY,
            session: Session::default(),
            previous: None,
        }
    }
    #[test]
    fn partial_projection_keeps_untouched_members_once() {
        let [a, b, c] = [1, 2, 3].map(|id| login(id).user);
        let spec = DisplayModel::Item(Transform3::IDENTITY, "minecraft:apple".into(), [1.; 3]);
        let old = [Group {
            members: vec![a, b],
            spec: spec.clone(),
            entity: (),
        }];
        let mut next = vec![Group {
            members: vec![c],
            spec,
            entity: (),
        }];
        merge_members(&old, |user| [a, c].contains(user), &mut next);
        assert_eq!(next.len(), 1);
        assert!(next[0].members == [b, c]);
    }

    fn output(mount: &WorldMount<()>, login: &Login) -> Output {
        let (ticket, instance) = mount.presentation(login.user.viewer()).unwrap();
        project(login, ticket, instance, &Theme::dark(), None, |_, _| Ok(())).unwrap()
    }

    #[test]
    fn mixed_scene_keeps_scoped_canvases_and_only_moves_native_transforms() {
        let mut a = login(1);
        let b = login(2);
        let viewers = [a.user.viewer(), b.user.viewer()];
        let mut mount = WorldMount::default();
        for v in viewers {
            mount.grant(v);
        }
        let ms = Duration::from_millis;
        mount
            .update(1, &viewers, &Theme::dark(), ms(0), || {
                let panel = |key, w| {
                    world::panel_with(
                        View::from_node(forma_model::Node::new("same")),
                        world::PanelOptions::new().resolution([w, 90]),
                    )
                    .key(key)
                };
                Ok(world::group([
                    panel("left", 120).position([-1., 0., 0.]),
                    panel("right", 160).position([1., 0., 0.]),
                    world::item("minecraft:diamond").on_press(()),
                    world::block("minecraft:stone").on_drop(()),
                ])
                .animation(world::translate_by([0., 2., 0.]).motion(Motion::ease_out_ms(100))))
            })
            .unwrap();
        let first = output(&mount, &a);
        let other = output(&mount, &b);
        assert_eq!(first.panels.len(), 2);
        assert_ne!(first.panels[0].id, first.panels[1].id);
        assert_eq!(first.panels[0].size, [120, 90]);
        assert_eq!(first.panels[1].size, [160, 90]);
        assert_ne!(first.ticket, other.ticket);
        assert_eq!(first.models.len(), 2);
        assert!(first.models == other.models);
        // A private item must not split the shared block.
        let mut variants = other.models;
        let private = variants[0].0;
        let shared = variants[1].0;
        variants[0].1 = DisplayModel::Item(Transform3::IDENTITY, "minecraft:apple".into(), [1.; 3]);
        let mut groups = HashMap::new();
        collect_models(&mut groups, a.user, first.models.clone());
        collect_models(&mut groups, b.user, variants);
        assert_eq!(groups[&private].len(), 2);
        assert_eq!(groups[&shared][0].members, [a.user, b.user]);
        assert!(first.panels.iter().all(|p| p.document.is_some()));
        assert!(first.models.iter().all(|(_, m)| Model::resolve(m).is_ok()));
        a.previous = Some(first.ticket);
        mount.sample(ms(100)).unwrap();
        let (ticket, instance) = mount.presentation(viewers[0]).unwrap();
        let delta = project(
            &a,
            ticket,
            instance,
            &Theme::dark(),
            Some(Arc::new(HashSet::from([private]))),
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(delta.models.len(), 1);
        assert_eq!(delta.models[0].0, private);
        assert_eq!(delta.targets.len(), 1);
        assert!(delta.panels.is_empty());
        assert!(delta.picker.is_some());
        assert!(delta.panels.iter().all(|p| p.document.is_none()));
        let moved = output(&mount, &a);
        assert_eq!(moved.ticket, first.ticket);
        assert!(moved.panels.iter().all(|p| p.document.is_none()));
        assert_eq!(moved.panels[0].local.position(), [-1., 2., 0.]);
        assert_eq!(moved.targets.len(), 2);
        assert_ne!(moved.targets[0].1, first.targets[0].1);
        assert!(moved.models[0].1.same_resource(&first.models[0].1));
    }

    #[test]
    fn model_only_placement_has_no_canvas_or_dummy_document() {
        let a = login(1);
        let mut mount = WorldMount::default();
        let viewer = a.user.viewer();
        mount.grant(viewer);
        mount
            .update(1, &[viewer], &Theme::dark(), Duration::ZERO, || {
                Ok(world::item("minecraft:diamond"))
            })
            .unwrap();
        let output = output(&mount, &a);
        assert!(output.panels.is_empty());
        assert_eq!(output.models.len(), 1);
        assert!(output.targets.is_empty());
    }

    #[test]
    fn offset_model_visibility_and_pickup_are_observer_local() {
        let mut a = login(1);
        let mut b = login(2);
        let ray = |x| world::Ray::new([x, 0., 2.], [0., 0., -1.]).unwrap();
        a.sight = Some(ray(120.));
        a.distance = 8.;
        b.sight = Some(ray(0.));
        b.distance = 8.;
        let viewers = [a.user.viewer(), b.user.viewer()];
        let mut mount = WorldMount::<()>::default();
        for v in viewers {
            mount.grant(v);
        }
        mount
            .update(1, &viewers, &Theme::dark(), Duration::ZERO, || {
                Ok(world::item("minecraft:diamond")
                    .position([120., 0., 0.])
                    .shared_element("moving")
                    .pickable())
            })
            .unwrap();
        let (ticket, i) = mount.presentation(viewers[0]).unwrap();
        let mut visibility = Visibility::default();
        assert!(visibility.refresh(&a, i, false));
        assert!(!visibility.refresh(&a, i, false));
        assert!(visibility.refresh(&b, i, false));
        assert_eq!(output(&mount, &a).models.len(), 1);
        assert!(output(&mount, &b).models.is_empty());
        assert_eq!(output(&mount, &b).culled.len(), 1);
        assert!(output(&mount, &a).culled.is_empty());
        assert!(visibility.needs_projection(&a, ticket, i, false));
        assert!(!visibility.needs_projection(&a, ticket, i, false));
        mount.activate(viewers[0], ticket, ray(120.)).unwrap();
        let (t, i) = mount.presentation(viewers[0]).unwrap();
        assert!(visibility.needs_projection(&a, t, i, false));
        a.sight = Some(ray(121.));
        b.sight = Some(ray(120.));
        assert_eq!(output(&mount, &a).models[0].1.local().position()[0], 121.);
        assert_eq!(output(&mount, &b).models[0].1.local().position()[0], 120.);
        mount.cancel_capture(viewers[0]);
        let (t, i) = mount.presentation(viewers[0]).unwrap();
        assert!(visibility.needs_projection(&a, t, i, false));
        assert_eq!(visibility.motion.take().unwrap().len(), 1);
        assert!(!visibility.needs_projection(&a, t, i, false));
    }
    #[test]
    fn moving_blocker_changes_a_stationary_panels_picker_without_republishing_it() {
        let mut a = login(1);
        let viewer = a.user.viewer();
        let mut mount = WorldMount::<()>::default();
        mount.grant(viewer);
        mount
            .update(1, &[viewer], &Theme::dark(), Duration::ZERO, || {
                Ok(world::group([
                    world::item("minecraft:diamond")
                        .position([0., 0., 1.])
                        .on_press(())
                        .animation(
                            world::translate_by([4., 0., 0.]).motion(Motion::ease_out_ms(50)),
                        ),
                    world::panel(View::from("stationary")),
                ]))
            })
            .unwrap();
        let first = output(&mount, &a);
        let panel = first.panels[0].node;
        let ray = world::Ray::new([0., 0., 3.], [0., 0., -1.]).unwrap();
        let old = first.picker.unwrap();
        assert!(old.pick(ray).is_none());
        a.previous = Some(first.ticket);
        let changes = mount.sample(Duration::from_millis(50)).unwrap();
        let (ticket, instance) = mount.presentation(viewer).unwrap();
        let ids = changes[0].1.iter().copied().collect();
        let next = project(
            &a,
            ticket,
            instance,
            &Theme::dark(),
            Some(Arc::new(ids)),
            |_, _| Ok(()),
        )
        .unwrap();
        assert!(next.panels.is_empty());
        assert_eq!(next.picker.as_ref().unwrap().pick(ray).unwrap().0, panel);
        assert!(old.pick(ray).is_none());
        let input = Arc::new(std::sync::Mutex::new(next.picker));
        let installed = Installed {
            ticket,
            input: Arc::clone(&input),
            models: Default::default(),
        };
        drop(installed);
        assert!(lock(&input).is_none());
    }

    #[test]
    fn panel_gate_obeys_the_nearest_spatial_blocker() {
        let a = login(1);
        let viewer = a.user.viewer();
        let mut mount = WorldMount::<()>::default();
        mount.grant(viewer);
        for (revision, behavior) in [
            (1, forma_model::HitBehavior::Block),
            (2, forma_model::HitBehavior::PassThrough),
        ] {
            mount
                .update(revision, &[viewer], &Theme::dark(), Duration::ZERO, || {
                    Ok(world::group([
                        world::region(Shape::Box([1.; 3]))
                            .position([0., 0., 1.])
                            .on_press(())
                            .on_drop(())
                            .hit_behavior(behavior),
                        world::panel(View::from("panel")),
                    ]))
                })
                .unwrap();
            let out = output(&mount, &a);
            assert_eq!(
                out.targets.is_empty(),
                behavior == forma_model::HitBehavior::PassThrough
            );
            let panel = &out.panels[0];
            let ray = world::Ray::new([0., 0., 3.], [0., 0., -1.]).unwrap();
            let (hit, _) = out.picker.as_ref().unwrap().pick(ray).unwrap();
            assert_eq!(
                hit == panel.node,
                behavior == forma_model::HitBehavior::PassThrough
            );
            let (ticket, instance) = mount.presentation(viewer).unwrap();
            assert_eq!(hit, instance.pick(viewer, ticket, ray).unwrap().0);
        }
    }
}
