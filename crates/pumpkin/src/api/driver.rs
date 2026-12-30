//! Deliver queued input and due work on the plugin tick.
use super::{Client, EventContext, Mount, Phase};
use crate::{
    Error, Interaction, Key, lock, report,
    resources::idle_screen,
    schedule::{Event, Task},
};
use pumpkin::{
    plugin::{
        BoxFuture, Context, EventPriority, EventRoHandler, events::server::ServerTickEndEvent,
    },
    server::Server,
};
use std::{
    sync::{Arc, Weak, atomic::Ordering},
    time::Instant,
};

pub(super) fn register(context: &Arc<Context>, client: &Arc<Client>) {
    context
        .register_event_nonblocking::<pumpkin::plugin::events::player::PlayerLocaleChangeEvent, _>(
            Arc::new(Driver(Arc::downgrade(client))),
            EventPriority::Normal,
        );
    context.register_event_nonblocking::<ServerTickEndEvent, _>(
        Arc::new(Driver(Arc::downgrade(client))),
        EventPriority::Normal,
    );
}

impl Client {
    fn activate(self: &Arc<Self>, input: &Interaction) -> Result<(), Error> {
        let rt = self.runtime()?;
        let player = input
            .player
            .upgrade()
            .filter(|p| !p.client.closed())
            .ok_or(Error::Expired)?;
        let slot = self.get(input.key)?;
        let current = match input.key {
            Key::Page(id) => rt.revision(&player, id)?.interaction,
            Key::World(id) => {
                let user = crate::Connection::of(&player)?;
                if lock(&rt.captures).contains_key(&user)
                    || !rt.packs.ready(user)
                    || !player.has_client_loaded()
                    || rt.pages.with_frame(user, |_| Ok(())).is_ok()
                {
                    return Err(Error::Expired);
                }
                rt.panels.generation(id, &player).ok_or(Error::Expired)?
            }
            Key::Hud(_) => return Err(Error::Expired),
        };
        let (actions, elapsed) = {
            let m = lock(&slot);
            if m.failed || !m.active(rt) {
                return Err(Error::Expired);
            }
            if input.generation != current {
                return Err(Error::Expired);
            }
            (
                m.actions.clone(),
                m.phase.started().ok_or(Error::Expired)?.elapsed(),
            )
        };
        match &input.event {
            crate::InteractionEvent::Action {
                input: event,
                action,
            } => {
                let ctx = EventContext {
                    client: self,
                    elapsed,
                    login: Arc::downgrade(&player),
                    player: &player,
                    key: input.key,
                    input: event,
                };
                actions.ok_or(Error::Expired)?.invoke(&ctx, *action)
            }
            crate::InteractionEvent::Wheel { point, deltas, .. } => {
                let wheel = super::WheelUpdate::prepare(rt, &player, input, *point, deltas)?;
                let Some(&(_, movement)) = wheel.actions.first() else {
                    return wheel.publish(rt, &player, input.key, false);
                };
                let movement = forma_model::Input::Scroll(movement);
                let ctx = EventContext {
                    client: self,
                    elapsed,
                    login: Arc::downgrade(&player),
                    player: &player,
                    key: input.key,
                    input: &movement,
                };
                actions.ok_or(Error::Expired)?.scroll(&ctx, &wheel)
            }
        }
    }
    fn event(self: &Arc<Self>, event: Event) -> Result<(), Error> {
        let user = match event {
            Event::Removed(key) => {
                self.forget(key);
                return Ok(());
            }
            Event::Input(input) => return self.activate(&input),
            Event::CancelPickup(user, capture) => {
                if let Some(slot) = self.scene(capture.key) {
                    slot.cancel_pickup(self, user, &capture)?;
                }
                return Ok(());
            }
            Event::Spatial {
                key,
                player,
                entity_id,
                button,
            } => {
                let Some((slot, player)) = self.scene(key).zip(player.upgrade()) else {
                    return Ok(());
                };
                return slot.activate(self, &player, entity_id, button);
            }
            Event::Left(user) | Event::Ready(user) | Event::Failed(user) => user,
        };
        let mut result = Ok(());
        for (key, slot) in self.for_player(user) {
            let mount = lock(&slot);
            if matches!(event, Event::Ready(_)) {
                let Phase::Pending { origin, .. } = mount.phase else {
                    continue;
                };
                let current = match key {
                    Key::Page(id) => {
                        self.runtime()?.clear_pending(user, id)
                            && origin.is_some()
                            && mount
                                .player
                                .upgrade()
                                .is_some_and(|p| origin == idle_screen(&p))
                    }
                    _ => true,
                };
                if current {
                    let loaded = Mount::read(&slot, mount, &self.inbox).and_then(|(mount, doc)| {
                        Mount::start(&slot, mount, self, doc, None).map(drop)
                    });
                    if loaded.is_ok() {
                        continue;
                    }
                    result = result.and(loaded);
                } else {
                    drop(mount);
                }
            } else {
                drop(mount);
            }
            let close = self.close(key);
            result = result.and(close);
        }
        if matches!(event, Event::Left(_)) {
            self.locales.forget(user);
        }
        if matches!(event, Event::Left(_))
            && let Some(on_leave) = self.leave.get()
        {
            on_leave(user);
        }
        result
    }
    pub(super) fn panel_animation_events(
        &self,
        id: crate::WorldId,
        tracks: &mut forma_render::motion::Tracks,
        view: &crate::declaration::Declaration,
        elapsed: std::time::Duration,
    ) {
        tracks.collect_events(view, elapsed, |slot, outcome| {
            let Some(&action) = view.indexed.bindings().get(*slot) else {
                return;
            };
            let Ok(rt) = self.runtime() else { return };
            rt.panels.animation_recipients(id, |player, generation| {
                self.inbox.push(Event::Input(Interaction {
                    key: Key::World(id),
                    player: Weak::clone(player),
                    generation,
                    event: crate::InteractionEvent::Action {
                        action,
                        input: forma_model::Input::Animation(outcome),
                    },
                }));
            });
        });
    }
    fn task(self: &Arc<Self>, key: Key, task: Task, now: Instant) -> Result<(), Error> {
        let result = self.run_task(key, task, now);
        if task != Task::Wake
            && let Err(error) = &result
            && !matches!(error, Error::Expired)
            && let Ok(slot) = self.get(key)
        {
            lock(&slot).failed = true;
        }
        result
    }
    fn run_task(self: &Arc<Self>, key: Key, task: Task, now: Instant) -> Result<(), Error> {
        let slot = self.get(key)?;
        let mut mount = lock(&slot);
        // Visibility gates drawing. A hidden hud can still have a live
        // domain clock, e.g. playback that ends while a menu is in front.
        let hud_wake = task == Task::Wake && matches!(key, Key::Hud(_));
        if !hud_wake && !mount.active(self.runtime()?) {
            mount.suspend();
            return Ok(());
        }
        if task == Task::Wake {
            let Some(wake) = mount.phase.take_due(now) else {
                return Ok(());
            };
            let player = mount.player.upgrade();
            let elapsed = mount.phase.started().ok_or(Error::Expired)?.elapsed();
            drop(mount);
            if let Some(player) = player.filter(|p| !p.client.closed()) {
                match key {
                    Key::Page(id) => {
                        self.runtime()?.revision(&player, id)?;
                    }
                    Key::Hud(_) => {
                        self.runtime()?.route(key)?;
                    }
                    Key::World(_) => return Err(Error::Expired),
                }
                wake(&EventContext {
                    client: self,
                    elapsed,
                    login: Arc::downgrade(&player),
                    player: &player,
                    key,
                    input: &forma_model::Input::Timer,
                })?;
            }
            return Ok(());
        }
        if let Some(last) = mount.last
            && now < last + mount.interval()
        {
            self.inbox.schedule(key, task, last + mount.interval());
            return Ok(());
        }
        if task != Task::Render {
            if mount.failed {
                return Ok(());
            }
            drop(Mount::render(&slot, mount, self, None, now, None)?);
            return Ok(());
        }
        let (mut mount, doc) = Mount::read(&slot, mount, &self.inbox)?;
        if !mount.active(self.runtime()?) {
            mount.suspend();
            return Ok(());
        }
        drop(Mount::render(&slot, mount, self, doc, now, None)?);
        Ok(())
    }
}

struct Driver(Weak<Client>);
impl EventRoHandler<ServerTickEndEvent> for Driver {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        _: &'a ServerTickEndEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let Some(client) = self.0.upgrade() else {
                return;
            };
            if client.stopped.load(Ordering::Acquire) {
                return;
            }
            if client.runtime.get().is_none()
                && let Err(error) = client.connect().await
            {
                client.stopped.store(true, Ordering::Release);
                report(&client.context, "host", &error);
                return;
            }
            client.inbox.dispatch_events(|event| {
                if let Err(error) = client.event(event) {
                    report(&client.context, "event", &error);
                }
            });
            let now = Instant::now();
            client.inbox.dispatch_due(now, |tasks| {
                for &(key, task) in tasks {
                    if let Err(error) = client.task(key, task, now) {
                        report(&client.context, "update", &error);
                    }
                }
            });
            client.drive_scenes(server);
        })
    }
}

impl EventRoHandler<pumpkin::plugin::events::player::PlayerLocaleChangeEvent> for Driver {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a pumpkin::plugin::events::player::PlayerLocaleChangeEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(client) = self.0.upgrade() {
                client.language_changed(&event.player)
            }
        })
    }
}
