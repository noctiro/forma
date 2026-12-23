mod build;
mod damage;
mod patch;
mod scroll;
mod snapshot;
mod states;
pub(crate) use scroll::InteractionMap;
pub use scroll::{ScrollHint, ScrollRoute, ScrollUpdate};

pub use damage::Damage;
pub(crate) use damage::StaticEffects;
pub use patch::FramePatch;

use forma_assets::GlyphIndex;
use forma_font_compiler::{GlyphRecipe, GlyphStream, HudWriter, RecipeRecorder};
use forma_layout::active_modal;
use forma_model::{Affine2, EngineError, Rect};
use forma_projection::{DrawOp, HitSource, Modal, Primitive, ResolvedHits, SceneNode, Semantics};
use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

type DrawingRun = (Option<Arc<forma_projection::PaintScope>>, Fragment);
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Fragment {
    drawing: Option<Arc<[DrawingRun]>>,
    pub layer: Option<usize>,
    pub recipe: Arc<GlyphRecipe>,
    pub vectors: Option<Arc<[Primitive]>>,
    pub text: bool,
    pub runs: Option<Arc<[StampRun]>>,
    pub has_effect: bool,
}

impl Fragment {
    fn new(layer: Option<usize>, items: &[Primitive], recipe: GlyphRecipe) -> Self {
        let vectors = (!items.is_empty()
            && items.iter().all(|item| {
                matches!(item.op, DrawOp::Vector { .. })
                    && item.options == forma_model::PaintOptions::DEFAULT
            }))
        .then(|| Arc::from(items));
        Self {
            drawing: None,
            layer,
            recipe: Arc::new(recipe),
            vectors,
            runs: None,
            text: items
                .iter()
                .any(|item| matches!(item.op, DrawOp::TextRun { .. })),
            has_effect: items.iter().any(|item| item.options.effect.animated()),
        }
    }
    fn stamps(&self) -> usize {
        self.drawing.as_ref().map_or_else(
            || self.recipe.0.len(),
            |parts| parts.iter().map(|(_, p)| p.recipe.0.len()).sum(),
        )
    }
    fn record(
        recorder: &mut RecipeRecorder<'_, '_>,
        layer: usize,
        items: &[Primitive],
        fixed: Rect,
    ) -> Result<Self, EngineError> {
        if !items.iter().any(|p| p.scope.is_some()) {
            return Self::record_run(recorder, layer, items, fixed);
        }
        let mut parts = Vec::new();
        for batch in items.chunk_by(|a, b| match (&a.scope, &b.scope) {
            (Some(x), Some(y)) => Arc::ptr_eq(x, y),
            (None, None) => true,
            _ => false,
        }) {
            parts.push((
                batch[0].scope.clone(),
                Self::record_run(recorder, layer, batch, fixed)?,
            ));
        }
        let mut result = Self::new(Some(layer), items, GlyphRecipe::default());
        result.drawing = Some(parts.into());
        Ok(result)
    }
    fn record_run(
        recorder: &mut RecipeRecorder<'_, '_>,
        layer: usize,
        items: &[Primitive],
        fixed: Rect,
    ) -> Result<Self, EngineError> {
        if !items
            .iter()
            .any(|item| item.local_clip || item.options != forma_model::PaintOptions::DEFAULT)
        {
            return Ok(Self::new(
                Some(layer),
                items,
                recorder.record_layer(items, fixed, |_, _| {})?,
            ));
        }
        let mut runs: Vec<StampRun> = Vec::new();
        let recipe = recorder.record_layer(items, fixed, |item, range| {
            let clip =
                (item.local_clip && !matches!(item.op, DrawOp::Fill(_))).then_some(item.clip);
            let effect = item.options;
            if let Some(last) = runs.last_mut()
                && last.clip == clip
                && last.options == effect
            {
                last.range.end = range.end;
            } else {
                runs.push(StampRun {
                    range,
                    clip,
                    options: effect,
                });
            }
        })?;
        let mut part = Self::new(Some(layer), items, recipe);
        part.runs = Some(runs.into());
        Ok(part)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StampRun {
    pub range: std::ops::Range<usize>,
    pub clip: Option<Rect>,
    pub options: forma_model::PaintOptions,
}

#[derive(Debug, Clone)]
struct Binding {
    layer: usize,
    fragment: usize,
    surface: Option<usize>,
    clip: Rect,
    semantic: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Output {
    Screen,
    Flat {
        prefix: usize,
        metrics: forma_font_compiler::FlatMetrics,
    },
}

#[derive(Debug, Clone)]
pub(super) struct RenderPlan {
    states: states::States,
    pub fragments: snapshot::Snapshot<Fragment>,
    modals: Arc<[Modal]>,
    named: Arc<std::collections::BTreeSet<usize>>,
    stamps: usize,
    pub profile: forma_model::Profile,
    output: Output,
    pub nodes: Arc<[SceneNode]>,
    pub layer_states: snapshot::Snapshot<forma_projection::LayerState>,
    pub scroll_regions: Arc<[forma_projection::ScrollRegion]>,
    bindings: Arc<BTreeMap<String, Binding>>,
    sources: Arc<[HitSource]>,
}

impl RenderPlan {
    pub fn layout_boxes<'a>(
        &self,
        original: &'a [forma_projection::BoxInfo],
    ) -> Cow<'a, [forma_projection::BoxInfo]> {
        let mut boxes = Cow::Borrowed(original);
        for (node, layer) in self.nodes.iter().zip(self.layer_states.iter()) {
            if node.group.is_some() {
                continue;
            }
            let area = &boxes[node.node];
            let clip = layer.visible.unwrap_or_default();
            if area.bounds != layer.bounds || area.clip != clip {
                let area = &mut boxes.to_mut()[node.node];
                area.bounds = layer.bounds;
                area.clip = clip;
            }
        }
        boxes
    }

    pub fn moving_hit_bounds(&self) -> Option<Rect> {
        self.sources
            .iter()
            .filter(|source| source.action.is_some() || source.secondary_action.is_some())
            .filter_map(|source| source.layer.map(|id| &self.nodes[id]))
            .filter(|layer| layer.can_move)
            .map(|layer| layer.fixed)
            .reduce(Rect::union)
    }
    pub fn modal_chain(&self) -> Vec<&str> {
        let Some(top) = self.modal() else {
            return Vec::new();
        };
        let mut chain = vec![top.key.as_str()];
        let mut layer = top.layer.and_then(|i| self.nodes[i].parent);
        while let Some(i) = layer {
            if let Some(m) = self.modals.iter().find(|m| m.layer == Some(i)) {
                chain.push(&m.key);
            }
            layer = self.nodes[i].parent;
        }
        chain.reverse();
        chain
    }
    pub fn modal(&self) -> Option<&Modal> {
        active_modal(&self.modals, &self.layer_states)
    }
    pub fn stream(
        &self,
        index: &GlyphIndex,
        previous: Option<&GlyphStream>,
    ) -> Result<GlyphStream, EngineError> {
        if let Some(visual) = self.visual_opacity()? {
            return visual.stream(index, previous);
        }
        if self.fragments.iter().any(|part| self.requires_clip(part))
            || self
                .layer_states
                .iter()
                .any(|world| world.visible.is_some() && world.composite)
        {
            return super::composite::render(self, index, previous);
        }
        let direct = (|| {
            let mut writer = HudWriter::new(index, self.profile, previous);
            for part in self.fragments.iter() {
                if let Some(layer) = part.layer {
                    let world = &self.layer_states[layer];
                    if let (Some(offset), Some(clip)) = (world.matrix.offset(), world.visible) {
                        writer.append(&part.recipe, offset, Some(clip))?;
                    }
                } else {
                    writer.append(&part.recipe, [0, 0], None)?;
                }
            }
            writer.finish()
        })();
        if matches!(direct, Err(EngineError::Budget { .. }))
            && self
                .fragments
                .iter()
                .any(|part| part.layer.is_some() && !part.text && !part.has_effect)
        {
            let mut reduced = self.clone();
            let layer_states = &mut reduced.layer_states;
            for part in self.fragments.iter() {
                if let Some(layer) = part.layer
                    && !part.text
                    && !part.has_effect
                    && !part.recipe.0.is_empty()
                {
                    layer_states[layer].composite = true;
                }
            }
            return super::composite::render(&reduced, index, previous);
        }
        direct
    }

    pub fn requires_clip(&self, part: &Fragment) -> bool {
        part.layer.is_some_and(|layer| {
            let world = &self.layer_states[layer];
            if (world.matrix != Affine2::IDENTITY || world.visible != Some(self.profile.bounds()))
                && part.recipe.0.iter().any(|s| {
                    matches!(
                        s.kind,
                        forma_font_compiler::StampKind::CanvasFill(..)
                            | forma_font_compiler::StampKind::Asset { .. }
                    )
                })
            {
                return true;
            }
            part.runs.as_deref().unwrap_or_default().iter().any(|run| {
                run.clip.is_some_and(|clip| {
                    world.matrix != Affine2::IDENTITY
                        || world
                            .visible
                            .is_none_or(|area| clip.intersect(area) != Some(clip))
                })
            })
        })
    }

    pub fn targets(&self, semantics: &mut Arc<[Semantics]>) -> Result<ResolvedHits, EngineError> {
        forma_layout::reproject_hits(
            &self.sources,
            &self.layer_states,
            semantics,
            self.modal().map(|item| item.node),
        )
    }
}
