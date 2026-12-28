use crate::{Error, send_packet};
use pumpkin::{entity::player::Player, net::ClientPlatform};
use pumpkin_data::{entity::EntityType, packet::CURRENT_MC_VERSION, tracked_data::interaction};
use pumpkin_protocol::{
    VarInt,
    java::client::play::{
        CActionBar, CEntityPositionSync, CGameEvent, CPlayerRotation, CRemoveEntities, CSetCamera,
        CSetEntityMetadata, CSetPassengers, CSpawnEntity, GameEvent, Metadata,
    },
};
use pumpkin_util::{GameMode, math::vector3::Vector3, text::TextComponent};
use uuid::Uuid;

pub(super) struct Camera {
    view: VarInt,
    seat: VarInt,
    seat_state: SeatState,
    masked_mode: Option<GameMode>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SeatState {
    Detached,
    AwaitingCenter,
    Controlling,
}

impl SeatState {
    fn accepts_rotation(&mut self, yaw: f32, pitch: f32) -> bool {
        // Java echoes the rotation immediately. Ignore older, in-flight mouse movement.
        if *self == Self::AwaitingCenter && yaw == 0.0 && pitch == 0.0 {
            *self = Self::Controlling;
        }
        *self == Self::Controlling
    }

    fn release(&mut self) -> bool {
        std::mem::replace(self, Self::Detached) != Self::Detached
    }
}

impl Camera {
    pub fn new(player: &Player, ids: &crate::transport::EntityIds) -> Result<Self, Error> {
        if player.living_entity.entity.has_vehicle() {
            return Err(Error::Unavailable("dismount before opening the HUD"));
        }
        if player.get_camera_entity_id() != player.entity_id() {
            return Err(Error::Unavailable(
                "return to your own view before opening the HUD",
            ));
        }
        if player.is_sleeping() || player.living_entity.is_dead_or_dying() {
            return Err(Error::Unavailable(
                "the HUD requires an awake, living player",
            ));
        }
        Ok(Self {
            view: ids.next()?,
            seat: ids.next()?,
            seat_state: SeatState::Detached,
            masked_mode: None,
        })
    }

    // The Java client renders hands even with a detached camera. Only change the
    // local game controller so left clicks use SPECTATOR_ACTION without swinging.
    pub fn sync_mode(&mut self, player: &Player) -> Result<(), Error> {
        let mode = player.gamemode.load();
        if mode == GameMode::Spectator {
            self.masked_mode = None;
        } else if self.masked_mode != Some(mode) {
            set_client_mode(player, GameMode::Spectator)?;
            self.masked_mode = Some(mode);
        }
        Ok(())
    }

    fn restore_mode(&self, player: &Player) -> Result<(), Error> {
        if self.masked_mode.is_some() {
            set_client_mode(player, player.gamemode.load())?;
            // Changing local mode also changes flight and other client abilities.
            player.send_abilities_update();
        }
        Ok(())
    }

    pub fn attach(&mut self, player: &Player) -> Result<(), Error> {
        let entity = &player.living_entity.entity;
        let position = entity.pos.load();
        let yaw = entity.yaw.load();
        let pitch = entity.pitch.load();

        // Camera interpolates eye height across entity changes. Match the player's
        // current eye height so switching views does not move the horizon.
        let height = entity.entity_dimension.load().eye_height / 0.85;
        let mut metadata = Vec::with_capacity(13);
        Metadata::new(interaction::WIDTH, 0.0_f32).write(&mut metadata, &CURRENT_MC_VERSION)?;
        Metadata::new(interaction::HEIGHT, height).write(&mut metadata, &CURRENT_MC_VERSION)?;
        metadata.push(0xff);
        let spawn = |id, kind: &EntityType, pos| {
            send_packet(
                player,
                &CSpawnEntity::new(
                    id,
                    Uuid::new_v4(),
                    VarInt(i32::from(kind.id)),
                    pos,
                    pitch,
                    yaw,
                    yaw,
                    VarInt(0),
                    Vector3::default(),
                ),
            )
        };
        spawn(self.view, &EntityType::INTERACTION, position)?;
        send_packet(player, &CSetEntityMetadata::new(self.view, metadata.into()))?;
        // The spawn packet stores angles in bytes. Restore full precision before switching.
        send_packet(
            player,
            &CEntityPositionSync::new(
                self.view,
                position,
                Vector3::default(),
                yaw,
                pitch,
                yaw,
                false,
            ),
        )?;

        // A detached camera normally stops Java's movement updates. A passenger
        // still sends rotation every tick, and an empty display cannot be steered.
        let mut seat = position;
        seat.y += EntityType::PLAYER.attachments.vehicle[1] * f64::from(entity.scale.load());
        spawn(self.seat, &EntityType::ITEM_DISPLAY, seat)?;
        send_packet(player, &CSetCamera::new(self.view))?;
        self.sync_mode(player)?;
        send_packet(
            player,
            &CSetPassengers::new(self.seat, &[VarInt(player.entity_id())]),
        )?;
        self.seat_state = SeatState::AwaitingCenter;
        send_packet(player, &CActionBar::new(&TextComponent::empty()))?;
        // Give the pointer its full vertical range even when looking straight up or down.
        send_packet(player, &CPlayerRotation::new(0.0, 0.0))?;
        if let ClientPlatform::Java(client) = player.client.as_ref() {
            client.reset_flying_ticks();
        }
        Ok(())
    }

    pub fn accepts_rotation(&mut self, yaw: f32, pitch: f32) -> bool {
        self.seat_state.accepts_rotation(yaw, pitch)
    }

    pub fn interrupt(&mut self) {
        // Death, teleport and world changes own the next player position.
        self.seat_state.release();
    }

    pub fn detach(&mut self, player: &Player) -> Result<(), Error> {
        let entity = &player.living_entity.entity;
        let rotation = CPlayerRotation::new(entity.yaw.load(), entity.pitch.load());
        // Attempt every cleanup packet even if an earlier one fails to encode.
        let eject = send_packet(player, &CSetPassengers::new(self.seat, &[]));
        // Java ignores player position corrections while riding, even though it
        // acknowledges them. Eject first, then use Pumpkin's movement correction
        // to restore the authoritative feet position without firing a teleport event.
        if eject.is_ok()
            && self.seat_state.release()
            && player.get_camera_entity_id() == player.entity_id()
            && !entity.has_vehicle()
            && !player.living_entity.is_dead_or_dying()
            && crate::lock(&player.awaiting_teleport).is_none()
        {
            player.reject_client_move();
        }
        // The rotation echo supersedes any pointer samples still in flight.
        let rotate = send_packet(player, &rotation);
        let restore = send_packet(
            player,
            &CSetCamera::new(VarInt(player.get_camera_entity_id())),
        );
        let remove = send_packet(player, &CRemoveEntities::new(&[self.seat, self.view]));
        let mode = self.restore_mode(player);
        eject.and(rotate).and(restore).and(remove).and(mode)
    }
}

fn set_client_mode(player: &Player, mode: GameMode) -> Result<(), Error> {
    send_packet(
        player,
        &CGameEvent::new(GameEvent::ChangeGameMode, f32::from(mode as u8)),
    )
}

#[cfg(test)]
mod tests {
    use super::{Camera, SeatState, VarInt};

    #[test]
    fn release_corrects_once_even_if_closed_before_center_echo() {
        let mut seat = SeatState::AwaitingCenter;
        assert!(!seat.accepts_rotation(35.0, -10.0));
        assert!(seat.release());
        assert!(!seat.accepts_rotation(0.0, 0.0));
        assert!(!seat.release());
    }

    #[test]
    fn interrupted_camera_cannot_correct_on_later_cleanup() {
        let mut camera = Camera {
            view: VarInt(-3),
            seat: VarInt(-2),
            seat_state: SeatState::AwaitingCenter,
            masked_mode: None,
        };
        assert!(camera.accepts_rotation(0.0, 0.0));
        assert!(camera.accepts_rotation(8.0, 10.0));

        camera.interrupt();

        assert!(!camera.seat_state.release());
        assert!(!camera.accepts_rotation(0.0, 0.0));
    }
}
