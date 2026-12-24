use super::{Fragment, RenderPlan};
use forma_assets::GlyphIndex;
use forma_font_compiler::RecipeRecorder;
use forma_layout::recompose;
use forma_model::{Affine2, DisplayList, EngineError};
use forma_projection::Semantics;
use std::{collections::BTreeMap, sync::Arc};

/// Edits to retained layers keyed by their resolved paths.
#[derive(Debug, Default, Clone)]
pub struct FramePatch(
    BTreeMap<String, Change>,
    pub(super) Option<Box<super::states::Update>>,
);

#[derive(Debug, Default, Clone)]
struct Change {
    list: Option<DisplayList>,
    surface: Option<Box<forma_model::Appearance>>,
    transform: Option<Affine2>,
    opacity: Option<u8>,
    visible: Option<bool>,
    label: Option<String>,
}

impl FramePatch {
    /// Apply later edits per property without losing other changes to the same layer.
    pub fn merge(&mut self, later: Self) {
        if later.1.is_some() {
            self.1 = later.1;
        }
        for (key, change) in later.0 {
            let target = self.0.entry(key).or_default();
            if change.list.is_some() {
                target.list = change.list;
            }
            if change.surface.is_some() {
                target.surface = change.surface;
            }
            if change.transform.is_some() {
                target.transform = change.transform;
            }
            if change.visible.is_some() {
                target.visible = change.visible;
            }
            if change.opacity.is_some() {
                target.opacity = change.opacity;
            }
            if change.label.is_some() {
                target.label = change.label;
            }
        }
    }

    /// Leave explicitly overridden pose channels untouched in a visual-only patch.
    pub fn exclude_overrides(&mut self, overrides: &Self) {
        self.0.retain(|key, change| {
            if let Some(fixed) = overrides.0.get(key) {
                if fixed.transform.is_some() {
                    change.transform = None;
                }
                if fixed.opacity.is_some() {
                    change.opacity = None;
                }
            }
            change.list.is_some()
                || change.surface.is_some()
                || change.transform.is_some()
                || change.visible.is_some()
                || change.opacity.is_some()
                || change.label.is_some()
        });
    }

    // The cells were compiled with identical geometry and material.
    pub(crate) fn travel_frame(&mut self, key: &str, surface: forma_model::Appearance) {
        self.0.entry(key.to_owned()).or_default().surface = Some(Box::new(surface));
    }

    // Restrict incremental repaint to unchanged, opaque surface geometry.
    // Other fills and outlines may need different materials and a full projection.
    pub(crate) fn surface(
        &mut self,
        key: &str,
        from: &forma_model::Appearance,
        to: &forma_model::Appearance,
    ) -> bool {
        use forma_model::Background;
        let solid = |appearance: &forma_model::Appearance| {
            matches!(appearance.background, Some(Background::Solid(c)) if c.alpha() == 255)
                && appearance.border.is_none_or(|b| b.color.alpha() == 255)
                && appearance.shadow.is_none()
        };
        if !solid(from)
            || !solid(to)
            || from.corners != to.corners
            || from.border.map(|b| b.width) != to.border.map(|b| b.width)
            || from.background_viewport != to.background_viewport
        {
            return false;
        }
        self.0.entry(key.to_owned()).or_default().surface = Some(Box::new(to.clone()));
        true
    }

    /// Compute supported changes, returning `None` when the new tree needs a full render.
    pub fn between<A: PartialEq>(
        old: &forma_model::Node<A>,
        next: &forma_model::Node<A>,
    ) -> Option<Self> {
        // A paint patch retains the previous input map and mount metadata.
        // A new component family or set of draft owners needs a new frame.
        if old.design != next.design || old.locals != next.locals {
            return None;
        }
        let mut patch = Self::default();
        patch.diff(old, next).then_some(patch)
    }
    /// Whether the patch contains no layer edits.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty() && self.1.is_none()
    }
    fn diff<A: PartialEq>(
        &mut self,
        old: &forma_model::Node<A>,
        next: &forma_model::Node<A>,
    ) -> bool {
        // Branch selection needs the allocated width. An inactive branch can reuse
        // a key from the active one, so never patch through a responsive boundary.
        if !old.variants.is_empty() || !next.variants.is_empty() {
            return old == next;
        }
        if old.key != next.key
            || old.skin != next.skin
            || old.theme_source != next.theme_source
            || old.role != next.role
            || old.state != next.state
            || old.paint != next.paint
            || old.foregrounds != next.foregrounds
            || old.hit != next.hit
            || old.cursor != next.cursor
            || old.drag_cursor != next.drag_cursor
            || old.description != next.description
            || old.range != next.range
            || old.range_track != next.range_track
            || old.hit_shape != next.hit_shape
            || old.focus != next.focus
            || old.drag_action != next.drag_action
            || old.scroll != next.scroll
            || old.action != next.action
            || old.secondary_action != next.secondary_action
            || old.tooltip != next.tooltip
            || old.sound != next.sound
            || old.shortcuts != next.shortcuts
            || old.page_shortcuts != next.page_shortcuts
            || old.animation_action != next.animation_action
            || old.transition != next.transition
            || old.children.len() != next.children.len()
        {
            return false;
        }
        if old.style != next.style {
            let mut rest = old.style.clone();
            rest.appearance.clone_from(&next.style.appearance);
            if old.layer.is_none()
                || old.paint.is_some()
                || rest != next.style
                || !self.surface(&next.key, &old.style.appearance, &next.style.appearance)
            {
                return false;
            }
        }
        let redraw = old.draws != next.draws;
        let relabel = old.label != next.label;
        if redraw || old.layer != next.layer || relabel {
            let (Some(before), Some(after)) = (old.layer, next.layer) else {
                return false;
            };
            if before.draw_only != after.draw_only
                || before.snap_translation != after.snap_translation
                || before.pivot != after.pivot
                || old.label.is_some() != next.label.is_some()
            {
                return false;
            }
            let change = self.0.entry(next.key.clone()).or_default();
            change.transform = Some(after.transform);
            change.opacity = Some(after.opacity);
            change.visible = Some(after.visible);
            change.list = redraw.then(|| DisplayList(next.draws.clone()));
            change.label = next.label.as_ref().filter(|_| relabel).cloned();
        }
        old.children
            .iter()
            .zip(&next.children)
            .all(|(old, next)| self.diff(old, next))
    }
    /// Sample a normalized input into a retained drawing.
    #[must_use]
    pub fn value(
        self,
        key: impl Into<String>,
        paint: forma_model::ValuePaint,
        fraction: f64,
    ) -> Self {
        self.redraw(key, DisplayList::record(|p| p.value(paint, fraction)))
    }
    /// Replace the drawing list once. Animated sources use their current sample or frame zero.
    #[must_use]
    pub fn redraw(mut self, key: impl Into<String>, list: DisplayList) -> Self {
        self.0.entry(key.into()).or_default().list = Some(list);
        self
    }
    /// Replace the layer transform with a translation in logical pixels.
    #[must_use]
    pub fn translate(self, key: impl Into<String>, left: i32, top: i32) -> Self {
        self.transform(key, Affine2::translation(left, top))
    }
    /// Set the layer's local affine transform.
    #[must_use]
    pub fn transform(mut self, key: impl Into<String>, transform: Affine2) -> Self {
        self.0.entry(key.into()).or_default().transform = Some(transform);
        self
    }
    /// Set the layer opacity from 0 (transparent) to 255 (opaque).
    #[must_use]
    pub fn opacity(mut self, key: impl Into<String>, opacity: u8) -> Self {
        self.0.entry(key.into()).or_default().opacity = Some(opacity);
        self
    }
    /// Show or hide the layer without changing its layout allocation.
    #[must_use]
    pub fn visible(mut self, key: impl Into<String>, visible: bool) -> Self {
        self.0.entry(key.into()).or_default().visible = Some(visible);
        self
    }
    /// Change the existing semantic label of a retained layer.
    #[must_use]
    pub fn label(mut self, key: impl Into<String>, label: impl Into<String>) -> Self {
        self.0.entry(key.into()).or_default().label = Some(label.into());
        self
    }
}

#[derive(Default)]
pub(crate) struct Changes {
    pub hits: bool,
    pub stream: bool,
}

impl RenderPlan {
    pub fn accepts(&self, patch: &FramePatch) -> bool {
        patch.0.iter().all(|(key, change)| {
            self.bindings
                .get(key)
                .is_some_and(|binding| change.surface.is_none() || binding.surface.is_some())
        })
    }

    fn retained_stamps(&self, patch: &FramePatch) -> Result<usize, EngineError> {
        let mut retained = self.stamps;
        for (key, change) in &patch.0 {
            let binding = self
                .bindings
                .get(key)
                .ok_or_else(|| EngineError::UnknownLayer(key.clone()))?;
            if change.surface.is_some() {
                let surface = binding
                    .surface
                    .ok_or(EngineError::InvalidState("missing surface"))?;
                retained -= self.fragments[surface].stamps();
            }
            if change.list.is_some() {
                retained -= self.fragments[binding.fragment].stamps();
            }
        }
        Ok(retained)
    }

    pub(crate) fn apply(
        &mut self,
        index: &GlyphIndex,
        mut patch: FramePatch,
        semantics: &mut Arc<[Semantics]>,
    ) -> Result<Changes, EngineError> {
        let mut changes = Changes::default();
        if let Some(active) = patch.1.take() {
            changes.stream = self.apply_states(index, *active, &mut patch)?;
        }
        let retained = self.retained_stamps(&patch)?;
        let mut recorder = RecipeRecorder::replacing(index, self.profile, retained);
        let engine = forma_layout::Engine::new(index.text());
        let engine = engine
            .with_resources(index.layers(), index.native_fonts())
            .with_pixels(index);
        let mut surface_stamps = 0;
        let mut dirty = Vec::new();
        let mut geometry_changed = false;
        for (key, change) in patch.0 {
            let binding = self
                .bindings
                .get(&key)
                .ok_or_else(|| EngineError::UnknownLayer(key.clone()))?;
            let node = &self.nodes[binding.layer];
            if let Some(appearance) = change.surface {
                let surface = binding
                    .surface
                    .ok_or(EngineError::InvalidState("missing surface"))?;
                let (items, states) = engine.record_surface(self.profile, node, *appearance)?;
                // A focused or pressed outline can have a different cost from the base.
                // Charge only the variant that will actually be displayed.
                let base = recorder.alternative(|rec| {
                    Fragment::record(rec, binding.layer, &items, binding.clip)
                })?;
                let painted = if let Some(state) = states {
                    let variants = Self::record_variants(
                        &mut recorder,
                        binding.layer,
                        &items,
                        binding.clip,
                        &key,
                        &state,
                    )?;
                    self.states.repaint(surface, &state, base, variants)?
                } else {
                    base
                };
                surface_stamps += painted.stamps();
                self.fragments[surface] = painted;
                changes.stream = true;
            }
            let mut label = change.label;
            if label.is_some() && node.label.is_none() && !self.named.contains(&binding.layer) {
                Arc::make_mut(&mut self.named).insert(binding.layer);
            }
            if let Some(list) = change.list {
                let (mut items, inferred) = engine.record(
                    self.profile,
                    node.origin,
                    node.content,
                    node.style
                        .as_deref()
                        .ok_or(EngineError::InvalidState("editable layer has no style"))?,
                    &list,
                )?;
                // Release each intermediate before allocating the next representation.
                drop(list);
                for item in &mut items {
                    if let forma_projection::DrawOp::Image { animation, .. } = &mut item.op {
                        *animation = None;
                    }
                    crate::images::prepare_item(
                        item,
                        match self.output {
                            super::Output::Screen => None,
                            super::Output::Flat { metrics, .. } => Some(metrics),
                        },
                        &key,
                    )?;
                }
                if matches!(self.output, super::Output::Flat { .. })
                    && items
                        .iter()
                        .any(|item| item.options != forma_model::PaintOptions::DEFAULT)
                {
                    return Err(EngineError::Unavailable("local effects require HUD"));
                }
                let part = &self.fragments[binding.fragment];
                let next = Fragment::record(&mut recorder, binding.layer, &items, binding.clip)?;
                drop(items);
                if next != *part {
                    self.fragments[binding.fragment] = next;
                    changes.stream |= self.layer_states[binding.layer].visible.is_some();
                }
                if label.is_none()
                    && node.label.is_none()
                    && !self.named.contains(&binding.layer)
                    && binding.semantic.is_some()
                {
                    label = Some(inferred.unwrap_or(key));
                }
            }
            if let (Some(label), Some(position)) = (label, binding.semantic)
                && semantics[position].label != label
            {
                Arc::make_mut(semantics)[position].label = label.into();
            }
            let before = self.layer_states[binding.layer].pose;
            let mut layer = before;
            if let Some(value) = change.transform {
                layer.transform = value;
            }
            if let Some(value) = change.opacity {
                layer.opacity = value;
            }
            if let Some(value) = change.visible {
                layer.visible = value;
            }
            if layer != before {
                self.layer_states[binding.layer].pose = layer;
                changes.stream = true;
                // Opacity affects picking only at zero. Crossing full opacity
                // also changes whether descendants require compositing.
                let moved = before.transform != layer.transform
                    || before.visible != layer.visible
                    || (before.opacity == 0) != (layer.opacity == 0);
                geometry_changed |= moved;
                if moved || (before.opacity == 255) != (layer.opacity == 255) {
                    if dirty.is_empty() {
                        dirty.resize(self.nodes.len(), false);
                    }
                    dirty[binding.layer] = true;
                }
            }
        }
        self.stamps = recorder.stamps() + surface_stamps;
        if surface_stamps != 0 {
            self.profile.check_budget(
                "recipe stamps",
                self.stamps,
                forma_font_compiler::MAX_RECIPE_STAMPS,
            )?;
        }
        if !dirty.is_empty() {
            recompose(&self.nodes, &mut self.layer_states, &mut dirty)?;
        }
        if geometry_changed {
            changes.hits = self
                .sources
                .iter()
                .any(|source| source.layer.is_some_and(|id| dirty[id]))
                || self
                    .modals
                    .iter()
                    .any(|modal| modal.layer.is_some_and(|id| dirty[id]));
        }
        Ok(changes)
    }
}
