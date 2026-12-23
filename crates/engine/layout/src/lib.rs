//! Measure and arrange declarations, then project their drawing and interaction regions.
//!
//! [`Engine::project`] turns a resolved [`forma_model::Node`] into a
//! [`forma_projection::Projection`]. Use [`Engine::project_with_tooltips`] when the
//! host can show hover content. Layout also resolves [`CustomLayout`] strategies
//! and looks up paragraphs through [`TextProvider`].
//!
//! # Examples
//!
//! ```
//! use forma_layout::Engine;
//! use forma_model::{EngineError, Node, Profile, Rect};
//!
//! let root = Node::new("panel").size(120, 48);
//! let scene = Engine::default().project(&root, Profile::new(120, 48))?;
//! assert_eq!(scene.layout.boxes[0].bounds, Rect::new(0, 0, 120, 48));
//! # Ok::<(), EngineError>(())
//! ```

mod arrange;
mod engine;
mod pass;
mod rich;
mod static_layer;
#[cfg(feature = "typography")]
mod text;

pub use engine::{CustomLayout, Engine, Measure, TextProvider};
pub use forma_model::{RowIndex, ScrollAnchor, VirtualList, VirtualWindow};
pub use pass::{
    active_modal, compose, recompose, reproject_hits, resolve_hits, tooltip_key, transform_sources,
};
#[cfg(feature = "typography")]
pub use text::FontBook;
