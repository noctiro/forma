use super::{Binding, Fragment, Output, RenderPlan, states::Alternative};
use forma_font_compiler::RecipeRecorder;
use forma_model::EngineError;
use forma_projection::{DrawOp, PaintKind, Projection, SceneNode};
use std::{collections::BTreeMap, sync::Arc};

impl RenderPlan {
    pub(super) fn record_variants(
        recorder: &mut RecipeRecorder<'_, '_>,
        layer: usize,
        batch: &[forma_projection::Primitive],
        clip: forma_model::Rect,
        key: &str,
        s: &forma_projection::StatePaint,
    ) -> Result<Vec<(Alternative, u8)>, EngineError> {
        let mut variants = Vec::with_capacity(s.alternatives.len());
        for (slot, (items, opacity)) in s.alternatives.iter().enumerate() {
            if let Some(rgb) = tint_only(batch, items) {
                variants.push((Alternative::Tint(rgb), *opacity));
                continue;
            }
            let part = recorder
                .alternative(|rec| Fragment::record(rec, layer, items, clip))
                .map_err(|e| EngineError::Field(format!("{} state {}: {e}", key, slot + 1)))?;
            variants.push((Alternative::Paint(Box::new(part)), *opacity));
        }
        Ok(variants)
    }

    pub fn build(
        recorder: &mut RecipeRecorder<'_, '_>,
        projection: &mut Projection,
        output: Output,
    ) -> Result<Self, EngineError> {
        let flat = matches!(output, Output::Flat { .. });
        let spans = match output {
            Output::Screen => &projection.spans[..],
            Output::Flat { prefix, .. } => &projection.spans[prefix..],
        };
        let items = &projection.display_list;
        let nodes = &projection.layers;
        let canvas = projection.layout.profile.bounds();
        let fixed = |kind| match kind {
            _ if flat => Some(forma_assets::positioning::Material::default().clip),
            PaintKind::Static => None,
            PaintKind::Editable(layer) | PaintKind::Retained(layer) => Some(nodes[layer].fixed),
        };
        if !flat {
            let mut effects = vec![forma_model::PaintOptions::DEFAULT];
            for span in spans.iter().filter(|s| s.kind != PaintKind::Static) {
                for item in items[span.items.clone()]
                    .iter()
                    .chain(&projection.preload[span.preload.clone()])
                {
                    if !effects.contains(&item.options) {
                        effects.push(item.options);
                    }
                }
            }
            for effect in effects {
                recorder.prepare_composition(effect)?;
            }
        }
        if !projection.preload.is_empty() {
            for span in spans {
                for item in &projection.preload[span.preload.clone()] {
                    recorder.preload(item, fixed(span.kind))?;
                }
            }
        }
        let mut extra = Vec::new();
        let mut fragments = Vec::new();
        let mut states = super::states::States::default();
        let mut bindings = BTreeMap::new();
        let mut surface = None;
        for group in spans.chunk_by(|left, right| {
            left.states.is_none()
                && right.states.is_none()
                && left.kind == right.kind
                && !matches!(left.kind, PaintKind::Editable(_))
                && (!flat || left.node == right.node)
                && (left.kind != PaintKind::Static || left.node == right.node)
        }) {
            let (Some(span), Some(last)) = (group.first(), group.last()) else {
                continue;
            };
            let batch = &items[span.items.start..last.items.end];
            if batch.is_empty()
                && span.states.is_none()
                && !matches!(span.kind, PaintKind::Editable(_))
            {
                continue;
            }
            // A runtime image needs a compositable fragment even when
            // only its neighbours are editable.
            let sampled = span.kind == PaintKind::Static
                && batch.iter().any(|item| match &item.op {
                    DrawOp::Image { image, .. } => recorder.index().runtime_image(image).is_some(),
                    _ => false,
                });
            let Some(clip) = fixed(span.kind).or_else(|| sampled.then_some(canvas)) else {
                fragments.push(Fragment::new(None, batch, recorder.record(batch)?));
                continue;
            };
            let layer = match span.kind {
                PaintKind::Static => {
                    let area = &projection.layout.boxes[span.node];
                    let layer = nodes.len() + extra.len();
                    extra.push(SceneNode {
                        key: area.key.as_str().into(),
                        group: None,
                        node: span.node,
                        parent: None,
                        fixed: canvas,
                        bounds: area.clip,
                        origin: area.bounds,
                        content: area.clip,
                        clip_children: true,
                        can_move: false,
                        layer: Default::default(),
                        style: None,
                        skin: None,
                        has_content: true,
                        label: None,
                        anchor: None,
                    });
                    layer
                }
                PaintKind::Retained(layer) => {
                    surface = Some((layer, span.node, fragments.len()));
                    layer
                }
                PaintKind::Editable(layer) => {
                    recorder.prepare_editable(clip)?;
                    let key = &projection.layout.boxes[span.node].key;
                    bindings.insert(
                        key.clone(),
                        Binding {
                            layer,
                            fragment: fragments.len(),
                            surface: surface
                                .take()
                                .filter(|&(owner, node, _)| {
                                    !flat
                                        && owner == layer
                                        && node == span.node
                                        && can_repaint(&nodes[layer])
                                })
                                .map(|(_, _, index)| index),
                            clip,
                            semantic: None,
                        },
                    );
                    layer
                }
            };
            let base = Fragment::record(recorder, layer, batch, clip)?;
            let key = &projection.layout.boxes[span.node].key;
            if let Some(motion) = projection.tooltip_motion.get(key) {
                states.bind_tip(&motion.owner, key, motion, fragments.len(), batch, clip);
            }
            if let Some(s) = &span.states {
                let variants = Self::record_variants(recorder, layer, batch, clip, key, s)?;
                states.insert(s, key, fragments.len(), base.clone(), variants, clip);
            }
            fragments.push(base);
        }
        for (position, semantic) in projection.semantics.iter().enumerate() {
            if let Some(binding) = bindings.get_mut(semantic.key.as_str()) {
                binding.semantic = Some(position);
            }
        }
        projection
            .layer_states
            .extend(forma_layout::compose(&extra)?);
        projection.layers.extend(extra);
        Ok(Self {
            states,
            profile: projection.layout.profile,
            stamps: recorder.stamps(),
            output,
            named: Arc::default(),
            fragments: fragments.into(),
            nodes: std::mem::take(&mut projection.layers).into(),
            layer_states: std::mem::take(&mut projection.layer_states).into(),
            scroll_regions: std::mem::take(&mut projection.scroll_regions).into(),
            bindings: Arc::new(bindings),
            sources: std::mem::take(&mut projection.sources).into(),
            modals: std::mem::take(&mut projection.modals).into(),
        })
    }
}

// Only pure surfaces can be recorded without measuring inline content or
// preparing image resources. Check each independent state once at binding time.
fn can_repaint(node: &SceneNode) -> bool {
    use forma_model::{Background, BackgroundPatch, FillValue};
    !node.has_content
        && node.skin.as_ref().is_none_or(|skin| {
            [1, 2, 4].into_iter().all(|mask| {
                let patch = skin.patch(mask);
                patch.image.is_none()
                    && patch.shadow.is_none()
                    && match patch.background {
                        None
                        | Some(
                            BackgroundPatch::Mix { .. }
                            | BackgroundPatch::Replace(FillValue::Paint(Background::Solid(_))),
                        ) => true,
                        Some(BackgroundPatch::Replace(FillValue::Paint(Background::Image(
                            image,
                        )))) => image
                            .source()
                            .pixels()
                            .is_some_and(|p| p.animation().is_none()),
                        _ => false,
                    }
            })
        })
}

// Opaque rectangles use identical carrier geometry at every RGB value. Store
// only the color, materializing stamps for the few actively hovered controls.
fn tint_only(
    base: &[forma_projection::Primitive],
    alt: &[forma_projection::Primitive],
) -> Option<u32> {
    use forma_projection::DrawOp;
    let ([a], [b]) = (base, alt) else { return None };
    if a.bounds != b.bounds || a.clip != b.clip || a.options != b.options {
        return None;
    }
    match (&a.op, &b.op) {
        (DrawOp::Fill(_), DrawOp::Fill(rgb)) => Some(*rgb),
        (
            DrawOp::Vector {
                rounded_fill: Some((r, _)),
                ..
            },
            DrawOp::Vector {
                rounded_fill: Some((s, rgb)),
                ..
            },
        ) if r == s => Some(*rgb),
        _ => None,
    }
}
