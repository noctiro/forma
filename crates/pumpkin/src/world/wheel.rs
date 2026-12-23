//! Java conveys wheel movement as hotbar selection. Leave unconsumed input to the game.
use super::*;
use pumpkin::{net::ClientPlatform, plugin::events::server::PacketReceivedEvent};
use pumpkin_data::packet::CURRENT_MC_VERSION;
use pumpkin_protocol::{
    ServerPacket,
    java::{client::play::CSetSelectedSlot, server::play::SSetHeldItem},
};

impl Runtime {
    pub(crate) fn route_panel_wheel(&self, event: &mut PacketReceivedEvent) -> Result<(), Error> {
        let player = &event.player;
        let ClientPlatform::Java(client) = player.client.as_ref() else {
            return Ok(());
        };
        let user = Connection::of(player)?;
        if lock(&self.captures).contains_key(&user)
            || !player.has_client_loaded()
            || player.living_entity.is_dead_or_dying()
            || !self.packs.ready(user)
            || self.pages.with_frame(user, |_| Ok(())).is_ok()
            || !self.compositor.visible(user, crate::DuringScreen::Hide)
        {
            return Ok(());
        }
        let mut bytes = &event.payload[..];
        let Ok(selected) = SSetHeldItem::read(&mut bytes, &CURRENT_MC_VERSION) else {
            return Ok(());
        };
        if !bytes.is_empty() {
            return Ok(());
        }
        let previous = player.inventory().get_selected_slot();
        let Some(step) = crate::screen::wheel_delta(i16::from(previous), selected.slot) else {
            return Ok(());
        };
        let delta = if player.living_entity.entity.is_sneaking() {
            [step, 0]
        } else {
            [0, step]
        };
        let nearby = lock(&self.panels.0).nearby(user);
        let mut nearest = None;
        let mut hits = PanelHits::default();
        for (id, slot) in nearby {
            let (panel, allowed) = hits.check(&slot, player);
            if !allowed {
                continue;
            }
            if !panel.viewers.contains_key(&user) || !panel.visible(player, &player.world()) {
                continue;
            }
            let Some(reach) = panel.interaction_range(player) else {
                continue;
            };
            let (frame, _, generation) = panel.current(user);
            if frame.scroll_regions().next().is_none() {
                continue;
            }
            let Some((distance, point)) = panel.plane.hit(player, reach, |x, y| {
                let point = [x.floor() as i32, y.floor() as i32];
                frame.scroll_region_at(point).map(|_| point)
            }) else {
                continue;
            };
            if nearest
                .as_ref()
                .is_none_or(|(d, ..): &(f64, _, _, _, _)| distance < *d)
            {
                drop(panel);
                nearest = Some((distance, id, slot, generation, point));
            }
        }
        let Some((_, id, slot, generation, point)) = nearest else {
            return Ok(());
        };
        let (mut panel, allowed) = hits.check(&slot, player);
        if !allowed
            || !panel.viewers.contains_key(&user)
            || panel.current(user).2 != generation
            || !panel.visible(player, &player.world())
            || panel.interaction_range(player).is_none()
        {
            return Ok(());
        }
        let Some(route) = panel.current(user).0.scroll_route(point, delta) else {
            return Ok(());
        };
        let queued = self
            .route(Key::World(id))?
            .upgrade()
            .ok_or(Error::Expired)?
            .queue_wheel(
                &Arc::downgrade(player),
                Key::World(id),
                generation,
                route,
                point,
                delta,
            );
        if !queued {
            if !route.can_scroll {
                return Ok(());
            }
            panel.apply_wheel(user, point, delta, &self.index)?;
        }
        event.cancelled = true;
        client.try_send_packet(&CSetSelectedSlot::new(previous as i8));
        Ok(())
    }
}
