//! Render and encode a candidate before publishing its state and interaction map.

use super::{Change, PreviewSession, Publication, PublishedDownloads, PublishedFrame};
use crate::{PreviewApp, PreviewState, PreviewSurface, snapshot};
use forma_render::Damage;

use std::time::Duration;

pub(super) fn wake_delay<Action>(
    now: Duration,
    timing: crate::PreviewTiming,
    background_due: Option<Duration>,
    surface: &PreviewSurface<Action>,
) -> Option<Duration> {
    let visual_delay = |scrolling: bool,
                        next: Option<std::time::Duration>,
                        policy: forma_render::motion::MotionPolicy| {
        if timing.reduced_motion {
            return None;
        }
        let interval = timing.frame_interval.or_else(|| policy.next(true, None))?;
        if scrolling {
            Some(interval)
        } else {
            next.map(|d| d.max(interval))
        }
    };
    let feedback_delay = match surface {
        PreviewSurface::Screen(frame) => visual_delay(
            frame.scrolling(),
            frame.next_interaction_change(),
            forma_render::motion::MotionPolicy::Tick,
        ),
        PreviewSurface::World(world) => world
            .panels
            .iter()
            .filter_map(|(_, frame)| {
                visual_delay(
                    frame.scrolling(),
                    frame.next_interaction_change(),
                    forma_render::motion::MotionPolicy::Economy,
                )
            })
            .min(),
        _ => None,
    };
    timing
        .next_update(now)
        .into_iter()
        .chain(background_due)
        .chain(feedback_delay)
        .min()
}

impl<A: PreviewApp> PreviewSession<A> {
    pub(super) fn background_due(&self) -> Option<Duration> {
        self.background
            .next_due()
            .map(|due| due.saturating_sub(self.visual_time))
            .into_iter()
            .chain(self.shared_due())
            .min()
    }

    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(crate) fn published_revision(&self) -> Option<u64> {
        self.published().map(|_| self.revision.visual)
    }

    pub(super) fn published(&self) -> Option<&PublishedFrame<A>> {
        match self.publication {
            Publication::Ready | Publication::Retry => self.active.frame.as_deref(),
            Publication::Initial | Publication::Restoring => None,
        }
    }

    /// Render the pending state and publish its snapshot as JSON.
    ///
    /// # Errors
    ///
    /// Reports application, revision or encoding failures. The previous frame remains published.
    pub fn render(&mut self) -> Result<String, String> {
        self.render_frame(None, self.active.pointer)
    }

    pub(super) fn render_frame(
        &mut self,
        scrolled: Option<PreviewSurface<A::Action>>,
        pointer: Option<[i32; 2]>,
    ) -> Result<String, String> {
        // A retry replaces the input map, including any live capture.
        if self.publication == Publication::Retry {
            self.cancel_drag()?;
        }
        let scrolled = scrolled.or_else(|| self.retry_scroll.take().map(|frame| *frame));
        let candidate = self.pending.take();
        let sampling = !matches!(candidate, Some(Change::Feedback))
            && !self
                .active
                .frame
                .as_ref()
                .is_some_and(|frame| frame.window == self.window() && frame.snapshot());
        let sample = self
            .session()
            .filter(|_| sampling)
            .map(forma_runtime::Session::sample_requests);
        if !self.rendering_peer {
            if let Some(peer) = &mut self.companion {
                peer.active.resume(&self.shared, self.visual_time);
            }
            self.active
                .local
                .prepare_visible(self.companion.as_mut().map(|c| &mut c.active.local));
        }
        self.active.local.begin_frame();
        let result = self.publish(candidate.as_ref(), scrolled.as_ref(), pointer);
        self.active.local.end_frame(result.is_ok());
        if result.is_err() {
            self.retry_scroll = scrolled.map(Box::new);
            if self.publication == Publication::Ready {
                self.publication = Publication::Retry;
            }
        } else {
            self.publication = Publication::Ready;
            self.active.hover = None;
            self.remember(sample);
        }
        result
    }

    pub(super) fn remember(&mut self, sample: Option<forma_runtime::SessionSample>) {
        let Some(session) = self.active.local.session_mut() else {
            return;
        };
        match self.active.frame.as_ref().map(|f| &f.surface) {
            Some(PreviewSurface::Screen(frame)) => {
                let key = self
                    .focus
                    .and_then(|id| frame.target(id))
                    .map(|h| h.area.key.as_str());
                if let Some(sample) = sample {
                    session.publish(sample, frame.declared_scroll_regions(), key);
                } else {
                    for (_, region) in frame.scroll_regions() {
                        session.remember_retained(region);
                    }
                }
                session.remember_focus(key, frame.modal.as_deref(), &self.memory);
            }
            Some(PreviewSurface::World(world)) => {
                if let Some(sample) = sample {
                    let regions: Vec<_> = world
                        .panels
                        .iter()
                        .flat_map(|(_, frame)| frame.declared_scroll_regions().iter().cloned())
                        .collect();
                    session.publish(sample, &regions, None);
                } else {
                    for (_, frame) in &world.panels {
                        for (_, region) in frame.scroll_regions() {
                            session.remember_retained(region);
                        }
                    }
                }
            }
            Some(PreviewSurface::NativeDialog(frame)) if frame.exit().is_some() => {
                if let Some(sample) = sample {
                    session.publish(sample, &[], None);
                }
            }
            _ => {}
        }
    }

    fn publish(
        &mut self,
        candidate: Option<&Change>,
        scrolled: Option<&PreviewSurface<A::Action>>,
        pointer: Option<[i32; 2]>,
    ) -> Result<String, String> {
        let current = &self.active.local;
        let change = candidate.unwrap_or(&Change::Refresh);
        let previous_focus = match change {
            Change::Activate(index) => Some(*index),
            Change::Refresh | Change::Feedback | Change::Environment => self.focus,
            Change::Remount => None,
        };
        let interaction_revision = current.interaction_revision();
        let bindings_changed = self
            .active
            .frame
            .as_ref()
            .is_none_or(|frame| frame.interaction_revision != interaction_revision);
        let remount = matches!(change, Change::Remount)
            || self
                .active
                .frame
                .as_ref()
                .is_some_and(|frame| frame.window != self.window());
        let restoring = self.publication == Publication::Restoring && !remount;
        let entry_changed = self.publication != Publication::Ready || remount;
        let retained = self
            .active
            .frame
            .as_deref()
            .filter(|frame| !remount && frame.window == self.window() && frame.snapshot());
        let previous = self.active.surface().filter(|_| !entry_changed);
        // A wheel can start, retarget or cancel a flight while its bound rows
        // rebuild. Use that proposal for motion, and the published frame for damage.
        let scrolled = scrolled.filter(|_| !remount);
        let motion_source = scrolled.or(previous);
        let (mut surface, mut damage) = if let Some(frame) = retained {
            (frame.surface.clone(), Damage::None)
        } else if let Some(previous) = previous
            && matches!(change, Change::Feedback)
        {
            (previous.clone(), Damage::None)
        } else {
            current
                .render(
                    self.active.context(&self.shared),
                    // Reconciliation may clone an unchanged declaration. Start
                    // it from the wheel proposal so a cancelled flight stays cancelled.
                    if entry_changed { None } else { motion_source },
                    self.bundle.index(),
                )
                .map_err(|error| error.to_string())?
        };
        let timing = self.timing();
        if entry_changed {
            damage = Damage::Full;
        }
        let same_panel = matches!((previous,&surface),(Some(PreviewSurface::World(old)),PreviewSurface::World(next)) if old.namespaces.get(old.selected)==next.namespaces.get(next.selected));
        let world_hover = match (previous.and_then(PreviewSurface::panel), surface.panel()) {
            (Some(old), Some(next)) if same_panel => {
                self.world_hover.filter(|&hover| match hover {
                    crate::WorldHover::Control(index) => old
                        .target(index)
                        .zip(next.target(index))
                        .is_some_and(|(a, b)| a.area.key == b.area.key),
                    crate::WorldHover::Hint(index) => old
                        .cursor_regions()
                        .get(index)
                        .zip(next.cursor_regions().get(index))
                        .is_some_and(|(a, b)| a.regions == b.regions),
                })
            }
            (None, Some(next)) if restoring => self.active.hover.as_deref().and_then(|key| {
                next.targets()
                    .iter()
                    .find(|hit| hit.area.key.as_str() == key)
                    .map(|hit| crate::WorldHover::Control(hit.id.0))
            }),
            _ => None,
        };
        let old = match previous {
            Some(PreviewSurface::Screen(frame)) if matches!(surface, PreviewSurface::Screen(_)) => {
                Some(frame)
            }
            _ => None,
        };
        let pointer = pointer.filter(|_| {
            old.is_some() || (restoring && matches!(surface, PreviewSurface::Screen(_)))
        });
        let pressed = self.pressed.filter(|&id| {
            match (previous, &surface) {
                (Some(PreviewSurface::Screen(prev)), PreviewSurface::Screen(next)) => {
                    prev.target(id).zip(next.target(id))
                }
                (Some(PreviewSurface::World(prev)), PreviewSurface::World(next)) if same_panel => {
                    prev.active()
                        .and_then(|p| p.target(id))
                        .zip(next.active().and_then(|p| p.target(id)))
                }
                _ => None,
            }
            .is_some_and(|(a, b)| {
                // Losing the drag binding ends the gesture even when the same
                // node still accepts ordinary clicks.
                a.area.key == b.area.key
                    && b.is_actionable()
                    && (a.drag_action.is_none() || b.drag_action.is_some())
            })
        });
        let mut memory = old.map(|_| self.memory.clone()).unwrap_or_default();
        let mut focus = None;
        let mut revision = self.revision;
        let same_map = if let PreviewSurface::Screen(next) = &mut surface {
            if let Some(PreviewSurface::Screen(source)) = motion_source {
                if scrolled.is_some() || current.session().is_none() {
                    next.keep_scroll(self.bundle.index(), source)
                        .map_err(|e| e.to_string())?;
                }
                if source.scrolling() {
                    next.advance_scroll(
                        self.bundle.index(),
                        source,
                        self.visual_time,
                        timing.reduced_motion,
                    )
                    .map_err(|e| e.to_string())?;
                }
                if (scrolled.is_some() || source.scrolling())
                    && let Some(prev) = old
                {
                    damage = next.damage_since(prev);
                }
            }
            if old.is_none()
                && let Some(nav) = current
                    .session()
                    .and_then(forma_runtime::Session::navigation)
            {
                memory.clone_from(&nav.memory);
                let restored =
                    memory.retarget_frame(nav.modal.as_deref(), next, nav.key.as_deref());
                focus = next
                    .requested_focus(None)
                    .or_else(|| restored.and_then(|key| next.focus_by_key(&key)))
                    .or_else(|| next.initial_focus());
            } else {
                focus = memory.reconcile(old, next, previous_focus);
            }
            let hover = pointer.and_then(|[x, y]| next.at(f64::from(x) + 0.5, f64::from(y) + 0.5));
            if next
                .set_interaction(self.bundle.index(), self.visual_time, hover, focus, pressed)
                .map_err(|e| e.to_string())?
                && let Some(prev) = old
            {
                damage = next.damage_since(prev);
            }
            old.is_some_and(|prev| prev.same_input_map(next))
        } else {
            if let (Some(PreviewSurface::World(source_world)), PreviewSurface::World(next_world)) =
                (motion_source, &mut surface)
            {
                for (source, next) in next_world.predecessors(source_world) {
                    next.keep_scroll(self.bundle.index(), source)
                        .map_err(|e| e.to_string())?;
                    if source.scrolling() {
                        next.advance_scroll(
                            self.bundle.index(),
                            source,
                            self.visual_time,
                            timing.reduced_motion,
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    if scrolled.is_some() || source.scrolling() {
                        damage = Damage::Full;
                    }
                }
            }
            match (previous, &mut surface) {
                (Some(PreviewSurface::World(prev)), PreviewSurface::World(next))
                    if same_panel && prev.active().is_some() && next.active().is_some() =>
                {
                    let same = prev.namespaces == next.namespaces
                        && prev
                            .panels
                            .iter()
                            .zip(&next.panels)
                            .all(|((_, a), (_, b))| a.same_input_map(b));
                    let prev = prev.active().ok_or("missing panel")?;
                    let next = next.active_mut().ok_or("missing panel")?;
                    if let Some(patched) = next
                        .with_interaction_from(
                            self.bundle.index(),
                            prev,
                            self.visual_time,
                            world_hover.and_then(crate::WorldHover::control),
                            pressed,
                        )
                        .map_err(|e| e.to_string())?
                    {
                        *next = patched;
                        damage = Damage::Full;
                    }
                    if self.world_hover.and_then(|id| id.marker(prev))
                        != world_hover.and_then(|id| id.marker(next))
                    {
                        damage = Damage::Full;
                    }
                    same
                }
                (Some(PreviewSurface::World(prev)), PreviewSurface::World(next)) => {
                    prev.panels.is_empty() && next.panels.is_empty()
                }
                (None, PreviewSurface::World(next)) if world_hover.is_some() => {
                    let next = next.active_mut().ok_or("missing panel")?;
                    if let Some(patched) = next
                        .with_interaction(
                            self.bundle.index(),
                            self.visual_time,
                            world_hover.and_then(crate::WorldHover::control),
                            pressed,
                        )
                        .map_err(|e| e.to_string())?
                    {
                        *next = patched;
                        damage = Damage::Full;
                    }
                    false
                }
                (Some(PreviewSurface::NativeDialog(prev)), PreviewSurface::NativeDialog(next)) => {
                    prev.exit() == next.exit() && prev.hotspots() == next.hotspots()
                }
                (Some(PreviewSurface::Hud(_)), PreviewSurface::Hud(_)) => true,
                (Some(PreviewSurface::NativeForm(prev)), PreviewSurface::NativeForm(next)) => {
                    prev == next
                }
                _ => false,
            }
        };
        let world_input = current.world_input();
        if !same_map
            || bindings_changed
            || self.active.frame.as_ref().and_then(|f| f.world_input) != world_input
        {
            revision.bump_interaction().map_err(|e| e.to_string())?;
        }
        revision.bump_visual().map_err(|e| e.to_string())?;
        let locale = retained.map_or_else(|| current.content_locale(), |f| f.locale);
        let elapsed = retained.map_or_else(|| current.elapsed(), |f| f.elapsed);
        let background_due = self.background_due();
        let encoded = self.encoder.encode::<A>(
            current,
            self.active.context(&self.shared),
            self.player,
            &surface,
            snapshot::Update {
                reduced_motion: timing.reduced_motion,
                locale,
                next_update: wake_delay(self.visual_time, timing, background_due, &surface),
                damage,
                revision,
                focused: focus,
                feedback: None,
                paused: self.paused,
                host_reduced_motion: self.environment.reduced_motion,
                world_hover,
            },
        )?;
        if entry_changed
            || self.capture.as_ref().is_some_and(
                |capture| !matches!(&surface, PreviewSurface::Screen(hud) if capture.drag.active(hud)),
            )
        {
            self.capture = None;
        }
        self.memory = memory;
        self.focus = focus;
        self.active.pointer = pointer;
        self.world_hover = world_hover;
        self.pressed = pressed;
        self.active.frame = Some(Box::new(PublishedFrame {
            surface,
            window: self.window(),
            interaction_revision,
            world_input,
            downloads: None,
            elapsed,
            locale,
            world_hover,
        }));
        self.commit_snapshot(encoded)
    }

    // Full frames, screen feedback and world feedback publish the same metadata.
    pub(super) fn commit_snapshot(&mut self, encoded: snapshot::Encoded) -> Result<String, String> {
        let frame = self
            .active
            .frame
            .as_deref_mut()
            .ok_or("no published frame")?;
        frame.downloads = (!encoded.downloads.is_empty()).then(|| {
            Box::new(PublishedDownloads {
                items: encoded.downloads,
                local: self.active.local.clone(),
            })
        });
        if self.capture.is_none() && self.pressed.is_none() {
            self.gesture_owner = None;
        }
        self.next_delay = encoded.next_delay;
        self.wheel_chain = None;
        self.revision = encoded.revision;
        self.pair_snapshot(encoded.json)
    }
}
