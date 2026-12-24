mod camera;
pub(crate) mod compositor;
use compositor::Compositor;
mod controls;
pub(crate) mod draw;
mod effect;
mod navigation;
mod packets;
pub(crate) use packets::wheel_delta;
mod segments;

use crate::{CanvasFrame, Error, Runtime};
use camera::Camera;
use controls::Controls;
use pumpkin::{
    entity::player::Player,
    plugin::{
        BoxFuture, Context, EventPriority, EventRoHandler,
        events::{
            entity::PlayerDeathEvent,
            player::{PlayerChangedWorldEvent, PlayerTeleportEvent},
        },
    },
    server::Server,
};
use std::sync::{Arc, Weak};

pub(super) fn install(context: &Context, ui: &Arc<Runtime>) {
    context
        .register_event_nonblocking::<PlayerDeathEvent, _>(Arc::clone(ui), EventPriority::Normal);
    context.register_event_nonblocking::<PlayerTeleportEvent, _>(
        Arc::clone(ui),
        EventPriority::Normal,
    );
    context.register_event_nonblocking::<PlayerChangedWorldEvent, _>(
        Arc::clone(ui),
        EventPriority::Normal,
    );
}

#[derive(Clone, Copy)]
pub(super) enum Update {
    Replace,
    Refresh,
    Patch,
}

pub(super) struct ActiveScreen<Action> {
    context: Weak<Context>,
    pub(super) player: Weak<Player>,
    pub(super) frame: Arc<CanvasFrame<Action>>,
    pub(super) revision: crate::Revision,
    controls: Controls,
    cursor_feedback: CursorFeedbackState,
    camera: Camera,
    fade: Option<navigation::Fade>,
    compositor: Arc<Compositor>,
    exit_requested: bool,
    post_effects: effect::ActiveEffects,
}

enum CursorFeedbackState {
    Pending,
    Sent(draw::CursorFeedback),
    Failed,
}

impl<Action> ActiveScreen<Action> {
    pub(crate) fn set_post_effects(
        &mut self,
        player: &Player,
        next: &forma_runtime::PostEffects,
    ) -> Result<(), Error> {
        self.post_effects.update(player, next)
    }

    pub(crate) fn configure_controls(
        &mut self,
        enabled: bool,
        settings: forma_model::PointerSettings,
    ) {
        if self.controls.settings != settings {
            self.controls.cancel_prediction();
            self.controls.settings = settings;
        }
        self.controls.paging_keys = enabled;
    }

    pub(crate) fn published(
        &mut self,
        player: &Player,
        session: &mut Arc<forma_runtime::Session>,
        sample: forma_runtime::SessionSample,
        entering: bool,
    ) {
        if !session.has_pending_requests()
            && session.locals().is_empty()
            && session.diagnostics().is_empty()
            && !(entering && session.navigation().is_some())
            && session.viewports().is_empty()
            && self.frame.declared_scroll_regions().is_empty()
        {
            return;
        }
        if entering && let Some(nav) = session.navigation() {
            self.controls.restore(&self.frame, nav);
            self.refresh_cursor_feedback(player);
        }
        let key = self
            .controls
            .focus
            .and_then(|id| self.frame.target(id))
            .map(|h| h.area.key.as_str());
        Arc::make_mut(session).publish_screen(sample, &self.frame, key);
    }
    pub(crate) fn remember(&self, session: &mut forma_runtime::Session) {
        for (_, r) in self.frame.scroll_regions() {
            session.remember_retained(r);
        }
        let key = self
            .controls
            .focus
            .and_then(|id| self.frame.target(id))
            .map(|h| h.area.key.as_str());
        session.remember_focus(
            key,
            self.frame.modal.as_deref(),
            &self.controls.focus_memory,
        );
    }
    pub(super) fn open(
        player: &Player,
        frame: Arc<CanvasFrame<Action>>,
        context: Weak<Context>,
        compositor: Arc<Compositor>,
    ) -> Result<Self, Error> {
        let owner = player
            .world()
            .get_player_by_uuid(player.gameprofile.id)
            .filter(|owner| std::ptr::eq(owner.as_ref(), player))
            .ok_or(Error::Expired)?;
        let mut controls = Controls::new(
            0.0,
            0.0,
            player.last_input.load(std::sync::atomic::Ordering::Relaxed),
        );
        controls.mount(&frame);
        let mut screen = Self {
            context,
            player: Arc::downgrade(&owner),
            controls,
            frame,
            revision: crate::Revision::default(),
            cursor_feedback: CursorFeedbackState::Pending,
            fade: None,
            camera: Camera::new(player, &compositor.ids)?,
            compositor,
            exit_requested: false,
            post_effects: effect::ActiveEffects::default(),
        };
        screen.camera.attach(player)?;
        screen.compositor.foreground(
            player,
            Some((screen.frame.shared_stream(), screen.frame.budget())),
        )?;
        screen.refresh_cursor_feedback(player);
        Ok(screen)
    }

    pub(super) fn commit(
        &mut self,
        frame: Arc<CanvasFrame<Action>>,
        update: Update,
    ) -> Result<(), Error> {
        self.replace_frame(frame, update)?;
        if let Some(player) = self.player.upgrade() {
            self.refresh_cursor_feedback(&player);
        }
        Ok(())
    }

    // A single input tick may update scrolling, tooltips and press feedback.
    // Only its final state should be transmitted as a subtitle.
    fn replace_frame(
        &mut self,
        frame: Arc<CanvasFrame<Action>>,
        update: Update,
    ) -> Result<(), Error> {
        let player = self.player.upgrade().ok_or(Error::Disconnected)?;
        if player.client.closed() {
            return Err(Error::Disconnected);
        }
        let redraw = !std::ptr::eq(self.frame.stream(), frame.stream())
            && self.frame.stream() != frame.stream();
        let rebind = !matches!(update, Update::Patch) || !self.frame.same_input_map(&frame);
        let mut revision = self.revision;
        if matches!(update, Update::Replace) {
            revision = crate::Revision::default();
        } else {
            if redraw {
                revision.bump_visual()?;
            }
            if rebind {
                revision.bump_interaction()?;
            }
        }
        self.present_page(&player, &frame, matches!(update, Update::Replace), redraw)?;
        if matches!(update, Update::Replace) {
            self.controls.mount(&frame);
            self.exit_requested = false;
            self.cursor_feedback = CursorFeedbackState::Pending;
        } else if rebind {
            self.controls.retarget(&self.frame, &frame);
        } else {
            self.controls.sync_pointer(&frame);
        }
        self.revision = revision;
        self.frame = frame;
        Ok(())
    }

    fn refresh_cursor_feedback(&mut self, player: &Player) {
        if matches!(self.cursor_feedback, CursorFeedbackState::Failed) {
            return;
        }
        let cursor_feedback = draw::CursorFeedback {
            cursor: self.controls.cursor(&self.frame),
            bounds: self.controls.focus_bounds(&self.frame),
            pressed: self.controls.pressed,
        };
        if !matches!(self.cursor_feedback, CursorFeedbackState::Sent(last) if last == cursor_feedback)
        {
            match draw::cursor_feedback(player, cursor_feedback) {
                Ok(()) => self.cursor_feedback = CursorFeedbackState::Sent(cursor_feedback),
                Err(error) => {
                    self.cursor_feedback = CursorFeedbackState::Failed;
                    crate::report(&self.context, "cursor_feedback", &error);
                }
            }
        }
    }

    pub(super) fn interrupt(&mut self) -> Result<(), Error> {
        self.camera.interrupt();
        self.close()
    }

    pub(super) fn close(&mut self) -> Result<(), Error> {
        if let Some(player) = self.player.upgrade()
            && !player.client.closed()
        {
            let effects = self.set_post_effects(&player, &Default::default());
            let detached = self.camera.detach(&player);
            let cleared = self.compositor.foreground(&player, None);
            effects.and(detached).and(cleared)?;
        }
        self.player = Weak::new();
        Ok(())
    }
}

impl<Action> Drop for ActiveScreen<Action> {
    fn drop(&mut self) {
        // Also covers a partially opened HUD and replacement by a Dialog.
        if let Err(error) = self.close() {
            crate::report(&self.context, "HUD cleanup", &error);
        }
    }
}

macro_rules! interrupt {
    ($event:ty) => {
        impl EventRoHandler<$event> for Runtime {
            fn handle<'event>(
                &'event self,
                _: &'event Arc<Server>,
                event: &'event $event,
            ) -> BoxFuture<'event, ()> {
                Box::pin(async move {
                    if let Err(error) = self.retire(&event.player, crate::runtime::Close::Interrupt)
                    {
                        crate::report(&self.context, "interruption", &error);
                    }
                })
            }
        }
    };
}

interrupt!(PlayerDeathEvent);
interrupt!(PlayerTeleportEvent);
interrupt!(PlayerChangedWorldEvent);
