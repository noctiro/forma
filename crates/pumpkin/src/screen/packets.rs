use super::{ActiveScreen, controls::KeyInput};
use crate::{Connection, Error, Interaction, Runtime, runtime::PageState};
use forma_model::Input;
use pumpkin::{
    entity::player::Player, net::ClientPlatform, plugin::events::server::PacketReceivedEvent,
};
use pumpkin_data::{
    packet::{CURRENT_MC_VERSION, PacketId, serverbound::play},
    sound::SoundCategory,
};
use pumpkin_protocol::{
    ServerPacket, VarInt,
    java::{
        client::play::{CBlockUpdate, CSetSelectedSlot},
        server::play::{
            SPlayerAction, SPlayerInput, SPlayerRotation, SSetHeldItem, SSpectateEntity, SUseItem,
            SUseItemOn, Status,
        },
    },
};
use pumpkin_util::math::position::BlockPos;
use std::sync::Arc;

impl Runtime {
    pub(crate) fn cancel_world_pickup(&self, event: &mut PacketReceivedEvent, packet: PacketId) {
        if !matches!(
            packet,
            play::INTERACT | play::USE_ITEM | play::USE_ITEM_ON | play::PLAYER_ACTION
        ) {
            return;
        }
        let player = &event.player;
        let Ok(user) = Connection::of(player) else {
            return;
        };
        let Some(capture) = crate::lock(&self.captures).get(&user).cloned() else {
            return;
        };
        let Some(inbox) = capture.inbox.upgrade() else {
            return;
        };
        if self.pages.with_frame(user, |_| Ok(())).is_ok()
            || !self.packs.ready(user)
            || !self.compositor.visible(user, crate::DuringScreen::Hide)
            || !player.has_client_loaded()
            || player.living_entity.is_dead_or_dying()
        {
            return;
        }
        let mut bytes = &event.payload[..];
        let version = &CURRENT_MC_VERSION;
        let ack = match packet {
            play::USE_ITEM => {
                let Ok(action) = SUseItem::read(&mut bytes, version) else {
                    return;
                };
                Some((action.sequence.0, None))
            }
            play::USE_ITEM_ON => {
                let Ok(action) = SUseItemOn::read(&mut bytes, version) else {
                    return;
                };
                Some((action.sequence.0, Some(action.position)))
            }
            play::PLAYER_ACTION => {
                let Ok(action) = SPlayerAction::read(&mut bytes, version) else {
                    return;
                };
                if !matches!(Status::try_from(action.status.0), Ok(Status::SwapItem)) {
                    return;
                }
                Some((action.sequence.0, None))
            }
            play::INTERACT => {
                if pumpkin_protocol::java::server::play::SInteract::read(&mut bytes, version)
                    .is_err()
                {
                    return;
                }
                None
            }
            _ => return,
        };
        if !bytes.is_empty() {
            return;
        }
        event.cancelled = true;
        if let Some((seq, block)) = ack {
            acknowledge(player, seq, block);
            sync_hand(player);
        }
        inbox.push(crate::schedule::Event::CancelPickup(user, capture));
    }
}

enum Effect<Action> {
    None,
    Exit,
    Click(Action, Input),
}

fn sync_hand(player: &Player) {
    let inventory = player.inventory();
    let slot = usize::from(inventory.get_selected_slot());
    player.sync_hand_slot(slot, inventory.get_slot(slot));
}

fn acknowledge(player: &Player, sequence: i32, position: Option<BlockPos>) {
    let ClientPlatform::Java(client) = player.client.as_ref() else {
        return;
    };
    if sequence >= 0 {
        client.update_sequence(sequence);
    }
    if let Some(position) = position
        && let Some(state) = player.world().get_block_state_id_if_loaded(&position)
    {
        client.try_send_packet(&CBlockUpdate::new(position, VarInt(state.as_u16().into())));
    }
}

pub(crate) fn wheel_delta(previous: i16, selected: i16) -> Option<i32> {
    if !(0..9).contains(&selected) || previous == selected {
        return None;
    }
    let steps = i32::from((selected - previous + 4).rem_euclid(9) - 4);
    Some(steps * 24)
}

impl<Action: Clone> ActiveScreen<Action> {
    fn wheel(
        &mut self,
        rt: &Runtime,
        page: crate::PageId,
        point: [i32; 2],
        delta: [i32; 2],
    ) -> Result<Effect<Action>, Error> {
        let Some(route) = self.frame.scroll_route(point, delta) else {
            return Ok(Effect::None);
        };
        let key = crate::Key::Page(page);
        let queued = rt.route(key)?.upgrade().ok_or(Error::Expired)?.queue_wheel(
            &self.player,
            key,
            self.revision.interaction,
            route,
            point,
            delta,
        );
        if queued || !route.can_scroll {
            return Ok(Effect::None);
        }
        let update = self.frame.scrolled_at(
            &rt.index,
            point,
            delta,
            (!self.frame.motion.reduced).then(crate::visual_time),
        )?;
        if let Some(next) = update.frame {
            self.commit(Arc::new(next), super::Update::Patch)?;
        }
        Ok(Effect::None)
    }

    fn receive(
        &mut self,
        event: &mut PacketReceivedEvent,
        packet: PacketId,
        rt: &Runtime,
        page: crate::PageId,
    ) -> Result<Effect<Action>, Error> {
        let index = &rt.index;
        let player = &event.player;
        let mut bytes = &event.payload[..];
        let version = &CURRENT_MC_VERSION;
        match packet {
            play::MOVE_PLAYER_ROT => {
                event.cancelled = true;
                if let Ok(rotation) = SPlayerRotation::read(&mut bytes, version)
                    && self.camera.accepts_rotation(rotation.yaw, rotation.pitch)
                {
                    self.controls
                        .look(&self.frame, rotation.yaw, rotation.pitch);
                }
            }
            play::CLIENT_TICK_END => {
                // Timestamp arrival before any scrolling or feedback work.
                let now = crate::visual_time();
                if self.exit_requested
                    || player.get_camera_entity_id() != player.entity_id()
                    || player.living_entity.entity.has_vehicle()
                {
                    return Ok(Effect::Exit);
                }
                self.camera.sync_mode(player)?;
                if self.fade.is_some() {
                    self.present_page(player, &Arc::clone(&self.frame), false, false)?;
                }
                if self.frame.scrolling() {
                    let mut next = (*self.frame).clone();
                    next.advance_scroll(index, &self.frame, now, self.frame.motion.reduced)?;
                    self.replace_frame(Arc::new(next), super::Update::Patch)?;
                }
                let drag = self
                    .controls
                    .drag_event(&self.frame)
                    .map(|(a, e)| (a.clone(), e));
                let pointer = self.controls.pointer_activation();
                let click = self.controls.finish_tick();
                let target = self.controls.focus;
                let (hover, focus) = if self.controls.pointer().is_some() {
                    (target, None)
                } else {
                    (None, target)
                };
                if let Some(frame) = self.frame.with_interaction(
                    index,
                    now,
                    hover,
                    focus,
                    click.map(|(id, _)| id),
                )? {
                    self.replace_frame(Arc::new(frame), super::Update::Patch)?;
                }
                let ping_ms = player.ping.load(std::sync::atomic::Ordering::Relaxed);
                self.controls.sample(
                    &self.frame,
                    now,
                    std::time::Duration::from_millis(u64::from(ping_ms)),
                );
                self.refresh_cursor_feedback(player);
                if let Some((action, input)) = drag {
                    return Ok(Effect::Click(action, input));
                }
                if let Some((index, button)) = click {
                    let activation = match pointer {
                        Some((left, top)) => self
                            .frame
                            .pick_for(f64::from(left) + 0.5, f64::from(top) + 0.5, button)
                            .filter(|hit| hit.target.id.0 == index)
                            .map(|hit| {
                                (
                                    hit.target,
                                    hit.action,
                                    forma_runtime::input::press(
                                        &hit,
                                        button,
                                        self.controls.modifiers(),
                                    ),
                                )
                            }),
                        None => self
                            .frame
                            .target(index)
                            .zip(self.frame.action_for(index, button))
                            .map(|(hit, action)| (hit, action, Input::Confirm)),
                    };
                    if let Some((hit, action, source)) = activation {
                        if let Some(cue) = &hit.sound {
                            player.play_custom_sound(
                                &cue.id,
                                SoundCategory::Master,
                                &player.position(),
                                cue.volume_f32(),
                                cue.pitch_f32(),
                            );
                        }
                        return Ok(Effect::Click(action.clone(), source));
                    }
                }
            }
            play::PLAYER_INPUT => {
                event.cancelled = true;
                if let Ok(input) = SPlayerInput::read(&mut bytes, version) {
                    return Ok(match self.controls.keys(&self.frame, input.input) {
                        // Java sends input before the passenger rotation for this tick.
                        KeyInput::Exit => {
                            self.exit_requested = true;
                            Effect::None
                        }
                        KeyInput::None => Effect::None,
                        KeyInput::Shortcut(key, action) => {
                            Effect::Click(action.clone(), Input::Shortcut(key))
                        }
                        KeyInput::Scroll { key, point, delta } => {
                            self.controls.cancel_prediction();
                            if let Some((action, event)) = forma_runtime::input::key_scroll(
                                &self.frame,
                                self.controls.focus,
                                key,
                                point,
                                delta,
                            ) {
                                return Ok(Effect::Click(action.clone(), event));
                            }
                            self.wheel(rt, page, point, delta)?
                        }
                    });
                }
            }
            _ => {
                event.cancelled = true;
                match packet {
                    play::PUNCH if bytes.is_empty() => self.controls.punch(),
                    play::SPECTATOR_ACTION => {
                        // Both an entity target and an empty target represent a left click.
                        if SSpectateEntity::read(&mut bytes, version).is_ok() && bytes.is_empty() {
                            self.controls.punch();
                        }
                    }
                    play::PLAYER_ACTION => {
                        if let Ok(action) = SPlayerAction::read(&mut bytes, version) {
                            let block = match Status::try_from(action.status.0) {
                                Ok(
                                    Status::StartedDigging
                                    | Status::FinishedDigging
                                    | Status::CancelledDigging
                                    | Status::ChangeDestroyDirection,
                                ) => Some(action.position),
                                Ok(Status::DropItem | Status::DropItemStack | Status::SwapItem) => {
                                    sync_hand(player);
                                    None
                                }
                                _ => None,
                            };
                            acknowledge(player, action.sequence.0, block);
                        }
                    }
                    play::USE_ITEM => {
                        if let Ok(action) = SUseItem::read(&mut bytes, version) {
                            acknowledge(player, action.sequence.0, None);
                            self.controls.secondary();
                        }
                    }
                    play::USE_ITEM_ON => {
                        if let Ok(action) = SUseItemOn::read(&mut bytes, version) {
                            acknowledge(player, action.sequence.0, Some(action.position));
                            self.controls.secondary();
                        }
                    }
                    play::SET_CARRIED_ITEM => {
                        if let ClientPlatform::Java(client) = player.client.as_ref() {
                            let slot = player.inventory().get_selected_slot();
                            client.try_send_packet(&CSetSelectedSlot::new(slot as i8));
                            if let Ok(selected) = SSetHeldItem::read(&mut bytes, version)
                                && bytes.is_empty()
                                && let Some(delta) = wheel_delta(i16::from(slot), selected.slot)
                                && let Some((left, top)) = self.controls.pointer()
                            {
                                let point = [i32::from(left), i32::from(top)];
                                let motion = if self.controls.modifiers().shift {
                                    [delta, 0]
                                } else {
                                    [0, delta]
                                };
                                self.controls.use_shift();
                                return self.wheel(rt, page, point, motion);
                            }
                        }
                    }
                    play::CONTAINER_CLICK | play::SET_CREATIVE_MODE_SLOT => sync_hand(player),
                    play::MOVE_PLAYER_POS
                    | play::MOVE_PLAYER_POS_ROT
                    | play::MOVE_PLAYER_STATUS_ONLY
                    | play::MOVE_VEHICLE
                    | play::TELEPORT_TO_ENTITY
                    | play::ATTACK
                    | play::INTERACT
                    | play::PICK_ITEM_FROM_BLOCK
                    | play::PICK_ITEM_FROM_ENTITY
                    | play::PLAYER_ABILITIES
                    | play::PLAYER_COMMAND => {}
                    _ => event.cancelled = false,
                }
            }
        }
        Ok(Effect::None)
    }
}

impl Runtime {
    // Drain only overdue predictions. Never hold the deadline lock across screen access.
    pub(crate) fn expire_cursors(&self) {
        let now = crate::visual_time();
        let due: Vec<_> = crate::lock(&self.cursor_expiry)
            .extract_if(|_, deadline| *deadline <= now)
            .map(|(user, _)| user)
            .collect();
        for user in due {
            let _ = self.pages.with_frame(user, |frame| {
                if let PageState::Screen(screen) = &mut frame.state
                    && screen
                        .controls
                        .prediction_deadline()
                        .is_some_and(|d| d <= now)
                    && let Some(player) = screen.player.upgrade()
                {
                    screen.controls.cancel_prediction();
                    screen.refresh_cursor_feedback(&player);
                }
                Ok(())
            });
        }
    }

    pub(crate) fn route_hud(
        &self,
        event: &mut PacketReceivedEvent,
        packet: PacketId,
    ) -> Result<(), Error> {
        let user = Connection::of(&event.player)?;
        let (id, revision, effect) = self.pages.with_frame(user, |frame| {
            let PageState::Screen(screen) = &mut frame.state else {
                return Err(Error::Expired);
            };
            let effect = screen.receive(event, packet, self, frame.id)?;
            if packet == play::CLIENT_TICK_END
                && let Some(deadline) = screen.controls.prediction_deadline()
            {
                crate::lock(&self.cursor_expiry).insert(user, deadline);
            }
            Ok((frame.id, screen.revision, effect))
        })?;
        let dispatch = |input_event| {
            self.dispatch(Interaction {
                player: Arc::downgrade(&event.player),
                key: crate::Key::Page(id),
                generation: revision.interaction,
                event: input_event,
            })
        };
        match effect {
            Effect::Exit => self.close(&event.player, id),
            Effect::Click(action, input) => {
                dispatch(crate::InteractionEvent::Action { action, input })
            }
            Effect::None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::wheel_delta;
    #[test]
    fn hotbar_steps_wrap_and_invalid_selections_are_ignored() {
        for (start, end, delta) in [
            (8, 0, Some(24)),
            (0, 8, Some(-24)),
            (1, 4, Some(72)),
            (4, 4, None),
            (0, 9, None),
            (7, -1, None),
        ] {
            assert_eq!(wheel_delta(start, end), delta);
        }
    }
}
