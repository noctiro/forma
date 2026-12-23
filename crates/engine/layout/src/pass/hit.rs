use super::{Context, Pass, compose::HitArea, occlusion::Occlusion};
use forma_model::{
    ActionId, Availability, Cursor, CursorIcon, EngineError, HitBehavior, Node, Rect, Role, Shape,
    Shortcut,
};
use forma_projection::{
    CursorRegion, Hit, HitBox, HitRegions, HitSource, LayerState, Modal, ResolvedHits, Semantics,
    ShortcutRoute, ShortcutScope, SmolStr, TargetId,
};
use std::{ops::Index, sync::Arc};

pub(super) struct Input<'tree> {
    layer: Option<usize>,
    shortcuts: [Option<ActionId>; Shortcut::ALL.len()],
    node: usize,
    scope: Option<usize>,
    group: Option<usize>,
    focus: forma_model::Focus,
    pub(super) view: &'tree Node,
    action: Option<ActionId>,
    secondary_action: Option<ActionId>,
    drag_action: Option<ActionId>,
    availability: Availability,
    blocks: bool,
}

type Span = (i32, i32);

pub(super) fn semantic_label(view: &Node) -> Option<SmolStr> {
    match &view.label {
        Some(label) => Some(SmolStr::new(label)),
        None => view.semantic_label().map(Into::into),
    }
}

fn scan(area: &HitArea<'_>, row: i32, spans: &mut Vec<Span>, crossings: &mut Vec<i32>) {
    let source = area.source;
    let clip = area.clip;
    if row < clip.top || row >= clip.bottom() {
        return;
    }
    if let Some(geometry) = area.geometry {
        let mut start = None;
        for column in clip.left..clip.right() {
            let point = [f64::from(column) + 0.5, f64::from(row) + 0.5];
            if geometry
                .local(point)
                .is_some_and(|local| source.shape.covers(geometry.bounds, local))
            {
                start.get_or_insert(column);
            } else if let Some(left) = start.take() {
                spans.push((left, column));
            }
        }
        if let Some(left) = start {
            spans.push((left, clip.right()));
        }
        return;
    }
    let bounds = area.bounds;
    let vertical = f64::from(row - bounds.top) + 0.5;
    let mut emit = |start: i32, end: i32| {
        let left = (bounds.left + start).max(clip.left);
        let right = (bounds.left + end).min(clip.right());
        if left < right {
            spans.push((left, right));
        }
    };
    let width = f64::from(bounds.width);
    let height = f64::from(bounds.height);
    match &source.shape {
        Shape::Rectangle => emit(0, bounds.width),
        Shape::Rounded(corners) => {
            let [left, right] = corners.horizontal_span(bounds, vertical);
            emit((left - 0.5).ceil() as i32, (right - 0.5).floor() as i32 + 1);
        }
        Shape::Circle => {
            let radius = width.min(height) / 2.;
            let distance = vertical - height / 2.;
            let squared = radius * radius - distance * distance;
            if squared >= 0. {
                let half = squared.sqrt();
                emit(
                    (width / 2. - half - 0.5).ceil() as i32,
                    (width / 2. + half - 0.5).floor() as i32 + 1,
                );
            }
        }
        Shape::Polygon(points) => {
            crossings.clear();
            for (from, to) in points.iter().zip(points.iter().cycle().skip(1)) {
                let [left, top] = from.map(f64::from);
                let [right, bottom] = to.map(f64::from);
                if (top > vertical) != (bottom > vertical) {
                    let edge = (right - left) * (vertical - top) / (bottom - top) + left;
                    crossings.push((edge - 0.5).ceil() as i32);
                }
            }
            crossings.sort_unstable();
            for &[start, end] in crossings.as_chunks::<2>().0 {
                emit(start, end);
            }
        }
        Shape::Path(_) => {
            let mut start = None;
            for column in 0..bounds.width {
                let point = [f64::from(column) + 0.5, vertical];
                if source.shape.covers(bounds, point) {
                    start.get_or_insert(column);
                } else if let Some(left) = start.take() {
                    emit(left, column);
                }
            }
            if let Some(left) = start {
                emit(left, bounds.width);
            }
        }
    }
}

/// Reuse row buffers for all shapes in one projection. Only finished regions
/// escape into a hit target.
#[derive(Default)]
struct Scanlines {
    active: Vec<Rect>,
    foreground: Vec<Span>,
    background: Vec<Span>,
    crossings: Vec<i32>,
}

impl Scanlines {
    fn visible(&mut self, target: &HitArea<'_>, above: &[HitArea<'_>]) -> HitRegions {
        let clip = target.clip;
        let mut result = HitRegions::new();
        if clip.width <= 0 || clip.height <= 0 {
            return result;
        }
        if target.geometry.is_none() && target.source.shape == Shape::Rectangle && above.is_empty()
        {
            result.push(clip);
            return result;
        }
        if above.iter().any(|other| {
            other.geometry.is_none()
                && other.source.shape == Shape::Rectangle
                && other.clip.intersect(clip) == Some(clip)
                && other.bounds.intersect(clip) == Some(clip)
        }) {
            return result;
        }
        let Self {
            active,
            foreground,
            background,
            crossings,
        } = self;
        for top in clip.top..clip.bottom() {
            background.clear();
            scan(target, top, background, crossings);
            foreground.clear();
            for other in above {
                scan(other, top, foreground, crossings);
            }
            foreground.sort_unstable();
            let mut append = |left: i32, right: i32| {
                if left >= right {
                    return;
                }
                if let Some(span) = active
                    .iter_mut()
                    .find(|span| span.left == left && span.right() == right && span.bottom() == top)
                {
                    span.height += 1;
                } else {
                    active.push(Rect::new(left, top, right - left, 1));
                }
            };
            for &(mut left, right) in background.iter() {
                for &(start, end) in foreground.iter() {
                    if start >= right {
                        break;
                    }
                    append(left, start);
                    left = left.max(end);
                    if left >= right {
                        break;
                    }
                }
                append(left, right);
            }
            active.retain(|span| {
                if span.bottom() <= top {
                    result.push(*span);
                    false
                } else {
                    true
                }
            });
        }
        result.extend(active.drain(..));
        result
    }
}

impl<'tree> Pass<'_, 'tree, '_> {
    pub(super) fn register_input(
        &mut self,
        view: &'tree Node,
        node: usize,
        layer: Option<usize>,
        context: Context,
        slot: forma_model::Focus,
    ) -> Result<(), EngineError> {
        if view.hit != HitBehavior::Auto
            && (view.action.is_some()
                || view.secondary_action.is_some()
                || view.drag_action.is_some())
        {
            return Err(EngineError::Layout(format!(
                "{}: explicit hit behavior conflicts with action",
                view.key
            )));
        }
        let blocks = match view.hit {
            HitBehavior::Auto => {
                view.action.is_some()
                    || view.secondary_action.is_some()
                    || view.drag_action.is_some()
                    || view.tooltip.is_some()
                    || (!view.state.interactive() && !context.inherited_disabled)
            }
            HitBehavior::Block => true,
            HitBehavior::PassThrough => false,
        };
        if blocks
            || (view.hit != HitBehavior::PassThrough && view.cursor != Cursor::Auto)
            || view.role != Role::Generic
            || !view.shortcuts.is_empty()
            || !view.page_shortcuts.is_empty()
            || view.label.is_some()
            || view.description.is_some()
        {
            let enabled = context.availability == Availability::Ready;
            self.inputs.push(Input {
                layer,
                shortcuts: context.shortcuts,
                node,
                scope: context.scope,
                group: context.group,
                focus: forma_model::Focus {
                    enabled: slot.enabled && view.focus.enabled,
                    initial: slot.initial || view.focus.initial,
                    request: slot.request.or(view.focus.request),
                    group: slot.group || view.focus.group,
                },
                view,
                action: view.action.filter(|_| enabled),
                secondary_action: view.secondary_action.filter(|_| enabled),
                drag_action: view.drag_action.filter(|_| enabled),
                availability: context.availability,
                blocks,
            });
        }
        Ok(())
    }

    fn range_axis(&self, view: &Node, bounds: Rect) -> Option<Arc<forma_projection::RangeAxis>> {
        if view.role != Role::Slider {
            return None;
        }
        let content = view.style.content_rect(bounds);
        let left = content.left - bounds.left;
        let rtl = view
            .style
            .direction
            .is_some_and(forma_model::LayoutDirection::is_rtl);
        let mut axis = forma_projection::RangeAxis {
            range: view.range?,
            rtl,
            origin: left,
            travel: (content.width - 1).max(0),
            thumb: None,
        };
        match view.range_track.as_deref() {
            Some(forma_model::RangeTrack::Insets(leading, trailing)) => {
                axis.origin += i32::from(if rtl { *trailing } else { *leading });
                axis.travel = (axis.travel - i32::from(*leading) - i32::from(*trailing)).max(0);
            }
            Some(forma_model::RangeTrack::Thumb { key, width }) => {
                // An entirely clipped thumb has no projected box. Preserve its
                // travel so the visible part of the track still accepts input.
                let measured = self.keys.get(key.as_str()).copied().flatten().map(|index| {
                    let mut thumb = self.result.layout.boxes[index].bounds;
                    thumb.left -= bounds.left;
                    thumb.top -= bounds.top;
                    thumb
                });
                let width = measured.map_or_else(|| i32::from(*width), |thumb| thumb.width);
                axis.origin += width / 2;
                axis.travel = (content.width - width).max(0);
                axis.thumb = measured;
            }
            None => {}
        }
        Some(Arc::new(axis))
    }

    pub(super) fn collect_inputs(&mut self) -> Result<(), EngineError> {
        self.result.semantics.reserve(self.inputs.len());
        let mut regions =
            Vec::with_capacity(self.inputs.iter().filter(|input| input.blocks).count());
        // Foreground draws can append a parent's lines after its children.
        // Index the first painted line once, only if a label needs it.
        let lines = &self.result.layout.lines;
        let mut first_lines = None;
        let mut next_id = 0;
        for input in &self.inputs {
            let node = input.node;
            let view = input.view;
            let area = &self.result.layout.boxes[node];
            let key = SmolStr::new(&area.key);
            let label = match input.layer {
                Some(layer) => self.result.layers[layer].label.clone(),
                None => semantic_label(view),
            }
            .or_else(|| {
                if lines.is_empty() {
                    return None;
                }
                let labels = first_lines.get_or_insert_with(|| {
                    let mut labels = vec![None; self.result.layout.boxes.len()];
                    for line in lines {
                        labels[line.node].get_or_insert(&line.text);
                    }
                    labels
                });
                labels[node].map(SmolStr::new)
            })
            .unwrap_or_else(|| key.clone());
            self.result.semantics.push(Semantics {
                key: key.clone(),
                label,
                description: view.description.as_ref().map(SmolStr::new),
                range: view.range,
                role: view.role,
                state: forma_model::Control {
                    availability: input.availability,
                    ..view.state
                },
                target: None,
            });
            let layer = input.layer;
            if view.role == Role::Modal {
                self.result.modals.push(Modal {
                    node,
                    layer,
                    key: area.key.clone(),
                });
            }
            if input.availability == Availability::Ready && !view.page_shortcuts.is_empty() {
                self.result.routes.push(ShortcutRoute {
                    modal: input.scope,
                    layer,
                    scope: ShortcutScope::Page,
                    actions: Shortcut::ALL.map(|key| view.page_shortcuts.get(&key).copied()),
                });
            }
            let id = TargetId(next_id);
            if (input.action.is_some()
                || input.secondary_action.is_some()
                || input.drag_action.is_some())
                && input.shortcuts.iter().any(Option::is_some)
            {
                self.result.routes.push(ShortcutRoute {
                    modal: input.scope,
                    layer,
                    scope: ShortcutScope::Control(id),
                    actions: input.shortcuts,
                });
            }
            if input.blocks || (view.hit != HitBehavior::PassThrough && view.cursor != Cursor::Auto)
            {
                next_id += usize::from(input.blocks);
                regions.push(HitSource {
                    range_axis: self.range_axis(view, area.bounds),
                    focus: input.focus,
                    group: input.group,
                    id: input.blocks.then_some(id),
                    cursor: match input.availability {
                        Availability::Ready => view.cursor,
                        Availability::Disabled => CursorIcon::NotAllowed.into(),
                        Availability::Loading => CursorIcon::Wait.into(),
                    },
                    drag_cursor: view.drag_cursor,
                    drag_action: input.drag_action,
                    node,
                    modal: input.scope,
                    layer,
                    geometry: None,
                    area: HitBox {
                        key,
                        bounds: area.bounds,
                        clip: area.clip,
                    },
                    shape: view.resolved_hit_shape(),
                    action: input.action,
                    secondary_action: input.secondary_action,
                    sound: view
                        .sound
                        .as_ref()
                        .filter(|_| input.action.is_some() || input.secondary_action.is_some())
                        .cloned(),
                    has_tooltip: input.blocks && view.tooltip.is_some(),
                    semantic: self.result.semantics.len() - 1,
                });
            }
        }
        self.result.sources = regions;
        Ok(())
    }
}

pub(super) fn resolve_initial(
    projection: &mut forma_projection::Projection,
) -> Result<(), EngineError> {
    let modal = active_modal(&projection.modals, &projection.layer_states);
    projection.modal = modal.map(|item| item.key.clone());
    let resolved = resolve_projected(
        &projection.sources,
        &mut projection.semantics,
        modal.map(|item| item.node),
        true,
    )?;
    projection.targets = resolved.targets;
    projection.cursors = resolved.cursors;
    Ok(())
}

/// Find the frontmost modal whose associated layer is visible.
pub fn active_modal<'a>(
    modals: &'a [Modal],
    layer_states: &(impl Index<usize, Output = LayerState> + ?Sized),
) -> Option<&'a Modal> {
    modals.iter().rev().find(|item| {
        item.layer
            .is_none_or(|layer| layer_states[layer].visible.is_some())
    })
}

/// Resolve targets for the active modal and update their semantic associations.
///
/// # Errors
///
/// Reports failures when constructing the visible hit regions.
pub fn resolve_hits(
    regions: &[HitSource],
    semantics: &mut [Semantics],
    modal: Option<usize>,
) -> Result<ResolvedHits, EngineError> {
    resolve_projected(regions, semantics, modal, false)
}

fn resolve_projected(
    regions: &[HitSource],
    semantics: &mut [Semantics],
    modal: Option<usize>,
    strict: bool,
) -> Result<ResolvedHits, EngineError> {
    resolve(
        regions,
        None::<&[LayerState]>,
        modal,
        strict,
        |position, target| {
            semantics.get_mut(position).ok_or(MISSING_SEMANTIC)?.target = target;
            Ok(())
        },
    )
}

const MISSING_SEMANTIC: EngineError = EngineError::InvalidState("hit source has no semantic node");

/// Recompute picking for a retained frame, borrowing the current layer geometry.
/// A movement that preserves visible targets leaves the semantics shared.
///
/// # Errors
///
/// Reports an invalid semantic index or a modal without a reachable exit.
pub fn reproject_hits(
    regions: &[HitSource],
    layers: &(impl Index<usize, Output = LayerState> + ?Sized),
    semantics: &mut Arc<[Semantics]>,
    modal: Option<usize>,
) -> Result<ResolvedHits, EngineError> {
    resolve(regions, Some(layers), modal, false, |position, target| {
        if semantics.get(position).ok_or(MISSING_SEMANTIC)?.target != target {
            Arc::make_mut(semantics)[position].target = target;
        }
        Ok(())
    })
}

fn resolve(
    regions: &[HitSource],
    layers: Option<&(impl Index<usize, Output = LayerState> + ?Sized)>,
    modal: Option<usize>,
    strict: bool,
    mut set_target: impl FnMut(usize, Option<TargetId>) -> Result<(), EngineError>,
) -> Result<ResolvedHits, EngineError> {
    let occlusion = Occlusion::new(regions, modal, layers);
    let mut targets = Vec::with_capacity(occlusion.candidates);
    let mut cursors = Vec::new();
    let mut above = Vec::new();
    let mut rows = Scanlines::default();
    for (index, region) in regions.iter().enumerate() {
        let actionable = region.is_actionable();
        if region.modal != modal {
            set_target(region.semantic, None)?;
            continue;
        }
        let area = HitArea::new(region, layers);
        above.clear();
        above.extend(
            occlusion
                .above(index, area.clip)
                .map(|i| HitArea::new(&regions[i], layers)),
        );
        let spans = rows.visible(&area, &above);
        if spans.is_empty() {
            set_target(region.semantic, None)?;
            if !strict
                || region.layer.is_some()
                || !actionable
                || above
                    .iter()
                    .any(|area| area.source.layer.is_some() || !area.source.is_actionable())
                || rows.visible(&area, &[]).is_empty()
            {
                continue;
            }
            return Err(EngineError::Unreachable(region.area.key.to_string()));
        }
        let cursor = match region.cursor {
            Cursor::Hidden => None,
            Cursor::Icon(icon) => Some(icon),
            Cursor::Auto if region.drag_action.is_some() => Some(CursorIcon::Grab),
            Cursor::Auto if actionable => Some(CursorIcon::Pointer),
            Cursor::Auto => Some(CursorIcon::Arrow),
        };
        if !actionable && !region.has_tooltip {
            cursors.push(CursorRegion {
                icon: cursor,
                regions: spans,
            });
            continue;
        }
        let id = region
            .id
            .ok_or(EngineError::InvalidState("target without input slot"))?;
        set_target(region.semantic, Some(id))?;
        let local = area
            .geometry
            .map_or(area.bounds, |geometry| geometry.bounds);
        targets.push(Hit {
            range_axis: region.range_axis.clone(),
            size: [local.width, local.height],
            geometry: area.geometry.cloned(),
            focus: region.focus,
            group: region.group,
            drag_action: region.drag_action,
            area: HitBox {
                key: region.area.key.clone(),
                bounds: area.bounds,
                clip: area.clip,
            },
            shape: region.shape.clone(),
            id,
            cursor,
            drag_cursor: match region.drag_cursor {
                Cursor::Hidden => None,
                Cursor::Icon(icon) => Some(icon),
                Cursor::Auto => Some(CursorIcon::Grabbing),
            },
            primary_action: region.action,
            secondary_action: region.secondary_action,
            sound: region.sound.clone(),
            has_tooltip: region.has_tooltip,
            regions: spans,
        });
    }
    if modal.is_some() && !targets.iter().any(Hit::is_actionable) {
        return Err(EngineError::Unreachable("modal exit".into()));
    }
    // A large overlay can cover almost every candidate for the entire
    // lifetime of this frame. Avoid retaining their unused storage.
    if targets.len() < targets.capacity() / 2 {
        targets.shrink_to_fit();
    }
    Ok(ResolvedHits { targets, cursors })
}
