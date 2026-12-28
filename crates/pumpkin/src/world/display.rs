//! Unregistered Pumpkin entities. Pairing them explicitly keeps private content
//! out of the world's automatic chunk broadcasts and persistence.
pub(crate) mod models;
pub(crate) mod proxy;
use super::{
    Facing, Options, Plane, Point,
    packet::{TextPacket, text_metadata},
};
use crate::{
    Error,
    transport::{self, EntityIds},
};
use forma_model::Profile;
use forma_render::{GlyphIndex, GlyphStream, RunContent, WorldPanelFrame};
use pumpkin::{
    entity::{
        Entity, EntityBase, decoration::display::TextDisplayEntity, interaction::InteractionEntity,
        player::Player,
    },
    world::{World, entity_tracker::TrackedEntity},
};
use pumpkin_data::{entity::EntityType, packet::CURRENT_MC_VERSION};
use pumpkin_protocol::java::client::play::CSetEntityMetadata;
use pumpkin_util::math::vector3::Vector3;
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};
use uuid::Uuid;

struct Tracked(TrackedEntity, HashMap<Uuid, Weak<Player>>);

impl Tracked {
    fn new(entity: Arc<dyn EntityBase>) -> Self {
        entity.get_entity().synched_data.clear_dirty();
        Self(TrackedEntity::new(entity, 0, 1, false), HashMap::new())
    }
    fn seen(&self, player: &Player) -> bool {
        self.1
            .get(&player.gameprofile.id)
            .is_some_and(|login| std::ptr::eq(login.as_ptr(), player))
    }
    fn unpair(&mut self, player: &Player) {
        if self.seen(player) {
            self.1.remove(&player.gameprofile.id);
            self.0.remove_player(player);
        }
    }
    fn pair(&mut self, player: &Arc<Player>, visible: bool) {
        if !visible {
            self.unpair(player);
        } else if !self.seen(player) {
            // Pumpkin indexes by UUID but removal checks the login pointer.
            // Retire the old pairing before sending a fresh spawn and metadata.
            let id = player.gameprofile.id;
            if let Some(old) = self.1.remove(&id).and_then(|login| login.upgrade()) {
                self.0.remove_player(&old);
            }
            self.0.add_pairing(player);
            if self.0.is_seen_by(&id) {
                self.1.insert(id, Arc::downgrade(player));
            }
        }
    }
    fn flush(&self, moved: bool) {
        let entity = self.0.entity.get_entity();
        let world = entity.world.load();
        // Entity::send_dirty_entity_data falls back to every chunk watcher for
        // unregistered entities. Send Pumpkin's dirty values to our own tracker.
        if let Some(data) = entity
            .synched_data
            .pack_dirty_for_version(&CURRENT_MC_VERSION)
        {
            self.0.send_to_tracking_players(
                &CSetEntityMetadata::new(self.0.entity_id.into(), data),
                &world,
            );
        }
        entity.synched_data.clear_dirty();
        if moved {
            self.0.send_changes(&world);
        }
    }
}
impl Drop for Tracked {
    fn drop(&mut self) {
        self.0
            .broadcast_removed(&self.0.entity.get_entity().world.load());
    }
}

fn entity(
    ids: &EntityIds,
    world: &Arc<World>,
    position: Point,
    kind: &'static EntityType,
) -> Result<Entity, Error> {
    Ok(Entity::from_uuid_with_id(
        ids.next()?.0,
        Uuid::new_v4(),
        Arc::clone(world),
        position,
        kind,
    ))
}

// Java client LightCoordsUtil.pack(block, sky).
const FULL_BRIGHT: i32 = (15 << 4) | (15 << 20);

#[derive(Clone, Copy)]
struct Placement {
    rows: usize,
    width: i32,
    image: Option<forma_render::WorldImage>,
    line_width: u16,
    opacity: u8,
}
impl Placement {
    fn apply(self, text: &TextDisplayEntity, plane: Plane, depth: usize) {
        let scale = (plane.unit / 0.025) as f32;
        let display = &text.display;
        let (sx, sy, angle, alpha, translation) = match self.image {
            Some(forma_render::WorldImage {
                bounds: b,
                angle: a,
                alpha: opacity,
            }) => (
                b.width as f32 / 8.,
                b.height as f32 / 8.,
                a,
                opacity,
                plane.image_translation(b, self.width, a, depth),
            ),
            None => (1., 1., 0, 255, plane.translation(self.rows, depth)),
        };
        text.set_line_width(if self.image.is_some() {
            self.width + 1
        } else {
            self.line_width.into()
        });
        text.set_text_opacity(((u16::from(self.opacity) * u16::from(alpha) + 127) / 255) as i8);
        display.set_scale(Vector3::new(scale * sx, scale * sy, scale));
        let (s, c) = (-f32::from(angle) * std::f32::consts::PI / 64.).sin_cos();
        let [x, y, z, w] = plane.rotation;
        display.set_left_rotation([x * c + y * s, y * c - x * s, z * c + w * s, w * c - z * s]);
        display.set_translation(translation);
    }
}
struct TextPlane {
    text: Arc<TextDisplayEntity>,
    tracker: Tracked,
    placement: Placement,
    payload: TextPacket,
}

impl TextPlane {
    fn new(
        entity: Entity,
        options: &Options,
        plane: Plane,
        depth: usize,
        profile: Profile,
        stream: &GlyphStream,
        image: Option<forma_render::WorldImage>,
    ) -> Result<Self, Error> {
        let payload = text_metadata(entity.entity_id.into(), stream)?;
        let text = TextDisplayEntity::new(entity);
        text.set_background_color(0);
        text.display.set_brightness(FULL_BRIGHT);
        let placement = Placement {
            rows: rows(stream),
            width: stream.advance,
            image,
            line_width: profile.line_width,
            opacity: options.opacity,
        };
        pose(&text, options, plane, placement, depth);
        let tracker = Tracked::new(Arc::clone(&text) as Arc<dyn EntityBase>);
        Ok(Self {
            text,
            tracker,
            placement,
            payload,
        })
    }

    fn pair(&mut self, player: &Arc<Player>) -> Result<(), Error> {
        if !self.tracker.seen(player) {
            self.tracker.pair(player, true);
            if let Err(error) = transport::send_with(player, || Ok(self.payload.bytes())) {
                self.tracker.pair(player, false);
                return Err(error);
            }
        }
        Ok(())
    }
}

struct Focus {
    marker: forma_render::WorldMarker,
    display: TextPlane,
}

#[derive(Default)]
pub(super) struct Display {
    layers: Vec<Option<TextPlane>>,
    interactions: Vec<Tracked>,
    focus: Vec<Focus>,
}
impl Display {
    pub fn update(
        &mut self,
        previous: &WorldPanelFrame<usize>,
        next: &WorldPanelFrame<usize>,
        plane: Plane,
    ) -> Result<(), Error> {
        // A transparent panel can still have a focus marker at depth zero.
        if self.layers.is_empty() && self.focus.is_empty() {
            return Ok(());
        }
        let reordered = previous.plane_ids().ne(next.plane_ids());
        let mut changed = smallvec::SmallVec::<[_; 2]>::new();
        // Encode everything before mutating trackers. A rejected update must leave
        // the previous text and depth assignments intact.
        for (old, layer) in self.layers.iter().enumerate() {
            let Some(layer) = layer else { continue };
            let depth = if reordered {
                let Some(d) = next
                    .plane_ids()
                    .position(|k| k == previous.planes()[old].id)
                else {
                    continue;
                };
                d
            } else {
                old
            };
            let stream = &next.planes()[depth];
            if old != depth || stream != &previous.planes()[old] {
                changed.push((
                    depth,
                    Placement {
                        rows: rows(&stream.stream),
                        width: stream.stream.advance,
                        image: stream.image,
                        line_width: next.profile().line_width,
                        ..layer.placement
                    },
                    (stream.stream.runs != previous.planes()[old].stream.runs)
                        .then(|| text_metadata(layer.tracker.0.entity_id.into(), &stream.stream))
                        .transpose()?,
                ));
            }
        }
        if reordered {
            self.focus.clear();
            self.layers = next
                .plane_ids()
                .map(|key| {
                    previous
                        .plane_ids()
                        .position(|k| k == key)
                        .and_then(|old| self.layers[old].take())
                })
                .collect();
        }
        for (depth, placement, payload) in changed {
            let Some(layer) = self.layers[depth].as_mut() else {
                continue;
            };
            layer.placement = placement;
            placement.apply(&layer.text, plane, depth);
            layer.tracker.flush(false);
            let Some(payload) = payload else { continue };
            layer
                .tracker
                .0
                .send_to_tracking_players(&payload, &layer.text.display.entity.world.load());
            layer.payload = payload;
        }
        Ok(())
    }
    pub fn configure(&mut self, options: &Options, plane: Plane) {
        self.focus.clear();
        for (depth, layer) in self.layers.iter_mut().enumerate() {
            let Some(layer) = layer else { continue };
            let entity = &layer.text.display.entity;
            let moved = entity.pos.load() != plane.origin;
            if moved {
                entity.set_pos(plane.origin);
            }
            layer.placement.opacity = options.opacity;
            pose(&layer.text, options, plane, layer.placement, depth);
            let display = &layer.text.display;
            display.set_teleport_duration(options.interpolation);
            display.set_interpolation_duration(options.interpolation);
            display.set_interpolation_start_delta_ticks(0);
            layer.tracker.flush(moved);
        }
    }
    pub fn reset_interactions(&mut self) {
        self.focus.clear();
        self.interactions.clear();
    }
    pub fn track(
        &mut self,
        player: &Arc<Player>,
        interactive: bool,
        ids: &EntityIds,
        options: &Options,
        plane: Plane,
        frame: &WorldPanelFrame<usize>,
    ) -> Result<(), Error> {
        self.layers.resize_with(frame.planes().len(), || None);
        let mut new_layers = smallvec::SmallVec::<[_; 2]>::new();
        for (depth, stream) in frame.planes().iter().enumerate() {
            if self.layers[depth].is_some() {
                continue;
            }
            let entity = entity(
                ids,
                &player.world(),
                plane.origin,
                &EntityType::TEXT_DISPLAY,
            )?;
            new_layers.push((
                depth,
                TextPlane::new(
                    entity,
                    options,
                    plane,
                    depth,
                    frame.profile(),
                    &stream.stream,
                    stream.image,
                )?,
            ));
        }
        if interactive && self.interactions.is_empty() {
            let world = player.world();
            self.interactions = plane
                .proxies(frame)
                .into_iter()
                .map(|area| {
                    let hit = InteractionEntity::new(entity(
                        ids,
                        &world,
                        area.bottom,
                        &EntityType::INTERACTION,
                    )?);
                    hit.set_width(area.width);
                    hit.set_height(area.height);
                    Ok(Tracked::new(hit))
                })
                .collect::<Result<_, Error>>()?;
        }
        for (depth, layer) in new_layers {
            self.layers[depth] = Some(layer);
        }
        for layer in self.layers.iter_mut().flatten() {
            layer.pair(player)?;
        }
        for hit in &mut self.interactions {
            hit.pair(player, interactive);
        }
        Ok(())
    }
    // Only players targeting the same control share its focus marks.
    pub fn focus(
        &mut self,
        player: &Arc<Player>,
        ids: &EntityIds,
        index: &GlyphIndex,
        options: &Options,
        plane: Plane,
        marker: forma_render::WorldMarker,
    ) -> Result<(), Error> {
        let mut found = false;
        self.focus.retain_mut(|mark| {
            let selected = mark.marker == marker;
            found |= selected;
            if !selected {
                mark.display.tracker.pair(player, false);
            }
            mark.display.tracker.0.has_viewers()
        });
        if found && let Some(mark) = self.focus.iter_mut().find(|mark| mark.marker == marker) {
            return mark.display.pair(player);
        }
        {
            let (profile, stream) = forma_render::world_focus(index, marker)?;
            let plane = plane.subplane(marker.bounds, profile);
            let entity = entity(
                ids,
                &player.world(),
                plane.origin,
                &EntityType::TEXT_DISPLAY,
            )?;
            let mut display = TextPlane::new(
                entity,
                options,
                plane,
                self.layers.len(),
                profile,
                &stream,
                None,
            )?;
            display.pair(player)?;
            self.focus.push(Focus { marker, display });
        }
        Ok(())
    }
    pub fn blur(&mut self, player: &Player) {
        self.focus.retain_mut(|mark| {
            if !mark.display.tracker.seen(player) {
                return true;
            }
            mark.display.tracker.unpair(player);
            mark.display.tracker.0.has_viewers()
        });
    }
    pub fn untrack(&mut self, player: &Player) {
        self.blur(player);
        for hit in &mut self.interactions {
            hit.unpair(player);
        }
        for layer in self.layers.iter_mut().flatten() {
            layer.tracker.unpair(player);
        }
    }
    pub fn owns(&self, player: &Player, id: i32) -> bool {
        self.interactions
            .iter()
            .any(|hit| hit.0.entity_id == id && hit.seen(player))
    }
}
fn pose(
    text: &TextDisplayEntity,
    options: &Options,
    plane: Plane,
    placement: Placement,
    depth: usize,
) {
    let display = &text.display;
    placement.apply(text, plane, depth);
    display.set_billboard(match options.facing {
        Facing::Fixed => 0,
        Facing::Vertical => 1,
        Facing::Camera => 3,
    });
    display.set_view_range(((options.distance + plane.radius()) / 64.) as f32);
}

fn rows(stream: &GlyphStream) -> usize {
    let mut rows = 1;
    for run in &stream.runs {
        if let RunContent::Text(content) = &run.content {
            rows += content.matches('\n').count();
        }
    }
    rows
}
