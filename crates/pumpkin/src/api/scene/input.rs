//! Server-authoritative actions for a single scene. The hit test runs against
//! the same typed presentation as the browser and outside the slot lock.
use super::*;
use crate::world::Proxy;
use forma_model::{Input, MouseButton, SessionId};
use forma_runtime::world::{Activation, WorldMount};
use pumpkin_world::clip::{ClipBlock, ClipContext, ClipFluid};

type TimerCallback = Box<dyn FnOnce(&EventContext<'_>, Arc<Session>) -> Result<(), Error> + Send>;

pub(super) struct WorldTimer {
    pub user: Connection,
    login: std::sync::Weak<Player>,
    pub panel: Option<forma_model::NodeId>,
    session: SessionId,
    callback: TimerCallback,
}

pub(super) struct Target {
    pub user: Connection,
    pub ticket: WorldInput,
    pub node: SpatialId,
    pub pose: Transform3,
    pub shape: Shape,
    pub proxy: Proxy,
}
#[derive(Default)]
pub(super) struct Targets {
    logins: HashMap<Connection, LoginTargets>,
}
#[derive(Default)]
struct LoginTargets {
    nodes: HashMap<SpatialId, Target>,
    entities: HashMap<i32, SpatialId>,
}
impl Targets {
    pub(super) fn clear(&mut self) {
        self.logins.clear();
    }
    pub(super) fn retain(&mut self, mut keep: impl FnMut(&Connection) -> bool) {
        self.logins.retain(|user, _| keep(user));
    }
    pub(super) fn insert(&mut self, target: Target) {
        let login = self.logins.entry(target.user).or_default();
        login.entities.insert(target.proxy.id(), target.node);
        login.nodes.insert(target.node, target);
    }
    fn get(&self, user: Connection, entity: i32) -> Option<&Target> {
        let login = self.logins.get(&user)?;
        login.nodes.get(login.entities.get(&entity)?)
    }
    pub(super) fn take(
        &mut self,
        user: Connection,
        dirty: Option<&HashSet<SpatialId>>,
        out: &mut HashMap<(Connection, SpatialId), Target>,
    ) {
        let Some(login) = self.logins.get_mut(&user) else {
            return;
        };
        if let Some(ids) = dirty {
            for &id in ids {
                if let Some(target) = login.nodes.remove(&id) {
                    login.entities.remove(&target.proxy.id());
                    out.insert((user, id), target);
                }
            }
        } else {
            login.entities.clear();
            out.extend(login.nodes.drain().map(|(id, t)| ((user, id), t)));
        }
        if login.nodes.is_empty() {
            self.logins.remove(&user);
        }
    }
}

/// The reducer committed. Subsequent delivery may still have failed.
pub(crate) struct Committed(pub(crate) Result<(), Error>);

pub(crate) struct Gesture<'a> {
    context: EventContext<'a>,
    session: Arc<Session>,
    ticket: WorldInput,
    node: SpatialId,
    button: MouseButton,
    origin: Transform3,
    reach: f64,
}
impl Gesture<'_> {
    pub(crate) fn dispatch<M: 'static>(
        self,
        mount: &mut WorldMount<M>,
        mut update: impl FnMut(&EventContext<'_>, Arc<Session>, M) -> Result<Committed, Error>,
    ) -> Result<(), Error> {
        let player = self.context.player;
        let user = Connection::of(player)?;
        let viewer = user.viewer();
        let client = self.context.client;
        let rt = client.runtime()?;
        let key = self.context.key;
        if lock(&rt.captures).get(&user).is_some_and(|c| c.key != key) {
            return Ok(());
        }
        let Some((ticket, instance)) = mount.presentation(viewer) else {
            return Ok(());
        };
        if ticket != self.ticket {
            return Ok(());
        }
        if self.button == MouseButton::Secondary && instance.captured().is_some() {
            mount.cancel_capture(viewer);
            lock(&rt.captures).remove(&user);
            return Ok(());
        }
        let eye = player.eye_position();
        let ray = crate::world::local_ray(self.origin, player)?;
        let Some((id, hit, node)) = instance.pick(viewer, ticket, ray) else {
            return Ok(());
        };
        if (id != self.node && instance.captured().is_none())
            || hit.distance * self.origin.scale() > self.reach
        {
            return Ok(());
        }
        let [x, y, z] = self
            .origin
            .transform_point(hit.world_position)
            .map_err(|_| Error::Expired)?;
        if !player
            .world()
            .clip(&ClipContext::new(
                eye,
                Point::new(x, y, z),
                ClipBlock::Visual,
                ClipFluid::None,
            ))
            .is_miss
        {
            return Ok(());
        }
        if instance.captured().is_none()
            && let Some(panel) = node.panel_namespace()
        {
            let client = self.context.client;
            let scene = client.scene(self.context.key).ok_or(Error::Expired)?;
            let key = lock(&scene.0)
                .children
                .get(&(Connection::of(player)?, panel.clone()))
                .filter(|c| c.ticket == ticket && c.shown)
                .map(|c| c.key);
            let Some(Key::World(key)) = key else {
                return Ok(());
            };
            let player = self.context.login.upgrade().ok_or(Error::Expired)?;
            if client.runtime()?.press_panel(&player, key, self.button)? {
                return Ok(());
            }
        }
        if self.button == MouseButton::Secondary {
            if let Some(message) = instance.secondary(viewer, ticket, ray) {
                return update(&self.context, self.session, message)?.0;
            }
            return Ok(());
        }
        if self.button != MouseButton::Primary {
            return Ok(());
        }
        let mut delivery = Ok(());
        mount.try_activate(viewer, ticket, ray, |activation| match activation {
            Activation::Pickup(_) => {
                use std::collections::hash_map::Entry;
                let mut captures = lock(&rt.captures);
                let Entry::Vacant(slot) = captures.entry(user) else {
                    return Err(Error::Expired);
                };
                slot.insert(Arc::new(crate::runtime::Capture {
                    key,
                    ticket,
                    inbox: Arc::downgrade(&client.inbox),
                }));
                Ok(())
            }
            Activation::Press(m) | Activation::Drop(_, _, m) => {
                delivery = update(&self.context, self.session, m)?.0;
                Ok(())
            }
        })?;
        if mount
            .presentation(viewer)
            .is_none_or(|(_, i)| i.captured().is_none())
        {
            lock(&rt.captures).retain(|u, c| *u != user || c.key != key);
        }
        delivery
    }
}

impl Slot {
    pub(in crate::api) fn cancel_pickup(
        &self,
        client: &Client,
        user: Connection,
        capture: &Arc<crate::runtime::Capture>,
    ) -> Result<(), Error> {
        let rt = client.runtime()?;
        let mut state = lock(&self.0);
        let mut captures = lock(&rt.captures);
        if state.closed
            || captures
                .get(&user)
                .is_none_or(|current| !Arc::ptr_eq(current, capture))
        {
            return Ok(());
        }
        let mut build = state.build.take().ok_or(Error::Expired)?;
        captures.remove(&user);
        drop(captures);
        drop(state);
        let result = build(Request::Cancel(user, capture.ticket));
        let mut state = lock(&self.0);
        // The presentation pass already tracks capture changes. Keep unrelated
        // tickets usable until a declaration or authorization actually changes.
        state.build = Some(build);
        result.map(drop)
    }

    pub(in crate::api) fn activate(
        &self,
        client: &Arc<Client>,
        player: &Arc<Player>,
        entity: i32,
        button: MouseButton,
    ) -> Result<(), Error> {
        let rt = client.runtime()?;
        let user = Connection::of(player)?;
        if player.client.closed()
            || !player.has_client_loaded()
            || player.living_entity.is_dead_or_dying()
            || !rt.packs.ready(user)
            || rt.pages.with_frame(user, |_| Ok(())).is_ok()
            || !rt.compositor.visible(user, crate::DuringScreen::Hide)
        {
            return Ok(());
        }
        let mut state = lock(&self.0);
        let options = &state.options;
        if state.closed
            || state.dirty
            || !options.shown
            || !options.audience.allows(user.player)
            || !options.operators.allows(user.player)
            || !options
                .world
                .upgrade()
                .is_some_and(|w| Arc::ptr_eq(&w, &player.world()))
        {
            return Ok(());
        }
        let Some(target) = state.targets.get(user, entity) else {
            return Ok(());
        };
        let (ticket, node) = (target.ticket, target.node);
        let origin = origin(options)?;
        let reach = player
            .entity_interaction_range()
            .min(options.distance)
            .min(options.reach.unwrap_or(f64::INFINITY));
        let context = EventContext {
            client,
            login: Arc::downgrade(player),
            player,
            key: state.key,
            input: &Input::Confirm,
            elapsed: client.start.elapsed(),
        };
        let session = Arc::clone(state.sessions.entry(user).or_default());
        let mut build = state.build.take().ok_or(Error::Expired)?;
        drop(state);
        let result = build(Request::Activate(Gesture {
            context,
            session,
            ticket,
            node,
            button,
            origin,
            reach,
        }));
        let mut state = lock(&self.0);
        // The presentation pass already tracks capture changes. Keep unrelated
        // tickets usable until a declaration or authorization actually changes.
        state.build = Some(build);
        result.map(drop)
    }
    pub(in crate::api) fn save(
        &self,
        user: Connection,
        previous: &Arc<Session>,
        next: Arc<Session>,
    ) -> Result<(), Error> {
        let mut state = lock(&self.0);
        let current = state.sessions.get_mut(&user).ok_or(Error::Expired)?;
        if !Arc::ptr_eq(previous, current) {
            return Err(Error::Expired);
        }
        *current = next;
        Ok(())
    }
    pub(in crate::api) fn schedule(
        &self,
        ctx: &EventContext<'_>,
        delay: Duration,
        id: SessionId,
        callback: impl FnOnce(&EventContext<'_>, Arc<Session>) -> Result<(), Error> + Send + 'static,
    ) -> Result<(), Error> {
        let user = Connection::of(ctx.player)?;
        let mut state = lock(&self.0);
        if state.closed
            || !state.options.audience.allows(user.player)
            || !state.options.operators.allows(user.player)
        {
            return Err(Error::Expired);
        }
        let panel = if ctx.key == state.key {
            None
        } else {
            Some(
                state
                    .children
                    .iter()
                    .find_map(|((owner, id), child)| {
                        (*owner == user && child.key == ctx.key).then(|| id.clone())
                    })
                    .ok_or(Error::Expired)?,
            )
        };
        state.timers.schedule(
            ctx.client.start.elapsed(),
            delay,
            WorldTimer {
                user,
                login: std::sync::Weak::clone(&ctx.login),
                panel,
                session: id,
                callback: Box::new(callback),
            },
        );
        Ok(())
    }
    pub(super) fn deliver_timers(&self, client: &Arc<Client>) -> Result<(), Error> {
        let elapsed = client.start.elapsed();
        let due = lock(&self.0).timers.take_due(elapsed);
        let mut result = Ok(());
        for WorldTimer {
            login,
            user,
            session: id,
            panel,
            callback,
        } in due
        {
            let Some(player) = login.upgrade() else {
                continue;
            };
            let state = lock(&self.0);
            if state.closed
                || player.client.closed()
                || Connection::of(&player).ok() != Some(user)
                || !state.options.audience.allows(user.player)
                || !state.options.operators.allows(user.player)
                || !state
                    .options
                    .world
                    .upgrade()
                    .is_some_and(|w| Arc::ptr_eq(&w, &player.world()))
            {
                continue;
            }
            let origin = if let Some(id) = panel {
                let Some(child) = state.children.get(&(user, id)) else {
                    continue;
                };
                child.key
            } else {
                state.key
            };
            let root = origin == state.key;
            let saved = root
                .then(|| state.sessions.get(&user).filter(|s| s.id() == id).cloned())
                .flatten();
            drop(state);
            let session = match origin {
                Key::World(panel) if !root => {
                    client.runtime()?.panels.timer_session(panel, user, id)
                }
                _ => saved,
            };
            let Some(session) = session else { continue };
            result = result.and(callback(
                &EventContext {
                    client,
                    login,
                    player: &player,
                    key: origin,
                    input: &Input::Timer,
                    elapsed,
                },
                session,
            ));
        }
        result
    }
}

#[test]
fn scaled_rotated_ray_keeps_reach_in_server_units() {
    let origin = Transform3::new([4., 2., 3.], [90., 0., 45.], 2., [0.; 3]).unwrap();
    let ray =
        crate::world::ray_from(origin, Point::new(0., 2., 3.), Point::new(1., 0., 0.)).unwrap();
    let hit = ray.cast(Transform3::IDENTITY, Shape::Sphere(0.5)).unwrap();
    assert!((hit.distance * origin.scale() - 3.).abs() < 1e-8);
    assert!(
        ray.cast(Transform3::IDENTITY, Shape::Panel([1., 1.], [320, 180]))
            .is_some()
    );
}
