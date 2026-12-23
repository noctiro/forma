//! One logical clock per declaration scope, independent of presentation membership.
use super::*;
use crate::WorldScope;
use forma_model::{AnimationCommand, AnimationOutcome};

/// One incarnation of a logical node. The opaque branch token is unique
/// across mounts, including separate personal declarations for one viewer.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct WorldNodeId {
    branch: u64,
    slot: SpatialId,
}

/// A terminal event for an explicitly identified spatial clip. The event
/// belongs to the logical scope, independent of presentation count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimationEvent {
    /// Shared, grouped or personal ownership within this mount.
    pub scope: WorldScope,
    /// Exact source, even when two personal branches use the same name.
    pub node: WorldNodeId,
    /// Stable node identity supplied with `WorldView::identity`.
    pub identity: String,
    /// Replay number for this clip, starting at one.
    pub generation: u64,
    /// Whether playback reached the end or was cancelled.
    pub outcome: AnimationOutcome,
}

use std::collections::HashSet;

struct Entry {
    parent: Option<usize>,
    local: Transform3,
    pivot: [f64; 3],
    placement: (Transform3, Motion),
    key: Option<String>,
    identity: Option<String>,
    transition: Motion,
    animation: Option<Animation3>,
}

struct Declaration {
    scope: Arc<Scope>,
    members: HashSet<Viewer>,
    nodes: Vec<Entry>,
    path: Vec<usize>,
    depth: usize,
}

#[derive(Default)]
pub(super) struct Plan {
    pub members: Vec<Viewer>,
    declarations: Vec<Declaration>,
}
impl Plan {
    pub fn new(grants: &HashSet<Viewer>) -> Self {
        let mut members: Vec<_> = grants.iter().copied().collect();
        members.sort_unstable();
        Self {
            members,
            ..Self::default()
        }
    }
    pub fn record(
        &mut self,
        path: &BranchPath,
        members: &[Viewer],
        props: &Properties,
        local: Transform3,
        placement: (Transform3, Motion),
    ) {
        let slot = self
            .declarations
            .iter()
            .rposition(|d| Arc::ptr_eq(&d.scope, &path.scope))
            .unwrap_or_else(|| {
                self.declarations.push(Declaration {
                    scope: Arc::clone(&path.scope),
                    members: members.iter().copied().collect(),
                    nodes: Vec::new(),
                    path: Vec::new(),
                    depth: path.depth,
                });
                self.declarations.len() - 1
            });
        let d = &mut self.declarations[slot];
        d.path.truncate(path.depth - d.depth);
        d.nodes.push(Entry {
            parent: d.path.last().copied(),
            local,
            pivot: props.pivot,
            placement,
            key: props.key.clone(),
            identity: props.identity.clone(),
            transition: props.transition,
            animation: props.animation.clone(),
        });
        d.path.push(d.nodes.len() - 1);
    }

    pub fn stage(self, previous: &Scopes, now: Duration) -> Result<Scopes, EngineError> {
        let mut clocks = Vec::new();
        let mut next_group = previous.1;
        for d in self.declarations {
            let nodes: Vec<_> = d
                .nodes
                .iter()
                .map(|e| Placement {
                    parent: e.parent,
                    local: e.local,
                    pivot: e.pivot,
                    layout: e.placement.0,
                    layout_transition: e.placement.1,
                    key: e.key.as_deref(),
                    identity: e.identity.as_deref(),
                    transition: e.transition,
                    animation: e.animation.as_ref(),
                })
                .collect();
            let empty = SpatialInstance::default();
            let old = previous.get(&d.scope).unwrap_or(&empty);
            let spatial = old.reconciled(&nodes, now).map_err(invalid)?;
            let named = d
                .nodes
                .iter()
                .zip(spatial.ids())
                .filter_map(|(entry, &id)| {
                    entry.animation.as_ref()?;
                    Some((entry.identity.clone()?, id))
                })
                .collect();
            let kind = if d.scope.is_empty() {
                WorldScope::Shared
            } else if let Some(Personal(viewer)) = d.scope.iter().rev().find_map(|(_, key)| {
                (key.0.as_ref() as &dyn std::any::Any).downcast_ref::<Personal>()
            }) {
                WorldScope::Personal(*viewer)
            } else if let Some(old) = previous.0.iter().find(|c| c.scope == d.scope) {
                old.kind.clone()
            } else {
                next_group = next_group
                    .checked_add(1)
                    .ok_or(EngineError::InvalidState("world group identity exhausted"))?;
                WorldScope::Group(next_group)
            };
            let labels = d
                .nodes
                .iter()
                .map(|n| (n.key.clone(), n.identity.clone()))
                .collect();
            let branch = if let Some(clock) = previous.0.iter().find(|c| c.scope == d.scope) {
                clock.branch
            } else {
                use std::sync::atomic::{AtomicU64, Ordering};
                static NEXT: AtomicU64 = AtomicU64::new(1);
                NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                    .map_err(|_| EngineError::InvalidState("world branch identity exhausted"))?
            };
            clocks.push(Clock {
                branch,
                labels,
                kind,
                named,
                scope: d.scope,
                members: d.members,
                spatial,
            });
        }
        Ok(Scopes(clocks, next_group))
    }
}

#[derive(Clone)]
struct Clock {
    branch: u64,
    labels: Vec<(Option<String>, Option<String>)>,
    kind: WorldScope,
    named: Vec<(String, SpatialId)>,
    scope: Arc<Scope>,
    members: HashSet<Viewer>,
    spatial: SpatialInstance,
}

#[derive(Default, Clone)]
pub(super) struct Scopes(Vec<Clock>, u64);
impl Scopes {
    pub fn control(
        &mut self,
        matches: impl Fn(&WorldScope, &str, WorldNodeId) -> bool,
        command: AnimationCommand,
        now: Duration,
    ) -> Result<usize, EngineError> {
        let mut updated = 0;
        for clock in &mut self.0 {
            if let Some((_, id)) = clock.named.iter().find(|(name, slot)| {
                matches(
                    &clock.kind,
                    name,
                    WorldNodeId {
                        branch: clock.branch,
                        slot: *slot,
                    },
                )
            }) {
                clock.spatial.control(*id, command, now).map_err(invalid)?;
                clock.spatial.sample_changed(now).map_err(invalid)?;
                updated += 1;
            }
        }
        Ok(updated)
    }
    pub fn deadline(&self) -> Option<Duration> {
        self.0
            .iter()
            .filter_map(|clock| {
                clock
                    .named
                    .iter()
                    .filter_map(|(_, id)| clock.spatial.deadline(*id))
                    .min()
            })
            .min()
    }
    pub fn drain(&mut self, now: Duration, events: &mut Vec<AnimationEvent>) {
        for clock in &mut self.0 {
            for (name, id) in &clock.named {
                if let Some((generation, outcome)) = clock.spatial.take_outcome(*id, now) {
                    events.push(AnimationEvent {
                        scope: clock.kind.clone(),
                        node: WorldNodeId {
                            branch: clock.branch,
                            slot: *id,
                        },
                        identity: name.clone(),
                        generation,
                        outcome,
                    });
                }
            }
        }
    }
    pub fn available(&self) -> Option<&Self> {
        (!self.0.is_empty()).then_some(self)
    }
    fn get(&self, scope: &Scope) -> Option<&SpatialInstance> {
        self.0
            .iter()
            .find(|c| c.scope.as_ref() == scope)
            .map(|c| &c.spatial)
    }
    pub fn contains_group(&self, id: u64) -> bool {
        self.0.iter().any(|c| c.kind == WorldScope::Group(id))
    }
    pub fn revoke(&mut self, v: Viewer, mut retire: impl FnMut(&Scope)) {
        self.0.retain_mut(|c| {
            c.members.remove(&v);
            if !c.scope.is_empty() && c.members.is_empty() {
                retire(&c.scope);
                return false;
            }
            true
        });
    }
    pub fn project<M>(
        &self,
        tree: &ResolvedTree<M>,
        spatial: SpatialInstance,
        logical: Option<&mut HashMap<SpatialId, WorldNodeId>>,
        now: Duration,
    ) -> Result<SpatialInstance, EngineError> {
        let mut matched = HashMap::new();
        let mut indices = Vec::<(&Arc<Scope>, &Clock, usize)>::new();
        let mut sources = Vec::with_capacity(tree.nodes.len());
        for ((_, node), &id) in tree.nodes.iter().zip(spatial.ids()) {
            let slot = if let Some(i) = indices
                .iter()
                .position(|(s, _, _)| Arc::ptr_eq(s, &node.scope) || *s == &node.scope)
            {
                i
            } else {
                // A direct observer may declare a different hierarchy. Its
                // independent tracks already contain the correct sampled pose.
                let Some(source) = self.0.iter().find(|c| c.scope == node.scope) else {
                    return Ok(spatial);
                };
                indices.push((&node.scope, source, 0));
                indices.len() - 1
            };
            let (_, source, index) = &mut indices[slot];
            if !source
                .labels
                .get(*index)
                .is_some_and(|(key, id)| key == &node.props.key && id == &node.props.identity)
            {
                return Ok(spatial);
            }
            if node.props.identity.is_some() && logical.is_some() {
                matched.insert(
                    id,
                    WorldNodeId {
                        branch: source.branch,
                        slot: source.spatial.ids()[*index],
                    },
                );
            }
            sources.push((&source.spatial, *index));
            *index += 1;
        }
        if indices
            .iter()
            .any(|(_, source, n)| *n != source.labels.len())
        {
            return Ok(spatial);
        }
        let projected = spatial.with_motion(&sources, now).map_err(invalid)?;
        if let Some(map) = logical {
            *map = matched;
        }
        Ok(projected)
    }
}
