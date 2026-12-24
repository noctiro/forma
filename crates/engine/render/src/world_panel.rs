use crate::{
    Engine, FramePatch, GlyphIndex, GlyphStream, composite::Raster, flat, plan::RenderPlan,
};
use forma_assets::Atlas;
use forma_font_compiler::FlatMetrics;
use forma_model::{Bindings, EngineError, MouseButton, Profile};
use forma_projection::{Hit, Projection, Semantics};
use std::sync::Arc;

/// Stable identity within a world panel, independent of the current depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WorldPlaneId {
    dynamic: bool,
    native: bool,
    source_layer: Option<usize>,
    ordinal: usize,
}
impl WorldPlaneId {
    /// Whether the client's native font or sprite metrics affect this plane.
    pub fn is_native(self) -> bool {
        self.native
    }
    /// Whether this plane belongs to the retained drawing.
    pub fn is_dynamic(self) -> bool {
        self.dynamic
    }
}

/// A single display in paint order. Identity travels with the stream across patches.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct WorldPlane {
    /// Stable key for client display reuse.
    #[serde(skip)]
    pub id: WorldPlaneId,
    /// Transform independent of the encoded payload.
    pub image: Option<crate::WorldImage>,
    /// Shared drawing.
    pub stream: Arc<GlyphStream>,
}

impl AsRef<GlyphStream> for WorldPlane {
    fn as_ref(&self) -> &GlyphStream {
        &self.stream
    }
}

/// A planar surface. It carries geometry for server-side picking, without dialog hotspots.
#[derive(Clone, Debug)]
pub struct WorldPanelFrame<A> {
    #[doc(hidden)]
    pub locals: Option<Arc<forma_model::LocalDeclaration>>,
    profile: Profile,
    /// Palette used for the panel focus indicator.
    pub cursor_palette: forma_model::CursorPalette,
    hovered_tooltip: Option<String>,
    interaction: crate::canvas::Interaction,
    plan: Option<RenderPlan>,
    planes: Arc<[WorldPlane]>,
    static_count: usize,
    targets: Arc<crate::bindings::Targets>,
    boxes: Arc<[forma_projection::BoxInfo]>,
    actions: Arc<Bindings<A>>,
    semantics: Arc<[Semantics]>,
}

impl<A> WorldPanelFrame<A> {
    /// Collect glyphs and compile a panel into ordered text display planes.
    ///
    /// # Errors
    ///
    /// Reports invalid layout, unsupported content or resource budget failures.
    pub fn compile(
        engine: &Engine<'_>,
        atlas: &mut Atlas,
        profile: Profile,
        view: impl Into<forma_model::Resolved<A>>,
    ) -> Result<Self, EngineError> {
        if atlas.is_sealed() {
            return Self::render(engine, atlas.index(), profile, view);
        }
        let view = view.into();
        let locals = view.tree().locals.clone();
        let (mut scene, actions) = flat::project(
            &engine
                .with_resources(atlas.index().layers(), atlas.index().native_fonts())
                .with_pixels(atlas.index()),
            profile,
            view,
            FlatMetrics::World,
            forma_model::Capabilities::WORLD_PANEL,
        )?;
        atlas.transaction(|atlas| {
            crate::discover_vectors(atlas, &scene, Some(FlatMetrics::World))?;
            if scene.sources.iter().any(|source| {
                source.is_actionable()
                    || source.has_tooltip
                    || source.cursor != forma_model::Cursor::Auto
            }) {
                forma_font_compiler::compile_focus(atlas)?;
            }
            let planes = forma_font_compiler::compile_world(atlas, scene.static_prefix())?;
            let plan = flat::compile_layers(atlas, &mut scene, FlatMetrics::World)?;
            Self::finish(atlas.index(), scene, actions, planes, plan, locals)
        })
    }
    /// Render a panel using the supplied packaged glyph index.
    ///
    /// # Errors
    ///
    /// Reports layout failures, missing glyphs or exceeded rendering limits.
    pub fn render(
        engine: &Engine<'_>,
        index: &GlyphIndex,
        profile: Profile,
        view: impl Into<forma_model::Resolved<A>>,
    ) -> Result<Self, EngineError> {
        let view = view.into();
        let locals = view.tree().locals.clone();
        let (mut scene, actions) = flat::project(
            &engine
                .with_resources(index.layers(), index.native_fonts())
                .with_pixels(index),
            profile,
            view,
            FlatMetrics::World,
            forma_model::Capabilities::WORLD_PANEL,
        )?;
        let planes = forma_font_compiler::render_world(index, scene.static_prefix())?;
        let plan = flat::render_layers(index, &mut scene, FlatMetrics::World)?;
        Self::finish(index, scene, actions, planes, plan, locals)
    }
    fn finish(
        index: &GlyphIndex,
        scene: Projection,
        actions: Bindings<A>,
        planes: Vec<forma_font_compiler::WorldRow>,
        mut plan: Option<RenderPlan>,
        locals: Option<Arc<forma_model::LocalDeclaration>>,
    ) -> Result<Self, EngineError> {
        let profile = scene.layout.profile;
        // Every depth and both kinds of ink draw from a single panel budget.
        let mut first = Some(planes);
        let (displays, static_count) = forma_font_compiler::retry_sampling(|step| {
            let planes = match first.take() {
                Some(rows) => rows,
                None => forma_font_compiler::render_world_at(index, scene.static_prefix(), step)?,
            };
            let mut remaining = profile.budget;
            let mut displays = Vec::with_capacity(planes.len() + 2);
            let mut counts = [0; 2];
            for forma_font_compiler::WorldRow { stream, image } in planes {
                let native = stream.runs.iter().any(|r| {
                    matches!(
                        r.font,
                        forma_assets::RunFont::Native | forma_assets::RunFont::Uniform
                    )
                });
                let ordinal = &mut counts[usize::from(native)];
                let id = WorldPlaneId {
                    dynamic: false,
                    source_layer: None,
                    native,
                    ordinal: *ordinal,
                };
                *ordinal += 1;
                profile.check_budget("world glyphs", stream.glyphs, remaining.glyphs)?;
                profile.check_budget(
                    "world component JSON",
                    stream.bytes,
                    remaining.component_bytes,
                )?;
                remaining.glyphs -= stream.glyphs;
                remaining.component_bytes -= stream.bytes;
                displays.push(WorldPlane {
                    id,
                    image,
                    stream: Arc::new(stream),
                });
            }
            let static_count = displays.len();
            if let Some(plan) = &mut plan {
                plan.profile.budget = remaining;
                displays.extend(overlays_at(index, plan, &[], step)?);
            }
            Ok((displays, static_count))
        })?;
        Ok(Self {
            locals,
            profile,
            hovered_tooltip: None,
            interaction: Default::default(),
            cursor_palette: Default::default(),
            plan,
            planes: displays.into(),
            static_count,
            targets: crate::bindings::Targets::shared(forma_projection::ResolvedHits {
                targets: scene.targets,
                cursors: scene.cursors,
            }),
            boxes: scene.layout.boxes.into(),
            actions: Arc::new(actions),
            semantics: scene.semantics.into(),
        })
    }
    /// Text displays in back-to-front order. Unchanged planes survive a patch.
    pub fn planes(&self) -> &[WorldPlane] {
        &self.planes
    }

    /// Stable display identities in paint order.
    pub fn plane_ids(&self) -> impl ExactSizeIterator<Item = WorldPlaneId> + '_ {
        self.planes.iter().map(|plane| plane.id)
    }

    fn refresh_planes(&mut self, index: &GlyphIndex) -> Result<(), EngineError> {
        let Some(plan) = &self.plan else {
            return Ok(());
        };
        let n = self.static_count;
        let layers = overlays(index, plan, &self.planes[n..])?;
        self.replace_overlays(layers);
        Ok(())
    }

    fn replace_overlays(&mut self, layers: Vec<WorldPlane>) {
        let n = self.static_count;
        if self.planes[n..].len() == layers.len() {
            if self.planes[n..].iter().zip(&layers).all(|(old, new)| {
                old.id == new.id && old.image == new.image && Arc::ptr_eq(&old.stream, &new.stream)
            }) {
                return;
            }
            Arc::make_mut(&mut self.planes)[n..].clone_from_slice(&layers);
        } else {
            self.planes = self.planes[..n].iter().cloned().chain(layers).collect();
        }
    }
    /// Share all drawing planes in paint order, independently of the live frame.
    pub fn shared_planes(&self) -> Arc<[WorldPlane]> {
        Arc::clone(&self.planes)
    }

    /// Resolve geometry animations against this frame's original layout.
    /// # Errors
    /// Reports an invalid sampled transform or glyph update.
    pub fn bind_layout(
        &mut self,
        index: &GlyphIndex,
        tracks: &mut crate::motion::Tracks,
        now: std::time::Duration,
    ) -> Result<(), EngineError>
    where
        A: Clone,
    {
        let patch = tracks.bind_layout(&self.boxes, now)?;
        if !patch.is_empty() {
            *self = self.patched(index, patch)?;
        }
        Ok(())
    }
    /// Inspect layout boxes with the current layer positions applied.
    pub fn layout_boxes(&self) -> std::borrow::Cow<'_, [forma_projection::BoxInfo]> {
        match &self.plan {
            Some(plan) => plan.layout_boxes(&self.boxes),
            None => std::borrow::Cow::Borrowed(&self.boxes),
        }
    }

    /// Return the logical canvas dimensions and rendering budget.
    pub fn profile(&self) -> Profile {
        self.profile
    }
    /// Borrow the currently visible interaction regions.
    pub fn targets(&self) -> &[Hit] {
        &self.targets.hits
    }
    /// Borrow the labels, roles and state of the projected controls.
    pub fn semantics(&self) -> &[Semantics] {
        &self.semantics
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

    /// Find the frontmost target at a canvas position.
    pub fn target_at(&self, x: f64, y: f64) -> Option<&Hit> {
        Hit::at(self.targets(), x, y)
    }

    /// Pick the primary action and its local pixel at a continuous surface position.
    pub fn pick(&self, x: f64, y: f64) -> Option<(&A, [i32; 2])> {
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
    ) -> Option<crate::PointerHit<'_, A>> {
        crate::bindings::pick_for(self.targets(), [x, y], button, |id| self.actions.get(id))
    }

    /// Resolve the chosen button on a currently visible target.
    pub fn action_for(&self, index: usize, button: MouseButton) -> Option<&A> {
        let id = self.target(index)?.action_for(button)?;
        self.actions.get(id)
    }

    /// Look up a primary binding. A secondary-only target has no primary action.
    pub fn action(&self, index: usize) -> Option<&A> {
        self.action_for(index, MouseButton::Primary)
    }

    /// Conservative world interaction bounds. A moving control keeps its
    /// fixed clip, so animation does not rebuild client entities every frame.
    pub fn interaction_bounds(&self) -> Option<forma_model::Rect> {
        if !self
            .targets()
            .iter()
            .any(|h| h.primary_action.is_some() || h.secondary_action.is_some())
        {
            return None;
        }
        self.targets()
            .iter()
            .filter(|h| h.primary_action.is_some() || h.secondary_action.is_some())
            .flat_map(|hit| hit.regions.iter().copied())
            .chain(self.plan.as_ref().and_then(|plan| plan.moving_hit_bounds()))
            .reduce(forma_model::Rect::union)
    }
    /// Map a panel pixel to coordinates relative to a visible target.
    pub fn local(&self, index: usize, left: i32, top: i32) -> Option<[i32; 2]> {
        crate::bindings::local(self.target(index)?, left, top)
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

    /// Visible, enabled viewports in the active modal scope.
    pub fn scroll_regions(
        &self,
    ) -> impl Iterator<Item = (forma_model::Rect, &forma_projection::ScrollRegion)> {
        self.plan
            .iter()
            .flat_map(|p| crate::plan::InteractionMap(p).regions())
    }

    /// Compare target geometry and viewport routing independently of paint.
    pub fn same_input_map(&self, other: &Self) -> bool {
        self.targets().len() == other.targets().len()
            && self
                .targets()
                .iter()
                .zip(other.targets())
                .all(|(a, b)| a.same_input(b))
            && crate::plan::RenderPlan::same_routes(self.plan.as_ref(), other.plan.as_ref())
    }

    /// Build a private presentation of the hovered target. The base frame stays shared.
    ///
    /// # Errors
    /// A tooltip can exceed the panel drawing budget or reference missing resources.
    pub fn with_hover(
        &self,
        index: &GlyphIndex,
        target: Option<usize>,
    ) -> Result<Option<Self>, EngineError>
    where
        A: Clone,
    {
        self.with_interaction(index, std::time::Duration::ZERO, target, None)
    }
    /// Whether entering this target needs a private paint or tooltip update.
    pub fn has_hover(&self, id: usize) -> bool {
        self.target(id).is_some_and(|h| {
            h.has_tooltip
                || self
                    .plan
                    .as_ref()
                    .is_some_and(|plan| plan.has_state(&h.area.key))
        })
    }
    /// Delay until visible feedback needs another sample. Zero requests the next presentation tick.
    pub fn next_interaction_change(&self) -> Option<std::time::Duration> {
        self.plan.as_ref()?.next_feedback()
    }
    /// Apply private pointer feedback without changing the shared panel.
    ///
    /// # Errors
    /// Reports missing glyphs or exceeded rendering budgets.
    pub fn with_interaction(
        &self,
        index: &GlyphIndex,
        now: std::time::Duration,
        target: Option<usize>,
        pressed: Option<usize>,
    ) -> Result<Option<Self>, EngineError>
    where
        A: Clone,
    {
        self.with_interaction_from(index, self, now, target, pressed)
    }

    /// Present a freshly rendered panel with playback from the same viewer's previous frame.
    /// Target IDs refer to the new frame. Only matching control keys inherit clocks.
    ///
    /// # Errors
    /// Reports missing glyphs or exceeded rendering budgets.
    pub fn with_interaction_from(
        &self,
        index: &GlyphIndex,
        previous: &Self,
        now: std::time::Duration,
        target: Option<usize>,
        pressed: Option<usize>,
    ) -> Result<Option<Self>, EngineError>
    where
        A: Clone,
    {
        let hit = target.and_then(|id| self.target(id));
        let key = hit.filter(|h| h.has_tooltip).map(|h| h.area.key.as_str());
        let hover = hit.map(|h| h.area.key.as_str());
        let press = pressed
            .and_then(|id| self.target(id))
            .map(|h| h.area.key.as_str());
        let mut patch = self
            .plan
            .as_ref()
            .map(|p| p.state_patch([None, hover, press], key, now))
            .unwrap_or_default();
        if !std::ptr::eq(self, previous)
            && let (Some(plan), Some(old)) = (&self.plan, &previous.plan)
        {
            plan.resume_feedback(old, &mut patch, now);
        }
        let feedback = crate::CanvasFeedback::new(&self.targets, target, None, pressed);
        let semantic_change = feedback != self.feedback();
        if key == self.hovered_tooltip.as_deref() && patch.is_empty() {
            if !semantic_change {
                return Ok(None);
            }
            let mut next = self.clone();
            next.interaction = feedback.stored();
            return Ok(Some(next));
        }
        if let Some(previous) = &self.hovered_tooltip {
            patch = patch.visible(forma_layout::tooltip_key(previous), false);
        }
        if let Some(key) = key {
            patch = patch.visible(forma_layout::tooltip_key(key), true);
        }
        let mut next = self.patched(index, patch)?;
        next.hovered_tooltip = key.map(str::to_owned);
        if semantic_change {
            next.interaction = feedback.stored();
        }
        Ok(Some(next))
    }

    /// Borrow the current viewer's input independently of the shared semantic tree.
    pub fn feedback(&self) -> crate::CanvasFeedback<'_> {
        self.interaction.projected(self.hovered_tooltip.as_deref())
    }

    /// Transient state for a stable control key.
    pub fn interaction(&self, key: &str) -> forma_model::InteractionState {
        self.feedback().state(key)
    }

    /// Frontmost unblocked viewport at a logical point, including its end stops.
    pub fn scroll_region_at(&self, point: [i32; 2]) -> Option<&forma_projection::ScrollRegion> {
        let plan = self.plan.as_ref()?;
        plan.scroll_regions
            .get(crate::plan::InteractionMap(plan).target(point)?)
    }

    /// Resolve the actual consuming path without cloning a frame or invoking bindings.
    pub fn scroll_route(&self, point: [i32; 2], delta: [i32; 2]) -> Option<crate::ScrollRoute> {
        crate::plan::InteractionMap(self.plan.as_ref()?).route(point, delta)
    }

    /// Whether the selected path can consume any of this input.
    pub fn can_scroll(&self, point: [i32; 2], delta: [i32; 2]) -> bool {
        self.plan
            .as_ref()
            .is_some_and(|p| crate::plan::InteractionMap(p).first(point, delta).is_some())
    }

    /// Apply local offsets and return requests for application-owned documents.
    ///
    /// # Errors
    /// Reports unavailable bindings, invalid geometry and rendering errors.
    pub fn scrolled(
        &self,
        index: &GlyphIndex,
        point: [i32; 2],
        delta: [i32; 2],
    ) -> Result<crate::ScrollUpdate<A, Self>, EngineError>
    where
        A: Clone,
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
    ) -> Result<crate::ScrollUpdate<A, Self>, EngineError>
    where
        A: Clone,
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
    ) -> Result<crate::ScrollUpdate<A, Self>, EngineError>
    where
        A: Clone,
    {
        crate::ScrollUpdate::route(
            self.plan.as_ref(),
            point,
            deltas,
            |id| self.actions.get(id),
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
        if let (Some(plan), Some(old)) = (&self.plan, &previous.plan)
            && old.scrolling()
        {
            let mut next = plan.clone();
            let moves = next.advance_scroll(old, now, reduced);
            self.commit_scroll(index, next, &moves)?;
        }
        Ok(())
    }

    /// Preserve matching managed viewports across a new declaration.
    ///
    /// # Errors
    /// Reports invalid geometry or drawing budget errors.
    pub fn keep_scroll(&mut self, index: &GlyphIndex, previous: &Self) -> Result<(), EngineError> {
        if let (Some(plan), Some(old)) = (&self.plan, &previous.plan) {
            self.move_scroll(index, &plan.retained_offsets(old))?;
        }
        Ok(())
    }

    /// Apply saved positions to a fresh shared drawing after a viewer returns.
    ///
    /// # Errors
    /// Propagates layout and drawing failures.
    pub fn restore_scroll(
        &mut self,
        index: &GlyphIndex,
        positions: &forma_model::Viewports,
    ) -> Result<(), EngineError> {
        let Some(plan) = &self.plan else {
            return Ok(());
        };
        let moves: Vec<_> = plan
            .scroll_regions
            .iter()
            .enumerate()
            .filter_map(|(id, r)| {
                if r.controlled || r.document.is_some() {
                    return None;
                }
                let offset = positions.get(r.key.as_str())?.offset;
                let next = if r.follow && positions.at_end.contains(r.key.as_str()) {
                    r.maximum
                } else {
                    std::array::from_fn(|i| offset[i].min(r.maximum[i] as u64) as i32)
                };
                (next != r.offset).then_some((id, next))
            })
            .collect();
        self.move_scroll(index, &moves)
    }

    fn move_scroll(
        &mut self,
        index: &GlyphIndex,
        moves: &[(usize, [i32; 2])],
    ) -> Result<(), EngineError> {
        if moves.is_empty() {
            return Ok(());
        }
        let Some(plan) = &self.plan else {
            return Ok(());
        };
        self.commit_scroll(index, plan.clone(), moves)
    }

    // Publish visual and input changes together, including when a newly
    // revealed row would overflow the remaining panel budget.
    fn commit_scroll(
        &mut self,
        index: &GlyphIndex,
        mut plan: RenderPlan,
        moves: &[(usize, [i32; 2])],
    ) -> Result<(), EngineError> {
        if !moves.is_empty() {
            plan.move_scroll(moves)?;
            let mut semantics = Arc::clone(&self.semantics);
            let targets = crate::bindings::Targets::shared(plan.targets(&mut semantics)?);
            let n = self.static_count;
            let layers = overlays(index, &plan, &self.planes[n..])?;
            self.replace_overlays(layers);
            self.semantics = semantics;
            self.targets = targets;
        }
        self.plan = Some(plan);
        Ok(())
    }

    /// Whether the retained panel supports all requested edits.
    pub fn accepts(&self, patch: &FramePatch) -> bool {
        self.plan.as_ref().is_some_and(|plan| plan.accepts(patch))
    }
    /// Apply a patch and share unchanged drawing planes with the original frame.
    ///
    /// # Errors
    ///
    /// Rejects unsupported edits, invalid geometry or unavailable drawing resources.
    pub fn patched(&self, index: &GlyphIndex, patch: FramePatch) -> Result<Self, EngineError>
    where
        A: Clone,
    {
        let mut next = self.clone();
        let plan = next
            .plan
            .as_mut()
            .ok_or(EngineError::Unavailable("panel has no retained layers"))?;
        let changes = plan.apply(index, patch, &mut next.semantics)?;
        if changes.hits {
            next.targets = crate::bindings::Targets::shared(plan.targets(&mut next.semantics)?);
        }
        if changes.stream {
            next.refresh_planes(index)?;
        }
        Ok(next)
    }
}

fn overlays(
    index: &GlyphIndex,
    plan: &RenderPlan,
    previous: &[WorldPlane],
) -> Result<Vec<WorldPlane>, EngineError> {
    forma_font_compiler::retry_sampling(|step| overlays_at(index, plan, previous, step))
}
fn overlays_at(
    index: &GlyphIndex,
    plan: &RenderPlan,
    previous: &[WorldPlane],
    step: i32,
) -> Result<Vec<WorldPlane>, EngineError> {
    let visual = plan.visual_opacity()?;
    let mut profile = plan.profile;
    let mut counts = std::collections::BTreeMap::new();
    let rasters = Raster::world(visual.as_ref().unwrap_or(plan), index)?;
    let mut result = Vec::with_capacity(rasters.len());
    for raster in rasters {
        let native = !raster.native.is_empty();
        let ordinal = counts.entry((raster.native_layer, native)).or_insert(0);
        let id = WorldPlaneId {
            dynamic: true,
            source_layer: raster.native_layer,
            native,
            ordinal: *ordinal,
        };
        *ordinal += 1;
        let old = previous.iter().find(|p| p.id == id).map(|p| &p.stream);
        let stream = flat::append(
            index,
            profile,
            FlatMetrics::World,
            &GlyphStream::default(),
            &raster,
            step,
            old.map(AsRef::as_ref),
        )?;
        profile.check_budget("world glyphs", stream.glyphs, profile.budget.glyphs)?;
        profile.check_budget(
            "world component JSON",
            stream.bytes,
            profile.budget.component_bytes,
        )?;
        profile.budget.glyphs -= stream.glyphs;
        profile.budget.component_bytes -= stream.bytes;
        let stream = match old {
            Some(old) if **old == stream => Arc::clone(old),
            _ => Arc::new(stream),
        };
        let image = raster
            .native
            .first()
            .and_then(|stamp| stamp.world_image())
            .map(|(bounds, angle, alpha)| crate::WorldImage {
                bounds,
                angle,
                alpha,
            });
        result.push(WorldPlane { id, stream, image });
    }
    Ok(result)
}
