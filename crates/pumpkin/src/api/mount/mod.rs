mod render;

#[cfg(test)]
mod benchmarks;
#[cfg(test)]
mod tests;

use super::prepare::{Config, Frame, Prepared as SharedFrame};
use super::{
    Client, Phase,
    spec::{Actions, Feed, Reader, Surface},
};
use crate::declaration::Declaration;
use crate::{
    Connection, Error, Key, Runtime,
    resources::idle_screen,
    runtime::Prepared,
    schedule::{Inbox, Subscription, Task},
    screen::compositor::Plane,
};
use forma_render::{FramePatch, motion::Tracks};
use pumpkin::entity::player::Player;
use std::{
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

pub(super) struct Mount {
    pub key: Key,
    pub owner: Key,
    pub user: Option<Connection>,
    pub player: Weak<Player>,
    pub surface: Surface,
    pub phase: Phase,
    reader: Option<Reader>,
    pub actions: Option<Arc<dyn Actions>>,
    pub failed: bool,
    pub shown: bool,
    subscription: Option<Subscription>,
    latest: Option<Arc<SharedFrame>>,
    source: Option<Arc<Declaration>>,
    target: Option<Arc<Declaration>>,
    pending: Option<Pending>,
    superseded: u8,
    // Invalidate work staged outside the lock when a newer render or a
    // handle operation wins the race to publish.
    pub(super) version: u64,
    tracks: Tracks,
    overrides: FramePatch,
    plan: forma_render::motion::MotionPlan,
    pub last: Option<Instant>,
}

struct Pending {
    frame: Arc<SharedFrame>,
    _completion: Subscription,
    // Keep the typed pure bindings alive while a fresh read rechecks the
    // snapshot on notification. Only the newly read handler may be published.
    _actions: Option<Arc<dyn Actions>>,
}

impl Mount {
    pub fn new(
        key: Key,
        surface: Surface,
        feed: Feed,
        player: Option<&Player>,
    ) -> Result<Self, Error> {
        Ok(Self {
            key,
            owner: key,
            surface,
            user: player.map(Connection::of).transpose()?,
            player: player.map(crate::owner).transpose()?.unwrap_or_default(),
            phase: Phase::pending(player.and_then(idle_screen), feed.initial),
            reader: feed.reader,
            subscription: feed.subscription,
            latest: None,
            source: None,
            pending: None,
            superseded: 0,
            version: 0,
            target: None,
            tracks: Tracks::default(),
            overrides: FramePatch::default(),
            plan: Default::default(),
            actions: None,
            failed: false,
            shown: true,
            last: None,
        })
    }
    pub fn active(&self, rt: &Runtime) -> bool {
        if !self.shown || self.phase.started().is_none() || rt.route(self.key).is_err() {
            return false;
        }
        match (&self.surface, self.key, self.user) {
            (Surface::World { .. }, Key::World(id), _) => rt.panels.active(id),
            (Surface::Hud { mode, .. }, _, Some(user)) => rt.compositor.visible(user, *mode),
            _ => true,
        }
    }
    fn player(&self) -> Result<Arc<Player>, Error> {
        self.player
            .upgrade()
            .filter(|p| !p.client.closed())
            .ok_or(Error::Disconnected)
    }
    fn publish(
        &self,
        rt: &Runtime,
        frame: &Frame,
        rebind: bool,
        expected: Option<crate::PageId>,
    ) -> Result<(), Error> {
        let live = self.phase.started().is_some();
        match (self.key, &self.surface, frame) {
            (
                Key::Hud(id),
                Surface::Hud {
                    placement,
                    order,
                    mode,
                    budget,
                },
                Frame::Canvas(frame),
            ) => {
                rt.compositor.put(
                    self.player()?.as_ref(),
                    *order,
                    id,
                    Plane {
                        owner: rt.route(self.key)?,
                        stream: frame.shared_stream(),
                        budget: *budget,
                        anchor: placement.anchor,
                        during_screen: *mode,
                        shown: self.shown,
                    },
                )?;
            }
            (Key::World(id), Surface::World { options, .. }, Frame::World(frame)) => {
                if live {
                    rt.panels.update(id, Arc::clone(frame), rebind, &rt.index)?;
                } else {
                    rt.panels.mount(id, options.clone(), Arc::clone(frame))?;
                }
            }
            (Key::Page(id), surface, frame) => {
                let player = self.player()?;
                if live {
                    let revision = rt.revision(&player, id)?;
                    match frame {
                        Frame::Canvas(frame) => {
                            rt.refresh_screen(&player, id, revision, Arc::clone(frame), rebind)?
                        }
                        Frame::NativeDialog(frame) => rt.refresh_native_dialog(
                            &player,
                            id,
                            revision,
                            Arc::clone(frame),
                            rebind,
                        )?,
                        _ => return Err(Error::Unavailable("page cannot be refreshed")),
                    };
                } else {
                    let prepared = match (frame, surface) {
                        (Frame::Canvas(frame), _) => Prepared::Screen(Arc::clone(frame)),
                        (Frame::NativeDialog(frame), _) => {
                            Prepared::NativeDialog(Arc::clone(frame))
                        }
                        (
                            Frame::NativeForm,
                            Surface::NativeForm(super::spec::FormSource::Ready(input)),
                        ) => Prepared::NativeForm(input.clone()),
                        _ => return Err(Error::InvalidInput("invalid page content")),
                    };
                    rt.show(&player, id, expected, prepared)?;
                }
            }
            _ => return Err(Error::InvalidInput("invalid surface content")),
        }
        Ok(())
    }
    // Only a new declaration can retire requests or change presentation policy.
    // This runs even when the drawing is already on the client.
    fn accept_declaration(
        &self,
        rt: &Runtime,
        publication: Option<&crate::declaration::Publication>,
        effects: Option<&forma_runtime::PostEffects>,
    ) -> Result<(), Error> {
        rt.route(self.key)?;
        match (self.key, &self.surface) {
            (
                Key::Page(id),
                Surface::Screen {
                    paging_keys,
                    pointer,
                    post_effects,
                    ..
                },
            ) => {
                let player = self.player()?;
                let mut session = publication.map(|p| (crate::lock(&p.session), p.sample));
                rt.pages.with_frame(Connection::of(&player)?, |page| {
                    let crate::runtime::PageState::Screen(screen) = &mut page.state else {
                        return Err(Error::Expired);
                    };
                    if page.id != id {
                        return Err(Error::Expired);
                    }
                    screen.set_post_effects(&player, effects.unwrap_or(post_effects))?;
                    screen.configure_controls(*paging_keys, *pointer);
                    if let Some((session, sample)) = session.as_mut() {
                        screen.published(&player, session, *sample, self.phase.started().is_none());
                    }
                    Ok(())
                })?;
            }
            (Key::Page(id), Surface::NativeDialog { .. }) => {
                if let Some(p) = publication {
                    let player = self.player()?;
                    let mut session = crate::lock(&p.session);
                    rt.pages.with_frame(Connection::of(&player)?, |page| {
                        if page.id != id {
                            return Err(Error::Expired);
                        }
                        if !session.locals().is_empty()
                            || session.has_pending_requests()
                            || !session.diagnostics().is_empty()
                        {
                            if let crate::runtime::PageState::LiveNativeDialog(dialog) = &page.state
                            {
                                Arc::make_mut(&mut session).publish_dialog(p.sample, &dialog.frame);
                            } else {
                                Arc::make_mut(&mut session).publish(p.sample, &[], None);
                            }
                        }
                        Ok(())
                    })?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn next_version(&mut self) -> u64 {
        self.version = self.version.wrapping_add(1);
        self.version
    }

    // A resume will read the current state. Release the old job and its
    // bindings now, even if this mount stays hidden indefinitely.
    pub(super) fn suspend(&mut self) {
        if self.phase.started().is_none() {
            return;
        }
        self.next_version();
        self.pending = None;
        self.superseded = 0;
    }

    fn wait_for_frame(&mut self, inbox: &Inbox, pending: Pending) {
        // A queued static view supersedes the previous animation. A late
        // sample of that animation must not replace the pending frame.
        if self.target.take().is_some() {
            inbox.unschedule(self.key, Task::Animation);
        }
        self.pending = Some(pending);
    }

    fn interrupt(&mut self, inbox: &Inbox) {
        if self.pending.is_some() {
            inbox.unschedule(self.key, Task::Render);
        }
        inbox.unschedule(self.key, Task::Animation);
        self.suspend();
    }

    pub fn patch(&mut self, client: &Client, patch: FramePatch) -> Result<(), Error> {
        if patch.is_empty() {
            return Ok(());
        }
        let next = self
            .latest
            .as_ref()
            .ok_or(Error::Expired)?
            .frame()?
            .patched(&client.runtime()?.index, patch.clone())?;
        self.publish(client.runtime()?, &next, false, None)?;
        self.next_version();
        if self.target.is_some() {
            self.overrides.merge(patch);
        }
        self.latest = Some(SharedFrame::detached(Config::from(&self.surface), next));
        self.source = None;
        Ok(())
    }
    pub(super) fn motion_policy(&self) -> forma_render::motion::MotionPolicy {
        use forma_render::motion::MotionPolicy as Policy;
        match &self.surface {
            Surface::World { options, .. } => options.motion,
            Surface::Screen { motion, .. } if motion.reduced => Policy::Reduced,
            Surface::NativeDialog {
                mode: forma_model::NativeDialogMode::Snapshot,
                ..
            }
            | Surface::NativeForm(_) => Policy::Reduced,
            Surface::NativeDialog { .. } => Policy::NativeDialog,
            _ => Policy::Tick,
        }
    }
    pub fn interval(&self) -> Duration {
        if matches!(self.surface, Surface::NativeDialog { .. }) {
            Duration::from_millis(200)
        } else {
            Duration::ZERO
        }
    }
    pub fn visibility(&mut self, client: &Client, shown: bool) -> Result<(), Error> {
        let rt = client.runtime()?;
        if self.shown == shown {
            return Ok(());
        }
        self.shown = shown;
        if self.phase.started().is_some() {
            let result = match self.key {
                Key::World(id) => rt.panels.configure(id, |o| o.shown = shown),
                Key::Hud(_) => self.publish(
                    rt,
                    self.latest.as_ref().ok_or(Error::Expired)?.frame()?,
                    false,
                    None,
                ),
                Key::Page(_) => Err(Error::Unavailable("foreground visibility")),
            };
            if let Err(error) = result {
                self.shown = !shown;
                return Err(error);
            }
            self.interrupt(&client.inbox);
            if shown {
                rt.resume(self.key);
            }
        }
        Ok(())
    }
    pub fn close(&mut self, rt: &Runtime) -> Result<(), Error> {
        // A first drawing may already have reached the registry before a
        // subsequent packet (such as the selected post effects) fails.
        if matches!(self.phase, Phase::Starting { .. } | Phase::Live { .. }) {
            match (self.key, &self.surface) {
                (Key::World(id), _) => rt.panels.remove(id),
                (Key::Hud(id), Surface::Hud { order, .. }) => {
                    if let Ok(player) = self.player() {
                        rt.compositor.remove(&player, *order, id)?;
                    }
                }
                (Key::Page(id), _) => {
                    if let Ok(player) = self.player()
                        && let Err(error) = rt.close(&player, id)
                        && !error.is_obsolete()
                    {
                        return Err(error);
                    }
                }
                _ => {}
            }
        }
        if let (Key::Page(id), Some(user)) = (self.key, self.user) {
            rt.clear_pending(user, id);
        }
        self.phase = Phase::Closed;
        rt.retire_route(self.key);
        Ok(())
    }
}
