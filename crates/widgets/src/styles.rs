//! Typed overrides for built-in widgets and their supported visual parts.
use forma_model::{
    Align, Color, Control, ControlSize, Corners, Insets, Layout, PaintPatch, PartStyle, Style,
    Theme, Tone,
};

/// Button emphasis is independent of tone or selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    /// High emphasis.
    Filled,
    /// Neutral surface.
    #[default]
    Tonal,
    /// Transparent surface with a stroke.
    Outlined,
    /// Foreground only.
    Text,
}
/// Optional overrides for a button.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[must_use]
pub struct ButtonStyle {
    /// Button surface and inherited text.
    pub body: PartStyle,
    /// Icon inside an icon button.
    pub icon: PartStyle,
    /// Override automatic emphasis.
    pub variant: Option<ButtonVariant>,
    /// Height class.
    pub size: Option<ControlSize>,
    /// Corner override.
    pub radius: Option<u16>,
    /// Inner spacing.
    pub padding: Option<Insets>,
}
impl ButtonStyle {
    /// Specify the visual variant.
    pub fn variant(mut self, v: ButtonVariant) -> Self {
        self.variant = Some(v);
        self
    }
    /// Set button size class.
    pub fn size(mut self, v: ControlSize) -> Self {
        self.size = Some(v);
        self
    }
    /// Set corner radius.
    pub fn radius(mut self, v: u16) -> Self {
        self.radius = Some(v);
        self
    }
    /// Set content insets.
    pub fn padding(mut self, v: impl Into<Insets>) -> Self {
        self.padding = Some(v.into());
        self
    }
    /// Set the base paint.
    pub fn base(mut self, v: PaintPatch) -> Self {
        self.body = self.body.base(v);
        self
    }
    /// Set hover paint.
    pub fn hovered(mut self, v: PaintPatch) -> Self {
        self.body = self.body.hovered(v);
        self
    }
    /// Set focus paint.
    pub fn focused(mut self, v: PaintPatch) -> Self {
        self.body = self.body.focused(v);
        self
    }
    /// Set pressed paint.
    pub fn pressed(mut self, v: PaintPatch) -> Self {
        self.body = self.body.pressed(v);
        self
    }
    /// Merge only supplied fields, including individual properties of state patches.
    pub fn merge(&mut self, v: &Self) {
        self.body.merge(&v.body);
        self.icon.merge(&v.icon);
        self.variant = v.variant.or(self.variant);
        self.size = v.size.or(self.size);
        self.radius = v.radius.or(self.radius);
        self.padding = v.padding.or(self.padding);
    }
    pub(crate) fn defaults(&self, theme: &Theme, state: Control, primary: bool) -> (Style, Color) {
        let (accent, on) = match state.tone {
            Tone::Neutral => (Color::Accent, Color::OnAccent),
            Tone::Warning => (Color::Warning, Color::OnWarning),
            Tone::Success => (Color::Success, Color::OnSuccess),
            Tone::Danger => (Color::Error, Color::OnError),
        };
        let variant = self.variant.unwrap_or(
            if primary || state.selected || state.checked || state.tone != Tone::Neutral {
                ButtonVariant::Filled
            } else {
                ButtonVariant::Tonal
            },
        );
        let (bg, fg) = if !state.interactive() {
            (Color::Disabled, Color::OnDisabled)
        } else {
            match variant {
                ButtonVariant::Filled => (accent, on),
                ButtonVariant::Tonal => (
                    Color::Control,
                    if state.tone == Tone::Neutral {
                        Color::Text
                    } else {
                        accent
                    },
                ),
                ButtonVariant::Text | ButtonVariant::Outlined => (Color::Surface, accent),
            }
        };
        let mut style = theme.surface(bg);
        if state.interactive() && matches!(variant, ButtonVariant::Text | ButtonVariant::Outlined) {
            style.appearance.background = None;
            style.appearance.shadow = None;
            style.appearance.border =
                (variant == ButtonVariant::Outlined).then(|| forma_model::Border {
                    width: 1,
                    color: theme.rgba(accent, 255),
                });
        }
        style.layout = Layout::Stack;
        style.align = Align::Center;
        style.justify = Align::Center;
        style.appearance.corners = Corners::uniform(
            self.radius
                .unwrap_or_else(|| theme.decoration.control_radius()),
        );
        style.padding = self.padding.unwrap_or(theme.metrics.control_padding);
        style.constraints.min_height = theme.metrics.height(self.size.unwrap_or_default());
        style.typography = theme.typography(forma_model::TextStyle::Label);
        (style, fg)
    }
}

pub(crate) fn interactive_part(
    ctx: &forma_model::Context<'_>,
    overrides: &PartStyle,
    fallback_fill: Option<Color>,
) -> PartStyle {
    // A custom surface owns its paints. An implicit solid fill would hide
    // images or gradients underneath a tint, border or opacity change.
    if !ctx.control.interactive()
        || ctx.capabilities.activation != forma_model::Activation::Pointer
        || overrides
            .base
            .as_ref()
            .is_some_and(|p| p.background.is_some() || p.image.is_some())
    {
        return overrides.clone();
    }
    let fallback_fill = match ctx.background_override {
        Some(forma_model::Background::Solid(c)) if c.alpha() == 255 => None,
        Some(_) => return overrides.clone(),
        None => fallback_fill,
    };
    // A retained fill can be mid-transition when the pointer arrives.
    // Text and outlined buttons have no fill to sample at rest.
    let mix = |weight, role| {
        let color = ctx.theme.color(role);
        let patch = PaintPatch::default();
        match fallback_fill {
            Some(base) => patch.background(ctx.theme.rgba(base, 255).mix_rgb(color, weight)),
            None => patch.mix_background(color, weight),
        }
    };
    let mut part = overrides.clone();
    if part.hovered.is_none() {
        part = part.hovered(mix(10, Color::Text));
    }
    if part.pressed.is_none() {
        part = part.pressed(mix(20, Color::Text));
    }
    if ctx.capabilities.keyboard && part.focused.is_none() {
        part = part.focused(mix(18, Color::Focus));
    }
    part
}

/// Inherited colors of a control caption.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LabelStyle {
    /// Resting color.
    pub base: Option<forma_model::ColorValue>,
    /// Keyboard focus color.
    pub focused: Option<forma_model::ColorValue>,
    /// Hover color.
    pub hovered: Option<forma_model::ColorValue>,
    /// Press color.
    pub pressed: Option<forma_model::ColorValue>,
    /// Override interaction timing.
    pub transition: Option<forma_model::Motion>,
}
impl LabelStyle {
    pub(crate) fn label_context<'a>(
        &self,
        ctx: &forma_model::Context<'a>,
        fallback: forma_model::ColorValue,
    ) -> forma_model::Context<'a> {
        ctx.label_context(
            self.base.unwrap_or(fallback),
            [self.focused, self.hovered, self.pressed],
            self.transition,
        )
    }
}
/// Sliding toggle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchStyle {
    /// Track.
    pub track: PartStyle,
    /// Sliding thumb.
    pub thumb: PartStyle,
    /// Caption.
    pub label: LabelStyle,
    /// Place the caption before the indicator in the row.
    pub label_first: bool,
    /// Track width and height.
    pub track_size: Option<[u16; 2]>,
    /// Thumb width and height within the inset track.
    pub thumb_size: Option<[u16; 2]>,
    /// Extra room around the thumb for artwork extending beyond the track.
    /// Also enlarges the indicator's layout box, leaving thumb travel unchanged.
    pub thumb_outset: u16,
    /// Space reserved on each side of the thumb.
    pub inset: Option<u16>,
    /// Track corner radius.
    pub track_radius: Option<u16>,
    /// Thumb corner radius.
    pub thumb_radius: Option<u16>,
}
impl SwitchStyle {
    /// Set the track width and height of a [`switch`](fn@crate::switch) in logical pixels.
    ///
    /// The default track measures 30 × 16. The switch raises the height to at
    /// least 5 and the width to at least the resulting height. The thumb traverses
    /// the available width between the insets. The caption takes additional
    /// space in the same row.
    ///
    /// # Examples
    ///
    /// ```
    /// use forma_model::Theme;
    /// use forma_widgets::{styles::SwitchStyle, switch};
    ///
    /// let theme = Theme::dark().with_style(SwitchStyle::default().track_size(40, 20));
    /// let control = switch("Music", true, |on| on).resolve(&theme)?;
    /// assert!(control.tree().state.checked);
    /// # Ok::<(), forma_model::EngineError>(())
    /// ```
    #[must_use]
    pub fn track_size(mut self, width: u16, height: u16) -> Self {
        self.track_size = Some([width, height]);
        self
    }
}
/// Checkable square and mark.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckboxStyle {
    /// Square.
    pub indicator: PartStyle,
    /// Scalable check mark. Use `PaintPatch::tint` to recolor it or
    /// `PaintPatch::image` to replace its artwork.
    pub mark: PartStyle,
    /// Caption.
    pub label: LabelStyle,
    /// Place the caption before the indicator in the row.
    pub label_first: bool,
    /// Corner radius.
    pub radius: Option<u16>,
    /// Edge length of the centered mark.
    pub mark_size: Option<u16>,
    /// Square size.
    pub size: Option<u16>,
}
/// Pointer slider.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SliderStyle {
    /// Track.
    pub track: PartStyle,
    /// Progress.
    pub fill: PartStyle,
    /// Optional thumb.
    pub thumb: Option<PartStyle>,
    /// Thumb dimensions independent of the track.
    pub thumb_size: Option<[u16; 2]>,
    /// Thumb corner radius.
    pub thumb_radius: Option<u16>,
    /// Split the track around the thumb, leaving this much space on either side.
    pub thumb_gap: u16,
    /// Diameter of a dot marking the far end of a split track.
    pub stop_size: u16,
    /// Radius of the track and progress fill.
    pub track_radius: Option<u16>,
    /// Height of the pointer target, including the thumb.
    pub hit_height: Option<u16>,
    /// Track height.
    pub height: Option<u16>,
}
/// Linear progress.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgressBarStyle {
    /// Leave this much space between the completed and remaining sections.
    pub gap: u16,
    /// Diameter of the dot at the end of the remaining section.
    pub stop_size: u16,
    /// Track.
    pub track: PartStyle,
    /// Progress.
    pub fill: PartStyle,
    /// Track height.
    pub height: Option<u16>,
}
/// Circular progress uses solid vector strokes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgressRingStyle {
    /// Unfilled stroke.
    pub track: Option<forma_model::ColorValue>,
    /// Completed stroke.
    pub fill: Option<forma_model::ColorValue>,
    /// Ring stroke width.
    pub stroke: Option<u16>,
}
/// Linked scrollbar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScrollBarStyle {
    /// Track.
    pub track: PartStyle,
    /// Scroll indicator.
    pub thumb: PartStyle,
    /// Cross-axis size.
    pub thickness: Option<u16>,
    /// Minimum length of the draggable thumb. Defaults to eight logical pixels.
    pub min_thumb_length: Option<u16>,
    /// Optional maximum length of the thumb.
    pub max_thumb_length: Option<u16>,
}
macro_rules! surface_styles{
    ($($name:ident),*)=>{$(
        #[doc=concat!("Surface and content settings for ", stringify!($name),".")]
        #[derive(Clone,Debug,Default,PartialEq,Eq)]
        pub struct $name{
            /// Body and inherited text.
            pub body:PartStyle,
            /// Inner spacing.
            pub padding:Option<Insets>,
            /// Corner override.
            pub radius:Option<u16>,
        }
    )*}
}
surface_styles!(
    PanelStyle,
    CardStyle,
    BadgeStyle,
    AlertStyle,
    ToastStyle,
    TooltipStyle
);

/// Inventory content and decoration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemSlotStyle {
    /// Interactive surface.
    pub body: PartStyle,
    /// Content inset.
    pub padding: Option<Insets>,
    /// Corner radius.
    pub radius: Option<u16>,
    /// Portion of the inner box reserved for the main view.
    pub content_size: forma_model::Size,
    /// Badge alignment.
    pub badge_anchor: forma_model::Anchor,
    /// Badge displacement.
    pub badge_offset: [i16; 2],
}
impl Default for ItemSlotStyle {
    fn default() -> Self {
        Self {
            body: PartStyle::default(),
            padding: None,
            radius: None,
            content_size: forma_model::Size::Percent(80),
            badge_anchor: forma_model::Anchor::BottomRight,
            badge_offset: [0; 2],
        }
    }
}
/// Theme-aware modal backdrop. Does not participate in hit testing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scrim {
    /// Palette role or explicit tint.
    pub color: forma_model::ColorValue,
    /// Normal opacity.
    pub opacity: u8,
    /// Opacity requested by high-contrast viewers.
    pub high_contrast_opacity: u8,
}
impl Default for Scrim {
    fn default() -> Self {
        Self {
            color: Color::Scrim.into(),
            opacity: 112,
            high_contrast_opacity: 155,
        }
    }
}
impl Scrim {
    /// Override the normal opacity.
    #[must_use]
    pub const fn opacity(mut self, value: u8) -> Self {
        self.opacity = value;
        self
    }
    /// Resolve against the active palette and accessibility settings.
    pub fn resolve(self, theme: &Theme) -> forma_model::Rgba {
        forma_model::Rgba::rgba(
            self.color.resolve(theme),
            if theme.accessibility().high_contrast {
                self.high_contrast_opacity
            } else {
                self.opacity
            },
        )
    }
}
/// Modal decoration. Style the supplied content separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModalStyle {
    /// Set to None to retain input isolation without dimming the background.
    pub scrim: Option<Scrim>,
}
impl Default for ModalStyle {
    fn default() -> Self {
        Self {
            scrim: Some(Scrim::default()),
        }
    }
}

/// Geometry and paint for one selectable row or segment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChoiceItemStyle {
    /// Paint shared by all items, including their labels.
    pub body: PartStyle,
    /// Overrides applied after the common paint for the selected item.
    pub selected: PartStyle,
    /// Content insets.
    pub padding: Option<Insets>,
    /// Minimum height class.
    pub size: Option<ControlSize>,
    /// Item corner radius.
    pub radius: Option<u16>,
}

/// How a choice strip indicates the active value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StripShape {
    /// One moving surface covers the selected item.
    #[default]
    Cover,
    /// Draw a line of this height along the bottom of the selected item.
    Underline(u16),
    /// Each item paints its own surface. Use this radius for adjoining
    /// corners, preserving the full radius on selected items and outer ends.
    Connected(u16),
}

macro_rules! strip_styles {
    ($($name:ident),*) => {$(
        #[doc = concat!("Independent track, indicator and item paint for ", stringify!($name), ".")]
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct $name {
            /// Placement of selection feedback.
            pub shape: StripShape,
            /// Passive strip background.
            pub track: PaintPatch,
            /// Passive selection surface behind the active item.
            pub indicator: PaintPatch,
            /// Paint and geometry for the choices.
            pub item: ChoiceItemStyle,
            /// Space between choices.
            pub gap: Option<u16>,
            /// Space around the row.
            pub inset: Option<u16>,
            /// Outer corner radius.
            pub radius: Option<u16>,
        }
    )*}
}
strip_styles!(TabsStyle, SegmentedControlStyle);

/// Optional leading indicator and its diameter in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadioMark {
    /// Outline with an accent dot inside the selected option.
    Ring(u16),
    /// Fill the selected circle and use a contrasting dot.
    Filled(u16),
}

/// Placement of a stepper’s controls around its numerical value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepperStyle {
    /// Place the value between the two buttons.
    #[default]
    Separate,
    /// Show the value first, then two adjoining buttons.
    Joined,
}

/// Single selection presented as a list of rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChoiceListStyle {
    /// Row padding, outer corners and selection feedback.
    pub item: ChoiceItemStyle,
    /// Separation between rows.
    pub gap: Option<u16>,
    /// Flatten the adjoining corners of unselected rows to this radius.
    pub inner_radius: Option<u16>,
    /// Show a trailing checkmark on the selected row.
    pub checkmark: bool,
}

/// A disclosure keeps its button semantics even with a custom header.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccordionStyle {
    /// Show the disclosure direction next to the header.
    pub chevron: bool,
    /// Separation between the header and expanded content.
    pub gap: u16,
    /// Optional header corner override.
    pub radius: Option<u16>,
}

/// Vertical single-selection list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RadioGroupStyle {
    /// Show a leading radio ring of this diameter in place of the default row fill.
    pub mark: Option<RadioMark>,
    /// Paint and geometry for each choice.
    pub item: ChoiceItemStyle,
    /// Space between choices.
    pub gap: Option<u16>,
}

/// Menu container independent of card and panel styles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuStyle {
    /// Container paint.
    pub body: PartStyle,
    /// Inner spacing.
    pub padding: Option<Insets>,
    /// Space between actions.
    pub gap: Option<u16>,
    /// Outer corners.
    pub radius: Option<u16>,
}

/// One menu command. Its content can be any composed view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuItemStyle {
    /// Command paint and geometry.
    pub item: ChoiceItemStyle,
}
