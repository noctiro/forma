use super::*;
use forma_motion::{AnimationCommand, AnimationOutcome};
use std::collections::{HashMap, HashSet};

/// A slot and its incarnation, scoped to one spatial instance.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct SpatialId(u32, u32);

/// Parent-first declaration for one update.
#[derive(Clone, Copy, Debug)]
pub struct Placement<'a> {
    /// Earlier index in this batch.
    pub parent: Option<usize>,
    /// Sibling key. Unkeyed children match by ordinal.
    pub key: Option<&'a str>,
    /// Overrides sibling matching across parents.
    pub identity: Option<&'a str>,
    /// Placement supplied by the parent layout, before local properties.
    pub layout: Transform3,
    /// Transition of the layout placement, independent of local properties.
    pub layout_transition: Motion,
    /// Target frame relative to the layout placement.
    pub local: Transform3,
    /// Local point whose trajectory follows the property transition.
    pub pivot: [f64; 3],
    /// Animate target changes from the current sample.
    pub transition: Motion,
    /// Relative motion applied after the target frame.
    pub animation: Option<&'a Animation3>,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
enum Key {
    Global(String),
    Child(Option<SpatialId>, Option<String>, usize),
}
#[derive(Clone)]
struct Track {
    pivot: DVec3,
    start: Duration,
    from: Transform3,
    target: Transform3,
    motion: Motion,
}
#[derive(Clone)]
struct Clip {
    start: Duration,
    offset: Duration,
    paused: bool,
    cancelled: bool,
    emitted: bool,
    generation: u64,
    animation: Animation3,
    pose: Transform3,
    done: bool,
}

impl Clip {
    fn elapsed(&self, now: Duration) -> Duration {
        if self.paused || self.cancelled {
            self.offset
        } else {
            self.offset.saturating_add(now.saturating_sub(self.start))
        }
    }
    fn deadline(&self) -> Option<Duration> {
        if self.emitted {
            return None;
        }
        if self.cancelled || self.offset >= self.animation.duration() {
            return Some(self.start);
        }
        if self.paused {
            return None;
        }
        self.start
            .checked_add(self.animation.duration().checked_sub(self.offset)?)
    }
    fn control(&mut self, command: AnimationCommand, now: Duration) -> Result<(), Invalid> {
        use AnimationCommand as C;
        let duration = self.animation.duration();
        let elapsed = self.elapsed(now).min(duration);
        match command {
            C::Replay => {
                self.generation = self.generation.checked_add(1).ok_or(Invalid)?;
                self.emitted = false;
                self.cancelled = false;
                self.paused = false;
                self.offset = Duration::ZERO;
            }
            C::Seek(time) => {
                self.offset = time.min(duration);
                self.cancelled = false;
            }
            C::Pause if !self.cancelled => {
                self.paused = true;
                self.offset = elapsed;
            }
            C::Resume if self.paused => {
                self.paused = false;
                self.offset = elapsed;
            }
            C::Finish if !self.cancelled => {
                self.offset = duration;
                self.paused = false;
            }
            C::Cancel => {
                self.cancelled = true;
                self.paused = false;
                self.offset = Duration::ZERO;
            }
            _ => return Ok(()),
        }
        self.start = now;
        // Schedule one sample for the new pose, including a paused seek.
        self.done = false;
        Ok(())
    }
}

#[derive(Default, Clone)]
struct Channel {
    poses: Vec<Transform3>,
    tracks: HashMap<SpatialId, Track>,
}
impl Channel {
    fn target(&self, id: SpatialId) -> Transform3 {
        self.tracks
            .get(&id)
            .map_or(self.poses[id.0 as usize], |t| t.target)
    }
    fn retarget(
        &mut self,
        id: SpatialId,
        target: Transform3,
        motion: Motion,
        now: Duration,
        from: Option<Transform3>,
    ) {
        if from.is_none() && self.target(id) == target {
            return;
        }
        let pose = &mut self.poses[id.0 as usize];
        let start = from.unwrap_or(*pose);
        if motion.duration_ms == 0 || start == target {
            *pose = target;
            self.tracks.remove(&id);
        } else {
            *pose = start;
            self.tracks.insert(
                id,
                Track {
                    pivot: DVec3::ZERO,
                    start: now,
                    from: start,
                    target,
                    motion,
                },
            );
        }
    }
    fn sample(&self, id: SpatialId, now: Duration) -> Result<(Transform3, bool), Invalid> {
        let Some(track) = self.tracks.get(&id) else {
            return Ok((self.poses[id.0 as usize], false));
        };
        let (progress, done) = track.motion.sample(now.saturating_sub(track.start));
        if done {
            return Ok((track.target, true));
        }
        let mut pose = track.from.interpolate(track.target, progress)?;
        if track.pivot != DVec3::ZERO {
            // Keep the pivot on its own path while rotation and scale change.
            let point = track
                .from
                .point(track.pivot)
                .lerp_monotonic(track.target.point(track.pivot), progress);
            pose = Transform3::checked(
                point - pose.rotation * (track.pivot * pose.scale),
                pose.rotation,
                pose.scale,
            )?;
        }
        Ok((pose, false))
    }
    fn commit(&mut self, id: SpatialId, (pose, done): (Transform3, bool)) -> bool {
        self.poses[id.0 as usize] = pose;
        if done {
            self.tracks.remove(&id);
        }
        done
    }
    fn project(&mut self, id: SpatialId, source: &Self, old: SpatialId) -> Result<(), Invalid> {
        if self.target(id) != source.target(old) {
            return Err(Invalid);
        }
        self.poses[id.0 as usize] = source.poses[old.0 as usize];
        if let Some(track) = source.tracks.get(&old) {
            self.tracks.insert(id, track.clone());
        } else {
            self.tracks.remove(&id);
        }
        Ok(())
    }
}
#[derive(Clone)]
struct Sample {
    id: SpatialId,
    local: (Transform3, bool),
    layout: (Transform3, bool),
    world: Transform3,
    clip: Option<(Transform3, bool)>,
}

/// Dense traversal order, with stable handles independent of that order.
#[derive(Default, Clone)]
pub struct SpatialInstance {
    order: Vec<SpatialId>,
    positions: Vec<u32>,
    remap: Vec<Option<usize>>,
    parents: Vec<Option<SpatialId>>,
    slots: Vec<u32>,
    free: Vec<u32>,
    keys: HashMap<Key, SpatialId>,
    world: Vec<Transform3>,
    local: Channel,
    layout: Channel,
    clips: HashMap<SpatialId, Clip>,
    // Only active tracks and their descendants participate in a sample.
    // The optional index points into the same parent-first schedule.
    schedule: Vec<(SpatialId, Option<usize>)>,
    scratch: Vec<Sample>,
    dirty: Vec<SpatialId>,
}
impl SpatialInstance {
    /// Whether a node or one of its parents has an active spatial track.
    pub fn moving(&self, id: SpatialId) -> bool {
        if self.schedule.is_empty() || self.pose(id).is_none() {
            return false;
        }
        let mut current = Some(id);
        while let Some(node) = current {
            if self.local.tracks.contains_key(&node)
                || self.layout.tracks.contains_key(&node)
                || self.clips.get(&node).is_some_and(|c| !c.done)
            {
                return true;
            }
            current = self.parents[node.0 as usize];
        }
        false
    }

    /// Current parent-first order.
    pub fn ids(&self) -> &[SpatialId] {
        &self.order
    }
    /// Resolve a live handle to its current declaration position.
    pub fn index_of(&self, id: SpatialId) -> Option<usize> {
        let index = *self.positions.get(id.0 as usize)? as usize;
        (self.order.get(index) == Some(&id)).then_some(index)
    }
    /// Latest sample, or none for a stale handle.
    pub fn pose(&self, id: SpatialId) -> Option<Transform3> {
        let i = id.0 as usize;
        (self.slots.get(i) == Some(&id.1) && id.1 % 2 == 1).then(|| self.world[i])
    }
    /// Reconcile atomically. Removed slots cannot match newly inserted nodes.
    /// # Errors
    /// Rejects duplicate keys, invalid parents and unrepresentable transforms.
    pub fn reconcile(&mut self, nodes: &[Placement<'_>], now: Duration) -> Result<(), Invalid> {
        *self = self.reconciled(nodes, now)?;
        Ok(())
    }
    /// Stage a replacement without mutating an already published snapshot.
    /// # Errors
    /// Rejects invalid hierarchy, identity or geometry.
    pub fn reconciled(&self, nodes: &[Placement<'_>], now: Duration) -> Result<Self, Invalid> {
        // Cross-parent identities override matching, but never make ambiguous
        // sibling keys valid (including a mix of keyed and global nodes).
        if nodes
            .iter()
            .any(|n| n.identity.is_some() && n.key.is_some())
        {
            let mut siblings = HashSet::new();
            for n in nodes {
                if let Some(key) = n.key
                    && !siblings.insert((n.parent, key))
                {
                    return Err(Invalid);
                }
            }
        }
        // Keep the published identity table borrowed. Reconciliation replaces
        // the traversal and keys in full, so copying their strings is wasted.
        let mut next = Self {
            order: Vec::with_capacity(nodes.len()),
            keys: HashMap::with_capacity(nodes.len()),
            parents: self.parents.clone(),
            slots: self.slots.clone(),
            free: self.free.clone(),
            world: self.world.clone(),
            local: self.local.clone(),
            layout: self.layout.clone(),
            clips: self.clips.clone(),
            schedule: self.schedule.clone(),
            ..Self::default()
        };
        if self.is_active() {
            next.order.extend_from_slice(&self.order);
            next.sample_changed(now)?;
            next.order.clear();
        }
        let old = &self.keys;
        let mut counts = vec![0; nodes.len() + 1];
        for node in nodes {
            let parent = match node.parent {
                Some(p) => Some(*next.order.get(p).ok_or(Invalid)?),
                None => None,
            };
            let count = &mut counts[node.parent.unwrap_or(nodes.len())];
            let index = *count;
            *count += 1;
            let key = if let Some(name) = node.identity {
                Key::Global(name.into())
            } else {
                Key::Child(
                    parent,
                    node.key.map(String::from),
                    if node.key.is_none() { index } else { 0 },
                )
            };
            let base = parent.map_or(Transform3::IDENTITY, |p| next.world[p.0 as usize]);
            let id = if let Some(&id) = old.get(&key) {
                let i = id.0 as usize;
                let moved = next.parents[i] != parent;
                // Rebase the current pose once on reparenting. Preserve an
                // in-flight property track when the layout owns the move.
                let from = if moved {
                    let current = base.inverse()?.compose(next.world[i])?;
                    Some(if let Some(clip) = next.clips.get(&id) {
                        current.compose(clip.pose.inverse()?)?
                    } else {
                        current
                    })
                } else {
                    None
                };
                let layout_move = node.layout_transition.duration_ms > 0;
                if layout_move {
                    next.local
                        .retarget(id, node.local, node.transition, now, None);
                    let layout_from = from
                        .map(|pose| pose.compose(next.local.poses[i].inverse()?))
                        .transpose()?;
                    next.layout
                        .retarget(id, node.layout, node.layout_transition, now, layout_from);
                } else {
                    next.layout.retarget(
                        id,
                        node.layout,
                        node.layout_transition,
                        now,
                        from.map(|_| node.layout),
                    );
                    let local_from = from
                        .map(|pose| node.layout.inverse()?.compose(pose))
                        .transpose()?;
                    next.local
                        .retarget(id, node.local, node.transition, now, local_from);
                }
                id
            } else {
                let slot = if let Some(slot) = next.free.pop() {
                    slot
                } else {
                    let slot = u32::try_from(next.slots.len()).map_err(|_| Invalid)?;
                    next.slots.push(0);
                    next.parents.push(None);
                    next.local.poses.push(node.local);
                    next.layout.poses.push(node.layout);
                    next.world.push(base);
                    slot
                };
                let i = slot as usize;
                next.slots[i] = next.slots[i].checked_add(1).ok_or(Invalid)?;
                next.local.poses[i] = node.local;
                next.layout.poses[i] = node.layout;
                SpatialId(slot, next.slots[i])
            };
            if let Some(track) = next.local.tracks.get_mut(&id) {
                track.pivot = node.pivot.into();
                if !track.pivot.is_finite() {
                    return Err(Invalid);
                }
            }
            if next.keys.insert(key, id).is_some() {
                return Err(Invalid);
            }
            let i = id.0 as usize;
            next.parents[i] = parent;
            let mut world = base
                .compose(next.layout.poses[i])?
                .compose(next.local.poses[i])?;
            if let Some(animation) = node.animation {
                if next
                    .clips
                    .get(&id)
                    .is_none_or(|c| &c.animation != animation)
                {
                    animation.sample(animation.duration())?;
                    next.clips.insert(
                        id,
                        Clip {
                            start: now,
                            offset: Duration::ZERO,
                            paused: false,
                            cancelled: false,
                            emitted: false,
                            generation: next.clips.get(&id).map_or(Ok(1), |clip| {
                                clip.generation.checked_add(1).ok_or(Invalid)
                            })?,
                            animation: animation.clone(),
                            pose: animation.sample(Duration::ZERO)?,
                            done: animation.duration().is_zero(),
                        },
                    );
                }
                world = world.compose(next.clips[&id].pose)?;
            } else {
                next.clips.remove(&id);
            }
            next.world[i] = world;
            next.order.push(id);
        }
        for (key, &id) in old {
            if !next.keys.contains_key(key) {
                next.local.tracks.remove(&id);
                next.layout.tracks.remove(&id);
                next.clips.remove(&id);
                let generation = &mut next.slots[id.0 as usize];
                *generation = generation.checked_add(1).ok_or(Invalid)?;
                next.free.push(id.0);
            }
        }
        next.positions.resize(next.slots.len(), 0);
        for (index, id) in next.order.iter().enumerate() {
            next.positions[id.0 as usize] = u32::try_from(index).map_err(|_| Invalid)?;
        }
        next.schedule_motion();
        Ok(next)
    }
    /// Project local playback into a composed hierarchy, preserving its handles.
    /// Each source index addresses the declaration order of its own scope.
    /// # Errors
    /// Rejects inconsistent targets, invalid indices and non-finite poses.
    pub fn with_motion(
        mut self,
        sources: &[(&Self, usize)],
        now: Duration,
    ) -> Result<Self, Invalid> {
        if sources.len() != self.order.len() {
            return Err(Invalid);
        }
        for (&id, &(source, index)) in self.order.iter().zip(sources) {
            let old = *source.order.get(index).ok_or(Invalid)?;
            let i = id.0 as usize;
            // Project only equivalent channels. Personal layout and explicit
            // observer clips keep their own retained tracks.
            if self.local.target(id) == source.local.target(old) {
                self.local.project(id, &source.local, old)?;
            }
            if !self.layout.tracks.contains_key(&id)
                && self.layout.target(id) == source.layout.target(old)
            {
                self.layout.project(id, &source.layout, old)?;
            }
            let base = self.parents[i].map_or(Transform3::IDENTITY, |p| self.world[p.0 as usize]);
            let mut world = base
                .compose(self.layout.poses[i])?
                .compose(self.local.poses[i])?;
            if let Some(clip) = self.clips.get_mut(&id) {
                if let Some(shared) = source.clips.get(&old)
                    && clip.animation == shared.animation
                {
                    clip.clone_from(shared);
                }
                world = world.compose(clip.pose)?;
            }
            self.world[i] = world;
        }
        self.schedule_motion();
        self.sample_changed(now)?;
        Ok(self)
    }
    /// Start visual entrances from sampled world poses. Input is in parent-first order.
    /// The caller stages this on an unpublished instance.
    /// # Errors
    /// Rejects stale, repeated or out-of-order nodes and non-invertible transforms.
    pub fn enter(
        &mut self,
        origins: &[(SpatialId, Transform3, Motion)],
        now: Duration,
    ) -> Result<(), Invalid> {
        let mut pending = origins.iter().peekable();
        let mut started = false;
        for &id in &self.order {
            let Some(&&(next, origin, motion)) = pending.peek() else {
                break;
            };
            if !started && next != id {
                continue;
            }
            let i = id.0 as usize;
            let parent = self.parents[i].map_or(Transform3::IDENTITY, |p| self.world[p.0 as usize]);
            let mut local = self.local.poses[i];
            if let Some(clip) = self.clips.get(&id) {
                local = local.compose(clip.pose)?;
            }
            if next == id {
                let from = parent
                    .inverse()?
                    .compose(origin)?
                    .compose(local.inverse()?)?;
                self.layout
                    .retarget(id, self.layout.target(id), motion, now, Some(from));
                pending.next();
                started = true;
            }
            // Descendant origins are absolute. Rebase them against the entering
            // parent, including any intermediate nodes without their own entrance.
            if pending.peek().is_some() {
                self.world[i] = parent.compose(self.layout.poses[i])?.compose(local)?;
            }
        }
        if pending.next().is_some() {
            return Err(Invalid);
        }
        self.schedule_motion();
        self.sample_changed(now)?;
        Ok(())
    }

    fn schedule_motion(&mut self) {
        self.schedule.clear();
        if self.local.tracks.is_empty()
            && self.layout.tracks.is_empty()
            && self.clips.values().all(|clip| clip.done)
        {
            return;
        }
        let mut indices = vec![None; self.slots.len()];
        for &id in &self.order {
            let i = id.0 as usize;
            let parent = self.parents[i].and_then(|p| indices[p.0 as usize]);
            if parent.is_some()
                || self.local.tracks.contains_key(&id)
                || self.layout.tracks.contains_key(&id)
                || self.clips.get(&id).is_some_and(|c| !c.done)
            {
                indices[i] = Some(self.schedule.len());
                self.schedule.push((id, parent));
            }
        }
    }
    /// Stage playback changes on a logical clip. The next sample projects
    /// the new pose into this node and its descendants.
    /// # Errors
    /// Rejects a stale node or an exhausted playback generation.
    pub fn control(
        &mut self,
        id: SpatialId,
        command: AnimationCommand,
        now: Duration,
    ) -> Result<(), Invalid> {
        self.clips
            .get_mut(&id)
            .ok_or(Invalid)?
            .control(command, now)?;
        self.schedule_motion();
        Ok(())
    }
    /// Earliest terminal sample for this playback, even with no viewers.
    pub fn deadline(&self, id: SpatialId) -> Option<Duration> {
        self.clips.get(&id)?.deadline()
    }
    /// Take the terminal event once for this node and playback generation.
    pub fn take_outcome(
        &mut self,
        id: SpatialId,
        now: Duration,
    ) -> Option<(u64, AnimationOutcome)> {
        let clip = self.clips.get_mut(&id)?;
        if clip.deadline()? > now {
            return None;
        }
        clip.emitted = true;
        Some((
            clip.generation,
            if clip.cancelled {
                AnimationOutcome::Cancelled
            } else {
                AnimationOutcome::Finished
            },
        ))
    }
    /// Whether sampling can change any pose.
    pub fn is_active(&self) -> bool {
        !self.schedule.is_empty()
    }
    /// Advance active tracks and propagate changed ancestors. Idle calls allocate nothing.
    /// # Errors
    /// Rejects an unrepresentable sample without publishing partial poses.
    pub fn sample(&mut self, now: Duration) -> Result<Vec<SpatialId>, Invalid> {
        Ok(self.sample_changed(now)?.to_vec())
    }

    /// Changed poses from the latest successful sample.
    pub fn changed(&self) -> &[SpatialId] {
        &self.dirty
    }

    /// Sample into retained scratch buffers. The returned slice lives until
    /// the next mutation, so multiple recipients can consume the same delta.
    /// # Errors
    /// An invalid transform leaves all published poses unchanged.
    pub fn sample_changed(&mut self, now: Duration) -> Result<&[SpatialId], Invalid> {
        self.dirty.clear();
        if self.schedule.is_empty() {
            return Ok(&[]);
        }
        let updates = &mut self.scratch;
        updates.clear();
        updates.reserve(self.schedule.len());
        let mut reschedule = false;
        for &(id, parent_index) in &self.schedule {
            let i = id.0 as usize;
            let parent = self.parents[i];
            let local = self.local.sample(id, now)?;
            let layout = self.layout.sample(id, now)?;
            let base = parent_index.map_or_else(
                || parent.map_or(Transform3::IDENTITY, |p| self.world[p.0 as usize]),
                |p| updates[p].world,
            );
            let clip = self.clips.get(&id);
            let mut world = base.compose(layout.0)?.compose(local.0)?;
            let mut sampled = None;
            if let Some(clip) = clip {
                let pose = if clip.done {
                    clip.pose
                } else {
                    let elapsed = clip.elapsed(now);
                    let pose = clip.animation.sample(elapsed)?;
                    sampled = Some((
                        pose,
                        clip.paused || clip.cancelled || elapsed >= clip.animation.duration(),
                    ));
                    pose
                };
                world = world.compose(pose)?;
            }
            updates.push(Sample {
                id,
                local,
                layout,
                world,
                clip: sampled,
            });
        }
        // Commit only after every candidate has been validated.
        for Sample {
            id,
            local,
            layout,
            world,
            clip: sampled,
        } in updates.drain(..)
        {
            let i = id.0 as usize;
            if let Some((pose, finished)) = sampled
                && let Some(c) = self.clips.get_mut(&id)
            {
                c.pose = pose;
                c.done = finished;
                reschedule |= finished;
            }
            reschedule |= self.local.commit(id, local);
            reschedule |= self.layout.commit(id, layout);
            if world != self.world[i] {
                self.dirty.push(id);
            }
            self.world[i] = world;
        }
        if reschedule {
            // The final sample can restore input even if the pose did not change.
            self.dirty.clear();
            self.dirty.extend(self.schedule.iter().map(|(id, _)| *id));
            // Completion only removes active roots. Rebase surviving parent
            // links in schedule order, even for interleaved declaration trees.
            self.remap.clear();
            let mut count = 0;
            self.schedule.retain_mut(|(id, parent)| {
                *parent = parent.and_then(|i| self.remap[i]);
                let keep = parent.is_some()
                    || self.local.tracks.contains_key(id)
                    || self.layout.tracks.contains_key(id)
                    || self.clips.get(id).is_some_and(|c| !c.done);
                self.remap.push(keep.then_some(count));
                count += usize::from(keep);
                keep
            });
        }
        Ok(&self.dirty)
    }
}

#[test]
fn stepped_transition_finishes_on_its_deadline() {
    let id = SpatialId(0, 0);
    let mut channel = Channel::default();
    channel.poses.push(Transform3::IDENTITY);
    let target = Transform3::new([8., 0., 0.], [0.; 3], 1., [0.; 3]).unwrap();
    let steps = forma_motion::Easing::Steps(2.try_into().unwrap());
    let motion = Motion::ease_out_ms(1001).easing(steps);
    let start = Duration::from_millis(20);
    channel.retarget(id, target, motion, start, None);
    let end = start + Duration::from_millis(1001);
    let last_tick = end.checked_sub(Duration::from_nanos(1)).unwrap();
    let (before, done) = channel.sample(id, last_tick).unwrap();
    assert!(!done);
    assert_eq!(before.position(), [4., 0., 0.]);
    assert_eq!(channel.sample(id, end).unwrap(), (target, true));
}

#[test]
fn pivot_does_not_move_along_an_unchanged_axis() {
    let mut node = Placement {
        pivot: [0.1, 0., 0.],
        parent: None,
        key: None,
        identity: None,
        layout: Transform3::IDENTITY,
        layout_transition: Motion::immediate(),
        local: Transform3::IDENTITY,
        transition: Motion::ease_out_ms(100).easing(forma_motion::Easing::Linear),
        animation: None,
    };
    let mut instance = SpatialInstance::default();
    instance.reconcile(&[node], Duration::ZERO).unwrap();
    node.local = Transform3::new([0., 1., 0.], [0.; 3], 1., node.pivot).unwrap();
    instance.reconcile(&[node], Duration::ZERO).unwrap();
    for ms in [20, 30, 70] {
        instance.sample(Duration::from_millis(ms)).unwrap();
        let pose = instance.pose(instance.ids()[0]).unwrap();
        assert_eq!(pose.position()[0], 0.);
    }
}

#[test]
fn schedule_skips_unrelated_subtrees_and_prunes_completed_roots() {
    let still = Placement {
        pivot: [0.; 3],
        parent: None,
        key: None,
        identity: None,
        layout: Transform3::IDENTITY,
        layout_transition: Motion::immediate(),
        local: Transform3::IDENTITY,
        transition: Motion::immediate(),
        animation: None,
    };
    let short = translate_by([1., 0., 0.]).motion(Motion::ease_out_ms(20));
    let long = translate_by([0., 2., 0.]).motion(Motion::ease_out_ms(40));
    let mut nodes = vec![still; 512];
    nodes[7].animation = Some(&short);
    nodes[21].parent = Some(7);
    nodes[35].parent = Some(21);
    nodes[35].animation = Some(&long);
    nodes[50].parent = Some(35);
    let mut instance = SpatialInstance::default();
    instance.reconcile(&nodes, Duration::ZERO).unwrap();
    assert_eq!(instance.schedule.len(), 4);
    let ms = Duration::from_millis;
    assert_eq!(instance.sample(ms(20)).unwrap().len(), 4);
    assert_eq!(instance.schedule.len(), 2);
    assert_eq!(instance.sample(ms(40)).unwrap().len(), 2);
    assert_eq!(
        instance.pose(instance.ids()[50]).unwrap().position(),
        [1., 2., 0.]
    );
    assert!(!instance.is_active());
}
