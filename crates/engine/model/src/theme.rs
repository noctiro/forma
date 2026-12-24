//! Theme tokens, scoped widget styles and resource-independent player choices.
mod skin;
use crate::{
    Background, Border, Control, Corners, Insets, Rgba, Shadow, SoundCue, Style, Typography,
};
use serde::{Deserialize, Serialize};
pub(crate) use skin::LabelSkin;
pub use skin::{BackgroundPatch, ColorValue, FillValue, ImagePatch, PaintPatch, PartStyle, Skin};
use std::{
    any::{Any, TypeId},
    borrow::Cow,
    collections::BTreeMap,
    sync::Arc,
};

/// Semantic palette entry. Order is internal to the built-in palettes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Color {
    /// Background color.
    Background,
    /// Surface color.
    Surface,
    /// SurfaceRaised color.
    SurfaceRaised,
    /// Control color.
    Control,
    /// Text color.
    Text,
    /// Muted color.
    Muted,
    /// Accent color.
    Accent,
    /// OnAccent color.
    OnAccent,
    /// Border color.
    Border,
    /// Focus color.
    Focus,
    /// Disabled color.
    Disabled,
    /// OnDisabled color.
    OnDisabled,
    /// Scrim color.
    Scrim,
    /// Shadow color.
    Shadow,
    /// Warning color.
    Warning,
    /// OnWarning color.
    OnWarning,
    /// Error color.
    Error,
    /// OnError color.
    OnError,
    /// Success color.
    Success,
    /// OnSuccess color.
    OnSuccess,
}

/// Dense, allocation-free RGB palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette([u32; Color::OnSuccess as usize + 1]);
impl Palette {
    const DARK: Self = Self([
        0x101318, 0x191e25, 0x232a34, 0x303945, 0xf4f7fb, 0xb3becc, 0x76d9c1, 0x082d26, 0x485563,
        0x9ccaff, 0x252b34, 0x9aa5b4, 0x05090c, 0x030a13, 0xffcf70, 0x382400, 0xff9393, 0x400911,
        0x9be582, 0x132b12,
    ]);
    const LIGHT: Self = Self([
        0xedf1f5, 0xf7f9fb, 0xffffff, 0xe2e8ef, 0x17212d, 0x526173, 0x006b59, 0xffffff, 0xaab6c4,
        0x185abc, 0xeaeef2, 0x596579, 0x101824, 0x142134, 0x865100, 0xffffff, 0xa32535, 0xffffff,
        0x116544, 0xffffff,
    ]);
    const CONTRAST: Self = Self([
        0x000000, 0x000000, 0x101010, 0x171717, 0xffffff, 0xe0e0e0, 0xffff00, 0x000000, 0xffffff,
        0x00ffff, 0x202020, 0xcfcfcf, 0x000000, 0x000000, 0xffd040, 0x000000, 0xff9999, 0x000000,
        0x99ff99, 0x000000,
    ]);

    /// Look up an opaque RGB color.
    pub const fn color(&self, role: Color) -> u32 {
        self.0[role as usize]
    }
    fn set(&mut self, role: Color, rgb: u32) {
        self.0[role as usize] = rgb & 0xffffff;
    }
}
/// Origin of the effective tokens on a resolved declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeSource {
    /// Appearance supplied by an owned drawing.
    Drawing,
    /// Program-level theme at the root.
    Root,
    /// Theme explicitly set on this subtree.
    Local,
    /// Theme received from an ancestor.
    Inherited,
}

/// A named paragraph role. Native fonts use their client metrics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TextStyle {
    /// Page title.
    Title,
    /// Section heading.
    Heading,
    /// Normal content.
    #[default]
    Body,
    /// Button or field label.
    Label,
    /// Secondary annotation.
    Caption,
}
/// Per-role overrides, relative to the theme's base font.
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TypeScale(pub BTreeMap<TextStyle, Typography>);
impl TypeScale {
    /// Resolve typography for this role.
    pub fn resolve(&self, base: &Typography, role: TextStyle) -> Typography {
        if let Some(t) = self.0.get(&role) {
            return t.clone();
        }
        let mut t = base.clone();
        let (size, height, weight) = match role {
            TextStyle::Title => (22, 28, 700),
            TextStyle::Heading => (18, 24, 600),
            TextStyle::Caption => (13, 18, 400),
            TextStyle::Label => {
                t.weight = t.weight.max(600);
                return t;
            }
            TextStyle::Body => return t,
        };
        if !t.font.is_native() {
            t.size = size;
            t.line_height = height;
        }
        t.weight = weight;
        t
    }
}
/// Control size class.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlSize {
    /// Compact.
    Small,
    /// Standard.
    #[default]
    Medium,
    /// Spacious.
    Large,
}
/// Default dimensions in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Metrics {
    /// Panel insets.
    pub padding: Insets,
    /// Default gap between controls.
    pub gap: u16,
    /// Content insets shared by buttons and selectable items.
    pub control_padding: Insets,
    /// Spacing scale from compact to spacious.
    pub spaces: [u16; 6],
    /// Minimum heights indexed by control size.
    pub heights: [u16; 3],
}
impl Default for Metrics {
    fn default() -> Self {
        Self {
            padding: Insets::all(12),
            gap: 8,
            control_padding: Insets::xy(12, 5),
            spaces: [2, 4, 8, 12, 16, 24],
            heights: [24, 30, 36],
        }
    }
}
impl Metrics {
    /// Minimum interactive height for a shared size class.
    pub const fn height(&self, size: ControlSize) -> u16 {
        self.heights[size as usize]
    }
    /// Per-item gap within a compact group.
    pub const fn item_gap(&self) -> u16 {
        self.spaces[1]
    }
    /// Leading indent for each nested branch.
    pub const fn indent(&self) -> u16 {
        self.spaces[3]
    }
}

/// Box decoration shared across widgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Decoration {
    /// Container corners.
    pub corners: Corners,
    /// Component radii from small to pill.
    pub radii: [u16; 5],
    /// Outline width.
    pub border: u16,
    /// Downward shadow offset.
    pub shadow: u16,
}
impl Default for Decoration {
    fn default() -> Self {
        Self {
            corners: Corners::uniform(6),
            radii: [2, 4, 6, 8, u16::MAX],
            border: 0,
            shadow: 0,
        }
    }
}
impl Decoration {
    /// Radius for buttons and selectable rows.
    pub const fn control_radius(&self) -> u16 {
        self.radii[1]
    }
    /// Radius for menus.
    pub const fn menu_radius(&self) -> u16 {
        self.radii[2]
    }
    /// Radius for pill-shaped badges.
    pub const fn pill_radius(&self) -> u16 {
        self.radii[4]
    }
}

/// Activation feedback.
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Feedback {
    /// None explicitly disables sound when applying a feedback override.
    pub click_sound: Option<SoundCue>,
}
/// Sparse configuration. Missing sections inherit the corresponding value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeLayer {
    /// Standard RGB overrides.
    pub colors: BTreeMap<Color, u32>,
    /// Accessible RGB overrides.
    pub contrast_colors: BTreeMap<Color, u32>,
    /// Base text.
    pub base_typography: Option<Typography>,
    /// Role overrides, merged per role.
    pub type_scale: TypeScale,
    /// Layout defaults.
    pub metrics: Option<Metrics>,
    /// Box defaults.
    pub decoration: Option<Decoration>,
    /// Playback defaults.
    pub motion: Option<MotionSettings>,
    /// Pointer visuals.
    pub cursor: Option<crate::CursorStyle>,
    /// Activation defaults.
    pub feedback: Option<Feedback>,
}
/// Preferences that remain active inside nested themes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Accessibility {
    /// Use the contrast palette.
    pub high_contrast: bool,
    /// Suppress animated presentation.
    pub reduced_motion: bool,
}
/// A named program theme.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ThemeId(pub Cow<'static, str>);
impl From<&'static str> for ThemeId {
    fn from(id: &'static str) -> Self {
        Self(Cow::Borrowed(id))
    }
}
impl From<String> for ThemeId {
    fn from(id: String) -> Self {
        Self(Cow::Owned(id))
    }
}
/// Player choices that require no new font or image assets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemePreferences {
    /// None selects the program default.
    pub preset: Option<ThemeId>,
    /// Custom RGB values.
    pub colors: BTreeMap<Color, u32>,
    /// Size and palette of the pointer.
    pub cursor: Option<crate::CursorStyle>,
    /// System accessibility settings.
    pub accessibility: Accessibility,
}
impl ThemePreferences {
    /// Select a registered theme with no other overrides.
    pub fn preset(id: impl Into<ThemeId>) -> Self {
        Self {
            preset: Some(id.into()),
            ..Self::default()
        }
    }
}
/// Semantic timing defaults available to any view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionRole {
    /// Discrete changes such as selection.
    State,
    /// Changes to a numerical target.
    Value,
    /// Hover, focus and press feedback.
    Interaction,
    /// Entering, leaving or navigating.
    Presentation,
}

/// Visual timing defaults. Explicit accessibility preferences always take precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MotionSettings {
    /// Numerical target changes.
    pub value: crate::Motion,
    /// Page transitions and view entrances or exits.
    pub presentation: crate::Motion,
    /// Preferred rendering location.
    pub interpolation: crate::Interpolation,
    /// Timing shared by discrete state changes.
    pub state: crate::Motion,
    /// Timing for hover, keyboard focus and press paint.
    pub interaction: crate::Motion,
    /// Retained viewport movement.
    pub scroll: crate::ScrollBehavior,
    /// Focus feedback duration in milliseconds.
    pub focus_ms: u16,
    /// Suppress animated presentation.
    pub reduced: bool,
}
impl Default for MotionSettings {
    fn default() -> Self {
        Self {
            state: crate::Motion::STATE,
            interaction: crate::Motion::ease_out_ms(100),
            value: crate::Motion::ease_out_ms(180),
            presentation: crate::Motion::new().easing(crate::Easing::EaseInOut),
            interpolation: crate::Interpolation::Auto,
            scroll: crate::ScrollBehavior::Immediate,
            focus_ms: 150,
            reduced: false,
        }
    }
}
impl MotionSettings {
    /// Disable decorative transitions while preserving application time.
    pub fn immediate() -> Self {
        Self {
            state: crate::Motion::immediate(),
            interaction: crate::Motion::immediate(),
            value: crate::Motion::immediate(),
            presentation: crate::Motion::immediate(),
            focus_ms: 0,
            reduced: true,
            ..Self::default()
        }
    }
    /// Effective transition timing for a semantic role.
    pub fn motion_for(&self, role: MotionRole) -> Option<crate::Motion> {
        self.resolve_motion(role, None)
    }

    /// Set a role's timing without overriding accessibility preferences.
    pub fn set_motion_for(&mut self, role: MotionRole, timing: crate::Motion) {
        *match role {
            MotionRole::State => &mut self.state,
            MotionRole::Value => &mut self.value,
            MotionRole::Interaction => &mut self.interaction,
            MotionRole::Presentation => &mut self.presentation,
        } = timing;
    }

    pub(crate) fn resolve_motion(
        &self,
        role: MotionRole,
        local: Option<crate::Motion>,
    ) -> Option<crate::Motion> {
        let timing = local.unwrap_or(match role {
            MotionRole::State => self.state,
            MotionRole::Value => self.value,
            MotionRole::Interaction => self.interaction,
            MotionRole::Presentation => self.presentation,
        });
        (!self.reduced && timing.duration_ms > 0).then_some(timing)
    }

    /// Effective focus feedback timing.
    pub const fn focus_duration(self) -> u16 {
        if self.reduced { 0 } else { self.focus_ms }
    }
}

/// Information available to a widget style factory at declaration time.
#[derive(Clone, Copy, Debug)]
pub struct StyleContext<'a> {
    /// Effective design tokens.
    pub theme: &'a Theme,
    /// Model state including inherited availability.
    pub control: Control,
    /// Primary emphasis.
    pub primary: bool,
}
type Factory<T> = dyn Fn(StyleContext<'_>) -> T + Send + Sync;
enum Entry<T> {
    Value(T),
    Factory(Box<Factory<T>>),
}
impl<T: Clone> Entry<T> {
    fn resolve(&self, ctx: StyleContext<'_>) -> Cow<'_, T> {
        match self {
            Self::Value(t) => Cow::Borrowed(t),
            Self::Factory(f) => Cow::Owned(f(ctx)),
        }
    }
}
type Styles = BTreeMap<TypeId, Arc<dyn Any + Send + Sync>>;

/// Resolved design settings. Cloning a theme shares its settings.
#[derive(Clone)]
pub struct Theme(Arc<ThemeData>);
/// Read-only settings shared by a theme and its clones.
#[derive(Clone)]
pub struct ThemeData {
    palette: Palette,
    contrast: Palette,
    access: Accessibility,
    styles: Option<Arc<Styles>>,
    /// Default font.
    pub base_typography: Typography,
    /// Text roles.
    pub type_scale: TypeScale,
    /// Layout defaults.
    pub metrics: Metrics,
    /// Surface decoration.
    pub decoration: Decoration,
    /// Animation and scrolling.
    pub motion: MotionSettings,
    /// Global cursor.
    pub cursor: crate::CursorStyle,
    /// Activation defaults.
    pub feedback: Feedback,
}
impl std::fmt::Debug for Theme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Theme")
            .field("palette", self.palette())
            .field("styles", &self.styles.as_deref().map_or(0, Styles::len))
            .field("accessibility", &self.access)
            .finish_non_exhaustive()
    }
}
impl std::ops::Deref for Theme {
    type Target = ThemeData;
    fn deref(&self) -> &ThemeData {
        &self.0
    }
}
impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}
impl Theme {
    fn new(palette: Palette) -> Self {
        Self(Arc::new(ThemeData {
            palette,
            contrast: Palette::CONTRAST,
            access: Default::default(),
            styles: None,
            base_typography: Default::default(),
            type_scale: Default::default(),
            metrics: Default::default(),
            decoration: Default::default(),
            motion: Default::default(),
            cursor: Default::default(),
            feedback: Default::default(),
        }))
    }
    /// Dark graphite with a mint accent.
    pub fn dark() -> Self {
        Self::new(Palette::DARK)
    }
    /// Light neutral surfaces and a teal accent.
    pub fn light() -> Self {
        Self::new(Palette::LIGHT)
    }
    /// Selected palette.
    pub fn palette(&self) -> &Palette {
        if self.access.high_contrast {
            &self.contrast
        } else {
            &self.palette
        }
    }
    fn data_mut(&mut self) -> &mut ThemeData {
        Arc::make_mut(&mut self.0)
    }
    /// Choose base typography for roles without their own settings.
    #[must_use]
    pub fn with_typography(mut self, typography: Typography) -> Self {
        self.data_mut().base_typography = typography;
        self
    }
    /// Change the default family while keeping the base metrics.
    #[must_use]
    pub fn with_font(mut self, font: crate::Font) -> Self {
        self.data_mut().base_typography.font = font;
        self
    }
    /// Override one role while preserving all other roles.
    #[must_use]
    pub fn with_text_style(mut self, role: TextStyle, typography: Typography) -> Self {
        self.data_mut().type_scale.0.insert(role, typography);
        self
    }
    /// Resolve the text role in this theme, using the base font as a fallback.
    pub fn typography(&self, role: TextStyle) -> Typography {
        self.type_scale.resolve(&self.base_typography, role)
    }
    /// Set layout defaults.
    #[must_use]
    pub fn with_metrics(mut self, metrics: Metrics) -> Self {
        self.data_mut().metrics = metrics;
        self
    }
    /// Set surface defaults.
    #[must_use]
    pub fn with_decoration(mut self, decoration: Decoration) -> Self {
        self.data_mut().decoration = decoration;
        self
    }
    /// Set default activation feedback.
    #[must_use]
    pub fn with_feedback(mut self, feedback: Feedback) -> Self {
        self.data_mut().feedback = feedback;
        self
    }
    /// Store a typed widget style in this theme only.
    #[must_use]
    pub fn with_style<T: Default + Clone + Send + Sync + 'static>(self, value: T) -> Self {
        self.insert(Entry::Value(value))
    }
    /// Evaluate a typed widget style once per request during view resolution.
    #[must_use]
    pub fn with_style_fn<T: Default + Clone + Send + Sync + 'static>(
        self,
        f: impl Fn(StyleContext<'_>) -> T + Send + Sync + 'static,
    ) -> Self {
        self.insert(Entry::Factory(Box::new(f)))
    }
    /// Edit the inherited value, retaining any state-dependent style factory.
    /// Static edits run once. Dynamic edits run on the factory result in registration order.
    #[must_use]
    pub fn edit_style<T: Default + Clone + Send + Sync + 'static>(
        self,
        edit: impl Fn(&mut T) + Send + Sync + 'static,
    ) -> Self {
        let entry = self
            .styles
            .as_ref()
            .and_then(|s| s.get(&TypeId::of::<T>()))
            .cloned()
            .and_then(|value| value.downcast::<Entry<T>>().ok());
        let mut value = match entry {
            Some(entry) => match entry.as_ref() {
                Entry::Value(t) => t.clone(),
                Entry::Factory(_) => {
                    return self.with_style_fn(move |ctx| {
                        let mut value = entry.resolve(ctx).into_owned();
                        edit(&mut value);
                        value
                    });
                }
            },
            None => T::default(),
        };
        edit(&mut value);
        self.with_style(value)
    }

    fn insert<T: Send + Sync + 'static>(mut self, entry: Entry<T>) -> Self {
        Arc::make_mut(self.data_mut().styles.get_or_insert_with(Arc::default))
            .insert(TypeId::of::<T>(), Arc::new(entry));
        self
    }
    /// Read a style for an owned drawing or custom control.
    pub fn style<T: Default + Clone + 'static>(
        &self,
        control: Control,
        primary: bool,
    ) -> Cow<'_, T> {
        match self
            .styles
            .as_ref()
            .and_then(|styles| styles.get(&TypeId::of::<T>()))
            .and_then(|e| e.downcast_ref::<Entry<T>>())
        {
            Some(entry) => entry.resolve(StyleContext {
                theme: self,
                control,
                primary,
            }),
            None => Cow::Owned(T::default()),
        }
    }
    /// Apply a configuration layer, retaining any widget extensions.
    #[must_use]
    pub fn with_layer(mut self, layer: &ThemeLayer) -> Self {
        for (&role, &rgb) in &layer.colors {
            self.data_mut().palette.set(role, rgb)
        }
        for (&role, &rgb) in &layer.contrast_colors {
            self.data_mut().contrast.set(role, rgb)
        }
        if let Some(font) = &layer.base_typography {
            self.data_mut().base_typography.clone_from(font)
        }
        if !layer.type_scale.0.is_empty() {
            self.data_mut()
                .type_scale
                .0
                .extend(layer.type_scale.0.clone());
        }
        if let Some(v) = layer.metrics {
            self.data_mut().metrics = v
        }
        if let Some(v) = layer.decoration {
            self.data_mut().decoration = v
        }
        if let Some(v) = layer.motion {
            self.data_mut().motion = v
        }
        if let Some(v) = layer.cursor {
            self.data_mut().cursor = v
        }
        if let Some(v) = &layer.feedback {
            self.data_mut().feedback.clone_from(v)
        }
        self.enforce()
    }
    /// Apply player overrides to the chosen preset.
    #[must_use]
    pub fn with_preferences(mut self, p: &ThemePreferences) -> Self {
        for (&c, &rgb) in &p.colors {
            self.data_mut().palette.set(c, rgb)
        }
        if let Some(cursor) = p.cursor {
            self.data_mut().cursor = cursor
        }
        self.accessible(&p.accessibility)
    }
    /// Effective player constraints.
    pub fn accessibility(&self) -> Accessibility {
        Accessibility {
            reduced_motion: self.access.reduced_motion || self.motion.reduced,
            ..self.access
        }
    }
    /// Inherit all mandatory accessibility preferences.
    #[must_use]
    pub fn accessible(mut self, a: &Accessibility) -> Self {
        if (a.high_contrast && !self.access.high_contrast)
            || (a.reduced_motion && !self.access.reduced_motion)
        {
            self.data_mut().access.high_contrast |= a.high_contrast;
            self.data_mut().access.reduced_motion |= a.reduced_motion;
        }
        self.enforce()
    }
    fn enforce(mut self) -> Self {
        if self.access.high_contrast && self.cursor.palette != crate::CursorPalette::HighContrast {
            self.data_mut().cursor.palette = crate::CursorPalette::HighContrast
        }
        if self.access.reduced_motion && !self.motion.reduced {
            self.data_mut().motion.reduced = true
        }
        self
    }
    /// Choose cursor appearance for this theme.
    #[must_use]
    pub fn with_cursor(mut self, cursor: crate::CursorStyle) -> Self {
        self.data_mut().cursor = cursor;
        self.enforce()
    }

    /// Set visual timing defaults for this theme.
    #[must_use]
    pub fn with_motion(mut self, motion: MotionSettings) -> Self {
        self.data_mut().motion = motion;
        self.enforce()
    }

    /// Change one timing without replacing other motion settings.
    #[must_use]
    pub fn with_motion_for(mut self, role: MotionRole, timing: crate::Motion) -> Self {
        self.data_mut().motion.set_motion_for(role, timing);
        self
    }

    /// Effective timing. Disabled roles do not create transition tracks.
    pub fn motion_for(&self, role: MotionRole) -> Option<crate::Motion> {
        self.motion.motion_for(role)
    }

    /// Override one RGB token on this theme, keeping the other resolved settings.
    #[must_use]
    pub fn with_color(mut self, token: Color, rgb: u32) -> Self {
        self.data_mut().palette.set(token, rgb);
        self
    }

    /// Resolve a semantic color.
    pub fn color(&self, role: Color) -> u32 {
        self.palette().color(role)
    }
    /// Resolve a semantic color with the supplied alpha byte.
    pub fn rgba(&self, token: Color, alpha: u8) -> Rgba {
        Rgba::rgba(self.color(token), alpha)
    }

    /// Build a decorated box style using the requested fill token.
    pub fn surface(&self, fill: Color) -> Style {
        Style {
            appearance: crate::Appearance {
                background_viewport: Default::default(),
                background: Some(Background::solid(self.color(fill))),
                corners: self.decoration.corners,
                border: (self.decoration.border > 0).then(|| Border {
                    width: self.decoration.border,
                    color: Rgba::rgb(self.color(Color::Border)),
                }),
                shadow: (self.decoration.shadow > 0).then(|| Shadow {
                    offset: [0, self.decoration.shadow.min(i16::MAX as u16) as i16],
                    color: Rgba::rgb(self.color(Color::Shadow)),
                }),
            },
            ..Style::default()
        }
    }
}
