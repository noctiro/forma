//! Build a view, handle input and prepare its resources.
//!
//! # How a Forma UI works
//!
//! A [`Program`](crate::runtime::Program) registers named surfaces such as a score
//! editor and a HUD. The preview or server runs that program. Both can use the
//! same definitions, and each starts with its own data.
//!
//! 1. The host creates a [`Store`](crate::runtime::Store) for one model, such as
//!    the current score. Reuse it for everyone watching the same match.
//! 2. A surface receives a [`Read`](crate::runtime::Read) to build a [`View`](crate::model::View)
//!    or a passive HUD [`Visual`](crate::model::Visual). The host tracks which fields
//!    the surface reads and keeps focus and scrolling in a [`Session`](crate::runtime::Session).
//! 3. A button emits a typed message. The update function writes through a
//!    [`Transaction`](crate::runtime::Transaction) and can return [`Effects`](crate::runtime::Effects)
//!    such as opening a page for the player who clicked. A score change refreshes
//!    the views that read the score.
//!
//! [Run the scoreboard](self::surfaces#share-a-model-across-surfaces) to see all three surfaces share a score.
//!
//! # Choose a task
//!
//! | Goal | Chapter |
//! | --- | --- |
//! | Build a settings screen | [Model and messages](self::model), [controls](self::components), [layout and themes](self::layout) |
//! | Keep one score and separate player preferences | [Surfaces](self::surfaces), [shared and personal state](self::players), [translated labels](self::localization) |
//! | Build a custom component or trace a click | [View resolution and action bindings](self::resolution) |
//! | Open a menu, confirm an action or collect input | [Overlays](self::overlays), [dialogs and forms](self::native) |
//! | Handle a shortcut, save or scroll request | [Interaction and effects](self::interaction), [virtual lists](self::scrolling) |
//! | Add artwork or transitions | [Drawing](self::drawing), [resource preparation](self::resources), [animation](self::motion) |
//!
//! The examples import [`crate::prelude`]. Run all chapters, including native preview
//! tests, with `cargo test --locked -p forma --features preview-build --doc`.

/// Register a [`View`](crate::model::View) with [`Program::screen`](crate::runtime::Program::screen) and update its model from messages.
///
#[doc = include_str!("../guide/model.md")]
pub mod model {}

/// Share one score across a screen, HUD and world panel using a [`Store`](crate::runtime::Store).
///
/// See [`Capabilities`](crate::model::Capabilities) for supported input and paint features.
///
#[doc = include_str!("../guide/surfaces.md")]
pub mod surfaces {}

/// Compose [`widgets`](crate::widgets), map messages with [`View::map`](crate::model::View::map) and preserve identity with [`View::key`](crate::model::View::key).
///
#[doc = include_str!("../guide/components.md")]
pub mod components {}

/// Arrange views and customize a [`Theme`](crate::theme::Theme) for each player.
///
/// See [`ButtonStyle`](crate::theme::ButtonStyle), [`PaintPatch`](crate::theme::PaintPatch)
/// and [`SwitchStyle::track_size`](crate::theme::SwitchStyle::track_size).
///
#[doc = include_str!("../guide/layout.md")]
pub mod layout {}

/// Animate [`Progress`](crate::model::Progress) values and control an [`Animation`](crate::model::Animation).
///
#[doc = include_str!("../guide/motion.md")]
pub mod motion {}

/// Route updates with [`UpdateContext`](crate::runtime::UpdateContext) and personalize views using a [`Viewer`](crate::runtime::Viewer).
///
#[doc = include_str!("../guide/players.md")]
pub mod players {}

/// Trace a [`NodeId`](crate::model::NodeId) and look up an action in a [`Resolved`](crate::model::Resolved) view.
///
/// Use [`View::compose`](crate::model::View::compose) for inherited settings or
/// [`View::from_node`](crate::model::View::from_node) for an owned drawing.
///
#[doc = include_str!("../guide/resolution.md")]
pub mod resolution {}

/// Build a [`catalog!`](crate::i18n::catalog) and let each player select a [`LocalePreference`](crate::i18n::LocalePreference).
///
#[doc = include_str!("../guide/localization.md")]
pub mod localization {}

/// Show a [`menu`](crate::widgets::menu), confirm with a [`modal`](crate::widgets::modal) and report results.
///
#[doc = include_str!("../guide/overlays.md")]
pub mod overlays {}

/// Schedule a live dialog update and validate a [`NativeForm`](crate::model::NativeForm) response.
///
#[doc = include_str!("../guide/native.md")]
pub mod native {}

/// Handle [`Input`](crate::model::Input), navigate and return [`Effects`](crate::runtime::Effects).
///
#[doc = include_str!("../guide/interaction.md")]
pub mod interaction {}

/// Bound a viewport and navigate a [`VirtualList`](crate::model::VirtualList) with [`Command::scroll_to`](crate::runtime::Command::scroll_to).
///
#[doc = include_str!("../guide/scrolling.md")]
pub mod scrolling {}

/// Draw controls and game assets with [`Painter`](crate::drawing::Painter) and [`NativeAsset`](crate::model::NativeAsset).
///
#[doc = include_str!("../guide/drawing.md")]
pub mod drawing {}

/// Prepare static layers and register conditional content with [`Program::sample`](crate::runtime::Program::sample).
///
#[doc = include_str!("../guide/resources.md")]
pub mod resources {}

#[cfg(all(feature = "preview-build", not(target_arch = "wasm32")))]
/// Exercise a control through a [`Workbench`](crate::preview::Workbench) session without a browser.
///
#[doc = include_str!("../guide/testing.md")]
pub mod testing {}
