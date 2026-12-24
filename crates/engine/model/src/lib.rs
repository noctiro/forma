//! View declarations, layout styles, drawing primitives and typed input.
//!
//! [`View`] can borrow application data while building a frame. Resolving a
//! view produces an owned [`Resolved`] tree with a separate [`Bindings`] table.
//! Use [`NodeId`] for identity across frames and [`ActionId`] only with the
//! table for the current frame.
//!
//! | Task | Types |
//! | --- | --- |
//! | Compose a custom component | [`View::compose`], [`Context`], [`Node`] |
//! | Set appearance and layout | [`Theme`], [`Style`], [`Size`], [`Layout`] |
//! | Route input | [`Capabilities`], [`Input`], [`Response`] |
//! | Edit native fields | [`NativeForm`], [`FormValues`] |
//! | Index variable-height rows | [`VirtualList`], [`ScrollAnchor`] |
//! | Draw content | [`Painter`], [`RichText`], [`PathBuilder`] |
//!
//! Geometry uses logical pixels unless a type specifies another unit.

mod capabilities;
mod cursor;
pub use cursor::{Cursor, CursorIcon, CursorPalette, CursorSize, CursorStyle, PointerSettings};
mod error;
mod form;
mod geometry;
mod image;
mod interaction;
mod node;
mod paint;
mod painter;
mod post;
pub use post::PostEffectId;
mod progress;
pub use progress::{
    Interpolation, Progress, ValueBinding, ValuePaint, ValueSample, ValueShape, ValueTarget,
};
mod profile;
mod selection;
mod semantics;
pub use selection::{Selection, SelectionChange, SelectionMode};
mod scroll;
pub use scroll::{
    Axis, ScrollAlign, ScrollFollow, ScrollMetrics, ScrollOp, ScrollTarget, Viewports,
};
mod style;
mod text;
pub mod theme;
mod transform;
mod transition;
mod vector;
mod view;
mod virtual_list;

pub use capabilities::{Activation, Capabilities, NativeImages};
pub use error::EngineError;
pub use form::{FormField, FormValue, FormValues, NativeForm};
pub use forma_i18n::{LayoutDirection, Localizer, literal_char};
pub use geometry::{Corners, Gap, Insets, Rect, Rgba, Shape};
pub use image::{
    ImageFit, ImageRef, ImageSampling, ImageSource, ImageSpec, PixelCatalog, PixelImage, PixelRef,
    PixelSheet, Playback, SpriteRef, UnsupportedPolicy,
};
pub use interaction::{Modifiers, MouseButton, SoundCue};
pub use node::{Node, ScrollBinding, ScrollExtent, ScrollThumb, ScrollTrack, ThumbAxis};
pub use paint::{
    Anchor, Draw, Effect, GroupEffect, Oscillator, Paint, PaintOptions, StaticLayerRef,
    ViewportFit, Wave,
};
pub use painter::{DisplayList, Painter};
pub use profile::{CANVAS_HEIGHT, CANVAS_WIDTH, DENSITY, Profile, RenderBudget};
pub use semantics::{
    ActionId, Availability, Control, Direction, Focus, HitBehavior, InteractionState, RangeTrack,
    RangeValue, Role, Tone, ZLayer,
};
pub use style::{
    Align, Appearance, Background, Border, Boundary, Constraints, GridArea, Layout, Overflow,
    Position, ScrollAxis, Shadow, Side, Size, Style, TextAlign, TrackLimit, Typography,
};
pub use text::{
    Font, InlineAlign, InlineImage, Label, NativeAsset, PlayerProfile, RichText, TextResources,
    TextRun, TextSpan,
};
pub use theme::{
    Accessibility, BackgroundPatch, Color, ColorValue, ControlSize, Decoration, Feedback,
    FillValue, ImagePatch, Metrics, MotionRole, MotionSettings, PaintPatch, Palette, PartStyle,
    Skin, StyleContext, TextStyle, Theme, ThemeId, ThemeLayer, ThemePreferences, ThemeSource,
    TypeScale,
};
pub use transform::{Affine2, Layer};
pub use transition::{
    Animation, AnimationCommand, AnimationId, AnimationOutcome, Bezier, Decay, Easing, Motion,
    MotionProperty, MotionSpec, Repeat, ScrollBehavior, Spring, Timeline,
};
pub use vector::{
    Fill, FillRule, Fx, Gradient, GradientStop, LineCap, LineJoin, Path, PathBuilder, PathCmd,
    Stroke, VectorCommand, VectorGraphic, VectorPaint,
};

pub use view::{
    Binding, Bindings, Context, DesignIndex, DragEvent, DragPhase, Input, Local, LocalChange,
    LocalDeclaration, LocalState, NodeId, Resolved, Response, ScrollInput, ScrollPosition,
    ScrollRequest, ScrollSource, SessionId, Shortcut, View, Visual,
};

pub use virtual_list::{RowIndex, ScrollAnchor, VirtualList, VirtualWindow};

/// The lifetime of a native dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeDialogMode {
    /// Keep the opening snapshot until it closes.
    Snapshot,
    /// Redraw with the model, always keeping this exit available.
    Live {
        /// Full path to the visible exit control.
        exit: crate::NodeId,
    },
}
