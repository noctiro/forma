use forma_model::{NativeAsset, Rect, VectorGraphic};
use serde::{Deserialize, Serialize};
use std::{ops::Range, sync::Arc};

/// A resolved paint operation with resources identified for compilation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum DrawOp {
    /// Fill the destination with a packed color.
    Fill(u32),
    /// Draw a line prepared by the text provider.
    TextRun {
        /// Identifier of the prepared line.
        id: u32,
        /// Build-time coverage bytes omitted from the serialized operation.
        #[serde(skip)]
        alpha: Option<Arc<[u8]>>,
        /// Text foreground color.
        color: u32,
    },
    /// Emit text for the Minecraft client to draw.
    NativeText {
        /// Fraction of a pixel carried in from the preceding run.
        phase: u16,
        /// Characters sent to the client.
        text: String,
        /// RGB foreground.
        color: u32,
        /// Select the uniform font provider.
        uniform: bool,
        /// Request bold glyphs.
        bold: bool,
        /// Request slanted glyphs.
        italic: bool,
        /// Draw a line beneath the text.
        underline: bool,
        /// Draw a line through the text.
        strikethrough: bool,
    },
    /// Place a client-rendered sprite or player head.
    NativeAsset {
        /// Live client object.
        asset: Box<NativeAsset>,
        /// Requested RGB multiplier.
        tint: u32,
    },
    /// Color a supplied coverage bitmap.
    Mask {
        /// One coverage byte per pixel in row-major order.
        alpha: Arc<[u8]>,
        /// RGB color applied through the mask.
        color: u32,
    },
    /// Sample a registered bitmap.
    Image {
        /// Resource name of the source bitmap.
        image: forma_model::PixelRef,
        /// Absolute region in source coordinates.
        source: Rect,
        /// Map the selected region to the destination.
        sampling: forma_model::ImageSampling,
        /// Exact animation instance for state and tooltip playback.
        #[serde(skip)]
        animation: Option<Arc<forma_model::PixelImage>>,
        /// RGB multiplier applied to the sampled pixels.
        tint: u32,
    },
    /// Draw vector commands mapped to the destination.
    Vector {
        /// Shared path and paint commands.
        graphic: Arc<VectorGraphic>,
        /// Optional uniform radius and color for a rounded fill.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rounded_fill: Option<(u16, u32)>,
    },
}

impl DrawOp {
    /// Whether this operation uses vector commands.
    pub fn uses_vectors(&self) -> bool {
        matches!(self, Self::Vector { .. })
    }
}

/// Local composition state shared by adjacent commands of a drawing group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaintScope {
    /// Enclosing drawing scope.
    pub parent: Option<Arc<Self>>,
    /// Local operation.
    pub effect: forma_model::GroupEffect,
    /// Group viewport.
    pub bounds: Rect,
    /// Parent clipping rectangle.
    pub clip: Rect,
}
/// A paint operation with projected bounds and a clip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Primitive {
    /// Degradation policy only for primitives originating from an image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsupported: Option<forma_model::UnsupportedPolicy>,
    /// Runtime drawing scope. Static layers reject scoped drawings.
    #[serde(skip)]
    pub scope: Option<Arc<PaintScope>>,
    /// Index of the owning layout node.
    pub node: usize,
    /// Whether positioning uses the viewport coordinate space.
    pub local_clip: bool,
    /// Local effect requested by the declaration.
    pub options: forma_model::PaintOptions,
    /// Destination rectangle in logical pixels.
    pub bounds: Rect,
    /// Region in which the operation may draw.
    pub clip: Rect,
    /// Resolved drawing instruction.
    pub op: DrawOp,
}

/// How a span participates in retained rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintKind {
    /// Unchanging commands that can be compiled together.
    Static,
    /// Commands associated with a retained layer index.
    Retained(usize),
    /// Commands replaceable through the indexed layer.
    Editable(usize),
}

/// Ranges of visible and preload commands owned by one node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaintSpan {
    /// Optional paint alternatives keyed by interaction owner.
    pub states: Option<Box<StatePaint>>,
    /// Index of the layout node that emitted this span.
    pub node: usize,
    /// Retention policy and optional layer index.
    pub kind: PaintKind,
    /// Range in [`crate::Projection::display_list`].
    pub items: Range<usize>,
    /// Range in [`crate::Projection::preload`].
    pub preload: Range<usize>,
}

/// Paint alternatives for one fixed part. Bit indices encode focus, hover and press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatePaint {
    /// Per-part interaction timing.
    pub transition: forma_model::Motion,
    /// Resolved input owner.
    pub owner: String,
    /// Map each interaction combination to a distinct recipe. Zero is the base.
    pub slots: [u8; 8],
    /// Unique paint batches and their opacity.
    pub alternatives: Vec<(Vec<Primitive>, u8)>,
}

impl Primitive {
    /// Resolve decorative effects before applying final surface geometry.
    /// # Errors
    /// Reports effects that the selected rendering path cannot represent.
    pub fn prepare_image(
        &mut self,
        flat: bool,
        key: &str,
        surface: &'static str,
    ) -> Result<(), forma_model::EngineError> {
        let unsupported = |feature| forma_model::EngineError::Unsupported {
            node: key.into(),
            surface,
            feature,
        };
        let item = self;
        use forma_model::UnsupportedPolicy;
        if flat && let Some(policy) = item.unsupported {
            let mapped = item.options.fit != forma_model::ViewportFit::Contain;
            if mapped || item.options.effect != forma_model::Effect::NONE {
                match policy {
                    UnsupportedPolicy::Hide => {
                        item.clip = Default::default();
                        item.options = Default::default();
                        return Ok(());
                    }
                    UnsupportedPolicy::IgnoreEffects if !mapped => {
                        item.options.effect = Default::default()
                    }
                    _ => {
                        return Err(unsupported(if mapped {
                            "viewport mapping"
                        } else {
                            "local effects"
                        }));
                    }
                }
            }
        }
        let DrawOp::NativeAsset { tint, .. } = &item.op else {
            return Ok(());
        };
        let policy = item.unsupported.unwrap_or_default();
        let mapped = item.options.fit != forma_model::ViewportFit::Contain;
        if *tint == 0xffffff && !item.options.effect.animated() && !mapped {
            return Ok(());
        }
        match policy {
            UnsupportedPolicy::Hide => {
                item.clip = Default::default();
                item.options = Default::default();
            }
            UnsupportedPolicy::IgnoreEffects if !mapped => item.options.effect = Default::default(),
            _ => {
                return Err(unsupported("native image effect or viewport mapping"));
            }
        }
        Ok(())
    }
}
