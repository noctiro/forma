mod display;
mod geometry;
mod grid;
mod packet;
mod viewer;
mod wheel;

use crate::{Connection, Error, Interaction, Key, Runtime, WorldId, lock, report};
use display::Display;
pub(crate) use display::models::{DisplayModel, Model, Native};
pub(crate) use display::proxy::Proxy;
use forma_render::WorldPanelFrame;
pub use forma_runtime::world::Facing;
use geometry::Plane;
use grid::{Grid, Region};
use pumpkin::{entity::player::Player, server::Server, world::World};
use pumpkin_util::math::{vector2::Vector2, vector3::Vector3};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, Weak},
};
use uuid::Uuid;

pub(crate) type Point = Vector3<f64>;

/// Players eligible to see or operate a world panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Audience {
    /// Include every player subject to the panel's other visibility and reach checks.
    #[default]
    All,
    /// Restrict access to a shared set of player UUIDs.
    Only(Arc<HashSet<Uuid>>),
}
impl Audience {
    /// Include all players.
    pub fn all() -> Self {
        Self::All
    }
    /// Collect the allowed player UUIDs into a shared set.
    pub fn only(players: impl IntoIterator<Item = Uuid>) -> Self {
        Self::Only(Arc::new(players.into_iter().collect()))
    }
    pub(crate) fn allows(&self, id: Uuid) -> bool {
        match self {
            Self::All => true,
            Self::Only(players) => players.contains(&id),
        }
    }
}
#[derive(Clone)]
pub(crate) struct Options {
    pub gate: Option<Arc<PanelGate>>,
    pub sessions: viewer::PanelSessions,
    pub login: Option<Connection>,
    pub roll: f32,
    pub world: Weak<World>,
    pub position: Point,
    pub opacity: u8,
    pub interpolation: i32,
    pub width: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub facing: Facing,
    pub distance: f64,
    pub audience: Audience,
    pub interactive: bool,
    pub motion: forma_render::motion::MotionPolicy,
    pub cursor_palette: forma_model::CursorPalette,
    pub reach: Option<f64>,
    pub operators: Audience,
    pub shown: bool,
}
#[derive(Clone, Copy)]
struct Aim {
    distance: f64,
    marker: forma_render::WorldMarker,
    target: Option<usize>,
}

pub(crate) fn local_ray(
    origin: forma_runtime::world::Transform3,
    player: &Player,
) -> Result<forma_runtime::world::Ray, Error> {
    let eye = player.eye_position();
    let direction = player.living_entity.entity.rotation().to_f64();
    ray_from(origin, eye, direction)
}
pub(crate) fn ray_from(
    origin: forma_runtime::world::Transform3,
    eye: Point,
    direction: Point,
) -> Result<forma_runtime::world::Ray, Error> {
    let inv = origin.inverse().map_err(|_| Error::Expired)?;
    let local = |p: Point| {
        inv.transform_point([p.x, p.y, p.z])
            .map_err(|_| Error::Expired)
    };
    let start = local(eye)?;
    let end = local(eye.add(&direction))?;
    forma_runtime::world::Ray::new(start, std::array::from_fn(|i| end[i] - start[i]))
        .map_err(|_| Error::Expired)
}
pub(crate) type InputSnapshot = Arc<Mutex<Option<Arc<forma_runtime::world::WorldPicker>>>>;
pub(crate) struct PanelGate {
    pub input: InputSnapshot,
    pub node: forma_runtime::world::SpatialId,
    pub basis: forma_runtime::world::Transform3,
}
impl PanelGate {
    fn target(
        &self,
        player: &Player,
        picker: &forma_runtime::world::WorldPicker,
    ) -> Option<forma_runtime::world::SpatialId> {
        let ray = local_ray(self.basis, player).ok()?;
        let (id, hit) = picker.pick(ray)?;
        hit.pixel.map(|_| id)
    }
}

// A picker belongs to one presentation. Never call application geometry
// while a panel lock is held. Recheck its publication before using the result.
#[derive(Default)]
struct PanelHits(
    Vec<(
        Arc<forma_runtime::world::WorldPicker>,
        Option<forma_runtime::world::SpatialId>,
    )>,
);
impl PanelHits {
    fn check<'a>(
        &mut self,
        slot: &'a grid::Slot,
        player: &Player,
    ) -> (std::sync::MutexGuard<'a, Panel>, bool) {
        let panel = lock(slot);
        let Some(gate) = panel.options.gate.clone() else {
            return (panel, true);
        };
        if panel.interaction_range(player).is_none() || !panel.visible(player, &player.world()) {
            return (panel, false);
        }
        drop(panel);
        let current = lock(&gate.input).clone();
        let Some(picker) = current else {
            return (lock(slot), false);
        };
        let target = if let Some((_, target)) = self.0.iter().find(|(g, _)| Arc::ptr_eq(g, &picker))
        {
            *target
        } else {
            let target = gate.target(player, &picker);
            self.0.push((Arc::clone(&picker), target));
            target
        };
        let panel = lock(slot);
        let allowed = target == Some(gate.node)
            && lock(&gate.input)
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, &picker))
            && panel
                .options
                .gate
                .as_ref()
                .is_some_and(|g| Arc::ptr_eq(g, &gate));
        (panel, allowed)
    }
}

struct Panel {
    options: Options,
    plane: Plane,
    frame: Arc<WorldPanelFrame<usize>>,
    generation: u64,
    display: Display,
    sequence: u64,
    personal: HashMap<Connection, viewer::Personal>,
    viewers: HashMap<Connection, Weak<Player>>,
}
impl Panel {
    fn visible(&self, player: &Player, world: &World) -> bool {
        if !self.options.shown
            || self.options.opacity == 0
            || self
                .options
                .login
                .is_some_and(|login| Connection::of(player).ok() != Some(login))
            || !self.options.audience.allows(player.gameprofile.id)
            || !self
                .options
                .world
                .upgrade()
                .is_some_and(|w| std::ptr::eq(w.as_ref(), world))
        {
            return false;
        }
        let eye = player.eye_position();
        let distance = if self.options.facing == Facing::Fixed {
            self.plane.distance(eye)
        } else {
            eye.sub(&self.options.position).length()
        };
        if distance > self.options.distance {
            return false;
        }
        let chunk = Vector2::new(
            (self.options.position.x.floor() as i32) >> 4,
            (self.options.position.z.floor() as i32) >> 4,
        );
        player
            .watched_section
            .load()
            .is_within_distance(chunk.x, chunk.y)
            && lock(&player.chunk_sender).is_chunk_ready(&chunk)
    }
    fn interaction_range(&self, player: &Player) -> Option<f64> {
        if !self.options.interactive
            || self.options.facing != Facing::Fixed
            || !self.options.operators.allows(player.gameprofile.id)
        {
            return None;
        }
        let eye = player.eye_position();
        let native = player.entity_interaction_range();
        let reach = self.options.reach.map_or(native, |cap| cap.min(native));
        (self.plane.in_front(eye) && self.plane.distance(eye) <= reach).then_some(reach)
    }
    fn track(
        &mut self,
        player: &Arc<Player>,
        user: Connection,
        ids: &crate::transport::EntityIds,
        allow_focus: bool,
    ) -> Result<Option<Aim>, Error> {
        let reach = self.interaction_range(player).filter(|_| allow_focus);
        self.pair(player, user, ids, reach.is_some())?;
        self.viewers
            .entry(user)
            .or_insert_with(|| Arc::downgrade(player));
        let frame = self.current(user).0;
        Ok(reach
            .filter(|_| {
                allow_focus && (!frame.targets().is_empty() || !frame.cursor_regions().is_empty())
            })
            .and_then(|reach| {
                self.plane.hit(player, reach, |x, y| {
                    let hit = frame.pointer_at(x, y);
                    let marker = hit.world_marker(frame.cursor_palette)?;
                    Some((marker, hit.target().map(|hit| hit.id.0)))
                })
            })
            .map(|(distance, (marker, target))| Aim {
                distance,
                marker,
                target,
            }))
    }
    fn focus(
        &mut self,
        player: &Arc<Player>,
        user: Connection,
        generation: u64,
        aim: Aim,
        runtime: &Runtime,
    ) -> Result<(), Error> {
        if self.current(user).2 != generation || !self.viewers.contains_key(&user) {
            self.blur(player, user);
            return Ok(());
        }
        if let Some(target) = aim.target
            && self.current(user).0.has_hover(target)
        {
            self.hint(user, target, false, runtime)?;
            self.pair(player, user, &runtime.compositor.ids, true)?;
        } else if self
            .personal
            .get(&user)
            .is_some_and(viewer::Personal::has_hint)
        {
            self.blur(player, user);
            self.pair(player, user, &runtime.compositor.ids, true)?;
        }
        let display = self
            .personal
            .get_mut(&user)
            .map_or(&mut self.display, |p| &mut p.display);
        display.focus(
            player,
            &runtime.compositor.ids,
            &runtime.index,
            &self.options,
            self.plane,
            aim.marker,
        )
    }
    fn detach(&mut self, user: Connection) {
        if let Some(player) = self.viewers.remove(&user).and_then(|weak| weak.upgrade()) {
            self.display.untrack(&player);
        }
        self.personal.remove(&user);
        if !self.options.audience.allows(user.player) {
            self.options.sessions.remove(user);
        }
        if self.viewers.is_empty() {
            self.display = Display::default();
        }
    }
}

#[derive(Default)]
pub(crate) struct Panels(Mutex<Grid>, pub(crate) display::proxy::Routes);
impl Panels {
    fn get(&self, id: WorldId) -> Result<grid::Slot, Error> {
        lock(&self.0).get(id).ok_or(Error::Expired)
    }
    pub fn mount(
        &self,
        id: WorldId,
        options: Options,
        frame: Arc<WorldPanelFrame<usize>>,
    ) -> Result<(), Error> {
        let world = options.world.upgrade().ok_or(Error::Expired)?;
        let plane = Plane::new(&options, frame.profile())?;
        let region = Region::new(world.uuid, plane, options.distance);
        let panel = Panel {
            options,
            plane,
            frame,
            generation: 1,
            sequence: 1,
            personal: HashMap::new(),
            display: Display::default(),
            viewers: HashMap::new(),
        };
        lock(&self.0).insert(id, panel, region);
        Ok(())
    }
    pub fn update(
        &self,
        id: WorldId,
        frame: Arc<WorldPanelFrame<usize>>,
        rebind: bool,
        index: &crate::GlyphIndex,
    ) -> Result<(), Error> {
        let slot = self.get(id)?;
        let mut panel = lock(&slot);
        panel.publish(frame, rebind, index)
    }
    pub fn configure(&self, id: WorldId, f: impl FnOnce(&mut Options)) -> Result<(), Error> {
        let slot = self.get(id)?;
        let panel = &mut *lock(&slot);
        let mut next = panel.options.clone();
        f(&mut next);
        let changed = next.position != panel.options.position
            || next.width != panel.options.width
            || next.yaw != panel.options.yaw
            || next.roll != panel.options.roll
            || next.pitch != panel.options.pitch
            || next.facing != panel.options.facing;
        if changed {
            next.interpolation = 0;
        }
        self.apply_options(id, panel, next)?;
        Ok(())
    }
    fn apply_options(&self, id: WorldId, panel: &mut Panel, next: Options) -> Result<(), Error> {
        let world = next.world.upgrade().ok_or(Error::Expired)?;
        let plane = Plane::new(&next, panel.frame.profile())?;
        let old = &panel.options;
        // Login ownership is fixed for the lifetime of this grid entry.
        if next.login != old.login {
            return Err(Error::Expired);
        }
        let geometry = next.position != old.position
            || next.yaw != old.yaw
            || next.roll != old.roll
            || next.pitch != old.pitch
            || next.width != old.width;
        let display_changed = geometry
            || next.opacity != old.opacity
            || next.interpolation != old.interpolation
            || next.facing != old.facing
            || next.distance != old.distance;
        let interaction_changed =
            geometry || next.operators != old.operators || next.reach != old.reach;
        if geometry || next.distance != old.distance {
            lock(&self.0).relocate(id, Region::new(world.uuid, plane, next.distance))?;
        }
        if interaction_changed {
            panel.sequence += 1;
            panel.generation = panel.sequence;
            let generation = panel.generation;
            for p in panel.personal.values_mut() {
                p.generation = generation;
                p.display.reset_interactions();
            }
        }
        panel.plane = plane;
        panel.options = next;
        if let Some(user) = panel.options.login
            && !panel.options.audience.allows(user.player)
        {
            panel.options.sessions.remove(user);
        }
        // Revoke pairings before sending the new pose or view range.
        let lost: Vec<_> = panel
            .viewers
            .iter()
            .filter_map(|(&user, owner)| {
                let visible = owner
                    .upgrade()
                    .is_some_and(|player| panel.visible(&player, &player.world()));
                (!visible).then_some(user)
            })
            .collect();
        for user in lost {
            panel.detach(user);
        }
        if display_changed {
            for p in panel.personal.values_mut() {
                p.display.configure(&panel.options, plane);
            }
        }
        if interaction_changed {
            panel.display.reset_interactions();
        }
        if display_changed {
            panel.display.configure(&panel.options, plane);
        }
        Ok(())
    }
    pub(crate) fn options(&self, id: WorldId) -> Result<Options, Error> {
        let slot = self.get(id)?;
        Ok(lock(&slot).options.clone())
    }
    pub fn active(&self, id: WorldId) -> bool {
        self.get(id)
            .is_ok_and(|slot| !lock(&slot).viewers.is_empty())
    }
    pub fn generation(&self, id: WorldId, player: &Player) -> Option<u64> {
        let slot = self.get(id).ok()?;
        let (panel, allowed) = PanelHits::default().check(&slot, player);
        allowed.then_some(())?;
        let user = Connection::of(player).ok()?;
        panel.viewers.get(&user)?;
        (panel.visible(player, &player.world()) && panel.interaction_range(player).is_some())
            .then(|| panel.current(user).2)
    }
    pub fn remove(&self, id: WorldId) {
        let slot = lock(&self.0).remove(id);
        if let Some(slot) = slot {
            let mut panel = lock(&slot);
            panel.options.shown = false;
            panel.viewers.clear();
            panel.display = Display::default();
        }
    }
    pub fn forget(&self, user: Connection) {
        let slots = lock(&self.0).slots(user);
        for slot in slots {
            lock(&slot).options.sessions.remove(user);
        }
        self.suspend(user);
    }
    fn suspend(&self, user: Connection) {
        let mut removed = Vec::new();
        lock(&self.0).reconcile(user, &mut [], &mut removed);
        grid::detach(user, &mut removed);
    }
    pub fn shutdown(&self) {
        let grid = std::mem::take(&mut *lock(&self.0));
        drop(grid);
    }
}

impl Runtime {
    pub(crate) fn track_panels(&self, server: &Server) {
        let expired = {
            let mut g = lock(&self.panels.0);
            if g.is_empty() {
                return;
            }
            g.expired()
        };
        for id in expired {
            self.panels.remove(id);
            self.retire_route(Key::World(id));
        }
        let mut candidates = Vec::new();
        let mut visible = Vec::new();
        let mut removed = Vec::new();
        for player in server.get_all_players() {
            let Ok(user) = Connection::of(&player) else {
                continue;
            };
            if player.client.closed() || player.living_entity.is_dead_or_dying() {
                self.panels.suspend(user);
                continue;
            }
            let Some(ready) = self.packs.world_access(user) else {
                self.panels.suspend(user);
                continue;
            };
            let world = player.world();
            lock(&self.panels.0).candidates(
                user,
                world.uuid,
                player.eye_position(),
                &mut candidates,
            );
            visible.clear();
            let mut offer = false;
            let allow_focus = ready
                && !lock(&self.captures).contains_key(&user)
                && !candidates.is_empty()
                && player.has_client_loaded()
                && self.pages.with_frame(user, |_| Ok(())).is_err()
                && self.compositor.visible(user, crate::DuringScreen::Hide);
            let mut nearest: Option<(grid::Slot, u64, Aim)> = None;
            let mut hits = PanelHits::default();
            for (id, slot) in candidates.drain(..) {
                let (mut panel, allowed) = if allow_focus {
                    hits.check(&slot, &player)
                } else {
                    (lock(&slot), false)
                };
                if !panel.visible(&player, &world) {
                    continue;
                }
                if !ready {
                    offer = true;
                    break;
                }
                if let Err(error) = panel.advance_scroll(user, &self.index) {
                    crate::report(&self.context, "panel scroll", &error);
                }
                let was_active = !panel.viewers.is_empty();
                if !panel.viewers.contains_key(&user) {
                    match panel.restore(user, &self.index) {
                        Ok(true) => self.resume(Key::World(id)),
                        Err(error) => {
                            report(&self.context, "restore world panel", &error);
                            continue;
                        }
                        Ok(false) => {}
                    }
                }
                let aim = match panel.track(
                    &player,
                    user,
                    &self.compositor.ids,
                    allow_focus && allowed,
                ) {
                    Ok(aim) => aim,
                    Err(error) => {
                        panel.detach(user);
                        report(&self.context, "world panel", &error);
                        continue;
                    }
                };
                if !was_active {
                    self.resume(Key::World(id));
                }
                visible.push(id);
                if let Some(aim) = aim
                    && nearest
                        .as_ref()
                        .is_none_or(|(_, _, hit)| match (aim.target, hit.target) {
                            (Some(_), None) => true,
                            (None, Some(_)) => false,
                            _ => aim.distance < hit.distance,
                        })
                {
                    let generation = panel.current(user).2;
                    // Never hold two panel locks while resolving overlapping controls.
                    drop(panel);
                    if let Some((previous, _, _)) = nearest.replace((slot, generation, aim)) {
                        lock(&previous).blur(&player, user);
                    }
                } else {
                    panel.blur(&player, user);
                }
            }
            if let Some((slot, generation, aim)) = nearest
                && let Err(error) = lock(&slot).focus(&player, user, generation, aim, self)
            {
                report(&self.context, "world focus", &error);
            }
            if offer && let Err(error) = self.packs.offer(&player, user) {
                report(&self.context, "world resource pack", &error);
            }
            lock(&self.panels.0).reconcile(user, &mut visible, &mut removed);
            grid::detach(user, &mut removed);
        }
    }
    pub(crate) fn route_panel(
        &self,
        player: &Arc<Player>,
        entity_id: i32,
        button: forma_model::MouseButton,
        cancelled: &mut bool,
    ) -> Result<(), Error> {
        if entity_id >= 0 || !player.has_client_loaded() || player.living_entity.is_dead_or_dying()
        {
            return Ok(());
        }
        let user = Connection::of(player)?;
        if self.pages.with_frame(user, |_| Ok(())).is_ok()
            || !self.compositor.visible(user, crate::DuringScreen::Hide)
        {
            return Ok(());
        }
        if let Some((key, inbox)) = self.panels.1.route(user, entity_id) {
            *cancelled = true;
            if self.packs.ready(user) {
                inbox.push(crate::schedule::Event::Spatial {
                    key,
                    player: Arc::downgrade(player),
                    entity_id,
                    button,
                });
            }
            return Ok(());
        }
        if lock(&self.captures).contains_key(&user) {
            return Ok(());
        }
        let nearby = lock(&self.panels.0).nearby(user);
        for (id, slot) in nearby {
            let panel = lock(&slot);
            if !panel.viewers.contains_key(&user) || !panel.current(user).1.owns(player, entity_id)
            {
                continue;
            }
            *cancelled = true;
            if !self.packs.ready(user) || !panel.visible(player, &player.world()) {
                return Ok(());
            }
            drop(panel);
            self.press_panel(player, id, button)?;
            return Ok(());
        }
        Ok(())
    }

    // A model proxy may also cover a panel. Give its controls the same
    // priority as a direct click on a panel entity.
    pub(crate) fn press_panel(
        &self,
        player: &Arc<Player>,
        id: WorldId,
        button: forma_model::MouseButton,
    ) -> Result<bool, Error> {
        let user = Connection::of(player)?;
        let slot = self.panels.get(id)?;
        let (mut panel, allowed) = PanelHits::default().check(&slot, player);
        if !allowed || !panel.viewers.contains_key(&user) || !panel.visible(player, &player.world())
        {
            return Ok(true);
        }
        let Some((_, hit)) = panel.interaction_range(player).and_then(|reach| {
            panel.plane.hit(player, reach, |x, y| {
                panel.current(user).0.pick_for(x, y, button)
            })
        }) else {
            return Ok(panel
                .interaction_range(player)
                .and_then(|reach| {
                    panel.plane.hit(player, reach, |x, y| {
                        Some(!matches!(
                            panel.current(user).0.pointer_at(x, y),
                            forma_render::PointerTarget::Background
                        ))
                    })
                })
                .is_none_or(|(_, blocked)| blocked));
        };
        if let Some(cue) = &hit.target.sound {
            player.play_custom_sound(
                &cue.id,
                pumpkin_data::sound::SoundCategory::Master,
                &player.position(),
                cue.volume_f32(),
                cue.pitch_f32(),
            );
        }
        let input = forma_runtime::input::press(
            &hit,
            button,
            forma_model::Modifiers {
                shift: player.living_entity.entity.is_sneaking(),
            },
        );
        let action = *hit.action;
        let target = hit.target.id.0;
        let generation = panel.current(user).2;
        // The Java interaction packet has no release. The next aim sample restores hover.
        let feedback = if panel.current(user).0.has_hover(target) {
            panel
                .hint(user, target, true, self)
                .and_then(|()| panel.pair(player, user, &self.compositor.ids, true))
        } else {
            Ok(())
        };
        drop(panel);
        self.dispatch(Interaction {
            player: Arc::downgrade(player),
            key: Key::World(id),
            generation,
            event: crate::InteractionEvent::Action { input, action },
        })?;
        feedback.map(|()| true)
    }
}
