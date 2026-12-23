//! Packaged drawing commands use coordinates relative to one decorative leaf.
use crate::{DrawOp, Primitive};
use forma_model::{EngineError, PaintOptions, Rect, StaticLayerRef};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

/// Packaged decorations indexed by their namespaced identifiers.
pub type StaticLayers = BTreeMap<String, StaticLayer>;

/// Precomputed drawing commands in the coordinate space of a decorative leaf.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaticLayer {
    /// Logical width used during compilation.
    pub width: u16,
    /// Logical height used during compilation.
    pub height: u16,
    /// Shared local drawing commands in paint order.
    items: Arc<[StaticPrimitive]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StaticPrimitive {
    bounds: Rect,
    clip: Rect,
    unsupported: Option<forma_model::UnsupportedPolicy>,
    op: StaticOp,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
struct StaticOp(DrawOp);
impl StaticLayer {
    /// Bake only local, passive primitives into a decoration.
    /// # Errors
    /// Rejects runtime state, invalid bounds and malformed drawing data.
    pub fn bake(target: &StaticLayerRef, items: Vec<Primitive>) -> Result<Self, EngineError> {
        let items = items
            .into_iter()
            .map(|item| {
                if item.scope.is_some()
                    || item.options != PaintOptions::DEFAULT
                    || item.local_clip
                    || item.node != 0
                    || matches!(
                        item.op,
                        DrawOp::Image {
                            animation: Some(_),
                            ..
                        }
                    )
                {
                    return Err(EngineError::Layout(format!(
                        "dynamic content in static layer '{}'",
                        target.name
                    )));
                }
                Ok(StaticPrimitive {
                    bounds: item.bounds,
                    clip: item.clip,
                    unsupported: item.unsupported,
                    op: StaticOp(item.op),
                })
            })
            .collect::<Result<Arc<[_]>, _>>()?;
        let result = Self {
            width: target.width,
            height: target.height,
            items,
        };
        result.validate(target)?;
        Ok(result)
    }
    /// Local drawing bounds and immutable commands in paint order.
    pub fn commands(&self) -> impl ExactSizeIterator<Item = (Rect, &DrawOp)> {
        self.items.iter().map(|item| (item.bounds, &item.op.0))
    }

    /// Check the stored commands against a layer reference.
    ///
    /// # Errors
    ///
    /// Rejects invalid references, mismatched dimensions, excessive command counts,
    /// nonlocal geometry, effects and malformed masks.
    pub fn validate(&self, target: &StaticLayerRef) -> Result<(), EngineError> {
        target.validate()?;
        let invalid = || EngineError::Layout(format!("invalid static layer '{}'", target.name));
        if (self.width, self.height) != (target.width, target.height)
            || self.items.len() > 1_048_576
        {
            return Err(invalid());
        }
        let local = Rect::new(0, 0, self.width.into(), self.height.into());
        for item in self.items.iter() {
            if item.clip.intersect(local) != Some(item.clip)
                || item.bounds.intersect(item.clip).is_none()
                || !(1..=65536).contains(&item.bounds.width)
                || !(1..=65536).contains(&item.bounds.height)
            {
                return Err(invalid());
            }
            if let DrawOp::Image {
                image,
                source,
                sampling,
                ..
            } = &item.op.0
            {
                let [w, h] = image.size().map(i32::from);
                let b = sampling.insets();
                if Rect::new(0, 0, w, h).intersect(*source) != Some(*source)
                    || b.horizontal() >= source.width
                    || b.vertical() >= source.height
                {
                    return Err(invalid());
                }
            }
            if let DrawOp::NativeText { text, .. } = &item.op.0
                && text
                    .chars()
                    .any(|c| crate::native_metrics::sanitize(c) != Some(c))
            {
                return Err(invalid());
            }
            if let DrawOp::Mask { alpha, .. } = &item.op.0
                && (item.bounds.width as usize).checked_mul(item.bounds.height as usize)
                    != Some(alpha.len())
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// Replay at the requested origin. The surrounding leaf owns the clip,
    /// semantic identity, layer and ordering of all commands.
    ///
    /// # Errors
    ///
    /// Rejects a layer whose dimensions differ from its registered reference.
    pub fn place(
        &self,
        target: &StaticLayerRef,
        node: usize,
        bounds: Rect,
        clip: Rect,
        output: &mut Vec<Primitive>,
    ) -> Result<(), EngineError> {
        if (self.width, self.height) != (target.width, target.height) {
            return Err(EngineError::Layout(format!(
                "static layer dimensions differ for '{}'",
                target.name
            )));
        }
        let Some(clip) = clip.intersect(bounds) else {
            return Ok(());
        };
        let translate = |rect: Rect| Rect {
            left: bounds.left.saturating_add(rect.left),
            top: bounds.top.saturating_add(rect.top),
            ..rect
        };
        for item in self.items.iter() {
            let bounds = translate(item.bounds);
            if let Some(clip) = translate(item.clip).intersect(clip)
                && bounds.intersect(clip).is_some()
            {
                output.push(Primitive {
                    node,
                    bounds,
                    clip,
                    local_clip: false,
                    scope: None,
                    unsupported: item.unsupported,
                    options: PaintOptions::DEFAULT,
                    op: item.op.0.clone(),
                });
            }
        }
        Ok(())
    }
}
