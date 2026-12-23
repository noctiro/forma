//! Prepared text and projected geometry shared by layout and rendering.
//!
//! A [`Projection`] keeps the products of one layout pass together.
//! [`LayoutSnapshot`] records measured boxes, [`Primitive`] describes what to
//! draw, and [`Hit`] and [`ShortcutRoute`] describe where to send input.
//!
//! [`TargetId`] is local to one frame. Preserve the control key from
//! [`Semantics`] when restoring focus after the next projection. Retained
//! layers use [`LayerState`] and [`Geometry`] to keep drawing and picking aligned.

mod input;
mod static_layer;
pub use smol_str::SmolStr;
pub use static_layer::{StaticLayer, StaticLayers};
pub mod native_metrics;
mod paint;
mod projection;
mod text;

pub use input::{
    CursorRegion, Hit, HitBox, HitRegions, HitSource, RangeAxis, ResolvedHits, Semantics,
    ShortcutRoute, ShortcutScope, TargetId,
};
pub use paint::{DrawOp, PaintKind, PaintScope, PaintSpan, Primitive, StatePaint};
pub use projection::{
    BoxInfo, Geometry, LayerState, LayoutSnapshot, Modal, Projection, SceneNode, ScrollFlight,
    ScrollRegion, StaticBatch, TooltipMotion,
};
pub use text::{Constraint, Paragraph, PreparedLine, TextCatalog, TextKey, TextLine};
