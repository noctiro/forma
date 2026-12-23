use forma_model::Rect;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Width policy used to measure or prepare a paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Constraint {
    /// Measure at the smallest intrinsic width.
    MinContent,
    /// Measure at the preferred unwrapped width.
    MaxContent,
    /// Wrap to the supplied logical pixel width.
    Wrap(i32),
}

/// Lookup key combining text, typography and the width constraint.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TextKey(pub String, pub forma_model::Typography, pub Constraint);

/// One measured text line with optional build-time coverage.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedLine {
    /// Identifier used to reference the prepared line in paint commands.
    pub id: u32,
    /// Characters belonging to this line.
    pub text: String,
    /// Line rectangle within the paragraph.
    pub bounds: Rect,
    /// Vertical baseline position in logical pixels.
    pub baseline: i32,
    /// Whether the line reads right to left.
    pub rtl: bool,
    /// Whether content was omitted to fit the layout.
    pub truncated: bool,
    /// Optional rasterized coverage retained during asset preparation.
    #[serde(skip)]
    pub alpha: Option<Arc<[u8]>>,
}

/// Text measurement and line layout for one [`TextKey`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paragraph {
    /// Measured paragraph width in logical pixels.
    pub width: i32,
    /// Measured paragraph height in logical pixels.
    pub height: i32,
    /// Baseline used to align this paragraph with neighboring content.
    pub baseline: Option<i32>,
    /// Prepared lines in layout order.
    pub lines: Vec<PreparedLine>,
}

/// Prepared paragraphs shared between resource compilation and runtime layout.
pub type TextCatalog = std::collections::BTreeMap<TextKey, Arc<Paragraph>>;

/// A placed line exposed by the layout inspector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextLine {
    /// Index of the node containing this line.
    pub node: usize,
    /// Characters shown on the line.
    pub text: String,
    /// Position and extent in layout coordinates.
    pub bounds: Rect,
    /// Baseline position in logical pixels.
    pub baseline: i32,
    /// Whether the line reads right to left.
    pub rtl: bool,
    /// Whether the line omits content because of layout limits.
    pub truncated: bool,
}
