//! Resolve a fixed-size decoration before a pack's surfaces are sampled.
use crate::Engine;
use forma_model::{EngineError, Node, Profile, Resolved, StaticLayerRef};
use forma_projection::StaticLayer;
use std::convert::Infallible;

impl Engine<'_> {
    /// Bake a passive subtree into local drawing commands. A layer can be
    /// clipped and positioned freely, and has no independent input identity.
    ///
    /// # Errors
    ///
    /// Reports invalid dimensions, interactive or animated content, nested layers and
    /// layout failures.
    pub fn compile_layer(
        &self,
        target: &StaticLayerRef,
        root: Node<Infallible>,
        catalog: &dyn forma_model::PixelCatalog,
    ) -> Result<StaticLayer, EngineError> {
        use forma_model::{Capabilities, Paint};
        target.validate()?;
        root.check_images(Some(catalog))?;
        Capabilities::STATIC_LAYER.validate(&root)?;
        let nested = |paint: &Paint| matches!(paint, Paint::StaticLayer(_));
        let mut stack = vec![&root];
        while let Some(node) = stack.pop() {
            if node.image_sources().any(|src| src.animation().is_some())
                || node.transition.is_some()
                || node.layer.is_some()
                || node.skin.is_some()
                || node.paint.as_ref().is_some_and(nested)
                || node.local_draws().any(|draw| nested(&draw.paint))
            {
                return Err(EngineError::Layout(format!(
                    "static layer '{}' contains dynamic or nested content at '{}'",
                    target.name, node.key
                )));
            }
            stack.extend(&node.children);
            stack.extend(node.variants.iter().map(|(_, variant)| variant));
        }
        let scene = self.project(
            Resolved::from(root).tree(),
            Profile::new(target.width, target.height),
        )?;
        if scene.display_list.iter().any(|item| item.scope.is_some())
            || !scene.targets.is_empty()
            || !scene.preload.is_empty()
            || !scene.scroll_regions.is_empty()
        {
            return Err(EngineError::Layout(format!(
                "static layer '{}' must be passive",
                target.name
            )));
        }
        let mut items = scene.display_list;
        for item in &mut items {
            item.prepare_image(true, &scene.layout.boxes[item.node].key, "static layer")?;
            item.node = 0;
            item.local_clip = false;
        }
        items.retain(|i| i.bounds.intersect(i.clip).is_some());
        StaticLayer::bake(target, items)
    }
}
