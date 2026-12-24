//! Layout-independent, resolved paint changes for interactive parts.
use crate::{
    Background, Border, Color, ImageSource, Node, Paint, Rgba, Shadow, Style, TextRun, Theme,
};
use std::sync::Arc;

/// A semantic role or an explicit RGB value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorValue {
    /// Look up the role in the current scope.
    Role(Color),
    /// Fixed RGB.
    Rgb(u32),
}
impl From<Color> for ColorValue {
    fn from(c: Color) -> Self {
        Self::Role(c)
    }
}
impl From<u32> for ColorValue {
    fn from(c: u32) -> Self {
        Self::Rgb(c)
    }
}
impl ColorValue {
    /// Resolve to 24-bit RGB.
    pub fn resolve(self, theme: &Theme) -> u32 {
        match self {
            Self::Role(c) => theme.color(c),
            Self::Rgb(rgb) => rgb & 0xffffff,
        }
    }
}
/// A semantic color or a concrete background (including images and gradients).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FillValue {
    /// Palette fill.
    Role(Color),
    /// Explicit background.
    Paint(Background),
}
impl From<Color> for FillValue {
    fn from(v: Color) -> Self {
        Self::Role(v)
    }
}
impl From<Rgba> for FillValue {
    fn from(v: Rgba) -> Self {
        Self::Paint(v.into())
    }
}
impl From<u32> for FillValue {
    fn from(v: u32) -> Self {
        Self::Paint(Background::solid(v))
    }
}
impl From<Background> for FillValue {
    fn from(v: Background) -> Self {
        Self::Paint(v)
    }
}
impl FillValue {
    /// Resolve semantic fills before layout.
    pub fn resolve(self, theme: &Theme) -> Background {
        match self {
            Self::Role(c) => Background::solid(theme.color(c)),
            Self::Paint(bg) => bg,
        }
    }
}

/// Paint-only changes. No layout or input properties are exposed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[must_use]
pub struct PaintPatch {
    /// Replace the fill or mix a color into the current solid fill.
    pub background: Option<BackgroundPatch>,
    /// Inherited label color.
    pub foreground: Option<ColorValue>,
    /// Override corner radii without changing layout.
    pub corners: Option<crate::Corners>,
    /// Outline replacement. A zero width removes it.
    pub border: Option<Border>,
    /// Shadow replacement.
    pub shadow: Option<Shadow>,
    /// Image in the existing content rectangle.
    pub image: Option<ImagePatch>,
    /// RGB image multiplier.
    pub tint: Option<ColorValue>,
    /// Opacity multiplier.
    pub opacity: Option<u8>,
}
/// How a state affects the background sampled for the current frame.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BackgroundPatch {
    /// Supply a fixed fill.
    Replace(FillValue),
    /// Blend toward a color, retaining the current fill's opacity.
    Mix {
        /// Target color.
        color: ColorValue,
        /// Contribution of the target color, capped at 100.
        percent: u8,
    },
}

impl BackgroundPatch {
    fn resolve(self, theme: &Theme) -> Self {
        match self {
            Self::Replace(fill) => Self::Replace(FillValue::Paint(fill.resolve(theme))),
            Self::Mix { color, percent } => Self::Mix {
                color: ColorValue::Rgb(color.resolve(theme)),
                percent,
            },
        }
    }
}

/// Mutually exclusive ways to change image content.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ImagePatch {
    /// Replace the entire declaration.
    Replace(crate::ImageSpec),
    /// Replace pixel operations and retain placement, policy and tint.
    Source(ImageSource),
}
impl PaintPatch {
    /// Override the background.
    pub fn background(mut self, bg: impl Into<FillValue>) -> Self {
        self.background = Some(BackgroundPatch::Replace(bg.into()));
        self
    }
    /// Mix a color into the current solid background. Images and gradients are unchanged.
    pub fn mix_background(mut self, color: impl Into<ColorValue>, percent: u8) -> Self {
        self.background = Some(BackgroundPatch::Mix {
            color: color.into(),
            percent: percent.min(100),
        });
        self
    }
    /// Override inherited text color.
    pub fn foreground(mut self, fg: impl Into<ColorValue>) -> Self {
        self.foreground = Some(fg.into());
        self
    }
    /// Change the silhouette without changing the control's layout.
    pub fn corners(mut self, corners: crate::Corners) -> Self {
        self.corners = Some(corners);
        self
    }
    /// Override the border.
    pub fn border(mut self, width: u16, color: Rgba) -> Self {
        self.border = Some(Border { width, color });
        self
    }
    /// Override the shadow.
    pub fn shadow(mut self, shadow: Shadow) -> Self {
        self.shadow = Some(shadow);
        self
    }
    /// Replace the entire image declaration.
    pub fn image(mut self, image: impl Into<crate::ImageSpec>) -> Self {
        self.image = Some(ImagePatch::Replace(image.into()));
        self
    }
    /// Replace artwork and its pixel operations, restart playback and retain placement and tint.
    pub fn image_source(mut self, source: impl Into<ImageSource>) -> Self {
        self.replace_source(source.into());
        self
    }
    fn replace_source(&mut self, mut next: ImageSource) {
        next.sample(std::time::Duration::ZERO);
        if let Some(ImagePatch::Replace(spec)) = &mut self.image {
            spec.source = next;
        } else {
            self.image = Some(ImagePatch::Source(next));
        }
    }
    /// Tint the image.
    pub fn tint(mut self, tint: impl Into<ColorValue>) -> Self {
        self.tint = Some(tint.into());
        self
    }
    /// Set opacity from transparent to fully visible.
    pub fn opacity(mut self, v: u8) -> Self {
        self.opacity = Some(v);
        self
    }
    /// Apply only specified fields.
    pub fn merge(&mut self, later: &Self) {
        if later.background.is_some() {
            self.background.clone_from(&later.background);
        }
        match &later.image {
            Some(ImagePatch::Source(src)) => self.replace_source(src.clone()),
            Some(ImagePatch::Replace(_)) => self.image.clone_from(&later.image),
            None => {}
        }
        self.foreground = later.foreground.or(self.foreground);
        self.corners = later.corners.or(self.corners);
        self.border = later.border.or(self.border);
        self.shadow = later.shadow.or(self.shadow);
        self.tint = later.tint.or(self.tint);
        self.opacity = later.opacity.or(self.opacity);
    }
    fn resolved(&self, theme: &Theme) -> Self {
        let mut patch = self.clone();
        patch.foreground = patch.foreground.map(|c| ColorValue::Rgb(c.resolve(theme)));
        patch.tint = patch.tint.map(|c| ColorValue::Rgb(c.resolve(theme)));
        patch.background = patch.background.map(|bg| bg.resolve(theme));
        patch
    }
    /// Apply a resolved patch to a part, preserving explicitly colored runs.
    pub fn apply(&self, style: &mut Style, paint: &mut Option<Paint>, inherited: &[usize]) {
        match &self.background {
            Some(BackgroundPatch::Replace(FillValue::Paint(bg))) => {
                style.appearance.background = Some(bg.clone());
            }
            Some(BackgroundPatch::Mix {
                color: ColorValue::Rgb(color),
                percent,
            }) => {
                if let Some(Background::Solid(base)) = &mut style.appearance.background {
                    *base = base.mix_rgb(*color, *percent);
                }
            }
            _ => {}
        }
        if let Some(corners) = self.corners {
            style.appearance.corners = corners;
        }
        if let Some(border) = self.border {
            style.appearance.border = (border.width > 0).then_some(border)
        }
        if let Some(shadow) = self.shadow {
            style.appearance.shadow = Some(shadow)
        }
        if let Some(ImagePatch::Replace(image)) = &self.image {
            *paint = Some(image.clone().paint());
        }
        if let Some(ImagePatch::Source(next)) = &self.image {
            if let Some(Paint::Image(crate::ImageSpec { source, .. })) = paint {
                source.clone_from(next);
            } else {
                *paint = Some(crate::ImageSpec::new(next.clone()).paint());
            }
        }
        if let Some(ColorValue::Rgb(rgb)) = self.tint {
            if let Some(Paint::Image(crate::ImageSpec { tint, .. })) = paint {
                *tint = rgb
            } else if let Some(bg) = &mut style.appearance.background {
                bg.tint(rgb)
            }
        }
        if let (Some(ColorValue::Rgb(rgb)), Some(Paint::Text(text))) = (self.foreground, paint) {
            for &i in inherited {
                if let Some(TextRun::Span(span)) = text.runs.get_mut(i) {
                    span.color = Some(rgb)
                }
            }
        }
    }
}

/// Sparse state table for a single component part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct PartStyle {
    /// Override the theme interaction timing.
    pub transition: Option<crate::Motion>,
    /// At rest.
    pub base: Option<Arc<PaintPatch>>,
    /// Keyboard focus.
    pub focused: Option<Arc<PaintPatch>>,
    /// Pointer over the owner.
    pub hovered: Option<Arc<PaintPatch>>,
    /// During activation.
    pub pressed: Option<Arc<PaintPatch>>,
}
impl PartStyle {
    /// Override interaction timing for this part.
    pub fn transition(mut self, motion: crate::Motion) -> Self {
        self.transition = Some(motion);
        self
    }
    /// Whether the part supplies inherited text colors.
    pub fn has_foreground(&self) -> bool {
        [&self.base, &self.focused, &self.hovered, &self.pressed]
            .into_iter()
            .flatten()
            .any(|p| p.foreground.is_some())
    }

    /// Set the base paint.
    pub fn base(mut self, v: PaintPatch) -> Self {
        self.base = Some(Arc::new(v));
        self
    }
    /// Set focus paint.
    pub fn focused(mut self, v: PaintPatch) -> Self {
        self.focused = Some(Arc::new(v));
        self
    }
    /// Set hover paint.
    pub fn hovered(mut self, v: PaintPatch) -> Self {
        self.hovered = Some(Arc::new(v));
        self
    }
    /// Set pressed paint.
    pub fn pressed(mut self, v: PaintPatch) -> Self {
        self.pressed = Some(Arc::new(v));
        self
    }
    /// Merge sparse overrides without discarding other state fields.
    pub fn merge(&mut self, later: &Self) {
        self.transition = later.transition.or(self.transition);
        for (dest, src) in [
            (&mut self.base, &later.base),
            (&mut self.focused, &later.focused),
            (&mut self.hovered, &later.hovered),
            (&mut self.pressed, &later.pressed),
        ] {
            if let Some(src) = src {
                match dest {
                    Some(d) => Arc::make_mut(d).merge(src),
                    None => *dest = Some(Arc::clone(src)),
                }
            }
        }
    }
    /// Bind this part to the current control's interaction state.
    pub fn apply<A>(&self, ctx: &crate::Context<'_>, mut node: Node<A>) -> Node<A> {
        if let Some(p) = &self.base {
            p.resolved(ctx.theme)
                .apply(&mut node.style, &mut node.paint, &[]);
            if let Some(alpha) = p.opacity {
                node = node.opacity(alpha)
            }
        }
        if ctx.control.interactive()
            && ctx.capabilities.activation == crate::Activation::Pointer
            && let Some(skin) = self.skin(ctx)
        {
            node.skin = Some(skin);
        }
        node
    }
    fn states(&self, ctx: &crate::Context<'_>) -> [Option<&Arc<PaintPatch>>; 3] {
        [
            self.focused.as_ref().filter(|_| ctx.capabilities.keyboard),
            self.hovered.as_ref(),
            self.pressed.as_ref(),
        ]
    }
    fn skin(&self, ctx: &crate::Context<'_>) -> Option<Arc<Skin>> {
        let states = self.states(ctx).map(|entry| {
            let patch = entry?;
            if patch.background.is_none()
                && patch.image.is_none()
                && patch.tint.is_none()
                && patch.corners.is_none()
                && patch.border.is_none()
                && patch.shadow.is_none()
                && patch.opacity.is_none()
            {
                return None;
            }
            if matches!(
                patch.background,
                Some(
                    BackgroundPatch::Replace(FillValue::Role(_))
                        | BackgroundPatch::Mix {
                            color: ColorValue::Role(_),
                            ..
                        }
                )
            ) || matches!(patch.tint, Some(ColorValue::Role(_)))
            {
                Some(Arc::new(patch.resolved(ctx.theme)))
            } else {
                Some(Arc::clone(patch))
            }
        });
        states.iter().any(Option::is_some).then(|| {
            Arc::new(Skin {
                owner: ctx.id.to_string(),
                transition: timing(ctx, self.transition),
                states,
                inherited: Box::default(),
            })
        })
    }
    /// Resolve inherited label paint for this control's children.
    pub fn label_context<'a>(
        &self,
        ctx: &crate::Context<'a>,
        fallback: impl Into<ColorValue>,
    ) -> crate::Context<'a> {
        let base = self
            .base
            .as_deref()
            .and_then(|p| p.foreground)
            .unwrap_or_else(|| fallback.into());
        ctx.label_context(
            base,
            self.states(ctx).map(|p| p.and_then(|p| p.foreground)),
            self.transition,
        )
    }
}
fn timing(ctx: &crate::Context<'_>, local: Option<crate::Motion>) -> crate::Motion {
    ctx.theme
        .motion
        .resolve_motion(crate::MotionRole::Interaction, local)
        .unwrap_or_else(crate::Motion::immediate)
}
impl<'a> crate::Context<'a> {
    /// Start an independent label scope owned by this control.
    pub fn label_context(
        &self,
        base: ColorValue,
        mut states: [Option<ColorValue>; 3],
        local: Option<crate::Motion>,
    ) -> Self {
        let mut child = self
            .clone()
            .with_default_text_style(crate::TextStyle::Label);
        child.label_skin = None;
        if self.explicit_foreground {
            return child;
        }
        child.foreground = base;
        if !self.capabilities.keyboard {
            states[0] = None;
        }
        if self.control.interactive()
            && self.capabilities.activation == crate::Activation::Pointer
            && states.iter().any(Option::is_some)
        {
            child.label_skin = Some(Arc::new(LabelSkin {
                owner: self.id.to_string(),
                states,
                transition: timing(self, local),
            }));
        }
        child
    }
}

// Preserve semantic tokens through nested theme edits. No paint patches are
// allocated until a text run actually inherits the control's foreground.
pub(crate) struct LabelSkin {
    transition: crate::Motion,
    owner: String,
    states: [Option<ColorValue>; 3],
}
impl LabelSkin {
    pub(crate) fn resolve(&self, theme: &Theme, inherited: Box<[usize]>) -> Skin {
        Skin {
            owner: self.owner.clone(),
            transition: self.transition,
            states: self.states.map(|color| {
                Some(Arc::new(
                    PaintPatch::default().foreground(color?.resolve(theme)),
                ))
            }),
            inherited,
        }
    }
}
/// Compact binding between a resolved part and its logical interaction owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skin {
    /// Interaction timing for this part.
    pub transition: crate::Motion,
    /// Full key of the owner.
    pub owner: String,
    states: [Option<Arc<PaintPatch>>; 3],
    /// Positions of spans whose color is inherited.
    pub inherited: Box<[usize]>,
}
impl Skin {
    pub(crate) fn reduce_motion(&mut self) {
        self.transition = crate::Motion::immediate();
        self.freeze_images();
    }
    pub(crate) fn freeze_images(&mut self) {
        for patch in self.states.iter_mut().flatten() {
            let patch = Arc::make_mut(patch);
            if let Some(BackgroundPatch::Replace(FillValue::Paint(Background::Image(spec)))) =
                &mut patch.background
            {
                spec.reduce_motion();
            }
            match &mut patch.image {
                Some(ImagePatch::Replace(spec)) => spec.reduce_motion(),
                Some(ImagePatch::Source(src)) => src.freeze(),
                _ => {}
            }
        }
    }

    /// Compose focus, hover and press in increasing precedence.
    pub fn patch(&self, mask: u8) -> PaintPatch {
        let mut patch = PaintPatch::default();
        for (bit, state) in self.states.iter().enumerate() {
            if mask & (1 << bit) != 0
                && let Some(value) = state
            {
                patch.merge(value)
            }
        }
        patch
    }
}
