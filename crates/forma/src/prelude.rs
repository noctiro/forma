//! Common imports for application views and message handling.
//!
//! Use `use forma::prelude::*;` in your application modules. Start with a
//! function returning [`View`] for interactive content or [`Visual`] for a HUD.
//! A [`Program`] registers each surface and routes messages to one update function.
//!
//! # Compose a component
//!
//! A child can emit a plain value. The parent uses [`View::map`] to attach
//! application context and [`View::key`] to keep identity stable across reordering.
//!
//! ```
//! use forma::prelude::*;
//!
//! enum Msg { Mute(u8, bool) }
//!
//! fn channel(id: u8, name: &str, muted: bool) -> View<'_, Msg> {
//!     switch(name, muted, |value| value)
//!         .key(id)
//!         .map(move |value| Msg::Mute(id, value))
//! }
//!
//! let mixer = row([channel(1, "Music", false), channel(2, "Voice", true)]);
//! let frame = mixer.resolve(&Theme::dark())?;
//! assert_eq!(frame.tree().children.len(), 2);
//! # Ok::<(), EngineError>(())
//! ```
//!
//! Use [`crate::drawing`] for owned nodes and rendering primitives.
pub use crate::design::{self, Design, DesignSystem, ProgramDesign, Standard, Ui, Views};
pub use crate::theme::{
    AccordionStyle, ButtonStyle, ButtonVariant, CheckboxStyle, ChoiceItemStyle, ChoiceListStyle,
    ControlSize, LabelStyle, MenuItemStyle, MenuStyle, ModalStyle, PaintPatch, PartStyle,
    ProgressBarStyle, ProgressRingStyle, RadioGroupStyle, RadioMark, Scrim, ScrollBarStyle,
    SegmentedControlStyle, SliderStyle, StepperStyle, StripShape, SwitchStyle, TabsStyle,
    TextStyle, ThemeId, ThemePreferences,
};
pub use forma_model::{
    Accessibility, Activation, Affine2, Align, Animation, AnimationCommand, AnimationId,
    AnimationOutcome, Availability, Axis, Background, Capabilities, Color, Control, Corners,
    Cursor, CursorIcon, CursorPalette, CursorSize, CursorStyle, Decay, Direction, DragEvent,
    DragPhase, Easing, EngineError, Font, FormField, FormValue, FormValues, Gap, ImageFit,
    ImageRef, ImageSampling, ImageSpec, InlineAlign, InlineImage, Input, Insets, Interpolation,
    Modifiers, Motion, MotionProperty, MotionRole, MotionSettings, MouseButton, NativeAsset,
    NativeForm, NativeImages, NodeId, PixelImage, PixelRef, PixelSheet, PlayerProfile,
    PointerSettings, Position, PostEffectId, Profile, Progress, Rect, Rgba, RichText, Role,
    ScrollAlign, ScrollAnchor, ScrollAxis, ScrollBehavior, ScrollFollow, ScrollInput,
    ScrollPosition, ScrollRequest, ScrollSource, ScrollTarget, Selection, SelectionChange,
    SelectionMode, Shape, Shortcut, Size, Spring, SpriteRef, StaticLayerRef, TextAlign, TextSpan,
    Theme, ThemeLayer, ThumbAxis, Tone, Typography, UnsupportedPolicy, ValuePaint, ValueShape,
    ValueTarget, View, ViewportFit, VirtualList, VirtualWindow, Visual, ZLayer,
};
pub use forma_post::PostEffect;
pub use forma_render::{Anchor, HudPlacement, motion::MotionPolicy};
pub use forma_runtime::{
    Atom, Command, ConnectionId, Effects, Field, MountId, NativeDialogMode, Observable, PlayerId,
    PostEffects, Program, Read, ScreenContext, ScreenSpec, Session, SessionDiagnostic, SessionId,
    SessionSample, StagedUpdate, Store, SurfaceId, SurfaceKind, SurfaceSpec, Transaction,
    UpdateContext, UpdateSource, Viewer, WindowId, WorldScope, WorldView, world,
};
pub use forma_widgets::{
    ChoiceRole, ToggleRole, accordion, alert, avatar, badge, button, canvas, card, checkbox,
    choice_group, choice_list, column, context_menu, dialog, divider, flow, grid, icon_button,
    image, item_grid, item_slot, list, loading, menu, menu_item, modal, panel, picker, popover,
    progress_bar, progress_ring, radio_group, row, scroll_bar, scroll_indicator, scroll_view,
    segmented_control, select, slider, slider_with, slot, spacer, split_pane, stack, stack_count,
    static_layer, stepper, switch, table, tabs, text, toast, toggle_button, toggleable, tooltip,
    tree, virtual_list,
};

pub use forma_i18n::{Catalog, LayoutDirection, LocalePreference, Localizer, catalog};
