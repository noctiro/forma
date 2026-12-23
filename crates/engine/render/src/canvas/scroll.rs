//! Scroll routing and preservation of viewport offsets between declarations.

use super::CanvasFrame;
use crate::plan::{InteractionMap, ScrollUpdate};
use forma_assets::GlyphIndex;
use forma_model::{EngineError, Rect};
use std::sync::Arc;

impl<Action> CanvasFrame<Action> {
    /// Frontmost unblocked viewport at a logical point.
    pub fn scroll_region_at(&self, point: [i32; 2]) -> Option<&forma_projection::ScrollRegion> {
        let plan = self.plan.as_ref()?;
        plan.scroll_regions.get(InteractionMap(plan).target(point)?)
    }
    /// Resolve the actual consuming path without cloning a frame or invoking bindings.
    pub fn scroll_route(&self, point: [i32; 2], delta: [i32; 2]) -> Option<crate::ScrollRoute> {
        crate::plan::InteractionMap(self.plan.as_ref()?).route(point, delta)
    }

    /// Whether this delta would move a retained or lazy viewport.
    pub fn can_scroll(&self, point: [i32; 2], delta: [i32; 2]) -> bool {
        self.plan
            .as_ref()
            .is_some_and(|p| InteractionMap(p).first(point, delta).is_some())
    }

    /// Resolve the first viewport that consumes movement and its binding.
    pub fn scroll_binding(
        &self,
        point: [i32; 2],
        delta: [i32; 2],
    ) -> Option<(&Action, &forma_projection::ScrollRegion)> {
        let region = InteractionMap(self.plan.as_ref()?).first(point, delta)?;
        Some((self.bindings.get(region.action?)?, region))
    }

    /// All declared regions including those covered by a modal.
    pub fn declared_scroll_regions(&self) -> &[forma_projection::ScrollRegion] {
        self.plan
            .as_ref()
            .map_or(&[], |p| p.scroll_regions.as_ref())
    }
    /// Wheel preflight in paint order for asynchronous input hosts.
    pub fn scroll_hints(&self) -> impl Iterator<Item = crate::ScrollHint> {
        self.plan
            .iter()
            .flat_map(|p| crate::plan::InteractionMap(p).hints())
    }

    /// Visible viewport bounds and scrolling rules in the active input scope.
    pub fn scroll_regions(&self) -> impl Iterator<Item = (Rect, &forma_projection::ScrollRegion)> {
        self.plan.iter().flat_map(|p| InteractionMap(p).regions())
    }

    /// Route remaining pixels from the innermost viewport to its ancestors.
    /// Retained layers move immediately. Each lazy binding receives only the
    /// portion consumed by its own document, even across a window boundary.
    ///
    /// # Errors
    ///
    /// Reports a missing scroll binding or a failed update to scroll geometry and
    /// rendering.
    pub fn scrolled(
        &self,
        index: &GlyphIndex,
        point: [i32; 2],
        delta: [i32; 2],
    ) -> Result<ScrollUpdate<Action, Self>, EngineError>
    where
        Action: Clone,
    {
        self.scrolled_at(index, point, delta, None)
    }

    /// Route using a monotonic playback clock. Passing no clock forces immediate movement.
    /// # Errors
    /// Reports a missing binding or an invalid retained frame.
    pub fn scrolled_at(
        &self,
        index: &GlyphIndex,
        point: [i32; 2],
        delta: [i32; 2],
        now: Option<std::time::Duration>,
    ) -> Result<ScrollUpdate<Action, Self>, EngineError>
    where
        Action: Clone,
    {
        self.scrolled_batch_at(index, point, &[delta], now)
    }

    /// Route ordered deltas sampled on a single interaction map. Clamping and
    /// parent handoff happen per delta, with a single final retained frame.
    /// # Errors
    /// Reports a missing binding or an invalid retained frame.
    pub fn scrolled_batch_at(
        &self,
        index: &GlyphIndex,
        point: [i32; 2],
        deltas: &[[i32; 2]],
        now: Option<std::time::Duration>,
    ) -> Result<ScrollUpdate<Action, Self>, EngineError>
    where
        Action: Clone,
    {
        ScrollUpdate::route(
            self.plan.as_ref(),
            point,
            deltas,
            |id| self.bindings.get(id),
            |moves| {
                let mut next = self.clone();
                if let Some(plan) = &mut next.plan {
                    let moves = plan.start_scroll(moves, now);
                    next.move_scroll(index, &moves)?;
                }
                Ok(next)
            },
        )
    }

    /// Whether another viewport sample is required.
    pub fn scrolling(&self) -> bool {
        self.plan.as_ref().is_some_and(|p| p.scrolling())
    }

    /// Carry pending scroll destinations into a candidate frame and update its hit map.
    /// # Errors
    /// Returns a rendering error if the sampled offsets cannot be applied.
    pub fn advance_scroll(
        &mut self,
        index: &GlyphIndex,
        previous: &Self,
        now: std::time::Duration,
        reduced: bool,
    ) -> Result<(), EngineError> {
        if let (Some(plan), Some(old)) = (&mut self.plan, &previous.plan) {
            let moves = plan.advance_scroll(old, now, reduced);
            self.move_scroll(index, &moves)?;
        }
        Ok(())
    }

    /// Carry viewport offsets across a new declaration when its initial offset has not changed.
    ///
    /// # Errors
    ///
    /// Reports failures while applying a retained offset to the new render plan.
    pub fn keep_scroll(&mut self, index: &GlyphIndex, previous: &Self) -> Result<(), EngineError> {
        self.move_scroll(index, &self.retained_offsets(previous))
    }

    /// Preserve a viewer's retained scroll positions on a shared frame.
    /// Only a changed offset needs a private frame.
    ///
    /// # Errors
    ///
    /// Reports failures while moving a scroll region or updating its drawing.
    pub fn with_scroll_from(
        mut self: Arc<Self>,
        index: &GlyphIndex,
        previous: &Self,
    ) -> Result<Arc<Self>, EngineError>
    where
        Action: Clone,
    {
        let moves = self.retained_offsets(previous);
        if !moves.is_empty() {
            Arc::make_mut(&mut self).move_scroll(index, &moves)?;
        }
        Ok(self)
    }

    fn retained_offsets(&self, previous: &Self) -> Vec<(usize, [i32; 2])> {
        let (Some(plan), Some(old)) = (&self.plan, &previous.plan) else {
            return Vec::new();
        };
        plan.retained_offsets(old)
    }

    fn move_scroll(
        &mut self,
        index: &GlyphIndex,
        moves: &[(usize, [i32; 2])],
    ) -> Result<(), EngineError> {
        if moves.is_empty() {
            return Ok(());
        }
        let Some(plan) = &mut self.plan else {
            return Ok(());
        };
        plan.move_scroll(moves)?;
        self.modal_node = plan.modal().map(|m| m.node);
        self.modal = plan.modal().map(|m| m.key.clone());
        self.targets = crate::bindings::Targets::shared(plan.targets(&mut self.semantics)?);
        self.order = Self::order(&self.targets.hits);
        let stream = plan.stream(index, Some(&self.stream))?;
        self.stream = Arc::new(stream);
        Ok(())
    }
}
