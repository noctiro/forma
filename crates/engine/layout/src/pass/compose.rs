use forma_model::{Affine2, EngineError, Layer};
use forma_projection::{Geometry, HitSource, LayerState, SceneNode};
use std::{
    ops::{Index, IndexMut},
    sync::Arc,
};

/// Compute transforms, visibility and clips in parent-before-child order.
///
/// # Errors
///
/// Returns an error when a composed transform or its bounds exceed scene limits.
///
/// # Panics
///
/// Panics if a parent or anchor refers to a layer that has yet to be resolved.
pub fn compose(nodes: &[SceneNode]) -> Result<Vec<LayerState>, EngineError> {
    let mut layer_states = Vec::with_capacity(nodes.len());
    for node in nodes {
        layer_states.push(resolve(nodes, &layer_states, node, node.layer, [0, 0])?);
    }
    Ok(layer_states)
}

/// Recompute dirty layers and propagate changes to descendants and anchored layers.
///
/// # Errors
///
/// Reports invalid geometry or transforms.
///
/// # Panics
///
/// Panics if the state or dirty arrays do not cover the referenced layer indices.
pub fn recompose(
    nodes: &[SceneNode],
    layer_states: &mut (impl IndexMut<usize, Output = LayerState> + ?Sized),
    dirty: &mut [bool],
) -> Result<(), EngineError> {
    for (index, node) in nodes.iter().enumerate() {
        if dirty[index]
            || node.parent.is_some_and(|parent| dirty[parent])
            || node.anchor.is_some_and(|(anchor, ..)| dirty[anchor])
        {
            dirty[index] = true;
            layer_states[index] = resolve(
                nodes,
                layer_states,
                node,
                layer_states[index].pose,
                layer_states[index].scroll,
            )?;
        }
    }
    Ok(())
}

fn resolve(
    nodes: &[SceneNode],
    layer_states: &(impl Index<usize, Output = LayerState> + ?Sized),
    node: &SceneNode,
    pose: Layer,
    scroll: [i32; 2],
) -> Result<LayerState, EngineError> {
    let mut matrix = pose.matrix(node.bounds)?;
    if scroll != [0, 0] {
        matrix = matrix.then(Affine2::translation(scroll[0], scroll[1]))?;
    }
    let mut clip = Some(node.fixed);
    let mut clips = Arc::default();
    let mut composite =
        pose.opacity != 255 || matches!(node.group, Some(forma_model::GroupEffect::Clip(..)));
    if let Some((anchor, side, gap)) = node.anchor {
        if let Some(target) = layer_states[anchor]
            .visible
            .and_then(|target| target.intersect(node.fixed))
        {
            let popup = super::overlay::place(node.bounds, target, node.fixed, side, gap);
            matrix = matrix.then(Affine2::translation(
                popup.left - node.bounds.left,
                popup.top - node.bounds.top,
            ))?;
        } else {
            clip = None;
        }
    } else if let Some(index) = node.parent {
        let parent = &layer_states[index];
        matrix = matrix.then(parent.matrix)?;
        let parent_node = &nodes[index];
        let content = parent_node.content;
        clips = Arc::clone(&parent.geometry.clips);
        if parent_node.clip_children {
            let viewport = parent.matrix.bounds(content)?;
            clip = parent.visible.and_then(|area| area.intersect(viewport));
            if parent.matrix.offset().is_none() {
                let mut chain = clips.to_vec();
                chain.push((parent.geometry.inverse, content));
                clips = chain.into();
            }
        } else {
            clip = parent.inherited_clip;
        }
        if node.group.is_some() {
            let viewport = parent.matrix.bounds(node.fixed)?;
            clip = clip.and_then(|c| c.intersect(viewport));
            if parent.matrix.offset().is_none() {
                let mut chain = clips.to_vec();
                chain.push((parent.geometry.inverse, node.fixed));
                clips = chain.into();
            }
        }
        composite |= parent.composite;
    }
    let bounds = matrix.bounds(node.bounds)?;
    let inverse = matrix.inverse();
    let inherited_clip = clip.filter(|_| pose.visible && pose.opacity > 0 && inverse.is_some());
    let visible = inherited_clip.and_then(|area| bounds.intersect(area));
    composite |= matrix.offset().is_none() || visible != bounds.intersect(node.fixed);
    Ok(LayerState {
        scroll,
        pose,
        matrix,
        bounds,
        visible,
        inherited_clip,
        composite,
        geometry: Geometry {
            inverse: inverse.unwrap_or_default(),
            bounds: node.bounds,
            clips,
        },
    })
}

/// The current extent of an input region. Retained frames borrow the
/// transform and clip chain directly from their layer snapshot.
pub(super) struct HitArea<'a> {
    pub source: &'a HitSource,
    pub bounds: forma_model::Rect,
    pub clip: forma_model::Rect,
    pub geometry: Option<&'a Geometry>,
}

impl<'a> HitArea<'a> {
    pub fn new(
        source: &'a HitSource,
        layers: Option<&'a (impl Index<usize, Output = LayerState> + ?Sized)>,
    ) -> Self {
        if let (Some(layer), Some(states)) = (source.layer, layers) {
            let world = &states[layer];
            Self {
                source,
                bounds: world.bounds,
                clip: world.visible.unwrap_or_default(),
                geometry: (world.matrix.offset().is_none() || !world.geometry.clips.is_empty())
                    .then_some(&world.geometry),
            }
        } else {
            Self {
                source,
                bounds: source.area.bounds,
                clip: source.area.clip,
                geometry: source.geometry.as_ref(),
            }
        }
    }
}

/// Apply composed layer geometry to the corresponding input sources.
pub fn transform_sources(sources: &mut [HitSource], layer_states: &[LayerState]) {
    for source in sources.iter_mut().filter(|source| source.layer.is_some()) {
        let area = HitArea::new(source, Some(layer_states));
        let (bounds, clip, geometry) = (area.bounds, area.clip, area.geometry.cloned());
        source.area.bounds = bounds;
        source.area.clip = clip;
        source.geometry = geometry;
    }
}
