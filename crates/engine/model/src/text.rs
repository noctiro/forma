use serde::{Deserialize, Serialize};
use std::{borrow::Cow, sync::Arc};

/// Font source used for text layout and rendering across all Forma surfaces.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Font {
    /// Minecraft's native default + unifont providers (`minecraft:include/default` + `unifont`).
    Native,
    /// Minecraft's native unifont provider (`minecraft:include/unifont`).
    Uniform,
    /// Build-time rasterized TTF/OTF font packaged in `forma.zip`.
    Baked {
        /// Registered font family, or `None` for the default family.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        family: Option<String>,
        /// Additional characters to prepare for dynamically changing labels.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        charset: Option<Arc<str>>,
    },
}

impl Default for Font {
    fn default() -> Self {
        Self::baked()
    }
}

impl Font {
    /// Use the default baked font family.
    pub const fn baked() -> Self {
        Self::Baked {
            family: None,
            charset: None,
        }
    }

    /// Select a registered baked font family by name.
    pub fn baked_family(family: impl Into<String>) -> Self {
        Self::Baked {
            family: Some(family.into()),
            charset: None,
        }
    }

    /// Prepare the given character set in the default baked family.
    pub fn baked_charset(charset: impl Into<Arc<str>>) -> Self {
        Self::Baked {
            family: None,
            charset: Some(charset.into()),
        }
    }

    /// Set the prepared character set on a baked font. Client fonts pass through.
    #[must_use]
    pub fn with_charset(self, charset: impl Into<Arc<str>>) -> Self {
        match self {
            Self::Baked { family, .. } => Self::Baked {
                family,
                charset: Some(charset.into()),
            },
            other => other,
        }
    }

    /// Whether Minecraft draws the text using its native or uniform font.
    pub const fn is_native(&self) -> bool {
        matches!(self, Self::Native | Self::Uniform)
    }

    /// Whether this selects Minecraft's uniform font.
    pub const fn is_uniform(&self) -> bool {
        matches!(self, Self::Uniform)
    }
}

/// Player skin identity for rendering vanilla `player` head components.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub struct PlayerProfile {
    /// UUID encoded as four 32-bit words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<[u32; 4]>,
    /// Player name for skin lookup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Vanilla Minecraft 26.4 native text-component object assets (`atlas/sprite` or `player` head).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum NativeAsset {
    /// A sprite rendered from a client texture atlas.
    AtlasSprite {
        /// Namespaced atlas identifier.
        atlas: Cow<'static, str>,
        /// Sprite identifier within the atlas.
        sprite: Cow<'static, str>,
    },
    /// A head rendered from a player's skin.
    PlayerHead {
        /// Identity used to select the skin.
        profile: PlayerProfile,
        /// Whether to render the outer skin layer.
        hat: bool,
    },
}

impl NativeAsset {
    /// Natural side of an object glyph in logical pixels.
    pub const SIDE: i32 = 8;
    /// Select a sprite from `minecraft:items`.
    pub fn item(sprite: impl Into<Cow<'static, str>>) -> Self {
        Self::AtlasSprite {
            atlas: Cow::Borrowed("minecraft:items"),
            sprite: sprite.into(),
        }
    }

    /// Select a sprite from `minecraft:blocks`.
    pub fn block(sprite: impl Into<Cow<'static, str>>) -> Self {
        Self::AtlasSprite {
            atlas: Cow::Borrowed("minecraft:blocks"),
            sprite: sprite.into(),
        }
    }

    /// Select a sprite from an explicitly named atlas.
    pub fn sprite(
        atlas: impl Into<Cow<'static, str>>,
        sprite: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self::AtlasSprite {
            atlas: atlas.into(),
            sprite: sprite.into(),
        }
    }

    /// Show a player's head by UUID with the outer layer enabled.
    pub fn player_head(uuid: [u32; 4]) -> Self {
        Self::PlayerHead {
            profile: PlayerProfile {
                uuid: Some(uuid),
                name: None,
            },
            hat: true,
        }
    }

    /// Show a player's head by name with the outer layer enabled.
    pub fn player_head_named(name: impl Into<String>) -> Self {
        Self::PlayerHead {
            profile: PlayerProfile {
                uuid: None,
                name: Some(name.into()),
            },
            hat: true,
        }
    }

    /// Toggle the outer head layer. Atlas sprites pass through.
    #[must_use]
    pub const fn hat(mut self, enabled: bool) -> Self {
        if let Self::PlayerHead { hat, .. } = &mut self {
            *hat = enabled;
        }
        self
    }
}

/// Single styled text segment within a [`RichText`] paragraph.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub struct TextSpan {
    /// Characters in this run.
    pub text: String,
    /// Explicit RGB foreground, or the inherited color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    /// Optional override for the paragraph font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<Font>,
    /// Optional size in logical pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u16>,
    /// Optional numeric font weight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    /// Request bold emphasis for this run.
    #[serde(default)]
    pub bold: bool,
    /// Request italic emphasis for this run.
    #[serde(default)]
    pub italic: bool,
    /// Underline this run.
    #[serde(default)]
    pub underline: bool,
    /// Draw a line through this run.
    #[serde(default)]
    pub strikethrough: bool,
}

impl TextSpan {
    /// Start a span that inherits its typography.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Override the span's RGB foreground.
    #[must_use]
    pub const fn color(mut self, rgb: u32) -> Self {
        self.color = Some(rgb & 0xff_ffff);
        self
    }

    /// Override the paragraph font for this span.
    #[must_use]
    pub fn font(mut self, font: Font) -> Self {
        self.font = Some(font);
        self
    }

    /// Set the span size in logical pixels.
    #[must_use]
    pub const fn size(mut self, size: u16) -> Self {
        self.size = Some(size);
        self
    }

    /// Set the span's numeric font weight.
    #[must_use]
    pub const fn weight(mut self, weight: u16) -> Self {
        self.weight = Some(weight);
        self
    }

    /// Enable bold emphasis.
    #[must_use]
    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    /// Enable italic emphasis.
    #[must_use]
    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Enable underlining.
    #[must_use]
    pub const fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// Enable strikethrough.
    #[must_use]
    pub const fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }
}

/// Vertical alignment relative to the surrounding text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InlineAlign {
    /// Bottom edge on the baseline.
    Baseline,
    /// Center on the native line.
    Center,
    /// Align to the ascent.
    Top,
    /// Align to the descent.
    Bottom,
}
/// An indivisible image box in the text flow.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[must_use]
pub struct InlineImage {
    /// Artwork and fit.
    pub image: crate::ImageSpec,
    /// Logical box dimensions.
    pub dimensions: [u16; 2],
    /// Vertical alignment.
    pub alignment: InlineAlign,
    /// Space after the image.
    pub gap: u16,
    /// Baseline correction.
    pub offset: i16,
}
impl<T: Into<crate::ImageSpec>> From<T> for InlineImage {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}
impl InlineImage {
    /// Start at the intrinsic size of the selected source region.
    pub fn new(image: impl Into<crate::ImageSpec>) -> Self {
        let image = image.into();
        let dimensions = image
            .natural_size()
            .map(|n| n.clamp(1, i32::from(u16::MAX)) as u16);
        Self {
            image,
            dimensions,
            alignment: InlineAlign::Top,
            gap: 1,
            offset: 0,
        }
    }
    /// Set logical dimensions.
    pub fn size(mut self, w: u16, h: u16) -> Self {
        self.dimensions = [w, h];
        self
    }
    /// Set vertical alignment.
    pub fn align(mut self, v: InlineAlign) -> Self {
        self.alignment = v;
        self
    }
    /// Set trailing space.
    pub fn gap(mut self, v: u16) -> Self {
        self.gap = v;
        self
    }
    /// Shift the image up by a signed pixel count.
    pub fn baseline_offset(mut self, v: i16) -> Self {
        self.offset = v;
        self
    }
}
/// Atomic inline element inside a [`RichText`] paragraph.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextRun {
    /// A run of text with optional style overrides.
    Span(TextSpan),
    /// A sized image in the text flow.
    Image(Box<InlineImage>),
}

/// Additional resources needed by unselected message alternatives at build time.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextResources {
    /// Additional shapeable fragments.
    pub literals: Vec<&'static str>,
    /// Dynamic characters that do not occur in the sampled branch.
    pub alphabet: Option<&'static str>,
}

/// Inline rich-text sequence mixing [`Font::Native`], [`Font::Baked`], and [`NativeAsset`] objects.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct RichText {
    /// Text and asset runs in reading order.
    pub runs: Vec<TextRun>,
    /// Build-only literal alternatives from select expressions.
    #[serde(skip)]
    pub alternatives: Option<Box<TextResources>>,
}

impl RichText {
    /// Start a paragraph with no runs.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            runs: Vec::new(),
            alternatives: None,
        }
    }

    /// Append text that inherits the paragraph style.
    #[must_use]
    pub fn push(mut self, text: impl Into<String>) -> Self {
        self.runs.push(TextRun::Span(TextSpan::new(text)));
        self
    }

    /// Append text with an explicit RGB foreground.
    #[must_use]
    pub fn colored(mut self, text: impl Into<String>, color: u32) -> Self {
        self.runs
            .push(TextRun::Span(TextSpan::new(text).color(color)));
        self
    }

    /// Append a styled span.
    #[must_use]
    pub fn span(mut self, span: TextSpan) -> Self {
        self.runs.push(TextRun::Span(span));
        self
    }

    /// Insert a measured inline image.
    #[must_use]
    pub fn image(mut self, image: impl Into<InlineImage>) -> Self {
        self.runs.push(TextRun::Image(Box::new(image.into())));
        self
    }

    /// Whether the paragraph contains no runs.
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// Concatenate the text spans in order, omitting inline assets.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for run in &self.runs {
            if let TextRun::Span(span) = run {
                out.push_str(&span.text);
            }
        }
        out
    }
}

impl From<&str> for RichText {
    fn from(value: &str) -> Self {
        Self::new().push(value)
    }
}

impl From<String> for RichText {
    fn from(value: String) -> Self {
        Self::new().push(value)
    }
}

impl From<TextSpan> for RichText {
    fn from(span: TextSpan) -> Self {
        Self::new().span(span)
    }
}

/// Plain text, rich text, or a deferred catalog message accepted by a widget.
#[derive(Clone, Debug)]
pub enum Label<'a> {
    /// Content supplied directly by the caller.
    Text(RichText),
    /// Content resolved against the nearest localization scope.
    Message(forma_i18n::Message<'a>),
}
impl<'a> From<forma_i18n::Message<'a>> for Label<'a> {
    fn from(m: forma_i18n::Message<'a>) -> Self {
        Self::Message(m)
    }
}
impl From<forma_i18n::Key> for Label<'_> {
    fn from(k: forma_i18n::Key) -> Self {
        Self::Message(k.into())
    }
}
impl<T: Into<RichText>> From<T> for Label<'_> {
    fn from(t: T) -> Self {
        Self::Text(t.into())
    }
}
impl From<&String> for RichText {
    fn from(text: &String) -> Self {
        Self::from(text.as_str())
    }
}
impl Label<'_> {
    /// Resolve as plain text for semantic descriptions and native controls.
    pub fn plain(self, locale: forma_i18n::Localizer) -> String {
        match self {
            Self::Text(text) => text.plain_text(),
            Self::Message(m) => m.plain(locale),
        }
    }
    /// Resolve as styled runs for a specific font family.
    pub fn resolve(self, locale: forma_i18n::Localizer, font: &Font, sampling: bool) -> RichText {
        let message = match self {
            Self::Text(t) => return t,
            Self::Message(m) => m,
        };
        let mut rich = RichText::new();
        message.visit(locale, |part| {
            use forma_i18n::Part;
            let span = match part {
                Part::Literal(s) => TextSpan::new(s),
                Part::Native(s) => TextSpan::new(s).font(Font::Native),
                Part::Formatted(s, alphabet) => {
                    TextSpan::new(s).font(font.clone().with_charset(alphabet))
                }
            };
            rich.runs.push(TextRun::Span(span));
        });
        if sampling && !font.is_native() {
            let mut literals = vec![];
            let alphabet=message.resources(locale,|s|{
                if !rich.runs.iter().any(|r|matches!(r,TextRun::Span(span) if span.text==s&&span.font.is_none())){literals.push(s)}
            }).filter(|_|!rich.runs.iter().any(|r|matches!(r,TextRun::Span(span) if matches!(span.font,Some(Font::Baked{charset:Some(_),..})))));
            if !literals.is_empty() || alphabet.is_some() {
                rich.alternatives = Some(Box::new(TextResources { literals, alphabet }));
            }
        }
        rich
    }
}
