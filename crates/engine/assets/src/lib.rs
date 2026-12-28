//! Glyph resources and their packaged runtime index.
//!
//! 1. Register images ([`Image`]), sprite masks ([`Mask`]) and text in an [`Atlas`].
//! 2. Collect glyphs in [`Atlas::transaction`]. A failed batch rolls back.
//! 3. Call [`Atlas::seal`] after collection. Use [`Atlas::shared_index`] to
//!    share a snapshot in memory or serialize the [`GlyphIndex`] for the runtime.
//!
//! Enable `pack` on native targets to stage and publish the resource archive.
//! The server and client pack must agree on the [`PackHash`].

mod atlas;
/// Built-in shapes, hotspots and subtitle encoding.
pub mod cursor;
mod glyph;
mod image;
mod index;
pub mod models;
mod tiles;
#[cfg(all(feature = "verify", not(target_arch = "wasm32")))]
pub mod verify;
pub use tiles::{SamplingTarget, TILE_SIZES, TileSet};
#[cfg(all(feature = "pack", not(target_arch = "wasm32")))]
mod pack;
/// Font selection, material placement and signed cursor advances.
pub mod positioning;

pub use atlas::{Atlas, GlyphTransaction, PackHash};
pub use forma_model::DENSITY;
pub use forma_projection::native_metrics::{FontFace, GlyphMetrics, NativeFonts, TextAdvance};
pub use glyph::{Glyph, Ink, Mask};
pub use image::{Image, PixelRegistration, PixelTarget};
pub use index::{
    GlyphIndex, INDEX_VERSION, PixelStrategy, RuntimeImage, Sample, SamplePixels, SliceKey,
    SlicePart, SliceSource,
};
#[cfg(all(feature = "pack", not(target_arch = "wasm32")))]
pub use pack::{PackAssets, PreparedPack, StagedPack};
pub use positioning::{
    CarrierFont, CarrierSurface, GlyphPlacement, HUD_BACK, HUD_FORWARD, HUD_OVERLAY, MaterialId,
    RunFont, VectorSupport, flat_carrier_ascent, flat_carrier_slot, spaces,
};

/// Minecraft Java Edition release targeted by the generated client resources.
pub const MINECRAFT_VERSION: &str = "26.4.1";
/// Major and minor format of the default client and HUD resource packs.
pub const RESOURCE_PACK_FORMAT: [u16; 2] = [104, 0];

/// First private-use character reserved for allocated bitmap glyphs.
pub const GLYPH_START: u32 = 0xe100;
/// Maximum glyph count before the private-use range is exhausted.
pub const LIMIT: usize = (0xf900 - GLYPH_START) as usize;
