use crate::{Connection, Runtime, report, screen};
use pumpkin::{
    plugin::{
        BoxFuture, Context, EventPriority, EventRoHandler, EventRwHandler,
        events::{
            dialog::DialogClickActionEvent,
            player::{
                PlayerInteractUnknownEntityEvent, PlayerLeaveEvent, PlayerResourcePackStatusEvent,
            },
            server::{PacketReceivedEvent, ServerTickEndEvent},
        },
    },
    server::Server,
};
use pumpkin_data::packet::{CURRENT_MC_VERSION, PacketId, serverbound::play};
use pumpkin_protocol::{
    ServerPacket,
    java::server::play::{ActionType, SAttack, SSpectateEntity},
};
use std::sync::Arc;

pub(super) fn register(context: &Arc<Context>, ui: &Arc<Runtime>) {
    context
        .register_event_nonblocking::<PlayerLeaveEvent, _>(Arc::clone(ui), EventPriority::Normal);
    context
        .register_event_nonblocking::<ServerTickEndEvent, _>(Arc::clone(ui), EventPriority::Normal);
    context.register_event_blocking::<PacketReceivedEvent, _>(Arc::clone(ui), EventPriority::High);

    context
        .register_event_blocking::<DialogClickActionEvent, _>(Arc::clone(ui), EventPriority::High);
    context.register_event_nonblocking::<PlayerResourcePackStatusEvent, _>(
        Arc::clone(ui),
        EventPriority::Normal,
    );
    context.register_event_blocking::<PlayerInteractUnknownEntityEvent, _>(
        Arc::clone(ui),
        EventPriority::High,
    );
    screen::install(context, ui);
}

impl EventRwHandler<DialogClickActionEvent> for Runtime {
    fn handle<'event>(
        &'event self,
        _: &'event Arc<Server>,
        event: &'event mut DialogClickActionEvent,
    ) -> BoxFuture<'event, ()> {
        Box::pin(async move {
            if !event.cancelled
                && !event.player.client.closed()
                && let Err(error) = self.route_dialog(
                    &event.player,
                    &mut event.cancelled,
                    &event.id,
                    event.payload.as_deref(),
                )
            {
                report(&self.context, "dialog", &error);
            }
        })
    }
}

impl EventRwHandler<PacketReceivedEvent> for Runtime {
    fn handle<'event>(
        &'event self,
        _: &'event Arc<Server>,
        event: &'event mut PacketReceivedEvent,
    ) -> BoxFuture<'event, ()> {
        Box::pin(async move {
            if event.cancelled || event.player.client.closed() {
                return;
            }
            let packet = PacketId(event.packet_id);
            if let Err(error) = self.route_hud(event, packet) {
                report(&self.context, "HUD", &error);
            }
            if event.cancelled {
                return;
            }
            self.cancel_world_pickup(event, packet);
            if event.cancelled {
                return;
            }
            if packet == play::SET_CARRIED_ITEM {
                if let Err(error) = self.route_panel_wheel(event) {
                    report(&self.context, "panel scroll", &error);
                }
                return;
            }
            // Java 26.4 sends left clicks separately. Pumpkin drops ATTACK
            // targets missing from the world before firing an entity event.
            let mut payload = &event.payload[..];
            let target = match packet {
                play::ATTACK if !event.player.is_spectator() => {
                    SAttack::read(&mut payload, &CURRENT_MC_VERSION)
                        .ok()
                        .map(|hit| hit.entity_id.0)
                }
                play::SPECTATOR_ACTION if event.player.is_spectator() => {
                    SSpectateEntity::read(&mut payload, &CURRENT_MC_VERSION)
                        .ok()
                        .and_then(|hit| hit.target_entity_id())
                }
                _ => return,
            };
            if let Some(id) = target
                && payload.is_empty()
                && let Err(error) = self.route_panel(
                    &event.player,
                    id,
                    forma_model::MouseButton::Primary,
                    &mut event.cancelled,
                )
            {
                report(&self.context, "panel input", &error);
            }
        })
    }
}

impl EventRoHandler<PlayerLeaveEvent> for Runtime {
    fn handle<'event>(
        &'event self,
        _: &'event Arc<Server>,
        event: &'event PlayerLeaveEvent,
    ) -> BoxFuture<'event, ()> {
        Box::pin(async move {
            if let Ok(connection) = Connection::of(&event.player) {
                self.left(connection);
            }
        })
    }
}
impl EventRoHandler<ServerTickEndEvent> for Runtime {
    fn handle<'event>(
        &'event self,
        server: &'event Arc<Server>,
        _: &'event ServerTickEndEvent,
    ) -> BoxFuture<'event, ()> {
        Box::pin(async move {
            if let Some(world) = server
                .worlds
                .load()
                .iter()
                .find(|w| w.dimension == pumpkin_data::dimension::Dimension::OVERWORLD)
            {
                let age = crate::lock(&world.level_time).world_age;
                crate::lock(&self.game_clock).observe(age, std::time::Instant::now());
            }
            self.packs.expire(self);
            self.expire_cursors();
            self.track_panels(server);
        })
    }
}

impl EventRwHandler<PlayerInteractUnknownEntityEvent> for Runtime {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerInteractUnknownEntityEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if !event.cancelled
                && !event.player.client.closed()
                && event.action == ActionType::InteractAt
                && let Err(error) = self.route_panel(
                    &event.player,
                    event.entity_id,
                    forma_model::MouseButton::Secondary,
                    &mut event.cancelled,
                )
            {
                report(&self.context, "panel input", &error);
            }
        })
    }
}
