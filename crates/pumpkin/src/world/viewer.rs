//! The shared runtime owns numeric hit maps and display entities only.
//! Typed bindings are installed by the owning plugin for the same generation.
use super::*;
use forma_model::NodeId;
use forma_runtime::Session;

type Sessions = HashMap<NodeId, Arc<Session>>;

/// One directory per placement. A physical canvas borrows its namespace.
#[derive(Default, Clone)]
pub(crate) struct PanelSessions {
    namespace: NodeId,
    logins: Arc<Mutex<HashMap<Connection, Arc<Sessions>>>>,
}
impl PanelSessions {
    pub(crate) fn scoped(&self, namespace: NodeId) -> Self {
        Self {
            namespace,
            logins: Arc::clone(&self.logins),
        }
    }
    pub(crate) fn snapshot(&self, user: Connection) -> Session {
        lock(&self.logins)
            .get(&user)
            .map_or_else(Session::default, |s| Session::world(Arc::clone(s)))
    }
    pub(crate) fn retain(&self, mut keep: impl FnMut(Connection, &NodeId) -> bool) {
        lock(&self.logins).retain(|user, panels| {
            if panels.keys().any(|id| !keep(*user, id)) {
                Arc::make_mut(panels).retain(|id, _| keep(*user, id));
            }
            !panels.is_empty()
        });
    }
    fn get(&self, user: &Connection) -> Option<Arc<Session>> {
        lock(&self.logins).get(user)?.get(&self.namespace).cloned()
    }
    pub(super) fn remove(&self, user: Connection) {
        let mut logins = lock(&self.logins);
        if let Some(panels) = logins.get_mut(&user)
            && panels.contains_key(&self.namespace)
        {
            Arc::make_mut(panels).remove(&self.namespace);
            if panels.is_empty() {
                logins.remove(&user);
            }
        }
    }
    fn edit<R>(&self, user: Connection, edit: impl FnOnce(&mut Arc<Session>) -> R) -> R {
        let mut logins = lock(&self.logins);
        let panels = Arc::make_mut(logins.entry(user).or_default());
        edit(panels.entry(self.namespace.clone()).or_default())
    }
    fn existing<R>(
        &self,
        user: Connection,
        edit: impl FnOnce(&mut Arc<Session>) -> R,
    ) -> Option<R> {
        let mut logins = lock(&self.logins);
        let panels = Arc::make_mut(logins.get_mut(&user)?);
        Some(edit(panels.get_mut(&self.namespace)?))
    }
}

pub(super) struct Personal {
    pub frame: Arc<WorldPanelFrame<usize>>,
    pub display: Display,
    pub generation: u64,
    hint: Option<(usize, Box<WorldPanelFrame<usize>>)>,
    pressed: bool,
}
impl Personal {
    pub fn has_hint(&self) -> bool {
        self.hint.is_some()
    }
    fn replace(
        &mut self,
        next: Arc<WorldPanelFrame<usize>>,
        plane: Plane,
        preserve: Option<&crate::GlyphIndex>,
    ) -> Result<(), Error> {
        let previous = self.hint.as_ref().map_or(&*self.frame, |(_, frame)| frame);
        let hint = if let (Some(index), Some((target, _))) = (preserve, &self.hint)
            && let Some(old) = self.frame.target(*target)
            && let Some(current) = next
                .targets()
                .iter()
                .find(|hit| hit.area.key == old.area.key)
            && next.has_hover(current.id.0)
        {
            next.with_interaction_from(
                index,
                previous,
                crate::visual_time(),
                Some(current.id.0),
                self.pressed.then_some(current.id.0),
            )?
            .map(|frame| (current.id.0, Box::new(frame)))
        } else {
            None
        };
        self.display.update(
            previous,
            hint.as_ref().map_or(&*next, |(_, frame)| frame),
            plane,
        )?;
        if self.frame.interaction_bounds() != next.interaction_bounds() {
            self.display.reset_interactions();
        }
        self.pressed &= hint.is_some();
        self.hint = hint;
        self.frame = next;
        Ok(())
    }
}

/// A fresh visual sample can arrive between two wheel samples, including before
/// the first pixel has moved. Preserve both the displayed offset and destination.
pub(super) fn carry_scroll(
    next: &mut Arc<WorldPanelFrame<usize>>,
    previous: &WorldPanelFrame<usize>,
    index: &crate::GlyphIndex,
    policy: forma_render::motion::MotionPolicy,
) -> Result<(), Error> {
    if previous
        .scroll_regions()
        .any(|(_, r)| r.offset != r.initial && r.document.is_none() && !r.controlled)
    {
        Arc::make_mut(next).keep_scroll(index, previous)?;
    }
    if previous.scrolling() {
        Arc::make_mut(next).advance_scroll(
            index,
            previous,
            crate::visual_time(),
            policy == forma_render::motion::MotionPolicy::Reduced,
        )?;
    }
    Ok(())
}

impl Panel {
    pub(super) fn current(
        &self,
        user: Connection,
    ) -> (&Arc<WorldPanelFrame<usize>>, &Display, u64) {
        self.personal
            .get(&user)
            .map_or((&self.frame, &self.display, self.generation), |p| {
                (&p.frame, &p.display, p.generation)
            })
    }

    pub(super) fn personalize(&mut self, user: Connection) -> &mut Personal {
        self.personal.entry(user).or_insert_with(|| {
            if let Some(player) = self.viewers.get(&user).and_then(Weak::upgrade) {
                self.display.untrack(&player);
            }
            Personal {
                frame: Arc::clone(&self.frame),
                display: Display::default(),
                generation: self.generation,
                hint: None,
                pressed: false,
            }
        })
    }

    fn needs_private_frame(&self, user: Connection) -> bool {
        self.options
            .sessions
            .get(&user)
            .is_some_and(|s| !s.viewports().is_empty())
    }

    pub(super) fn blur(&mut self, player: &Player, user: Connection) {
        if !self.needs_private_frame(user) {
            self.personal.remove(&user);
        }
        if let Some(p) = self.personal.get_mut(&user) {
            p.display.blur(player);
            if let Some((_, hint)) = &p.hint
                && p.display.update(hint, &p.frame, self.plane).is_ok()
            {
                p.hint = None;
            }
        } else {
            self.display.blur(player);
        }
    }

    pub(super) fn hint(
        &mut self,
        user: Connection,
        target: usize,
        pressed: bool,
        runtime: &Runtime,
    ) -> Result<(), Error> {
        if self
            .personal
            .get(&user)
            .filter(|p| p.pressed == pressed)
            .and_then(|p| p.hint.as_ref())
            .is_some_and(|(id, frame)| *id == target && frame.next_interaction_change().is_none())
        {
            return Ok(());
        }
        let active = self
            .personal
            .get(&user)
            .and_then(|p| p.hint.as_ref())
            .map_or_else(
                || self.current(user).0.as_ref(),
                |(_, frame)| frame.as_ref(),
            );
        let Some(hint) = active.with_interaction(
            &runtime.index,
            crate::visual_time(),
            Some(target),
            pressed.then_some(target),
        )?
        else {
            return Ok(());
        };
        let plane = self.plane;
        let p = self.personalize(user);
        let previous = p.hint.as_ref().map_or(&*p.frame, |(_, frame)| frame);
        p.display.update(previous, &hint, plane)?;
        p.hint = Some((target, Box::new(hint)));
        p.pressed = pressed;
        Ok(())
    }

    pub(super) fn pair(
        &mut self,
        player: &Arc<Player>,
        user: Connection,
        ids: &crate::transport::EntityIds,
        allow: bool,
    ) -> Result<(), Error> {
        let (display, frame) = if let Some(p) = self.personal.get_mut(&user) {
            (
                &mut p.display,
                p.hint.as_ref().map_or(&*p.frame, |(_, frame)| frame),
            )
        } else {
            (&mut self.display, &*self.frame)
        };
        display.track(
            player,
            allow && !frame.targets().is_empty(),
            ids,
            &self.options,
            self.plane,
            frame,
        )
    }

    fn install(
        &mut self,
        user: Connection,
        next: Arc<WorldPanelFrame<usize>>,
        preserve: Option<&crate::GlyphIndex>,
    ) -> Result<u64, Error> {
        let plane = self.plane;
        self.sequence += 1;
        let seq = self.sequence;
        let p = self.personalize(user);
        let keep = preserve.filter(|_| p.frame.same_input_map(&next));
        p.replace(next, plane, keep)?;
        if keep.is_none() {
            p.generation = seq;
        }
        Ok(p.generation)
    }

    pub(super) fn publish(
        &mut self,
        next: Arc<WorldPanelFrame<usize>>,
        rebind: bool,
        index: &crate::GlyphIndex,
    ) -> Result<(), Error> {
        self.display.update(&self.frame, &next, self.plane)?;
        if rebind || !self.frame.same_input_map(&next) {
            self.sequence += 1;
            self.generation = self.sequence;
            if rebind || self.frame.interaction_bounds() != next.interaction_bounds() {
                self.display.reset_interactions();
            }
        }
        self.frame = next;
        // A callback may have allocated only a session identity. It does not
        // need a private drawing once its transient hint expires.
        self.personal.retain(|user, _| {
            self.options
                .sessions
                .get(user)
                .is_some_and(|s| !s.viewports().is_empty())
        });
        for (user, p) in &mut self.personal {
            let mut next = Arc::clone(&self.frame);
            if let Some(session) = self.options.sessions.get(user) {
                Arc::make_mut(&mut next).restore_scroll(index, session.viewports())?;
            }
            carry_scroll(&mut next, &p.frame, index, self.options.motion)?;
            let stable = !rebind && p.frame.same_input_map(&next);
            p.replace(next, self.plane, stable.then_some(index))?;
            if !stable {
                self.sequence += 1;
                p.generation = self.sequence;
            }
        }
        Ok(())
    }

    pub(super) fn restore(
        &mut self,
        user: Connection,
        index: &crate::GlyphIndex,
    ) -> Result<bool, Error> {
        let Some(session) = self
            .options
            .sessions
            .get(&user)
            .filter(|s| !s.viewports().is_empty())
        else {
            return Ok(false);
        };
        let mut next = (*self.frame).clone();
        next.restore_scroll(index, session.viewports())?;
        self.install(user, Arc::new(next), None)?;
        Ok(true)
    }

    pub(super) fn advance_scroll(
        &mut self,
        user: Connection,
        index: &crate::GlyphIndex,
    ) -> Result<(), Error> {
        let frame = self.current(user).0;
        let now = crate::visual_time();
        let cadence = self.options.motion.next(true, None).unwrap_or_default();
        if !frame.declared_scroll_regions().iter().any(|r| {
            r.flight
                .as_ref()
                .is_some_and(|f| now.saturating_sub(f.sampled) >= cadence)
        }) {
            return Ok(());
        }
        let mut next = (**frame).clone();
        next.advance_scroll(
            index,
            frame,
            now,
            self.options.motion == forma_render::motion::MotionPolicy::Reduced,
        )?;
        let next = Arc::new(next);
        {
            self.install(user, Arc::clone(&next), Some(index))?;
            self.options
                .sessions
                .edit(user, |s| remember(Arc::make_mut(s), &next));
        }
        Ok(())
    }

    pub(super) fn apply_wheel(
        &mut self,
        user: Connection,
        point: [i32; 2],
        delta: [i32; 2],
        index: &crate::GlyphIndex,
    ) -> Result<(), Error> {
        let update = self.current(user).0.scrolled_at(
            index,
            point,
            delta,
            (self.options.motion != forma_render::motion::MotionPolicy::Reduced)
                .then(crate::visual_time),
        )?;
        if let Some(frame) = update.frame {
            self.install_wheel(user, &Arc::new(frame), false)?;
        }
        Ok(())
    }

    fn install_wheel(
        &mut self,
        user: Connection,
        frame: &Arc<WorldPanelFrame<usize>>,
        managed: bool,
    ) -> Result<(), Error> {
        self.install(user, Arc::clone(frame), None)?;
        if !managed {
            self.options
                .sessions
                .edit(user, |s| remember(Arc::make_mut(s), frame));
        }
        Ok(())
    }
}
fn remember(session: &mut Session, frame: &WorldPanelFrame<usize>) {
    for (_, r) in frame.scroll_regions() {
        session.remember_retained(r);
    }
}

fn published(
    session: &mut Arc<Session>,
    frame: &WorldPanelFrame<usize>,
    sample: forma_runtime::SessionSample,
) {
    if !session.locals().is_empty()
        || session.has_pending_requests()
        || !session.diagnostics().is_empty()
        || !session.viewports().is_empty()
        || !frame.declared_scroll_regions().is_empty()
    {
        Arc::make_mut(session).publish_panels(sample, std::iter::once(frame));
    }
}

impl Panels {
    pub(crate) fn wheel_frame(
        &self,
        id: WorldId,
        user: Connection,
        generation: u64,
    ) -> Result<(Arc<WorldPanelFrame<usize>>, bool), Error> {
        let slot = self.get(id)?;
        let panel = lock(&slot);
        let (frame, _, current) = panel.current(user);
        if !panel.viewers.contains_key(&user) || current != generation {
            return Err(Error::Expired);
        }
        Ok((
            Arc::clone(frame),
            panel.options.motion != forma_render::motion::MotionPolicy::Reduced,
        ))
    }

    pub(crate) fn commit_wheel(
        &self,
        id: WorldId,
        user: Connection,
        previous: &Arc<WorldPanelFrame<usize>>,
        next: &Arc<WorldPanelFrame<usize>>,
        managed: bool,
    ) -> Result<(), Error> {
        let slot = self.get(id)?;
        let mut panel = lock(&slot);
        if !panel.viewers.contains_key(&user) || !Arc::ptr_eq(panel.current(user).0, previous) {
            return Err(Error::Expired);
        }
        panel.install_wheel(user, next, managed)
    }

    // Leaving range preserves the session. A later grant, even for the same
    // login, must never inherit a timer belonging to the revoked session.
    pub(crate) fn timer_session(
        &self,
        id: WorldId,
        user: Connection,
        expected: forma_model::SessionId,
    ) -> Option<Arc<Session>> {
        let slot = self.get(id).ok()?;
        let panel = lock(&slot);
        let current = panel.options.sessions.get(&user)?;
        (current.id() == expected
            && panel.options.audience.allows(user.player)
            && panel.options.operators.allows(user.player))
        .then_some(current)
    }

    // A hidden panel can be restored before the display tracker pairs it again.
    // Only the trusted scene driver may read this state without a live pairing.
    #[cfg(test)]
    pub(crate) fn saved_session(&self, id: WorldId, user: Connection) -> Option<Arc<Session>> {
        let slot = self.get(id).ok()?;
        let panel = lock(&slot);
        if panel.options.login != Some(user) {
            return None;
        }
        panel.options.sessions.get(&user)
    }
    pub(crate) fn acknowledge(
        &self,
        id: WorldId,
        user: Connection,
        sample: forma_runtime::SessionSample,
    ) -> Result<(), Error> {
        let slot = self.get(id)?;
        let panel = lock(&slot);
        if panel.options.login != Some(user) {
            return Err(Error::Expired);
        }
        let frame = Arc::clone(panel.current(user).0);
        panel
            .options
            .sessions
            .existing(user, |s| published(s, &frame, sample));
        Ok(())
    }

    pub fn session(&self, id: WorldId, user: Connection) -> Result<Option<Arc<Session>>, Error> {
        let slot = self.get(id)?;
        let panel = lock(&slot);
        if !panel.viewers.contains_key(&user) {
            return Err(Error::Expired);
        }
        {
            if let Some(session) = panel.options.sessions.get(&user) {
                return Ok(Some(session));
            }
            let mut session = Arc::<Session>::default();
            let sample = session.sample_requests();
            published(&mut session, panel.current(user).0, sample);
            panel
                .options
                .sessions
                .edit(user, |s| *s = Arc::clone(&session));
            Ok(Some(session))
        }
    }
    pub fn save(
        &self,
        id: WorldId,
        user: Connection,
        expected: &Arc<Session>,
        session: Arc<Session>,
    ) -> Result<(), Error> {
        let slot = self.get(id)?;
        let panel = lock(&slot);
        if !panel.options.audience.allows(user.player) {
            return Err(Error::Expired);
        }
        panel
            .options
            .sessions
            .existing(user, |previous| {
                if !Arc::ptr_eq(previous, expected) {
                    return Err(Error::Expired);
                }
                *previous = session;
                Ok(())
            })
            .ok_or(Error::Expired)?
    }
    /// Route a terminal sample only to viewers displaying the corresponding bindings.
    /// Normal input validation checks the generation and operator permissions on dispatch.
    pub fn animation_recipients(&self, id: WorldId, mut emit: impl FnMut(&Weak<Player>, u64)) {
        let Ok(slot) = self.get(id) else { return };
        let panel = lock(&slot);
        for (&user, player) in &panel.viewers {
            emit(player, panel.current(user).2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forma_model::{Node, Profile, ScrollAxis};
    use forma_render::{Atlas, Engine};

    #[test]
    fn logical_sessions_survive_canvas_replacement_and_isolate_logins() {
        let directory = PanelSessions::default();
        let user = Connection {
            player: uuid::Uuid::nil(),
            id: 1,
        };
        let namespace = NodeId::new("left");
        let first = directory.scoped(namespace.clone());
        let id = first.edit(user, |s| s.id());
        let snapshot = directory.snapshot(user);
        assert!(directory.scoped(namespace.clone()).get(&user).unwrap().id() == id);
        assert!(directory.scoped(NodeId::new("right")).get(&user).is_none());
        assert!(first.get(&Connection { id: 2, ..user }).is_none());
        directory.retain(|_, _| false);
        assert!(first.get(&user).is_none());
        assert!(snapshot.panel(&namespace).unwrap().id() == id);
        assert!(first.edit(user, |s| s.id()) != id);
    }
    fn panel() -> (Panel, Atlas) {
        let options = Options {
            gate: None,
            sessions: Default::default(),
            login: None,
            roll: 0.,
            opacity: 255,
            interpolation: 0,
            world: Weak::new(),
            position: Point::new(0., 0., 0.),
            width: 4.,
            yaw: 0.,
            pitch: 0.,
            distance: 12.,
            reach: None,
            facing: Facing::Fixed,
            audience: Audience::All,
            operators: Audience::All,
            interactive: true,
            motion: forma_render::motion::MotionPolicy::Economy,
            cursor_palette: Default::default(),
            shown: true,
        };
        let mut atlas = Atlas::default();
        let profile = Profile::new(180, 100);
        let frame = WorldPanelFrame::compile(
            &Engine::default(),
            &mut atlas,
            profile,
            Node::stack("rows")
                .size(120, 60)
                .scrollable(ScrollAxis::Vertical)
                .child(Node::new("body").size(120, 220).on_click(1)),
        )
        .unwrap();
        atlas.seal();
        (
            Panel {
                plane: Plane::new(&options, profile).unwrap(),
                options,
                frame: Arc::new(frame),
                sequence: 1,
                generation: 1,
                personal: HashMap::new(),
                display: Display::default(),
                viewers: HashMap::new(),
            },
            atlas,
        )
    }
    fn offset(p: &Panel, user: Connection) -> i32 {
        p.current(user).0.scroll_regions().next().unwrap().1.offset[1]
    }

    #[test]
    fn independent_views_detach_only_on_write() {
        let a = Connection {
            player: Uuid::nil(),
            id: 1,
        };
        let b = Connection {
            player: Uuid::nil(),
            id: 2,
        };
        {
            let (mut p, atlas) = panel();
            assert!(Arc::ptr_eq(p.current(a).0, p.current(b).0));
            p.apply_wheel(a, [4, 4], [0, 24], atlas.index()).unwrap();
            assert_eq!(offset(&p, a), 24);
            {
                assert_eq!(offset(&p, b), 0);
                assert_ne!(p.current(a).2, p.current(b).2);
                p.detach(a);
                assert!(p.personal.is_empty());
                assert!(!p.restore(b, atlas.index()).unwrap());
                assert!(p.restore(a, atlas.index()).unwrap());
                assert_eq!(offset(&p, a), 24);
                p.options.audience = Audience::Only(Arc::default());
                p.detach(a);
                assert!(p.options.sessions.get(&a).is_none() && p.personal.is_empty());
            }
        }
    }
    #[test]
    fn private_grid_membership_survives_relocation_and_expires_on_removal() {
        let user = Connection {
            player: Uuid::nil(),
            id: 1,
        };
        let other = Connection { id: 2, ..user };
        let panels = Panels::default();
        let mut grid = lock(&panels.0);
        let mut eye = None;
        for (i, owner) in [None, Some(user), Some(other)].into_iter().enumerate() {
            let (mut panel, _atlas) = panel();
            panel.options.login = owner;
            let region = Region::new(Uuid::nil(), panel.plane, 20.);
            let next = Region::new(Uuid::nil(), panel.plane, 90.);
            eye = Some(panel.plane.origin);
            let id = WorldId(i as _);
            grid.insert(id, panel, region);
            grid.relocate(id, next).unwrap();
        }
        let mut found = Vec::new();
        grid.candidates(user, Uuid::nil(), eye.unwrap(), &mut found);
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|(id, _)| *id != WorldId(2)));
        grid.remove(WorldId(1));
        assert_eq!(grid.slots(user).len(), 1);
        assert_eq!(grid.slots(other).len(), 2);
    }
    #[test]
    fn timer_requires_the_original_authorized_session_even_after_regrant() {
        let (mut panel, _atlas) = panel();
        let user = Connection {
            player: Uuid::nil(),
            id: 1,
        };
        let id = WorldId(3);
        panel.viewers.insert(user, Weak::new());
        let region = Region::new(Uuid::nil(), panel.plane, 20.);
        let panels = Panels::default();
        lock(&panels.0).insert(id, panel, region);
        let original = panels.session(id, user).unwrap().unwrap().id();
        let slot = panels.get(id).unwrap();
        lock(&slot).detach(user);
        assert!(panels.timer_session(id, user, original).is_some());
        {
            let mut panel = lock(&slot);
            panel.options.audience = Audience::only([]);
            panel.detach(user);
            panel.options.audience = Audience::All;
            panel.viewers.insert(user, Weak::new());
        }
        let replacement = panels.session(id, user).unwrap().unwrap().id();
        assert!(panels.timer_session(id, user, original).is_none());
        assert!(panels.timer_session(id, user, replacement).is_some());
        lock(&slot).options.operators = Audience::only([]);
        assert!(panels.timer_session(id, user, replacement).is_none());
    }

    #[test]
    fn a_session_identity_does_not_pin_a_private_display_or_overwrite_more_recent_input() {
        let (mut panel, atlas) = panel();
        let user = Connection {
            player: Uuid::nil(),
            id: 7,
        };
        let id = WorldId(3);
        panel.viewers.insert(user, Weak::new());
        let region = Region::new(Uuid::nil(), panel.plane, 20.);
        let panels = Panels::default();
        lock(&panels.0).insert(id, panel, region);
        let previous = panels.session(id, user).unwrap().unwrap();
        let slot = panels.get(id).unwrap();
        {
            let mut p = lock(&slot);
            p.personalize(user);
            let frame = Arc::clone(&p.frame);
            p.publish(frame, false, atlas.index()).unwrap();
            assert!(p.personal.is_empty());
            p.apply_wheel(user, [4, 4], [0, 24], atlas.index()).unwrap();
        }
        assert!(panels.save(id, user, &previous, Arc::default()).is_err());
        assert_eq!(
            lock(&slot).options.sessions.get(&user).unwrap().viewports()["rows"].offset,
            [0, 24]
        );
    }

    #[test]
    fn world_redraw_keeps_wheel_destination_before_the_first_sample() {
        use forma_model::{Motion, ScrollBehavior};
        use forma_render::motion::MotionPolicy;
        let mut atlas = Atlas::default();
        let mut compile = |behavior| {
            Arc::new(
                WorldPanelFrame::compile(
                    &Engine::default(),
                    &mut atlas,
                    Profile::new(180, 100),
                    Node::stack("rows")
                        .size(120, 60)
                        .scrollable(ScrollAxis::Vertical)
                        .scroll_behavior(behavior)
                        .child(Node::new("body").size(120, 220).on_click(1usize)),
                )
                .unwrap(),
            )
        };
        let base = compile(ScrollBehavior::Smooth(Motion::new().duration_ms(5000)));
        let mut local = compile(ScrollBehavior::Immediate);
        atlas.seal();
        let moving = base
            .scrolled_at(atlas.index(), [5, 5], [0, 24], Some(crate::visual_time()))
            .unwrap()
            .frame
            .unwrap();
        let mut redraw = Arc::clone(&base);
        carry_scroll(&mut redraw, &moving, atlas.index(), MotionPolicy::Tick).unwrap();
        assert!(redraw.scrolling());
        assert_eq!(redraw.declared_scroll_regions()[0].destination(), [0, 24]);
        // A viewer preference can settle the declaration without changing panel cadence.
        carry_scroll(&mut local, &redraw, atlas.index(), MotionPolicy::Tick).unwrap();
        assert!(!local.scrolling());
        assert_eq!(local.declared_scroll_regions()[0].offset, [0, 24]);
        let mut still = Arc::clone(&base);
        carry_scroll(&mut still, &redraw, atlas.index(), MotionPolicy::Reduced).unwrap();
        assert!(!still.scrolling());
        assert_eq!(still.declared_scroll_regions()[0].offset, [0, 24]);
        assert!(!base.scrolling());
    }

    #[test]
    fn terminal_sample_uses_the_published_generation_and_skips_detached_users() {
        let (mut panel, _) = panel();
        let user = Connection {
            player: Uuid::nil(),
            id: 4,
        };
        let id = WorldId(3);
        panel.viewers.insert(user, Weak::new());
        panel.personalize(user).generation = 17;
        let region = Region::new(Uuid::nil(), panel.plane, 20.);
        let panels = Panels::default();
        lock(&panels.0).insert(id, panel, region);
        let mut seen = vec![];
        panels.animation_recipients(id, |_, generation| seen.push(generation));
        lock(&panels.get(id).unwrap()).detach(user);
        panels.animation_recipients(id, |_, generation| seen.push(generation));
        assert_eq!(seen, [17]);
    }

    #[test]
    fn visual_panel_ticks_leave_requests_for_the_pending_declaration() {
        let (mut panel, atlas) = panel();
        let user = Connection {
            player: Uuid::nil(),
            id: 6,
        };
        let id = WorldId(3);
        panel.viewers.insert(user, Weak::new());
        let frame = Arc::clone(&panel.frame);
        let mut session = Session::default();
        session.scroll_by(forma_model::NodeId::new("rows"), [0, 20]);
        let session = Arc::new(session);
        panel
            .options
            .sessions
            .edit(user, |s| *s = Arc::clone(&session));
        let region = Region::new(Uuid::nil(), panel.plane, 20.);
        let panels = Panels::default();
        lock(&panels.0).insert(id, panel, region);
        let slot = panels.get(id).unwrap();
        lock(&slot).options.login = Some(user);
        panels.update(id, frame, false, atlas.index()).unwrap();
        assert!(
            lock(&slot)
                .options
                .sessions
                .get(&user)
                .unwrap()
                .has_pending_requests()
        );
        let other = Connection { id: 7, ..user };
        assert!(panels.saved_session(id, other).is_none());
        assert!(
            panels
                .acknowledge(id, other, session.sample_requests())
                .is_err()
        );
        assert!(
            lock(&slot)
                .options
                .sessions
                .get(&user)
                .unwrap()
                .has_pending_requests()
        );
        panels
            .acknowledge(id, user, session.sample_requests())
            .unwrap();
        assert!(
            !lock(&slot)
                .options
                .sessions
                .get(&user)
                .unwrap()
                .has_pending_requests()
        );
        panels.remove(id);
        assert!(
            panels
                .acknowledge(id, user, session.sample_requests())
                .is_err()
        );
    }
}
