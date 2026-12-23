//! Inspect a Forma application in a browser or drive it from Rust.
//!
//! Start with [`Workbench::program`] for a [`forma_runtime::Program`]. Implement
//! [`PreviewApp`] for a custom simulation. Both use the same [`PreviewSession`]
//! to process input and publish frames.
//!
//! # Session lifecycle
//!
//! 1. Pair the application with a [`PreviewBundle`] using [`PreviewSession::with_app`].
//! 2. Call [`PreviewSession::render`] to publish a JSON snapshot. Use its
//!    `generation` for targeted input. A visual change alone can preserve it.
//! 3. Stage an update with [`PreviewSession::dispatch`] or [`PreviewSession::advance`].
//!    Render again before sending more input. A failed render preserves the last frame.
//! 4. For worlds, send camera rays through [`PreviewSession::world_gesture`] and
//!    read individual tiles with [`PreviewSession::panel_pixels_into`].
//!    For screens, [`PreviewSession::pixels_into`] can redraw a region into a
//!    reusable buffer. Fetch a full image after skipping a snapshot.
//!
//! # Cargo features
//!
//! | Feature | Purpose |
//! | --- | --- |
//! | `build` | Compile registered resources and create a session from a workbench |
//! | `server` | Serve a native session over HTTP |
//! | `wasm` | Mount the offline browser player with `export_wasm!` on `wasm32` |
//!
//! Enable `build` and `server` together for `Workbench::serve`. The native
//! `forma_tools` CLI configures both. Live browser tabs share one server session.
//! An exported HTML page runs its own session locally.

mod app;
mod bundle;
mod error;
pub use forma_post::wire as post;
mod protocol;
mod raster;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod server;
mod session;
mod snapshot;
#[cfg(all(target_arch = "wasm32", feature = "wasm"))]
mod wasm;
mod workbench;
mod world;
pub use world::{WorldObject, WorldScene, WorldTarget, inspect as inspect_world};

pub use app::{
    PreviewApp, PreviewContext, PreviewDownload, PreviewEntry, PreviewEnvironment, PreviewMeta,
    PreviewNotes, PreviewState, PreviewSurface, PreviewTiming, PreviewUpdate, WorldFrame,
};
pub use bundle::PreviewBundle;
pub use error::PreviewError;
pub use protocol::{RayGesture, RequestError, WorldHover};
pub use raster::{PreviewViewport, RasterOptions, Rasterizer, WORLD_ALPHA_CUTOFF};
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub use server::{RunningServer, ServerConfig, serve, spawn};
pub use session::{PreviewRasterOptions, PreviewSession};
pub use workbench::{ActionContext, Coverage, Workbench, WorkbenchAction};

/// Shared browser workbench and its single-document packaging.
#[cfg(any(
    all(target_arch = "wasm32", feature = "wasm"),
    all(not(target_arch = "wasm32"), feature = "server")
))]
pub mod web;
