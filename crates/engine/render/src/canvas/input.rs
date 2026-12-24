//! Pointer targeting, keyboard traversal, action lookup and hover feedback.

use super::CanvasFrame;
use crate::{Direction, FramePatch, bindings::Slots};
use forma_assets::GlyphIndex;
use forma_model::{EngineError, MouseButton, Rect, Shortcut};
use forma_projection::{Hit, ShortcutRoute, ShortcutScope, SmolStr};
use std::sync::Arc;

// Preserve declaration order within a scope, including fallback page bindings.
// Visibility still comes from the current layer state after each patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shortcuts(Arc<ShortcutTable>);

#[derive(Debug, PartialEq, Eq)]
struct ShortcutTable {
    routes: Vec<ShortcutRoute>,
    pages: usize,
    controls: Slots,
}

fn control(scope: ShortcutScope) -> Option<usize> {
    match scope {
        ShortcutScope::Page => None,
        ShortcutScope::Control(id) => Some(id.0),
    }
}

impl From<Vec<ShortcutRoute>> for Shortcuts {
    fn from(mut routes: Vec<ShortcutRoute>) -> Self {
        routes.sort_by_key(|route| control(route.scope));
        let pages = routes.partition_point(|r| r.scope == ShortcutScope::Page);
        let controls = Slots::new(&routes[pages..], |route| {
            control(route.scope).unwrap_or_default()
        });
        Self(Arc::new(ShortcutTable {
            routes,
            pages,
            controls,
        }))
    }
}

impl Shortcuts {
    fn in_scope(&self, scope: ShortcutScope) -> impl Iterator<Item = &ShortcutRoute> {
        let (page, controls) = self.0.routes.split_at(self.0.pages);
        let routes = match scope {
            ShortcutScope::Page => page,
            ShortcutScope::Control(id) => self
                .0
                .controls
                .position(id.0)
                .and_then(|start| controls.get(start..))
                .unwrap_or_default(),
        };
        routes.iter().take_while(move |r| r.scope == scope)
    }
}

/// A borrowed projection of transient control state, keyed by stable node identity.
/// Hosts can inspect this before committing a fallible snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanvasFeedback<'a> {
    hovered: Option<&'a str>,
    focused: Option<&'a str>,
    pressed: Option<&'a str>,
    tooltip: Option<&'a str>,
}

impl<'a> CanvasFeedback<'a> {
    pub(crate) fn new(
        targets: &'a crate::bindings::Targets,
        hover: Option<usize>,
        focus: Option<usize>,
        pressed: Option<usize>,
    ) -> Self {
        let hover = hover.and_then(|id| targets.by_id(id));
        let focus = focus
            .and_then(|id| targets.by_id(id))
            .filter(|hit| hit.focusable());
        let key = |hit: &'a Hit| hit.area.key.as_str();
        Self {
            hovered: hover.map(key),
            focused: focus.map(key),
            pressed: pressed
                .and_then(|id| targets.by_id(id))
                .filter(|hit| hit.is_actionable())
                .map(key),
            tooltip: hover.or(focus).filter(|hit| hit.has_tooltip).map(key),
        }
    }

    /// Project feedback for a semantic node without copying its label or description.
    pub fn state(&self, key: &str) -> forma_model::InteractionState {
        forma_model::InteractionState {
            hovered: self.hovered == Some(key),
            focused: self.focused == Some(key),
            pressed: self.pressed == Some(key),
        }
    }

    pub(crate) fn stored(self) -> Interaction {
        Interaction([self.hovered, self.focused, self.pressed].map(|key| key.map(SmolStr::new)))
    }
}

/// Only three identities change during input. Labels and roles remain shared.
#[derive(Debug, Clone, Default)]
pub(crate) struct Interaction([Option<SmolStr>; 3]);

impl Interaction {
    pub(crate) fn projected<'a>(&'a self, tooltip: Option<&'a str>) -> CanvasFeedback<'a> {
        let [hovered, focused, pressed] = self.0.each_ref().map(Option::as_deref);
        CanvasFeedback {
            hovered,
            focused,
            pressed,
            tooltip,
        }
    }
}

impl<Action> CanvasFrame<Action> {
    /// Borrow the current input state independently of the shared semantic tree.
    pub fn feedback(&self) -> CanvasFeedback<'_> {
        self.interaction.projected(self.tooltip_owner())
    }

    /// Transient state for a stable control key.
    pub fn interaction(&self, key: &str) -> forma_model::InteractionState {
        self.feedback().state(key)
    }

    /// Return the hit regions in the active input scope.
    pub fn targets(&self) -> &[Hit] {
        &self.targets.hits
    }

    /// Look up a visible target by the index used for picking and focus.
    pub fn target(&self, index: usize) -> Option<&Hit> {
        self.targets.by_id(index)
    }

    /// Query hover appearance and real input membership together.
    pub fn pointer_at(&self, x: f64, y: f64) -> crate::PointerTarget<'_> {
        self.targets.pointer_at(x, y)
    }

    /// Additional hints outside regular input and tooltip targets.
    pub fn cursor_regions(&self) -> &[forma_projection::CursorRegion] {
        &self.targets.cursors
    }

    /// Whether this frame permits a free cursor to anticipate motion.
    pub fn allows_cursor_prediction(&self) -> bool {
        !self.motion.reduced && !self.scrolling()
    }

    /// Check a proposed cursor lead against all controls, hints and scroll
    /// viewports in one pass. A conservative viewport bound also protects
    /// rounded or transformed edges when the visible content is moving.
    pub fn pointer_path_clear(&self, area: Rect) -> bool {
        let overlaps = |r: &Rect| r.intersect(area).is_some();
        !self
            .targets()
            .iter()
            .any(|h| overlaps(&h.area.clip) && h.regions.iter().any(overlaps))
            && !self
                .cursor_regions()
                .iter()
                .any(|hint| hint.regions.iter().any(overlaps))
            && !self
                .scroll_regions()
                .any(|(bounds, region)| !region.pass_through && overlaps(&bounds))
    }

    /// Find the frontmost target at a canvas position.
    pub fn target_at(&self, x: f64, y: f64) -> Option<&Hit> {
        Hit::at(self.targets(), x, y)
    }

    /// Pick the primary action and its local pixel at a continuous surface position.
    pub fn pick(&self, x: f64, y: f64) -> Option<(&Action, [i32; 2])> {
        let hit = self.pick_for(x, y, MouseButton::Primary)?;
        Some((hit.action, hit.local))
    }

    /// Resolve the frontmost target, requested action and local pixel together.
    ///
    /// Pass continuous surface coordinates. For integer pixels use their centers
    /// (`x + 0.5`, `y + 0.5`). A missing binding on the frontmost control returns
    /// `None` without activating a control behind it.
    pub fn pick_for(
        &self,
        x: f64,
        y: f64,
        button: MouseButton,
    ) -> Option<crate::PointerHit<'_, Action>> {
        crate::bindings::pick_for(self.targets(), [x, y], button, |id| self.bindings.get(id))
    }

    /// Resolve the chosen button on a currently visible target.
    pub fn action_for(&self, index: usize, button: MouseButton) -> Option<&Action> {
        let id = self.target(index)?.action_for(button)?;
        self.bindings.get(id)
    }

    /// Resolve only a drag binding on a currently visible target.
    pub fn drag_action(&self, index: usize) -> Option<&Action> {
        self.bindings.get(self.target(index)?.drag_action?)
    }

    /// Look up a primary binding. A secondary-only target has no primary action.
    pub fn action(&self, index: usize) -> Option<&Action> {
        self.action_for(index, MouseButton::Primary)
    }

    /// Borrow the proposed semantic state when the painted frame can stay in place.
    /// If a tooltip must change, use [`Self::with_interaction`] to stage a new frame.
    /// After publishing a borrowed projection, commit it with [`Self::set_interaction`].
    pub fn project_feedback(
        &self,
        now: std::time::Duration,
        hover: Option<usize>,
        focus: Option<usize>,
        pressed: Option<usize>,
    ) -> Option<CanvasFeedback<'_>> {
        let feedback = CanvasFeedback::new(&self.targets, hover, focus, pressed);
        (feedback.tooltip == self.hovered_tooltip.as_deref()
            && self.feedback_patch(feedback, now).is_empty())
        .then_some(feedback)
    }

    /// Delay until visible feedback needs another sample. Zero requests the next presentation tick.
    pub fn next_interaction_change(&self) -> Option<std::time::Duration> {
        self.plan.as_ref()?.next_feedback()
    }
    /// Update transient feedback without rebuilding application views or dispatching actions.
    ///
    /// # Errors
    ///
    /// Reports failures applying the optional tooltip layer.
    pub fn with_interaction(
        &self,
        index: &GlyphIndex,
        now: std::time::Duration,
        hover: Option<usize>,
        focus: Option<usize>,
        pressed: Option<usize>,
    ) -> Result<Option<Self>, EngineError>
    where
        Action: Clone,
    {
        let feedback = CanvasFeedback::new(&self.targets, hover, focus, pressed);
        let mut next =
            self.patch_feedback(index, feedback.tooltip, self.feedback_patch(feedback, now))?;
        if feedback != self.feedback() {
            next.get_or_insert_with(|| self.clone()).interaction = feedback.stored();
        }
        Ok(next)
    }

    /// Apply feedback to an owned frame, reusing unique semantic data.
    /// Returns whether the tooltip or any control state changed.
    ///
    /// # Errors
    ///
    /// A failed tooltip patch leaves the frame intact.
    pub fn set_interaction(
        &mut self,
        index: &GlyphIndex,
        now: std::time::Duration,
        hover: Option<usize>,
        focus: Option<usize>,
        pressed: Option<usize>,
    ) -> Result<bool, EngineError>
    where
        Action: Clone,
    {
        let feedback = CanvasFeedback::new(&self.targets, hover, focus, pressed);
        if let Some(mut next) =
            self.patch_feedback(index, feedback.tooltip, self.feedback_patch(feedback, now))?
        {
            if feedback != next.feedback() {
                next.interaction = feedback.stored();
            }
            *self = next;
            return Ok(true);
        }
        if feedback == self.feedback() {
            return Ok(false);
        }
        self.interaction = feedback.stored();
        Ok(true)
    }

    /// Key of the currently displayed tooltip owner.
    pub fn tooltip_owner(&self) -> Option<&str> {
        self.hovered_tooltip.as_deref()
    }

    /// Apply pointer hover and its tooltip by stable key, clearing focus and press.
    ///
    /// # Errors
    ///
    /// Reports failures when updating tooltip layers or recomputing the visible drawing.
    pub fn with_hover(
        &self,
        index: &GlyphIndex,
        hover: Option<&str>,
    ) -> Result<Option<Self>, EngineError>
    where
        Action: Clone,
    {
        let id = hover.and_then(|key| {
            self.targets()
                .iter()
                .find(|hit| {
                    hit.area.key == key
                        && (hit.has_tooltip || self.plan.as_ref().is_some_and(|p| p.has_state(key)))
                })
                .map(|hit| hit.id.0)
        });
        self.with_interaction(index, std::time::Duration::ZERO, id, None, None)
    }

    /// Restore a viewer's control state and playback on a freshly rendered HUD.
    /// Keys that disappeared or became disabled are dropped.
    ///
    /// # Errors
    /// Reports missing glyphs or exceeded rendering budgets.
    pub fn with_interaction_from(
        &self,
        index: &GlyphIndex,
        previous: &Self,
    ) -> Result<Option<Self>, EngineError>
    where
        Action: Clone,
    {
        let previous_state = previous.feedback();
        let lookup = |key: &str| self.targets().iter().find(|hit| hit.area.key == key);
        let mut hover = previous_state.hovered.and_then(lookup).map(|h| h.id.0);
        let focus = previous_state
            .focused
            .and_then(|key| self.focus_by_key(key));
        let press = previous_state
            .pressed
            .and_then(lookup)
            .filter(|h| h.is_actionable())
            .map(|h| h.id.0);
        if hover.is_none()
            && previous_state.focused.is_none()
            && let Some(owner) = previous.tooltip_owner()
        {
            hover = self
                .targets()
                .iter()
                .find(|hit| hit.area.key == owner && hit.has_tooltip)
                .map(|hit| hit.id.0);
        }
        let feedback = CanvasFeedback::new(&self.targets, hover, focus, press);
        let now = previous
            .plan
            .as_ref()
            .map_or(std::time::Duration::ZERO, |plan| plan.last_sample());
        let mut patch = self.feedback_patch(feedback, now);
        if let (Some(plan), Some(old)) = (&self.plan, &previous.plan) {
            plan.resume_feedback(old, &mut patch, now);
        }
        let mut next = self.patch_feedback(index, feedback.tooltip, patch)?;
        if feedback != self.feedback() {
            next.get_or_insert_with(|| self.clone()).interaction = feedback.stored();
        }
        Ok(next)
    }
    fn feedback_patch(&self, state: CanvasFeedback<'_>, now: std::time::Duration) -> FramePatch {
        self.plan
            .as_ref()
            .map(|plan| {
                plan.state_patch(
                    [state.focused, state.hovered, state.pressed],
                    state.tooltip,
                    now,
                )
            })
            .unwrap_or_default()
    }

    fn patch_feedback(
        &self,
        index: &GlyphIndex,
        next: Option<&str>,
        mut patch: FramePatch,
    ) -> Result<Option<Self>, EngineError>
    where
        Action: Clone,
    {
        if next == self.hovered_tooltip.as_deref() && patch.is_empty() {
            return Ok(None);
        }
        if let Some(previous) = &self.hovered_tooltip {
            patch = patch.visible(forma_layout::tooltip_key(previous), false);
        }
        if let Some(key) = &next {
            patch = patch.visible(forma_layout::tooltip_key(key), true);
        }
        let mut frame = self.patched(index, patch)?;
        frame.declaration = self.declaration.clone();
        frame.hovered_tooltip = next.map(str::to_owned);
        Ok(Some(frame))
    }

    /// Match the exact shortcut in the focused subtree, then on the active page.
    pub fn resolve_shortcut(
        &self,
        focus: Option<usize>,
        key: impl Into<Shortcut>,
    ) -> Option<&Action> {
        let key = key.into();
        let find = |scope| {
            self.routes.in_scope(scope).find_map(|route| {
                if route.modal != self.modal_node {
                    return None;
                }
                if let Some(layer) = route.layer {
                    self.plan.as_ref()?.layer_states[layer].visible?;
                }
                route.actions[key as usize]
            })
        };
        let action = match focus {
            Some(index) => {
                self.target(index).filter(|hit| hit.focusable())?;
                find(ShortcutScope::Control(forma_projection::TargetId(index)))
                    .or_else(|| find(ShortcutScope::Page))?
            }
            None => find(ShortcutScope::Page)?,
        };
        self.bindings.get(action)
    }

    /// Convert canvas coordinates to coordinates within a hit target.
    pub fn local(&self, index: usize, left: i32, top: i32) -> Option<[i32; 2]> {
        crate::bindings::local(self.target(index)?, left, top)
    }

    pub(super) fn order(targets: &[Hit]) -> Arc<[usize]> {
        let mut order: Vec<_> = targets
            .iter()
            .enumerate()
            .filter_map(|(index, hit)| hit.focusable().then_some(index))
            .collect();
        order.sort_by_key(|&index| {
            let rect = targets[index].visible_bounds();
            (rect.top, rect.left)
        });
        order.into()
    }

    /// Hit-test a canvas position and return the target index.
    pub fn at(&self, horizontal: f64, vertical: f64) -> Option<usize> {
        self.target_at(horizontal, vertical).map(|hit| hit.id.0)
    }

    /// Return the clipped bounds for a target index.
    pub fn bounds(&self, index: usize) -> Option<Rect> {
        self.target(index).map(|hit| hit.area.clip)
    }

    /// First explicitly preferred control, falling back to visual order.
    pub fn initial_focus(&self) -> Option<usize> {
        self.requested_focus(None).or_else(|| self.default_focus())
    }

    /// Return a newly issued request once, even across animation frames.
    pub fn requested_focus(&self, previous: Option<&Self>) -> Option<usize> {
        self.targets()
            .iter()
            .filter(|h| h.focusable())
            .find_map(|hit| {
                let seq = hit.focus.request?;
                if previous.is_some_and(|p| {
                    p.targets()
                        .iter()
                        .any(|old| old.area.key == hit.area.key && old.focus.request == Some(seq))
                }) {
                    return None;
                }
                Some(hit.id.0)
            })
    }

    /// Active modal roots ordered from outermost to innermost.
    pub fn modal_chain(&self) -> Vec<&str> {
        self.plan.as_ref().map_or_else(
            || self.modal.as_deref().into_iter().collect(),
            |plan| plan.modal_chain(),
        )
    }
    /// Compare geometry, scoping and bindings by slot, independent of paint.
    pub fn same_input_map(&self, other: &Self) -> bool {
        self.design == other.design
            && self.modal == other.modal
            && self.routes == other.routes
            && (Arc::ptr_eq(&self.targets, &other.targets)
                || (self.targets().len() == other.targets().len()
                    && self
                        .targets()
                        .iter()
                        .zip(other.targets())
                        .all(|(a, b)| a.same_input(b))))
            && crate::plan::RenderPlan::same_routes(self.plan.as_ref(), other.plan.as_ref())
    }

    fn default_focus(&self) -> Option<usize> {
        self.order
            .iter()
            .map(|&i| &self.targets()[i])
            .find(|hit| hit.focus.initial)
            .or_else(|| self.order.first().map(|&i| &self.targets()[i]))
            .map(|hit| hit.id.0)
    }

    /// Restore focus by persistent key after insertion, removal or reordering.
    pub fn focus_by_key(&self, key: &str) -> Option<usize> {
        self.targets()
            .iter()
            .find(|hit| hit.focusable() && hit.area.key == key)
            .map(|hit| hit.id.0)
    }

    /// Move forward or backward in visual order, wrapping at either end.
    pub fn traverse(&self, current: Option<usize>, backwards: bool) -> Option<usize> {
        let count = self.order.len();
        if count == 0 {
            return None;
        }
        let action = |position: usize| self.targets()[self.order[position]].id.0;
        let position = (0..count).find(|&position| Some(action(position)) == current);
        let next = match (position, backwards) {
            (None, false) => return self.initial_focus(),
            (None, true) => count - 1,
            (Some(position), false) => (position + 1) % count,
            (Some(position), true) => (position + count - 1) % count,
        };
        Some(action(next))
    }

    /// Move focus toward the nearest actionable target in the given direction.
    pub fn neighbor(&self, current: Option<usize>, direction: Direction) -> Option<usize> {
        let Some(origin) = current
            .and_then(|id| self.target(id))
            .filter(|hit| hit.focusable())
        else {
            return self.traverse(None, false);
        };
        let axes = |rect: Rect| match direction {
            Direction::Right => (rect.left, rect.right(), rect.top, rect.bottom()),
            Direction::Left => (-rect.right(), -rect.left, rect.top, rect.bottom()),
            Direction::Down => (rect.top, rect.bottom(), rect.left, rect.right()),
            Direction::Up => (-rect.bottom(), -rect.top, rect.left, rect.right()),
        };
        let (_, edge, low, high) = axes(origin.visible_bounds());
        self.targets()
            .iter()
            .filter(|hit| hit.focusable())
            .filter_map(|hit| {
                let (start, _, first, last) = axes(hit.visible_bounds());
                let gap = start - edge;
                let side = (first + last - low - high).abs();
                let separate = first >= high || last <= low;
                (gap >= 0).then_some((
                    origin.group.is_some() && origin.group != hit.group,
                    separate,
                    gap + if separate { side } else { 0 },
                    side,
                    hit.id.0,
                ))
            })
            .min()
            .map(|(_, _, _, _, action)| action)
            .or(current)
    }
}
