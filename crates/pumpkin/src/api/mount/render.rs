//! Stage a declaration, prepare its immutable frame and publish only if current.
use super::{
    Client, Config, Declaration, Error, FramePatch, Mount, Pending, Phase, SharedFrame, Surface,
    Task,
};
use crate::{
    api::{prepare::Frames, spec::Document},
    lock,
};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

impl Mount {
    fn publish_sample(
        &self,
        rt: &crate::Runtime,
        frame: &super::Frame,
        base: &Declaration,
        tracks: &forma_render::motion::Tracks,
        elapsed: Duration,
        publication: (bool, Option<crate::PageId>),
    ) -> Result<Option<Duration>, Error> {
        let (rebind, expected) = publication;
        let tick = || lock(&rt.game_clock).tick(Instant::now());
        if base.transitions
            && self.overrides.is_empty()
            && !base.has_images()
            && let super::Frame::Canvas(hud) = frame
            && let Some(tick) = tick()
            && let Some((sample, delay)) =
                hud.client_segment(&rt.index, base, tracks, elapsed, tick)
        {
            match self.publish(
                rt,
                &super::Frame::Canvas(Arc::new(sample)),
                rebind,
                expected,
            ) {
                Ok(()) => return Ok(Some(delay)),
                // The full composition can exceed the title budget even if the
                // individual accelerated plane fits. Retry the original drawing.
                Err(Error::Engine(forma_model::EngineError::Budget { .. })) => {}
                Err(error) => return Err(error),
            }
        }
        self.publish(rt, frame, rebind, expected)?;
        Ok(None)
    }

    fn animation_events(&mut self, client: &Client, base: &Declaration, elapsed: Duration) {
        let id = match self.key {
            crate::Key::Page(id) => id,
            crate::Key::World(id) => {
                client.panel_animation_events(id, &mut self.tracks, base, elapsed);
                return;
            }
            crate::Key::Hud(_) => return,
        };
        let mut generation = None;
        self.tracks.collect_events(base, elapsed, |slot, outcome| {
            let Some(&action) = base.indexed.bindings().get(*slot) else {
                return;
            };
            let Some(player) = self.player.upgrade() else {
                return;
            };
            let revision = generation.get_or_insert_with(|| {
                client
                    .runtime()
                    .and_then(|rt| rt.revision(&player, id))
                    .ok()
            });
            if let Some(revision) = revision {
                client
                    .inbox
                    .push(crate::schedule::Event::Input(crate::Interaction {
                        key: self.key,
                        player: Arc::downgrade(&player),
                        generation: revision.interaction,
                        event: crate::InteractionEvent::Action {
                            action,
                            input: forma_model::Input::Animation(outcome),
                        },
                    }));
            }
        });
    }

    // View functions run without the mount lock and can call handles themselves.
    // Check the revision before accepting either a document or a reader error.
    pub(in crate::api) fn read<'a>(
        slot: &'a Mutex<Self>,
        mut mount: MutexGuard<'a, Self>,
        inbox: &Arc<super::Inbox>,
    ) -> Result<(MutexGuard<'a, Self>, Option<Document>), Error> {
        let Some(reader) = mount.reader.clone() else {
            return Ok((mount, None));
        };
        let version = mount.next_version();
        drop(mount);
        let (doc, observed) = reader.read();
        let mut mount = lock(slot);
        mount.check_version(version)?;
        let key = mount.key;
        observed.install(key, inbox, &mut mount.subscription);
        if doc.is_err() {
            mount.pending = None;
            mount.superseded = 0;
        }
        Ok((mount, Some(doc?)))
    }

    fn check_version(&self, version: u64) -> Result<(), Error> {
        if self.version != version || matches!(self.phase, Phase::Closed) {
            return Err(Error::Expired);
        }
        Ok(())
    }

    pub(super) fn select_frame(
        &mut self,
        frames: &Frames,
        config: &Config,
        view: &Arc<Declaration>,
    ) -> Arc<SharedFrame> {
        // A bounded directory can evict a live job. This mount still owns it.
        if let Some(pending) = self.pending.take() {
            if pending.frame.matches(config, view) {
                return pending.frame;
            }
            self.superseded = self.superseded.saturating_add(1);
        }
        if !view.custom
            && let Some(old) = &self.latest
            && old.configured(config)
            && self.source.as_ref().is_some_and(|s| s.same(view))
        {
            return Arc::clone(old);
        }
        frames.find(config.clone(), Arc::clone(view))
    }

    pub(in crate::api) fn render<'a>(
        slot: &'a Mutex<Self>,
        mut mount: MutexGuard<'a, Self>,
        client: &Client,
        doc: Option<Document>,
        now: Instant,
        expected: Option<crate::PageId>,
    ) -> Result<MutexGuard<'a, Self>, Error> {
        if !matches!(mount.phase, Phase::Starting { .. } | Phase::Live { .. }) {
            return Err(Error::Expired);
        }
        let version = mount.next_version();
        let elapsed = now.saturating_duration_since(client.start);

        // Animation ticks sample the existing tracks and keep the same callbacks.
        // Stage a replacement only when a new declaration arrives.
        let replacing = doc.is_some();
        let rebind = doc
            .as_ref()
            .is_some_and(|doc| match (&mount.actions, &doc.actions) {
                (None, None) => false,
                (Some(a), Some(b)) => !Arc::ptr_eq(a, b) && !a.same(b.as_ref()),
                _ => true,
            });
        let (base, actions, effects, publication) = match doc {
            Some(doc) => (doc.view, doc.actions, doc.post_effects, doc.publication),
            None => {
                let Some(target) = &mount.target else {
                    return Ok(mount);
                };
                (Arc::clone(target), None, None, None)
            }
        };
        if let Surface::World { options, .. } = &mount.surface
            && !options.interactive
        {
            forma_model::Capabilities::READ_ONLY_WORLD_PANEL.validate(base.indexed.tree())?;
        }
        let mut config = Config::from(&mount.surface);
        let mut policy = mount.motion_policy();
        if let Some(crate::declaration::Presentation { motion, cursor, .. }) = base.presentation {
            if let Config::Screen(_, _, budget) = config {
                config = Config::Screen(Arc::new(motion), cursor, budget);
                policy = forma_render::motion::MotionPolicy::Tick;
            }
            if motion.reduced {
                policy = forma_render::motion::MotionPolicy::Reduced;
            }
        }
        let reduced = policy == forma_render::motion::MotionPolicy::Reduced;
        if let Config::World { reduced: flag, .. } = &mut config {
            *flag = reduced;
        }
        use forma_render::motion::MotionPlan;
        let scope = if replacing
            && (base.transitions || base.has_images() || mount.tracks.has_exits())
        {
            let profile = match &mount.surface {
                Surface::World { profile, .. } | Surface::NativeDialog { profile, .. } => *profile,
                _ => {
                    forma_model::Profile::new(forma_model::CANVAS_WIDTH, forma_model::CANVAS_HEIGHT)
                }
            };
            crate::api::prepare::motion_layout(
                &base,
                profile,
                &client.runtime()?.index,
                &client.package.layouts,
            )?
        } else {
            Default::default()
        };
        // A static replacement has no tracks. Only visual ticks reuse the published state.
        let mut next_tracks = if !replacing {
            None
        } else if base.transitions || mount.tracks.has_exits() {
            Some(mount.tracks.retarget_in(&base, elapsed, reduced, &scope)?)
        } else {
            Some(Default::default())
        };
        let tracks = next_tracks.as_ref().unwrap_or(&mount.tracks);
        let change = tracks.next_change(elapsed);
        let playing = change.is_some();
        let next_plan = replacing.then(|| {
            if base.has_images() {
                MotionPlan::new(&base, &scope)
            } else {
                MotionPlan::default()
            }
        });
        let plan = next_plan.as_ref().unwrap_or(&mount.plan);
        let image_time = mount
            .phase
            .started()
            .filter(|_| !reduced)
            .map_or(Duration::ZERO, |start| now.saturating_duration_since(start));
        let next_delay = if reduced {
            change
        } else {
            policy.next(
                false,
                change.into_iter().chain(plan.next_image(image_time)).min(),
            )
        };
        let mut active = next_delay.is_some();
        let mut delay = next_delay.unwrap_or_default();

        if !replacing
            && base.transitions
            && !base.has_images()
            && !base.custom
            && let Some(latest) = &mount.latest
            && let Some(mut patch) = tracks.patch(elapsed)?
            && !patch.is_empty()
            && latest.frame()?.accepts(&patch)
        {
            let rt = client.runtime()?;
            patch.exclude_overrides(&mount.overrides);
            let frame = latest.frame()?.patched(&rt.index, patch)?;
            if let Some(next) =
                mount.publish_sample(rt, &frame, &base, tracks, elapsed, (false, None))?
            {
                delay = next;
            }
            mount.animation_events(client, &base, elapsed);
            mount.tracks.settle(elapsed);
            mount.latest = Some(SharedFrame::detached(config, frame));
            mount.source = (!playing && mount.overrides.is_empty()).then(|| Arc::clone(&base));
            if playing {
                client
                    .inbox
                    .schedule(mount.key, Task::Animation, now + delay);
            } else {
                mount.target = None;
            }
            mount.last = Some(now);
            return Ok(mount);
        }
        let view = base.sample_frame(
            (playing || tracks.retains_sample()).then_some(tracks),
            elapsed,
            image_time,
        )?;
        let mut next = mount.select_frame(&client.frames, &config, &view);
        let rt = client.runtime()?;
        let old = mount.latest.as_ref();
        let same = old.is_some_and(|last| Arc::ptr_eq(last, &next));
        if !same || rebind || mount.failed {
            // Reuse an in-flight full render before scanning the declaration
            // for a local patch. A joiner need not have rendered a costly view.
            let can_wait = !active
                && base.shared
                && mount.reader.is_some()
                && old.is_some()
                && mount.superseded < 2;
            let mut completion = if can_wait { next.join(mount.key) } else { None };
            let mut incremental = None;
            if completion.is_none() && !next.ready() {
                if !view.custom
                    && let (Some(previous), Some(old)) = (&mount.source, old)
                    && old.configured(&config)
                    && let Some(patch) = FramePatch::between(previous, &view)
                    && old.frame()?.accepts(&patch)
                {
                    incremental = Some((Arc::clone(old), patch));
                } else if can_wait
                    && old.is_some_and(|old| old.expensive() && Arc::strong_count(old) > 1)
                {
                    completion = client
                        .frames
                        .defer(&rt.index, &next, &client.inbox, mount.key);
                }
            }
            if let Some(completion) = completion {
                mount.wait_for_frame(
                    &client.inbox,
                    Pending {
                        frame: next,
                        _completion: completion,
                        _actions: actions,
                    },
                );
                return Ok(mount);
            }
            if !next.ready() {
                // Layout and glyph generation may block, or invoke a custom
                // layout. They never need access to the live player or mount.
                drop(mount);
                let patch = match incremental {
                    Some((ref old, patch)) => Some((old.frame()?, patch)),
                    None => None,
                };
                let prepared = next.finish(&rt.index, &client.package.layouts, patch);
                mount = lock(slot);
                mount.check_version(version)?;
                let rt = client.runtime()?;
                if mount.phase.started().is_some() {
                    if !mount.active(rt) {
                        mount.suspend();
                        return Ok(mount);
                    }
                } else {
                    rt.route(mount.key)?;
                }
                prepared?;
            }
            if let Some(tracks) = next_tracks.as_mut().filter(|t| t.needs_layout()) {
                let mut frame = next.frame()?.clone();
                match &mut frame {
                    super::Frame::Canvas(hud) => {
                        Arc::make_mut(hud).bind_layout(&rt.index, tracks, elapsed)?
                    }
                    super::Frame::World(world) => {
                        Arc::make_mut(world).bind_layout(&rt.index, tracks, elapsed)?
                    }
                    _ => {}
                }
                if tracks.playing(elapsed)
                    && let Some(cadence) = policy.next(true, None)
                {
                    active = true;
                    delay = cadence;
                    next = SharedFrame::detached(config.clone(), frame);
                }
            }
            if !replacing && !mount.overrides.is_empty() {
                let patched = next.frame()?.patched(&rt.index, mount.overrides.clone())?;
                next = SharedFrame::detached(config.clone(), patched);
            }
            if let Some(next) = mount.publish_sample(
                rt,
                next.frame()?,
                &base,
                next_tracks.as_ref().unwrap_or(&mount.tracks),
                elapsed,
                (rebind || mount.failed, expected),
            )? {
                delay = next;
            }
        }
        if replacing {
            mount.accept_declaration(rt, publication.as_ref(), effects.as_ref())?;
            mount.failed = false;
        }
        mount.superseded = 0;
        let retain = mount.reader.is_some() || active || base.shared;
        mount.source = (retain && (replacing || mount.overrides.is_empty())).then(|| {
            if view.shared {
                Arc::clone(&view)
            } else {
                next.view
                    .as_ref()
                    .map_or_else(|| Arc::clone(&view), Arc::clone)
            }
        });
        mount.latest = match mount.surface {
            Surface::NativeForm(_)
            | Surface::NativeDialog {
                mode: forma_model::NativeDialogMode::Snapshot,
                ..
            } if !base.shared => None,
            _ if retain => Some(next),
            _ => Some(SharedFrame::detached(config, next.frame()?.clone())),
        };
        if replacing {
            mount.overrides = FramePatch::default();
            mount.actions = actions;
            mount.plan = next_plan.unwrap_or_default();
            mount.tracks = next_tracks.unwrap_or_default();
        }
        mount.animation_events(client, &base, elapsed);
        mount.tracks.settle(elapsed);
        mount.target = active.then_some(base);
        mount.last = Some(now);
        if active {
            client
                .inbox
                .schedule(mount.key, Task::Animation, now + delay);
        }
        Ok(mount)
    }
    pub(super) fn freeze_native<'a>(
        slot: &'a Mutex<Self>,
        mut mount: MutexGuard<'a, Self>,
    ) -> Result<MutexGuard<'a, Self>, Error> {
        use crate::api::spec::FormSource;
        // Form definitions and snapshot declarations freeze at first presentation,
        // after the resource wait. User builders must run outside the mount lock.
        if let Surface::NativeForm(FormSource::Pending(build)) = &mount.surface {
            let build = Arc::clone(build);
            let version = mount.next_version();
            drop(mount);
            let form = build().and_then(|fields| crate::FormDialog::new(fields, 0, 1));
            mount = lock(slot);
            mount.check_version(version)?;
            mount.surface = Surface::NativeForm(FormSource::Ready(form?));
        }
        if matches!(
            mount.surface,
            Surface::NativeDialog {
                mode: forma_model::NativeDialogMode::Snapshot,
                ..
            }
        ) {
            mount.reader = None;
        }
        Ok(mount)
    }

    // A resource download must not consume animation time or show an old snapshot.
    pub(in crate::api) fn start<'a>(
        slot: &'a Mutex<Self>,
        mount: MutexGuard<'a, Self>,
        client: &Client,
        latest: Option<Document>,
        expected: Option<crate::PageId>,
    ) -> Result<MutexGuard<'a, Self>, Error> {
        let mut mount = Self::freeze_native(slot, mount)?;
        let now = Instant::now();
        let initial = mount.phase.begin(now)?;
        let mut mount = Self::render(
            slot,
            mount,
            client,
            Some(latest.unwrap_or(initial)),
            now,
            expected,
        )?;
        mount.phase.presented()?;
        if let Some(due) = mount.phase.next_wake() {
            client.inbox.schedule(mount.key, Task::Wake, due);
        }
        Ok(mount)
    }
}
