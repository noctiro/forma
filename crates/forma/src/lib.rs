//! Build interactive Minecraft Java interfaces for Pumpkin plugins.
//!
//! Start with [`prelude`]. A [`View`](model::View) borrows the model to describe
//! the current controls. A control emits a message when activated. The update
//! function changes the model, and the host asks for a fresh view.
//!
//! See [how a Forma UI works](guide#how-a-forma-ui-works) for the relationship
//! between a program, its shared data and each player's local state.
//!
//! # Quickstart
//!
//! The switch and reset button share one boolean. The example drives the program
//! through a [`Store`](runtime::Store) so you can test it without a running server.
//!
//! ```
//! use forma::prelude::*;
//!
//! #[derive(Clone, Copy)]
//! enum Msg {
//!     SetMuted(bool),
//!     Reset,
//! }
//!
//! fn update(muted: &mut bool, msg: Msg) {
//!     *muted = match msg {
//!         Msg::SetMuted(value) => value,
//!         Msg::Reset => false,
//!     };
//! }
//!
//! fn view(muted: &bool) -> View<'_, Msg> {
//!     column([
//!         switch("Mute music", *muted, Msg::SetMuted),
//!         button("Reset").enabled(*muted).on_press(Msg::Reset),
//!     ]).gap(12)
//! }
//!
//! let app = Program::new(|| false, update).screen("audio", view);
//! app.validate()?;
//! let mut store = app.store();
//! let _ = store.update(&app, Msg::SetMuted(true)).expect("model update");
//! assert!(*store.model());
//! let _ = store.update(&app, Msg::Reset).expect("model update");
//! assert!(!*store.model());
//! # Ok::<(), EngineError>(())
//! ```
//!
//! Run `cargo run -p forma-quickstart -- preview` from the repository root to
//! try these controls in a browser. The example adds a centered card.
//!
//! # Where to go next
//!
//! | Task | Start here |
//! | --- | --- |
//! | Follow the [view guide](guide) | [Model and messages](guide::model), [surfaces](guide::surfaces), [components](guide::components) |
//! | Style controls and animate changes | [Layout and themes](guide::layout), [motion](guide::motion) |
//! | Share data while personalizing the display | [Personal views](guide::players), [translated labels](guide::localization) |
//! | Open a menu, dialog or form | [Overlays](guide::overlays), [native dialogs and forms](guide::native) |
//! | Handle input, navigation and long lists | [Interaction and effects](guide::interaction), [scrolling](guide::scrolling) |
//! | Add artwork and prepare a resource pack | [Drawing and game assets](guide::drawing), [resources](guide::resources) |
//! | Find a control | [`widgets`], [`prelude`] |
//! | Reuse a component with a different message type | [`View::map`](model::View::map) |
//! | Follow an action across redraws | [View resolution](guide::resolution), [`View::key`](model::View::key), [`model::NodeId`] |
//! | Choose a screen, HUD, world panel, native dialog or native form | [`runtime::Program`], [`model::Capabilities`] |
//! | Handle navigation and delayed work | [`runtime::Command`], [`runtime::Effects`] |
//! | Share a declaration across mounts | [`runtime::SurfaceSpec::memoized`] |
//! | Implement a renderer or host | [`drawing`], [`layout`], [`render`] |
//!
//! # Cargo features
//!
//! The default build includes the view, runtime and drawing APIs.
//!
//! | Feature | Adds |
//! | --- | --- |
//! | `pack` | Font preparation and native resource pack generation |
//! | `preview` | `forma::preview` with sessions, rasterization and the workbench |
//! | `preview-build` | Resource discovery, compilation and the native `guide::testing` chapter |
//! | `preview-server` | Native preview server, including `preview-build` |
//! | `preview-wasm` | Browser player and export macro on `wasm32` |
//!
//! Use `forma_tools` to preview and package the UI and `forma_pumpkin` to run it in your plugin.
//! Both accept the same [`runtime::Program`].
pub mod drawing;
pub use forma_assets as assets;
pub use forma_font_compiler as font_compiler;
pub use forma_i18n as i18n;
pub use forma_layout as layout;
pub use forma_model as model;
pub use forma_post as post;
#[cfg(feature = "preview")]
pub use forma_preview as preview;
pub use forma_projection as projection;
pub use forma_render as render;
pub use forma_runtime as runtime;
pub use forma_runtime::{WorldView, world};
pub use forma_vector as vector;
pub use forma_widgets as widgets;

/// A passive view with no interactive actions.
pub type PassiveNode = forma_model::Node<std::convert::Infallible>;

pub mod prelude;

#[cfg(doc)]
pub mod guide;

pub use forma_render::motion;

/// Design tokens, typed widget styles and state paint.
pub mod theme {
    pub use forma_model::{
        Accessibility, BackgroundPatch, Color, ColorValue, ControlSize, Decoration, Feedback,
        FillValue, ImagePatch, Metrics, MotionSettings, PaintPatch, Palette, PartStyle,
        StyleContext, TextStyle, Theme, ThemeId, ThemeLayer, ThemePreferences, ThemeSource,
        TypeScale,
    };
    pub use forma_widgets::styles::{
        AlertStyle, BadgeStyle, ButtonStyle, ButtonVariant, CardStyle, CheckboxStyle,
        ChoiceItemStyle, ItemSlotStyle, LabelStyle, MenuItemStyle, MenuStyle, ModalStyle,
        PanelStyle, ProgressBarStyle, ProgressRingStyle, RadioGroupStyle, Scrim, ScrollBarStyle,
        SegmentedControlStyle, SliderStyle, SwitchStyle, TabsStyle, ToastStyle, TooltipStyle,
    };
}
