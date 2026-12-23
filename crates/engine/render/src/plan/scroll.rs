//! The same paint order, blockers, clips and parent chain drive both presentations.
use super::RenderPlan;
use forma_model::{ActionId, EngineError, Rect, ScrollInput, Shape};
use forma_projection::{Geometry, HitSource, ScrollRegion};
use std::sync::Arc;

// Cursor appearance and binding identity do not affect wheel routing.
fn scroll_blocker(source: &HitSource) -> (Option<usize>, Option<usize>, Rect, Rect, &Shape) {
    (
        source.modal,
        source.layer,
        source.area.bounds,
        source.area.clip,
        &source.shape,
    )
}

pub(crate) struct InteractionMap<'a>(pub &'a RenderPlan);

/// The hit viewport and dispatch mode for one wheel delta, including end stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollRoute {
    /// Index of the innermost viewport in this interaction map, even when only an ancestor moves.
    pub target: usize,
    /// Whether any viewport on this path can move.
    pub can_scroll: bool,
    /// At least one consuming viewport needs an application callback.
    pub requires_dispatch: bool,
}

/// A wheel event may move retained ancestors and rebuild lazy rows together.
#[must_use]
pub struct ScrollUpdate<A, F> {
    /// Updated frame when the host could apply a local scroll immediately.
    pub frame: Option<F>,
    /// Viewport bindings and their individual movements for application dispatch.
    pub actions: Vec<(A, ScrollInput)>,
}

/// Wheel preflight for hosts that cannot synchronously query the frame.
/// The frame remains authoritative for foreground input blockers.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct ScrollHint {
    #[serde(flatten)]
    bounds: Rect,
    #[serde(flatten)]
    local: Directions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ancestors: Option<Directions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outline: Option<Box<Outline>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    foreground: Vec<Occluder>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Occluder {
    bounds: Rect,
    outline: Option<Outline>,
    descendant: bool,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Outline {
    geometry: Geometry,
    clip: Rect,
    shape: Shape,
}

fn covers_viewport(geometry: &Geometry, clip: Rect, shape: &Shape, point: [f64; 2]) -> bool {
    let Some([x, y]) = geometry.unproject(point) else {
        return false;
    };
    let bounds = geometry.bounds;
    clip.contains(x, y)
        && shape.covers(
            bounds,
            [x - f64::from(bounds.left), y - f64::from(bounds.top)],
        )
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Directions {
    up: bool,
    down: bool,
    leftward: bool,
    rightward: bool,
}

impl Directions {
    fn include(&mut self, region: &ScrollRegion) {
        self.up |= region.can_scroll([0, -1]);
        self.down |= region.can_scroll([0, 1]);
        self.leftward |= region.can_scroll([-1, 0]);
        self.rightward |= region.can_scroll([1, 0]);
    }

    fn accepts(&self, [dx, dy]: [i32; 2]) -> bool {
        (dx < 0 && self.leftward)
            || (dx > 0 && self.rightward)
            || (dy < 0 && self.up)
            || (dy > 0 && self.down)
    }
}

impl ScrollHint {
    /// Conservative viewport guard for host-side pointer prediction.
    pub fn overlaps(&self, area: Rect) -> bool {
        self.bounds.intersect(area).is_some()
    }

    /// Check the frontmost viewport in paint order and only its own ancestors.
    pub fn accepts(hints: &[Self], [x, y]: [i32; 2], delta: [i32; 2]) -> bool {
        let point = [x, y].map(|v| f64::from(v) + 0.5);
        hints
            .iter()
            .rev()
            .find(|hint| {
                hint.bounds.contains(point[0], point[1])
                    && hint
                        .outline
                        .as_ref()
                        .is_none_or(|o| covers_viewport(&o.geometry, o.clip, &o.shape, point))
            })
            .is_some_and(|hint| {
                if let Some(source) = hint.foreground.iter().find(|s| {
                    s.bounds.contains(point[0], point[1])
                        && s.outline
                            .as_ref()
                            .is_none_or(|o| covers_viewport(&o.geometry, o.clip, &o.shape, point))
                }) && !source.descendant
                {
                    return false;
                }
                hint.local.accepts(delta)
                    || hint.ancestors.as_ref().is_some_and(|a| a.accepts(delta))
            })
    }
}

impl<'a> InteractionMap<'a> {
    pub fn hints(&self) -> impl Iterator<Item = ScrollHint> + use<'a> {
        let plan = self.0;
        let modal = plan.modal().map(|m| m.node);
        plan.scroll_regions.iter().filter_map(move |region| {
            if region.pass_through || region.modal != modal {
                return None;
            }
            let state = &plan.layer_states[region.layer];
            let mut bounds = state.visible?;
            // The common translation-only rectangle needs no inverse or clip chain on the wire.
            let outline = if matches!(region.shape, Shape::Rectangle)
                && state.geometry.clips.is_empty()
                && state.matrix.offset().is_some()
            {
                bounds = bounds.intersect(state.matrix.bounds(region.clip).ok()?)?;
                None
            } else {
                Some(Box::new(Outline {
                    geometry: state.geometry.clone(),
                    clip: region.clip,
                    shape: region.shape.clone(),
                }))
            };
            let mut hint = ScrollHint {
                bounds,
                outline,
                local: Directions::default(),
                ancestors: None,
                foreground: Vec::new(),
            };
            if region.enabled {
                hint.local.include(region);
                // Descendant controls can cover an unrelated blocker. Include them
                // only when there is an overlapping blocker behind them.
                for source in plan.sources[region.foreground..]
                    .iter()
                    .filter(|s| s.id.is_some() && s.modal == modal)
                {
                    let descendant = plan.descends_from(source.layer, region.layer);
                    if descendant && hint.foreground.is_empty() {
                        continue;
                    }
                    let (visible, geometry) = if let Some(layer) = source.layer {
                        let state = &plan.layer_states[layer];
                        (state.visible, Some(&state.geometry))
                    } else {
                        (source.area.clip.intersect(source.area.bounds), None)
                    };
                    let Some(visible) = visible.and_then(|v| v.intersect(bounds)) else {
                        continue;
                    };
                    let outline = geometry
                        .map(|g| Outline {
                            geometry: g.clone(),
                            clip: g.bounds,
                            shape: source.shape.clone(),
                        })
                        .or_else(|| {
                            (!matches!(source.shape, Shape::Rectangle)).then(|| Outline {
                                geometry: Geometry {
                                    inverse: Default::default(),
                                    bounds: source.area.bounds,
                                    clips: Arc::default(),
                                },
                                clip: source.area.clip,
                                shape: source.shape.clone(),
                            })
                        });
                    hint.foreground.push(Occluder {
                        bounds: visible,
                        outline,
                        descendant,
                    });
                }
                hint.foreground.reverse();
                let mut parent = region.parent;
                while let Some(id) = parent {
                    let ancestor = &plan.scroll_regions[id];
                    if ancestor.enabled {
                        hint.ancestors.get_or_insert_default().include(ancestor);
                    }
                    parent = ancestor.parent;
                }
            }
            Some(hint)
        })
    }

    pub fn regions(&self) -> impl Iterator<Item = (Rect, &'a ScrollRegion)> + use<'a> {
        let plan = self.0;
        let modal = plan.modal().map(|m| m.node);
        plan.scroll_regions
            .iter()
            .filter(move |region| region.enabled && region.modal == modal)
            .filter_map(move |region| Some((plan.layer_states[region.layer].visible?, region)))
    }

    fn covers(&self, source: &HitSource, point: [f64; 2]) -> bool {
        if let Some(layer) = source.layer {
            let state = &self.0.layer_states[layer];
            state
                .visible
                .is_some_and(|clip| clip.contains(point[0], point[1]))
                && state
                    .geometry
                    .local(point)
                    .is_some_and(|local| source.shape.covers(state.geometry.bounds, local))
        } else {
            let b = source.area.bounds;
            source.area.clip.contains(point[0], point[1])
                && b.contains(point[0], point[1])
                && source.shape.covers(
                    b,
                    [point[0] - f64::from(b.left), point[1] - f64::from(b.top)],
                )
        }
    }

    pub(crate) fn target(&self, point: [i32; 2]) -> Option<usize> {
        let plan = self.0;
        let modal = plan.modal().map(|m| m.node);
        let point = point.map(|v| f64::from(v) + 0.5);
        let (id, region) = plan
            .scroll_regions
            .iter()
            .enumerate()
            .rev()
            .find(|(_, r)| {
                let state = &plan.layer_states[r.layer];
                !r.pass_through
                    && r.modal == modal
                    && state
                        .visible
                        .is_some_and(|b| b.contains(point[0], point[1]))
                    && covers_viewport(&state.geometry, r.clip, &r.shape, point)
            })?;
        if !region.enabled {
            return None;
        }
        // A source may be a pure blocker with no final Hit. A descendant
        // button, on the other hand, still belongs to this scroll path.
        if let Some(source) = plan.sources[region.foreground..]
            .iter()
            .rev()
            .find(|s| s.id.is_some() && s.modal == modal && self.covers(s, point))
            && !plan.descends_from(source.layer, region.layer)
        {
            return None;
        }
        Some(id)
    }

    // A single packet needs no temporary storage. For a burst, save only
    // the visited part of the path so a reversal starts at the clamped result.
    fn movements(
        &self,
        target: usize,
        mut remaining: [i32; 2],
        mut positions: Option<&mut Vec<forma_model::ScrollExtent>>,
    ) -> impl Iterator<Item = (usize, ScrollInput)> {
        let mut current = Some(target);
        let mut depth = 0;
        std::iter::from_fn(move || {
            while remaining != [0, 0] {
                let id = current?;
                let region = &self.0.scroll_regions[id];
                current = region.parent;
                if !region.enabled {
                    continue;
                }
                let Some(mut extent) = region.wheel_extent() else {
                    continue;
                };
                let extent = if let Some(path) = &mut positions {
                    if path.len() == depth {
                        path.push(extent);
                    }
                    let entry = &mut path[depth];
                    depth += 1;
                    entry
                } else {
                    &mut extent
                };
                let offset = extent.offset;
                let delta = extent.consumed(remaining);
                if delta == [0, 0] {
                    continue;
                }
                for i in 0..2 {
                    remaining[i] -= delta[i];
                    extent.offset[i] = offset[i].saturating_add_signed(i64::from(delta[i]));
                }
                return Some((id, ScrollInput { offset, delta }));
            }
            None
        })
    }

    pub fn route(&self, point: [i32; 2], delta: [i32; 2]) -> Option<ScrollRoute> {
        let target = self.target(point)?;
        let mut moves = self.movements(target, delta, None).peekable();
        Some(ScrollRoute {
            target,
            can_scroll: moves.peek().is_some(),
            requires_dispatch: moves.any(|(id, _)| self.0.scroll_regions[id].action.is_some()),
        })
    }

    pub fn first(&self, point: [i32; 2], delta: [i32; 2]) -> Option<&'a ScrollRegion> {
        let (id, _) = self.movements(self.target(point)?, delta, None).next()?;
        Some(&self.0.scroll_regions[id])
    }
}

impl<A: Clone, F> ScrollUpdate<A, F> {
    pub(crate) fn route<'a>(
        plan: Option<&'a RenderPlan>,
        point: [i32; 2],
        deltas: &[[i32; 2]],
        binding: impl Fn(ActionId) -> Option<&'a A>,
        render: impl FnOnce(&[(usize, [i32; 2])]) -> Result<F, EngineError>,
    ) -> Result<Self, EngineError>
    where
        A: 'a,
    {
        let mut update = Self {
            frame: None,
            actions: Vec::new(),
        };
        let Some(plan) = plan else { return Ok(update) };
        let map = InteractionMap(plan);
        let Some(target) = map.target(point) else {
            return Ok(update);
        };
        let mut moves: Vec<(usize, [i32; 2])> = Vec::new();
        let mut positions = (deltas.len() > 1).then(Vec::new);
        for &delta in deltas {
            for (id, input) in map.movements(target, delta, positions.as_mut()) {
                let region = &plan.scroll_regions[id];
                if let Some(action) = region.action {
                    update.actions.push((
                        binding(action)
                            .ok_or(EngineError::InvalidState("missing viewport binding"))?
                            .clone(),
                        input,
                    ));
                } else {
                    let to = std::array::from_fn(|i| input.offset[i] as i32 + input.delta[i]);
                    if deltas.len() > 1
                        && let Some((_, previous)) =
                            moves.iter_mut().find(|(index, _)| *index == id)
                    {
                        *previous = to;
                    } else {
                        moves.push((id, to));
                    }
                }
            }
        }
        if !moves.is_empty() {
            update.frame = Some(render(&moves)?);
        }
        Ok(update)
    }
}

impl RenderPlan {
    fn descends_from(&self, mut layer: Option<usize>, ancestor: usize) -> bool {
        while let Some(i) = layer {
            if i == ancestor {
                return true;
            }
            layer = self.nodes[i].parent;
        }
        false
    }

    pub(crate) fn same_routes(a: Option<&Self>, b: Option<&Self>) -> bool {
        let (Some(a), Some(b)) = (a, b) else {
            return a.or(b).is_none_or(|p| p.scroll_regions.is_empty());
        };
        if a.scroll_regions.is_empty() && b.scroll_regions.is_empty() {
            return true;
        }
        let geometry = |p: &Self, i: usize| {
            (
                p.layer_states[i].visible,
                p.layer_states[i].matrix,
                p.nodes[i].parent,
            )
        };
        // A hint can move the start of a viewport's source slice without
        // changing the paint order of any wheel blocker. Only normalize the
        // slice index on that uncommon declaration change.
        let same_region = |(left, right): (&ScrollRegion, &ScrollRegion)| {
            if left.foreground == right.foreground {
                return left == right;
            }
            let blockers_before = |plan: &Self, end| {
                plan.sources[..end]
                    .iter()
                    .filter(|source| source.id.is_some())
                    .count()
            };
            if blockers_before(a, left.foreground) != blockers_before(b, right.foreground) {
                return false;
            }
            let mut rebased = right.clone();
            rebased.foreground = left.foreground;
            left == &rebased
        };
        a.scroll_regions.len() == b.scroll_regions.len()
            && (Arc::ptr_eq(&a.scroll_regions, &b.scroll_regions)
                || a.scroll_regions
                    .iter()
                    .zip(b.scroll_regions.iter())
                    .all(same_region))
            && a.sources
                .iter()
                .filter(|s| s.id.is_some())
                .map(scroll_blocker)
                .eq(b
                    .sources
                    .iter()
                    .filter(|s| s.id.is_some())
                    .map(scroll_blocker))
            && a.nodes.len() == b.nodes.len()
            && (0..a.nodes.len()).all(|i| {
                geometry(a, i) == geometry(b, i)
                    && a.layer_states[i].geometry == b.layer_states[i].geometry
            })
    }

    pub(crate) fn retained_offsets(&self, previous: &Self) -> Vec<(usize, [i32; 2])> {
        let index = (previous.scroll_regions.len() > 8).then(|| {
            previous
                .scroll_regions
                .iter()
                .map(|r| (r.key.as_str(), r))
                .collect::<std::collections::HashMap<_, _>>()
        });
        self.scroll_regions
            .iter()
            .enumerate()
            .filter_map(|(id, region)| {
                if region.document.is_some() || region.controlled {
                    return None;
                }
                let old = match &index {
                    Some(map) => map.get(region.key.as_str()).copied(),
                    None => previous.scroll_regions.iter().find(|o| o.key == region.key),
                }
                .filter(|o| {
                    o.key == region.key
                        && o.initial == region.initial
                        // An explicit reset can repeat the same starting offset. Samples
                        // of that declaration must still retain later wheel movement.
                        && (region.request == 0 || region.request == o.request)
                        && o.document.is_none()
                        && !o.controlled
                })?;
                let offset = if region.follow && old.follow && old.offset == old.maximum {
                    region.maximum
                } else {
                    std::array::from_fn(|i| old.offset[i].clamp(0, region.maximum[i]))
                };
                (offset != region.offset).then_some((id, offset))
            })
            .collect()
    }

    pub(crate) fn move_scroll(&mut self, moves: &[(usize, [i32; 2])]) -> Result<(), EngineError> {
        if moves.is_empty() {
            return Ok(());
        }
        let mut dirty = vec![false; self.nodes.len()];
        let layers = &mut self.layer_states;
        let mut shift = |layer: usize, [x, y]: [i32; 2]| {
            if x != 0 || y != 0 {
                dirty[layer] = true;
                let offset = &mut layers[layer].scroll;
                offset[0] += x;
                offset[1] += y;
            }
        };
        let regions = Arc::make_mut(&mut self.scroll_regions);
        for &(id, offset) in moves {
            let region = &mut regions[id];
            let [x, y] = std::array::from_fn(|i| region.offset[i] - offset[i]);
            let x = if region.rtl { -x } else { x };
            for &child in &region.children {
                shift(child, [x, y]);
            }
            for &(child, limit) in &region.sticky {
                shift(
                    child,
                    [x, region.offset[1].min(limit) - offset[1].min(limit)],
                );
            }
            for &(thumb, travel) in &region.thumbs {
                let [left, top] = region.thumb_position(offset, travel);
                let [old_left, old_top] = region.thumb_position(region.offset, travel);
                shift(thumb, [left - old_left, top - old_top]);
            }
            region.offset = offset;
        }
        forma_layout::recompose(&self.nodes, layers, &mut dirty)
    }
}

impl RenderPlan {
    pub(crate) fn start_scroll(
        &mut self,
        moves: &[(usize, [i32; 2])],
        now: Option<std::time::Duration>,
    ) -> Vec<(usize, [i32; 2])> {
        use forma_model::ScrollBehavior;
        let regions = Arc::make_mut(&mut self.scroll_regions);
        let mut immediate = Vec::new();
        for &(id, to) in moves {
            let r = &mut regions[id];
            if let Some(start) = now
                && !matches!(
                    r.behavior,
                    ScrollBehavior::Immediate
                        | ScrollBehavior::Smooth(forma_model::Motion { duration_ms: 0, .. })
                )
                && to != r.offset
            {
                r.flight = Some(Box::new(forma_projection::ScrollFlight {
                    from: r.offset,
                    to,
                    start,
                    sampled: start,
                }));
            } else {
                r.flight = None;
                immediate.push((id, to));
            }
        }
        immediate
    }

    pub(crate) fn scrolling(&self) -> bool {
        self.scroll_regions.iter().any(|r| r.flight.is_some())
    }

    pub(crate) fn advance_scroll(
        &mut self,
        previous: &Self,
        now: std::time::Duration,
        reduced: bool,
    ) -> Vec<(usize, [i32; 2])> {
        use forma_model::ScrollBehavior;
        let mut moves = Vec::new();
        if !previous.scrolling() {
            return moves;
        }
        let regions = Arc::make_mut(&mut self.scroll_regions);
        for old in previous
            .scroll_regions
            .iter()
            .filter(|r| r.flight.is_some())
        {
            let Some((id, r)) = regions.iter_mut().enumerate().find(|(_, r)| {
                r.key == old.key
                    && (r.initial == old.initial || r.initial == old.offset)
                    && (r.behavior == old.behavior
                        || reduced
                        || matches!(
                            r.behavior,
                            ScrollBehavior::Immediate
                                | ScrollBehavior::Smooth(forma_model::Motion {
                                    duration_ms: 0,
                                    ..
                                })
                        ))
                    && r.maximum == old.maximum
                    && !r.controlled
                    && r.document.is_none()
                    && (r.request == 0 || r.request == old.request)
            }) else {
                continue;
            };
            let Some(f) = old.flight.as_deref() else {
                continue;
            };
            let elapsed = now.saturating_sub(f.start);
            let (t, done) = match r.behavior {
                ScrollBehavior::Smooth(m) if !reduced && m.duration_ms > 0 => {
                    let t = elapsed.as_secs_f64() * 1000. / f64::from(m.duration_ms);
                    (m.easing.apply(t), t >= 1.)
                }
                ScrollBehavior::Inertia(d) if !reduced => {
                    let rest = d.remaining(elapsed);
                    let distance = (0..2)
                        .map(|i| (f.to[i] - f.from[i]).abs())
                        .max()
                        .unwrap_or(0);
                    (1. - rest, rest * f64::from(distance) < 0.5)
                }
                _ => (1., true),
            };
            let offset = if done {
                f.to
            } else {
                std::array::from_fn(|i| {
                    (f64::from(f.from[i]) + t * f64::from(f.to[i] - f.from[i]))
                        .round()
                        .clamp(0., f64::from(r.maximum[i])) as i32
                })
            };
            if done {
                r.flight = None;
            } else {
                let flight = r.flight.get_or_insert_with(|| Box::new(*f));
                **flight = forma_projection::ScrollFlight { sampled: now, ..*f };
            }
            if r.offset != offset {
                moves.push((id, offset));
            }
        }
        moves
    }
}
