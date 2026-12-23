//! Compile a scene into frames for screens, HUDs, native dialogs and world panels.
//!
//! | Surface | Resource preparation | Runtime rendering |
//! | --- | --- | --- |
//! | Screen or HUD | [`CanvasFrame::compile`] | [`CanvasFrame::render`] |
//! | Native dialog | [`NativeDialogFrame::compile`] | [`NativeDialogFrame::render`] |
//! | World panel | [`WorldPanelFrame::compile`] | [`WorldPanelFrame::render`] |
//!
//! Compile representative content into an [`Atlas`] before distributing the
//! resource pack. Runtime rendering borrows its [`GlyphIndex`]. A new drawing
//! that needs an unregistered glyph must be included during preparation.
//!
//! # Updating a canvas
//!
//! [`CanvasFrame::reconcile`] reuses compatible retained data. For explicit
//! layer edits, use [`FramePatch`]. [`CanvasFrame::damage_since`] identifies
//! pixels to redraw locally. A Minecraft title update still sends the whole
//! changed component.

mod bindings;
mod canvas;
#[cfg(feature = "catalog")]
pub mod catalog;
mod composite;
mod flat;
mod hud;
/// Interpolation, timelines and fixed-step simulation for retained content.
pub mod motion;
mod native_dialog;
mod plan;
mod world_panel;

pub use bindings::{PointerHit, PointerTarget};
pub use canvas::{CANVAS_HEIGHT, CANVAS_WIDTH, CanvasFeedback, CanvasFrame};
pub use forma_assets::{Atlas, GlyphIndex, HUD_BACK, HUD_FORWARD, HUD_OVERLAY, cursor};
pub use forma_font_compiler::{
    ComponentSize, FlatMetrics, GlyphRun, GlyphStream, GlyphStyle, LINE_HEIGHT, RunContent,
    StampKind, WorldImage, WorldMarker, spacing, world_focus,
};
pub use forma_layout::{CustomLayout, Engine};
pub use forma_model::{Affine2, Direction, DisplayList, EngineError, Layer, Painter};
pub use forma_projection::{ScrollRegion, native_metrics};
pub use hud::{Anchor, HudPlacement};
pub use native_dialog::{
    Hotspot, NATIVE_DIALOG_HEIGHT, NATIVE_DIALOG_MAX_HEIGHT, NATIVE_DIALOG_MAX_WIDTH,
    NATIVE_DIALOG_TEXT_PADDING, NATIVE_DIALOG_WIDTH, NativeDialogFrame, NativeDialogSpec,
};
pub use plan::{Damage, FramePatch, ScrollHint, ScrollRoute, ScrollUpdate};
pub use world_panel::{WorldPanelFrame, WorldPlane, WorldPlaneId};

/// A band's 800 rows include up to 255 rows of glyph overhang above the canvas.
pub const fn viewport_offset(anchor: Anchor) -> i32 {
    use forma_assets::positioning::{BANK_GAP, BANK_ROWS, STRIDE};
    let n = anchor as i32;
    // Stay below 2^23 so even the farthest anchor can advance in half pixels.
    if n <= 4 {
        -n * BANK_ROWS * STRIDE
    } else {
        ((n - 4) * BANK_ROWS + BANK_GAP) * STRIDE
    }
}

// Discover carriers from projected drawing operations, including generated paths,
// rounded borders, gradients and inactive tooltip layers.
mod images;
fn discover_vectors(
    atlas: &mut forma_assets::GlyphTransaction<'_>,
    projection: &forma_projection::Projection,
    surface: Option<FlatMetrics>,
) -> Result<(), EngineError> {
    if projection
        .display_list
        .iter()
        .chain(&projection.preload)
        .chain(
            projection
                .spans
                .iter()
                .filter_map(|s| s.states.as_deref())
                .flat_map(|s| s.alternatives.iter().flat_map(|(items, _)| items)),
        )
        .any(|item| item.op.uses_vectors())
    {
        atlas.require_vectors(forma_assets::VectorSupport {
            hud: surface.is_none(),
            dialog: surface == Some(FlatMetrics::Dialog),
            world: surface == Some(FlatMetrics::World),
        })?;
    }
    Ok(())
}
