//! Minecraft Java 26.4 and 26.4.1 font advances. The built-in pages contain numbers only.
use forma_model::EngineError;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

/// Version of the font metrics and HUD positioning protocol shared by pack and verifier.
pub const TEXT_FORMAT: &str = "native-26.4-images-1";

/// Native line height in logical pixels.
pub const LINE_HEIGHT: i32 = 9;
/// Baseline from the top of a native line.
pub const BASELINE: i32 = 7;
/// Native sprite side length.
pub const ASSET_SIZE: i32 = forma_model::NativeAsset::SIDE;
/// Native sprite pen movement.
pub const ASSET_ADVANCE: i32 = 9;

const UNIT: i64 = 1 << 16;
/// Signed logical pixel displacement with 16 fractional bits.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextAdvance(i64);
impl TextAdvance {
    /// Exact integer displacement.
    pub fn pixels(n: i32) -> Self {
        Self(i64::from(n) * UNIT)
    }
    /// Signed units of 1/65536 pixel.
    pub const fn units(self) -> i64 {
        self.0
    }
    /// Position rounded to the nearest pixel.
    pub fn round(self) -> i32 {
        self.shifted(UNIT / 2)
    }
    /// Width rounded outward.
    pub fn ceil(self) -> i32 {
        self.shifted(UNIT - 1)
    }
    /// Integral part, rounded towards negative infinity.
    pub fn floor(self) -> i32 {
        self.shifted(0)
    }
    fn shifted(self, n: i64) -> i32 {
        self.0
            .saturating_add(n)
            .div_euclid(UNIT)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
    /// Unsigned fractional part in 1/65536 pixel units.
    pub fn fraction(self) -> u16 {
        self.0.rem_euclid(UNIT) as u16
    }
    /// Exact subpixel displacement.
    pub fn fractional(n: u16) -> Self {
        Self(i64::from(n))
    }
}
impl std::ops::Add for TextAdvance {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }
}
impl std::ops::AddAssign for TextAdvance {
    fn add_assign(&mut self, rhs: Self) {
        *self = *self + rhs;
    }
}
impl std::iter::Sum for TextAdvance {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self::default(), std::ops::Add::add)
    }
}

/// Native pen movement, stored independently of the preview bitmap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GlyphMetrics(i32, i32);
impl GlyphMetrics {
    /// Create metrics in logical pixels.
    /// # Errors
    /// Rejects negative, non-finite or out-of-range measurements.
    pub fn new(advance: f32, bold_offset: f32) -> Result<Self, EngineError> {
        if !(0.0..=4096.0).contains(&advance) || !(0.0..=16.0).contains(&bold_offset) {
            return Err(invalid());
        }
        Ok(Self(
            (advance * 65536.).round() as i32,
            (bold_offset * 65536.).round() as i32,
        ))
    }
    /// Effective advance for a character style.
    pub fn advance(self, bold: bool) -> TextAdvance {
        TextAdvance(i64::from(self.0) + if bold { i64::from(self.1) } else { 0 })
    }
}

/// Measured overrides grouped by Unicode page, optionally referencing a client font.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontFace {
    id: Option<String>,
    pages: BTreeMap<u32, Vec<u16>>,
    palette: Vec<GlyphMetrics>,
}
impl FontFace {
    /// Build a compact overlay on the vanilla font.
    /// # Errors
    /// Rejects invalid references, reserved commands and oversized palettes.
    pub fn new(id: String, glyphs: BTreeMap<char, GlyphMetrics>) -> Result<Self, EngineError> {
        Self::build(Some(id), glyphs)
    }

    /// Override measured advances without adding another font provider.
    /// # Errors
    /// Rejects reserved commands and oversized palettes.
    pub fn overrides(glyphs: BTreeMap<char, GlyphMetrics>) -> Result<Self, EngineError> {
        Self::build(None, glyphs)
    }

    fn build(
        id: Option<String>,
        glyphs: BTreeMap<char, GlyphMetrics>,
    ) -> Result<Self, EngineError> {
        let mut face = Self {
            id,
            pages: BTreeMap::new(),
            palette: Vec::new(),
        };
        let mut ids = BTreeMap::new();
        for (ch, m) in glyphs {
            let next = u16::try_from(face.palette.len() + 1).map_err(|_| invalid())?;
            let key = *ids.entry(m).or_insert_with(|| {
                face.palette.push(m);
                next
            });
            let cp = u32::from(ch);
            face.pages.entry(cp >> 8).or_insert_with(|| vec![0; 256])[(cp & 255) as usize] = key;
        }
        face.validate()?;
        Ok(face)
    }
    fn validate(&self) -> Result<(), EngineError> {
        let valid = self.id.as_deref().is_none_or(|id| {
            id.split_once(':').is_some_and(|(ns, path)| {
                let legal =
                    |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b);
                !matches!(ns, "" | "." | ".." | "forma")
                    && ns.bytes().all(legal)
                    && path
                        .split('/')
                        .all(|s| !matches!(s, "" | "." | "..") && s.bytes().all(legal))
            })
        });
        if !valid
            || self.palette.len() > 65535
            || self
                .palette
                .iter()
                .any(|m| !(0..=4096 << 16).contains(&m.0) || !(0..=16 << 16).contains(&m.1))
        {
            return Err(invalid());
        }
        for (&page, values) in &self.pages {
            if page > 0x10ff
                || values.len() != 256
                || values.iter().enumerate().any(|(i, &v)| {
                    let ch = char::from_u32(page * 256 + i as u32);
                    usize::from(v) > self.palette.len()
                        || (v != 0 && ch.is_none_or(|c| sanitize(c) != Some(c)))
                })
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
    fn lookup(&self, ch: char) -> Option<GlyphMetrics> {
        let cp = u32::from(ch);
        let id = self.pages.get(&(cp >> 8))?[(cp & 255) as usize];
        self.palette.get(usize::from(id.checked_sub(1)?)).copied()
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FontData {
    target: String,
    source: String,
    faces: [Option<FontFace>; 2],
}

/// One immutable configuration shared by all surfaces using a pack.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(try_from = "Option<Arc<FontData>>")]
pub struct NativeFonts(Option<Arc<FontData>>);

fn invalid() -> EngineError {
    EngineError::Field("invalid native font metrics for Java 26.4 or 26.4.1".into())
}
impl TryFrom<Option<Arc<FontData>>> for NativeFonts {
    type Error = EngineError;
    fn try_from(value: Option<Arc<FontData>>) -> Result<Self, EngineError> {
        if let Some(data) = &value {
            if data.target != "26.4/1"
                || data.source.is_empty()
                || data.faces.iter().all(Option::is_none)
            {
                return Err(invalid());
            }
            for face in data.faces.iter().flatten() {
                face.validate()?;
            }
        }
        Ok(Self(value))
    }
}
impl NativeFonts {
    /// Bind measured native and uniform fonts to an external resource identity.
    /// # Errors
    /// Requires a non-empty source and at least one external face.
    pub fn external(
        source: String,
        native: Option<FontFace>,
        uniform: Option<FontFace>,
    ) -> Result<Self, EngineError> {
        Self::try_from(Some(Arc::new(FontData {
            target: "26.4/1".into(),
            source,
            faces: [native, uniform],
        })))
    }
    /// Read a file produced by the offline font importer.
    /// # Errors
    /// Rejects malformed or incompatible input.
    pub fn decode(bytes: &[u8]) -> Result<Self, EngineError> {
        serde_json::from_slice(bytes).map_err(|e| EngineError::Field(format!("native fonts: {e}")))
    }
    /// Encode a portable font configuration.
    /// # Errors
    /// Returns a serialization error for an unrepresentable configuration.
    pub fn encode(&self) -> Result<Vec<u8>, EngineError> {
        serde_json::to_vec(self).map_err(|e| EngineError::Field(e.to_string()))
    }
    /// Identity of the external font inputs, if any.
    pub fn source(&self) -> Option<&str> {
        self.0.as_ref().map(|d| d.source.as_str())
    }
    fn face(&self, uniform: bool) -> Option<&FontFace> {
        self.0.as_ref()?.faces[usize::from(uniform)].as_ref()
    }
    /// Client reference inserted before vanilla fallback providers.
    pub fn reference(&self, uniform: bool) -> Option<&str> {
        self.face(uniform)?.id.as_deref()
    }
    /// Look up a printable character, respecting provider priority.
    pub fn glyph(&self, ch: char, uniform: bool) -> GlyphMetrics {
        if let Some(m) = self.face(uniform).and_then(|f| f.lookup(ch)) {
            return m;
        }
        Self::vanilla(ch, uniform).unwrap_or(GlyphMetrics(6 << 16, 1 << 16))
    }
    /// Return a vanilla provider record, excluding the missing-glyph fallback.
    pub fn vanilla(ch: char, uniform: bool) -> Option<GlyphMetrics> {
        let cp = ch as usize;
        let table = include_bytes!("native-26.4.bin");
        let index = (usize::from(uniform) * 4352 + (cp >> 8)) * 2;
        let page = u16::from_le_bytes([table[index], table[index + 1]]) as usize;
        let value = table[17408 + page * 256 + (cp & 255)];
        (value != 127).then_some(GlyphMetrics(
            i32::from(value & 127) << 16,
            if value & 128 == 0 { 65536 } else { 32768 },
        ))
    }
    /// Corrections used by external providers on the client pen grids.
    /// The vanilla font only uses integer and half-pixel advances.
    pub fn corrections(&self) -> impl Iterator<Item = i32> + '_ {
        self.0
            .iter()
            .flat_map(|d| d.faces.iter().flatten())
            .flat_map(|face| &face.palette)
            .flat_map(|m| [m.0, m.0 + m.1])
            .flat_map(|units| {
                [PenGrid::Flat, PenGrid::Hud]
                    .into_iter()
                    .flat_map(move |grid| {
                        // At an exact tie, rounding depends on the previous grid position.
                        [grid.correction(units), grid.correction(units + grid.step())]
                    })
            })
            .filter(|&delta| delta != 0)
    }

    /// Measure one line with the same input policy as rich text.
    pub fn measure(&self, text: &str, uniform: bool, bold: bool) -> TextAdvance {
        text.chars()
            .filter_map(sanitize)
            .map(|c| self.glyph(c, uniform).advance(bold))
            .sum()
    }
}

/// Pixel precision guaranteed for all origins of a presentation surface.
#[derive(Debug, Clone, Copy)]
pub enum PenGrid {
    /// Flat lines use a 1/32 pixel grid.
    Flat,
    /// Even the outermost HUD bank can represent half pixels.
    Hud,
}
impl PenGrid {
    fn step(self) -> i32 {
        match self {
            Self::Flat => 2048,
            Self::Hud => 32768,
        }
    }

    /// Round to the nearest grid point with even ties, like Java float addition.
    pub fn correction(self, units: i32) -> i32 {
        if units & 32767 == 0 {
            return 0;
        }
        let step = self.step();
        let remainder = units.rem_euclid(step);
        if remainder > step / 2 || remainder == step / 2 && units.div_euclid(step) % 2 != 0 {
            step - remainder
        } else {
            -remainder
        }
    }
}
pub use forma_model::literal_char as sanitize;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_26_4_reference_advances_and_input_policy() {
        let fonts = NativeFonts::default();
        for (text, uniform, regular, bold_twice) in [
            (" ", false, 4, 10),
            (" ", true, 4, 10),
            ("Wi.", false, 10, 26),
            ("Wi.", true, 9, 21),
            ("世界", false, 18, 38),
            ("🍎", true, 6, 13),
            ("\u{10ffff}", false, 6, 14),
            ("\u{200c}", false, 0, 2),
        ] {
            assert_eq!(
                fonts.measure(text, uniform, false),
                TextAdvance::pixels(regular)
            );
            assert_eq!(
                fonts.measure(text, uniform, true).units(),
                i64::from(bold_twice) * 32768
            );
        }
        assert_eq!(fonts.measure("北", false, true).fraction(), 32768);
        assert_eq!(fonts.measure("北南", false, true).ceil(), 19);
        assert_eq!(
            "A\u{e000}\u{e0fa}\u{e0ff}\u{e100}\u{202e}\0"
                .chars()
                .filter_map(sanitize)
                .collect::<String>(),
            "A���\u{e100}"
        );
    }

    #[test]
    fn invalid_external_pages_never_reach_lookup() -> Result<(), EngineError> {
        let metric = GlyphMetrics::new(4.25, 0.5)?;
        let face = FontFace::new("demo:thin".into(), BTreeMap::from([('a', metric)]))?;
        let fonts = NativeFonts::external("source".into(), Some(face), None)?;
        let mut json: serde_json::Value = serde_json::from_slice(&fonts.encode()?).unwrap();
        assert_eq!(
            NativeFonts::decode(&fonts.encode()?)?
                .measure("aaaa", false, false)
                .ceil(),
            17
        );
        assert!(FontFace::new("demo:../invalid".into(), BTreeMap::new()).is_err());
        assert!(FontFace::new("demo:font".into(), BTreeMap::from([('\u{e001}', metric)])).is_err());
        assert!(GlyphMetrics::new(f32::NAN, 0.).is_err());
        json["faces"][0]["pages"]["0"][97] = 2.into();
        assert!(NativeFonts::decode(json.to_string().as_bytes()).is_err());
        json["faces"][0]["pages"]["0"] = serde_json::json!([]);
        assert!(NativeFonts::decode(json.to_string().as_bytes()).is_err());
        Ok(())
    }
}
