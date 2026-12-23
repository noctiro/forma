use forma_assets::RunFont;
use forma_model::{NativeAsset, PlayerProfile};
use forma_projection::SmolStr;
use serde::{Deserialize, Serialize};

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
/// Text decorations shared by all characters in a run.
pub struct GlyphStyle {
    /// Use bold glyphs.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    /// Slant glyphs.
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    /// Draw a line below the text.
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
    /// Draw a line through the text.
    #[serde(default, skip_serializing_if = "is_false")]
    pub strikethrough: bool,
}

/// Immutable text or a client-rendered object in a glyph run.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RunContent {
    /// Committed text is immutable. Short runs are inline and long runs
    /// can share storage with another frame.
    Text(SmolStr),
    /// A sprite from a named Minecraft atlas.
    AtlasSprite {
        /// Client atlas identifier.
        atlas: String,
        /// Sprite identifier within that atlas.
        sprite: String,
    },
    /// A head drawn using a player's skin.
    PlayerHead {
        /// Identity used for skin lookup.
        profile: PlayerProfile,
        /// Include the outer skin layer.
        hat: bool,
    },
}

impl RunContent {
    /// Convert a native asset into owned run content.
    pub fn from_asset(asset: NativeAsset) -> Self {
        match asset {
            NativeAsset::AtlasSprite { atlas, sprite } => Self::AtlasSprite {
                atlas: atlas.into_owned(),
                sprite: sprite.into_owned(),
            },
            NativeAsset::PlayerHead { profile, hat } => Self::PlayerHead { profile, hat },
        }
    }
}

/// A contiguous section of a stream sharing font, color and decorations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlyphRun {
    /// Alignment for local rasterization. Minecraft receives a pen bank offset.
    #[serde(skip)]
    pub anchor: forma_model::Anchor,
    /// Text or native object drawn by this run.
    pub content: RunContent,
    /// Packed RGB foreground or tint.
    pub color: u32,
    /// Provider used for the text characters.
    #[serde(default, skip_serializing_if = "RunFont::is_default")]
    pub font: RunFont,
    /// Render bold text.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    /// Render italic text.
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    /// Underline the run.
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
    /// Strike through the run.
    #[serde(default, skip_serializing_if = "is_false")]
    pub strikethrough: bool,
}

impl GlyphRun {
    /// Start an undecorated text run with the supplied color and font.
    pub fn text(text: impl Into<SmolStr>, color: u32, font: RunFont) -> Self {
        Self {
            anchor: Default::default(),
            content: RunContent::Text(text.into()),
            color,
            font,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
        }
    }

    /// Borrow the string content, returning `None` for native objects.
    pub fn as_text(&self) -> Option<&str> {
        match &self.content {
            RunContent::Text(text) => Some(text.as_str()),
            _ => None,
        }
    }

    /// Extract the decoration flags independently of color and font.
    pub const fn style(&self) -> GlyphStyle {
        GlyphStyle {
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            strikethrough: self.strikethrough,
        }
    }
}

/// Transform of the first object in an independently positioned world row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldImage {
    /// Unrotated logical destination.
    pub bounds: forma_model::Rect,
    /// Clockwise rotation in sixty-fourths of a turn.
    pub angle: u8,
    /// Effective opacity.
    pub alpha: u8,
}

/// Finished world drawing and its independent placement.
pub struct WorldRow {
    /// Client payload.
    pub stream: GlyphStream,
    /// Object placement, absent for conventional text rows.
    pub image: Option<WorldImage>,
}

/// An ordered client drawing with cursor metrics and resource usage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlyphStream {
    /// Text and native object components in drawing order.
    pub runs: Vec<GlyphRun>,
    /// Final signed position of the horizontal cursor.
    pub advance: i32,
    /// Largest positive cursor position reached while drawing.
    pub peak: i32,
    /// Number of glyphs charged to the rendering budget.
    pub glyphs: usize,
    /// Recorded JSON component size in bytes.
    pub bytes: usize,
    /// Coarsest image sampling step used for this drawing. None means full precision.
    #[serde(skip)]
    pub downsample: Option<u8>,
}

// The resource IDs emitted by RunFont are ASCII. JSON and modified UTF-8
// therefore use the same byte count, including for numbered carrier fonts.
fn font_id_bytes(font: RunFont) -> usize {
    struct Count(usize);
    impl std::fmt::Write for Count {
        fn write_str(&mut self, value: &str) -> std::fmt::Result {
            self.0 += value.len();
            Ok(())
        }
    }
    let mut count = Count(0);
    let _ = std::fmt::write(&mut count, format_args!("{font}"));
    count.0
}

/// Additive JSON budget for independently shared runs. The enclosing
/// component and the first separator are counted exactly once at the end.
#[derive(Default, Clone, Copy)]
pub struct ComponentSize {
    runs: usize,
    payload: usize,
}
impl ComponentSize {
    /// Measure an iterator of borrowed runs without building a JSON tree.
    pub fn of<'a>(runs: impl IntoIterator<Item = &'a GlyphRun>) -> Self {
        let mut size = Self::default();
        for run in runs {
            let content_bytes = match &run.content {
                RunContent::Text(text) => {
                    let font_bytes = if run.font.is_default() {
                        0
                    } else {
                        10 + font_id_bytes(run.font)
                    };
                    size.append_text(text);
                    font_bytes
                }
                RunContent::AtlasSprite { atlas, sprite } => 36 + atlas.len() + sprite.len(),
                RunContent::PlayerHead { profile, hat } => {
                    30 + profile.name.as_ref().map_or(0, |n| n.len() + 10)
                        + profile.uuid.map_or(0, |_| 48)
                        + if *hat { 0 } else { 12 }
                }
            };
            let style_bytes = if run.bold { 12 } else { 0 }
                + if run.italic { 14 } else { 0 }
                + if run.underline { 18 } else { 0 }
                + if run.strikethrough { 21 } else { 0 };
            size.payload += content_bytes + style_bytes;
            size.runs += 1;
        }
        size
    }
    /// Count additional text attached to an existing run without adding another component.
    pub fn append_text(&mut self, text: &str) {
        self.payload += text.len() + text.matches('\n').count();
    }
    /// Combine the counts of two adjacent run sequences.
    pub fn append(&mut self, part: Self) {
        self.runs += part.runs;
        self.payload += part.payload;
    }
    /// Return the number of runs included in this measurement.
    pub fn runs(self) -> usize {
        self.runs
    }
    /// Return the JSON byte budget including the enclosing component.
    pub fn bytes(self) -> usize {
        static OVERHEAD: std::sync::OnceLock<(usize, usize, usize)> = std::sync::OnceLock::new();
        let &(empty, first, additional) = OVERHEAD.get_or_init(|| {
            let mut sample = GlyphStream::default();
            let empty = sample.component().to_string().len();
            sample
                .runs
                .push(GlyphRun::text(String::new(), 0, RunFont::Ui));
            let first = sample.component().to_string().len();
            sample
                .runs
                .push(GlyphRun::text(String::new(), 1, RunFont::Ui));
            (empty, first, sample.component().to_string().len() - first)
        });
        if self.runs == 0 {
            empty
        } else {
            first + (self.runs - 1) * additional + self.payload
        }
    }
}

impl GlyphStream {
    /// Compute the JSON component size from the current runs.
    pub fn component_bytes(&self) -> usize {
        ComponentSize::of(&self.runs).bytes()
    }

    /// Number of bytes written for the Java 26.4 HUD title's unnamed NBT component.
    /// This excludes the packet ID and Minecraft's outer transport framing.
    pub fn title_nbt_bytes(&self) -> usize {
        fn string_bytes(name: &str, bytes: usize) -> usize {
            5 + name.len() + bytes
        }
        fn string(name: &str, value: &str) -> usize {
            let modified_utf8 = value
                .encode_utf16()
                .map(|unit| match unit {
                    1..=0x7f => 1,
                    0 | 0x80..=0x7ff => 2,
                    _ => 3,
                })
                .sum::<usize>();
            string_bytes(name, modified_utf8)
        }
        fn byte(name: &str) -> usize {
            4 + name.len()
        }
        fn compound(name: &str) -> usize {
            4 + name.len()
        }

        let root = 2
            + string("text", "")
            + string("font", "forma:ui")
            + 7
            + "shadow_color".len()
            + byte("bold")
            + byte("italic")
            + 8
            + "extra".len();
        root + self
            .runs
            .iter()
            .map(|run| {
                let content = match &run.content {
                    RunContent::Text(value) => {
                        string("text", value)
                            + if run.font.is_default() {
                                0
                            } else {
                                string_bytes("font", font_id_bytes(run.font))
                            }
                    }
                    RunContent::AtlasSprite { atlas, sprite } => {
                        string("object", "atlas")
                            + string("atlas", atlas)
                            + string("sprite", sprite)
                    }
                    RunContent::PlayerHead { profile, hat } => {
                        compound("player")
                            + profile
                                .name
                                .as_deref()
                                .map_or(0, |value| string("name", value))
                            + if profile.uuid.is_some() { 25 } else { 0 }
                            + if *hat { 0 } else { byte("hat") }
                    }
                };
                1 + content
                    + if run.color != 0xffffff {
                        string("color", "#000000")
                    } else {
                        0
                    }
                    + if run.bold { byte("bold") } else { 0 }
                    + if run.italic { byte("italic") } else { 0 }
                    + if run.underline { byte("underlined") } else { 0 }
                    + if run.strikethrough {
                        byte("strikethrough")
                    } else {
                        0
                    }
            })
            .sum::<usize>()
    }

    /// Build the Minecraft text component as a JSON value.
    pub fn component(&self) -> serde_json::Value {
        if self.runs.is_empty() {
            return serde_json::json!({"text":""});
        }
        let extra = self
            .runs
            .iter()
            .map(|run| {
                let mut map = serde_json::Map::new();
                match &run.content {
                    RunContent::Text(text) => {
                        map.insert("text".into(), serde_json::json!(text));
                        if !run.font.is_default() {
                            map.insert("font".into(), serde_json::json!(run.font.font_id()));
                        }
                    }
                    RunContent::AtlasSprite { atlas, sprite } => {
                        map.insert("object".into(), serde_json::json!("atlas"));
                        map.insert("atlas".into(), serde_json::json!(atlas));
                        map.insert("sprite".into(), serde_json::json!(sprite));
                    }
                    RunContent::PlayerHead { profile, hat } => {
                        map.insert("object".into(), serde_json::json!("player"));
                        let mut player = serde_json::Map::new();
                        if let Some(name) = &profile.name {
                            player.insert("name".into(), serde_json::json!(name));
                        }
                        if let Some(uuid) = profile.uuid {
                            player.insert("id".into(), serde_json::json!(uuid));
                        }
                        map.insert("player".into(), serde_json::Value::Object(player));
                        if !*hat {
                            map.insert("hat".into(), serde_json::json!(false));
                        }
                    }
                }
                map.insert(
                    "color".into(),
                    serde_json::json!(format!("#{:06x}", run.color)),
                );
                if run.bold {
                    map.insert("bold".into(), serde_json::json!(true));
                }
                if run.italic {
                    map.insert("italic".into(), serde_json::json!(true));
                }
                if run.underline {
                    map.insert("underlined".into(), serde_json::json!(true));
                }
                if run.strikethrough {
                    map.insert("strikethrough".into(), serde_json::json!(true));
                }
                serde_json::Value::Object(map)
            })
            .collect();
        let mut component = serde_json::json!({"text":"","font":"forma:ui","shadow_color":0,"bold":false,"italic":false});
        component["extra"] = serde_json::Value::Array(extra);
        component
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[test]
    fn budget_matches_serialized_text_with_numbered_fonts() {
        use forma_assets::{CarrierFont, CarrierSurface};
        let mut stream = GlyphStream::default();
        for font in [RunFont::Ui, RunFont::Hud, RunFont::Native, RunFont::Uniform] {
            stream.runs.push(GlyphRun::text("a中🍎\n", 0xffffff, font));
        }
        for (surface, variant) in [
            (CarrierSurface::Hud, 0),
            (CarrierSurface::Hud, 10),
            (CarrierSurface::Flat, 3),
        ] {
            let font = RunFont::Carrier(CarrierFont {
                surface,
                size: 16,
                variant,
            });
            stream.runs.push(GlyphRun::text("x", 0xabcd12, font));
        }
        assert_eq!(
            stream.component_bytes(),
            stream.component().to_string().len()
        );
    }

    #[test]
    fn glyph_runs_have_a_single_content_source() {
        let run = GlyphRun::text("Ready", 0x112233, RunFont::Ui);
        let mut encoded = serde_json::to_value(&run).unwrap();
        assert_eq!(encoded["content"]["Text"], "Ready");
        assert_eq!(
            serde_json::from_value::<GlyphRun>(encoded.clone()).unwrap(),
            run
        );
        encoded["text"] = "Conflicting text".into();
        assert!(serde_json::from_value::<GlyphRun>(encoded).is_err());
    }

    #[test]
    fn component_serializes_native_styles_and_mc26_objects() {
        let mut stream = GlyphStream::default();
        stream.runs.push(GlyphRun {
            anchor: Default::default(),
            content: RunContent::Text("Hello 世界".into()),
            color: 0xffaa00,
            font: RunFont::Native,
            bold: true,
            italic: false,
            underline: true,
            strikethrough: false,
        });
        stream.runs.push(GlyphRun {
            anchor: Default::default(),
            content: RunContent::from_asset(NativeAsset::AtlasSprite {
                atlas: Cow::Borrowed("minecraft:items"),
                sprite: Cow::Borrowed("minecraft:item/diamond"),
            }),
            color: 0xffffff,
            font: RunFont::Native,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
        });
        stream.runs.push(GlyphRun {
            anchor: Default::default(),
            content: RunContent::from_asset(NativeAsset::PlayerHead {
                profile: PlayerProfile {
                    uuid: None,
                    name: Some("Notch".into()),
                },
                hat: false,
            }),
            color: 0xffffff,
            font: RunFont::Native,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
        });
        let value = stream.component();
        let extra = value["extra"].as_array().unwrap();
        assert_eq!(extra[0]["font"], "forma:native");
        assert_eq!(extra[0]["bold"], true);
        assert_eq!(extra[0]["underlined"], true);
        assert_eq!(extra[1]["object"], "atlas");
        assert_eq!(extra[1]["sprite"], "minecraft:item/diamond");
        assert_eq!(extra[2]["object"], "player");
        assert_eq!(extra[2]["player"]["name"], "Notch");
        assert_eq!(extra[2]["hat"], false);
        assert!(stream.component_bytes() >= value.to_string().len() / 2);
    }
}
