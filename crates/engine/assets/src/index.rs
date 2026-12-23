use crate::positioning::Material;
use crate::{GLYPH_START, Glyph, GlyphPlacement, Ink, LIMIT, MaterialId, VectorSupport};
use forma_model::{EngineError, Rect};
use forma_projection::native_metrics::TEXT_FORMAT;
use forma_projection::{Paragraph, TextCatalog, TextKey};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Current runtime index schema.
pub const INDEX_VERSION: u8 = 1;
const CURSOR_FORMAT: &str = "tip-half-pixel";

/// Pixel data retained for runtime composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SamplePixels {
    /// Coverage samples for a tintable glyph.
    Alpha(Arc<[u8]>),
    /// Color and coverage samples for an image glyph.
    Rgba(Arc<[u8]>),
}

/// Dimensions and optional pixels of a registered glyph for compositing.
#[derive(Debug, Clone)]
pub struct Sample {
    /// Logical glyph width.
    pub width: u16,
    /// Logical glyph height.
    pub height: u16,
    /// Retained samples, when available.
    pub pixels: Option<SamplePixels>,
    /// Whether every pixel is fully covered.
    pub solid: bool,
    /// Constant procedural alpha, without a pixel buffer.
    pub uniform: Option<u8>,
}

/// Source of a cached recipe for drawing a cropped or resized resource.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum SliceSource {
    /// A prepared line.
    Text(u32),
    /// A selected bitmap or mask region.
    Pixels {
        /// Registered logical resource.
        resource: forma_model::PixelRef,
        /// Absolute source rectangle.
        region: [i32; 4],
        /// Mapping within the selected source region.
        sampling: forma_model::ImageSampling,
    },
}

/// Lookup key for a reusable sequence of glyph placements.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliceKey {
    /// Original sprite, text line or image.
    pub source: SliceSource,
    /// Destination width and height.
    pub size: [i32; 2],
    /// Flat baseline position or HUD material.
    pub placement: GlyphPlacement,
    /// Visible rectangle relative to the destination origin.
    pub clip: [i32; 4],
}

impl SliceKey {
    fn matches_part(&self, placement: GlyphPlacement, top: i32) -> bool {
        match (self.placement, placement) {
            (GlyphPlacement::Flat(origin), GlyphPlacement::Flat(row)) => {
                top.checked_sub(self.clip[1]) == Some(i32::from(row) - i32::from(origin))
            }
            (GlyphPlacement::Hud(expected), GlyphPlacement::Hud(actual)) => expected == actual,
            _ => false,
        }
    }
    // Apply the same geometry and advance checks at both index entry points.
    pub(super) fn validate_parts(
        &self,
        parts: &[SlicePart],
        lookup: impl Fn(char) -> Option<(u16, u16, GlyphPlacement, i32)>,
    ) -> Result<(), EngineError> {
        for &SlicePart(left, top, code, advance) in parts {
            if !lookup(code).is_some_and(|(width, height, placement, expected)| {
                expected == advance
                    && self.matches_part(placement, top)
                    && left >= self.clip[0]
                    && top >= self.clip[1]
                    && top
                        .checked_add(i32::from(height))
                        .is_some_and(|bottom| bottom <= self.clip[1].saturating_add(self.clip[3]))
                    && left
                        .checked_add(i32::from(width))
                        .is_some_and(|right| right <= self.clip[0].saturating_add(self.clip[2]))
            }) {
                return Err(EngineError::Layout("invalid slice glyph".into()));
            }
        }
        Ok(())
    }

    /// Build a key using the visible rectangle relative to the drawing bounds.
    pub fn new(
        source: SliceSource,
        bounds: Rect,
        visible: Rect,
        placement: GlyphPlacement,
    ) -> Self {
        Self {
            source,
            size: [bounds.width, bounds.height],
            placement,
            clip: [
                visible.left - bounds.left,
                visible.top - bounds.top,
                visible.width,
                visible.height,
            ],
        }
    }
}

/// One recipe entry containing left offset, top offset, character and advance.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SlicePart(pub i32, pub i32, pub char, pub i32);

/// Storage and compilation policy for one registered image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelStrategy {
    /// Compile declared geometry only.
    #[default]
    Precompile,
    /// Compile declarations and retain pixels for unseen geometry.
    PrecompileAndRetain,
    /// Sample the retained artwork directly.
    Runtime,
}
/// Source pixels explicitly retained for sampling unseen layouts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeImage {
    storage: PixelStorage,
    pub(crate) size: [u16; 2],
    pub(crate) density: u16,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
enum PixelStorage {
    Precompile,
    PrecompileAndRetain(Arc<[u8]>),
    Runtime(Arc<[u8]>),
}
impl RuntimeImage {
    pub(super) fn new(size: [u16; 2], density: u16, strategy: PixelStrategy, data: &[u8]) -> Self {
        let storage = match strategy {
            PixelStrategy::Precompile => PixelStorage::Precompile,
            PixelStrategy::PrecompileAndRetain => PixelStorage::PrecompileAndRetain(data.into()),
            PixelStrategy::Runtime => PixelStorage::Runtime(data.into()),
        };
        Self {
            size,
            density,
            storage,
        }
    }
    fn pixels(&self) -> &[u8] {
        match &self.storage {
            PixelStorage::Precompile => &[],
            PixelStorage::PrecompileAndRetain(p) | PixelStorage::Runtime(p) => p,
        }
    }

    /// Selected resource policy.
    pub fn strategy(&self) -> PixelStrategy {
        match self.storage {
            PixelStorage::Precompile => PixelStrategy::Precompile,
            PixelStorage::PrecompileAndRetain(_) => PixelStrategy::PrecompileAndRetain,
            PixelStorage::Runtime(_) => PixelStrategy::Runtime,
        }
    }
    /// Logical dimensions before scaling.
    pub fn size(&self) -> [u16; 2] {
        self.size
    }
    /// Whether this pack retained the source for new sampling requests.
    pub fn retained(&self) -> bool {
        !self.pixels().is_empty()
    }
    /// Physical samples per logical unit.
    pub fn density(&self) -> u16 {
        self.density
    }
    /// Read one physical sample from retained artwork.
    pub fn pixel(&self, x: usize, y: usize) -> Option<[u8; 4]> {
        let [w, h] = self
            .size
            .map(|v| usize::from(v) * usize::from(self.density));
        if x >= w || y >= h || self.pixels().is_empty() {
            return None;
        }
        let pos = y * w + x;
        if self.pixels().len() == w * h {
            Some([255, 255, 255, self.pixels()[pos]])
        } else {
            self.pixels().get(pos * 4..pos * 4 + 4)?.try_into().ok()
        }
    }
    fn valid(&self, channels: u64) -> bool {
        let [w, h] = self.size;
        let d = u64::from(self.density);
        (self.retained() == (self.strategy() != PixelStrategy::Precompile))
            && w > 0
            && h > 0
            && matches!(self.density, 1 | 3)
            && u64::from(w).max(u64::from(h)) * d <= u64::from(u16::MAX)
            && (self.pixels().is_empty()
                || u64::from(w) * u64::from(h) * d * d * channels == self.pixels().len() as u64)
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Resources {
    pub(super) bitmaps: BTreeMap<String, RuntimeImage>,
    pub(super) masks: BTreeMap<String, RuntimeImage>,
}

/// Runtime lookup tables shared by frames built from one resource pack.
#[derive(Debug, Default, Clone)]
pub struct GlyphIndex {
    pub(super) tiles: crate::tiles::TileCatalog,
    pub(super) sampling: Vec<crate::SamplingTarget>,
    pub(super) retained_images: usize,
    pub(super) resources: Resources,
    pub(super) native_fonts: crate::NativeFonts,
    pub(super) layers: forma_projection::StaticLayers,
    pub(super) samples: Vec<Sample>,
    pub(super) materials: Vec<Material>,
    pub(super) values: Vec<forma_model::ValuePaint>,
    pub(super) objects: Vec<crate::positioning::ObjectTemplate>,
    pub(super) text: TextCatalog,
    ids: BTreeMap<Glyph, (char, i32)>,
    pub(super) slices: BTreeMap<SliceKey, Vec<SlicePart>>,
    /// Surfaces for which the pack includes vector carriers.
    pub vector_support: VectorSupport,
}

type SampleRecord = (usize, bool, Vec<(u16, u8)>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    tiles: Vec<char>,
    sampling: Vec<crate::SamplingTarget>,
    resources: Resources,
    #[serde(deserialize_with = "crate::NativeFonts::deserialize")]
    native_fonts: crate::NativeFonts,
    #[serde(default)]
    layers: Vec<(String, forma_projection::StaticLayer)>,
    samples: Vec<SampleRecord>,
    version: u8,
    material_format: String,
    text_format: String,
    cursor_format: String,
    materials: Vec<Material>,
    values: Vec<forma_model::ValuePaint>,
    objects: Vec<crate::positioning::ObjectTemplate>,
    text: Vec<(TextKey, Arc<Paragraph>)>,
    glyphs: Vec<(Ink, u16, u16, GlyphPlacement, i32)>,
    slices: Vec<(SliceKey, Vec<SlicePart>)>,
    vector_support: VectorSupport,
}

// Encoding borrows the catalog. Decoding owns its records until their
// references have been checked and the index can take ownership of them.
#[derive(Serialize)]
struct FileRef<'a> {
    tiles: Vec<char>,
    sampling: &'a [crate::SamplingTarget],
    resources: &'a Resources,
    native_fonts: &'a crate::NativeFonts,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    layers: Vec<(&'a str, &'a forma_projection::StaticLayer)>,
    samples: Vec<(usize, bool, Runs<'a>)>,
    version: u8,
    material_format: &'static str,
    text_format: &'static str,
    cursor_format: &'static str,
    materials: &'a [Material],
    values: &'a [forma_model::ValuePaint],
    objects: &'a [crate::positioning::ObjectTemplate],
    text: Vec<(&'a TextKey, &'a Paragraph)>,
    glyphs: Vec<(&'a Ink, u16, u16, GlyphPlacement, i32)>,
    slices: Vec<(&'a SliceKey, &'a [SlicePart])>,
    vector_support: VectorSupport,
}

struct Runs<'a>(&'a [u8]);

impl Serialize for Runs<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let runs = self
            .0
            .chunk_by(|a, b| a == b)
            .flat_map(|run| run.chunks(usize::from(u16::MAX)))
            .map(|run| (run.len() as u16, run[0]));
        serializer.collect_seq(runs)
    }
}

fn key(mut glyph: Glyph) -> Glyph {
    if let Ink::Mask(data) | Ink::Dense(data) | Ink::Rgba(data) | Ink::DenseRgba(data) =
        &mut glyph.ink
    {
        *data = Sha1::digest(&*data).as_slice().into();
    }
    glyph
}

impl forma_model::PixelCatalog for GlyphIndex {
    fn check_pixel(&self, r: &forma_model::PixelRef) -> Result<(), EngineError> {
        self.resource(r).map(drop)
    }
}
impl GlyphIndex {
    pub(super) fn validate_layer(
        &self,
        layer: &forma_projection::StaticLayer,
    ) -> Result<(), EngineError> {
        for (_, op) in layer.commands() {
            if let forma_projection::DrawOp::Image { image, .. } = op {
                self.resource(image)?;
            }
        }
        Ok(())
    }

    pub(super) fn validate_slice(&self, key: &SliceKey) -> Result<(), EngineError> {
        let [x, y, w, h] = key.clip;
        if x < 0
            || y < 0
            || w <= 0
            || h <= 0
            || x.checked_add(w).is_none_or(|end| end > key.size[0])
            || y.checked_add(h).is_none_or(|end| end > key.size[1])
        {
            return Err(EngineError::Layout("invalid slice clip".into()));
        }
        if let SliceSource::Pixels {
            resource,
            region: [x, y, w, h],
            sampling,
        } = &key.source
        {
            let entry = self.resource(resource)?;
            if entry.strategy() == PixelStrategy::Runtime {
                return Err(EngineError::Field(
                    "runtime resource has a baked slice".into(),
                ));
            }
            let [width, height] = entry.size.map(i32::from);
            let b = sampling.insets();
            if *x < 0
                || *y < 0
                || *w > width - *x
                || *h > height - *y
                || b.horizontal() >= *w
                || b.vertical() >= *h
            {
                return Err(EngineError::Field("invalid slice region".into()));
            }
        }
        if !self.valid_placement(key.placement) {
            return Err(EngineError::Layout("invalid slice placement".into()));
        }
        Ok(())
    }

    /// Check the registration even when the pack only contains compiled recipes.
    ///
    /// # Errors
    /// Rejects unknown resources and mismatched dimensions.
    pub fn resource(&self, resource: &forma_model::PixelRef) -> Result<&RuntimeImage, EngineError> {
        let table = match resource {
            forma_model::PixelRef::Mask(_) => &self.resources.masks,
            forma_model::PixelRef::Bitmap(_) => &self.resources.bitmaps,
        };
        let key = resource.name();
        let entry = table
            .get(key)
            .ok_or_else(|| EngineError::MissingGlyph(key.into()))?;
        if entry.size != resource.size() {
            return Err(EngineError::Field(format!(
                "incorrect dimensions for {key}"
            )));
        }
        Ok(entry)
    }
    /// Find the source for an opt-in image or mask.
    pub fn runtime_image(&self, resource: &forma_model::PixelRef) -> Option<&RuntimeImage> {
        self.resource(resource).ok().filter(|r| r.retained())
    }
    /// Whether this pack needs sampling carriers.
    pub fn has_runtime_images(&self) -> bool {
        self.retained_images != 0
    }
    /// Whether collection prepared this surface for new image layouts.
    pub fn supports_sampling(&self, target: crate::SamplingTarget) -> bool {
        self.sampling.contains(&target)
    }
    /// Image placement templates used by the HUD shader.
    pub fn object_templates(&self) -> &[crate::positioning::ObjectTemplate] {
        &self.objects
    }
    /// Find a precompiled visual template without allocating a material.
    pub fn value_template(&self, paint: forma_model::ValuePaint) -> Option<char> {
        let index = self.values.iter().position(|v| *v == paint)?;
        char::from_u32(crate::positioning::VALUE_START + index as u32)
    }
    /// Native font metrics shared by every surface using this pack.
    pub fn native_fonts(&self) -> &crate::NativeFonts {
        &self.native_fonts
    }
    /// Precomputed display lists, shared across all placements.
    pub fn layers(&self) -> &forma_projection::StaticLayers {
        &self.layers
    }

    /// Standard rectangles ordered by their reserved code points.
    pub fn tiles(&self) -> impl ExactSizeIterator<Item = (char, &Glyph)> {
        self.tiles.entries.iter().map(|(&code, (g, _))| (code, g))
    }
    /// Look up retained composition data by glyph character.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::MissingGlyph`] for an unavailable sample.
    pub fn sample(&self, code: char) -> Result<&Sample, EngineError> {
        if let Some((_, s)) = self.tiles.entries.get(&code) {
            return Ok(s);
        }
        u32::from(code)
            .checked_sub(GLYPH_START)
            .and_then(|offset| self.samples.get(offset as usize))
            .ok_or_else(|| EngineError::MissingGlyph(format!("U+{:04X}", u32::from(code))))
    }
    /// Find the ID assigned to a material during compilation.
    ///
    /// # Errors
    ///
    /// Reports a material that the index cannot resolve.
    pub fn material(&self, material: Material) -> Result<MaterialId, EngineError> {
        let index = self
            .materials
            .iter()
            .position(|item| *item == material)
            .ok_or_else(|| EngineError::MissingGlyph(format!("HUD material {material:?}")))?;
        MaterialId::try_from(index)
    }

    /// Return a material by its compact ID, if present.
    pub fn material_at(&self, id: MaterialId) -> Option<Material> {
        self.materials.get(id.index()).copied()
    }
    pub(super) fn valid_placement(&self, placement: GlyphPlacement) -> bool {
        match placement {
            GlyphPlacement::Flat(_) => true,
            GlyphPlacement::Hud(id) => self.material_at(id).is_some(),
        }
    }
    /// Collect glyphs and their advances in character allocation order.
    pub fn ordered(&self) -> Vec<(&Glyph, i32)> {
        let Some((first, &(_, advance))) = self.ids.first_key_value() else {
            return Vec::new();
        };
        // Insertion and decoding assign contiguous code points. Fill each slot
        // directly, independently of the map's glyph-key iteration order.
        let mut entries = vec![(first, advance); self.ids.len()];
        for (glyph, &(code, advance)) in &self.ids {
            entries[(u32::from(code) - GLYPH_START) as usize] = (glyph, advance);
        }
        entries
    }
    /// Borrow the prepared paragraphs used for runtime layout.
    pub fn text(&self) -> &TextCatalog {
        &self.text
    }
    /// Look up a compiled slice.
    pub fn recipe(&self, key: &SliceKey) -> Option<&[SlicePart]> {
        self.slices.get(key).map(Vec::as_slice)
    }

    pub(super) fn remove(&mut self, glyph: Glyph) {
        self.ids.remove(&key(glyph));
    }

    pub(super) fn insert(&mut self, glyph: &Glyph, code: char, advance: i32) {
        self.samples.push(Sample {
            width: glyph.width,
            height: glyph.height,
            pixels: None,
            solid: glyph.ink == Ink::Solid,
            uniform: None,
        });
        self.ids.insert(key(glyph.clone()), (code, advance));
    }

    pub(super) fn get(&self, glyph: &Glyph) -> Option<(char, i32)> {
        if let Some(key) = crate::tiles::TileKey::from_glyph(glyph) {
            return self
                .tiles
                .entries
                .contains_key(&key.code())
                .then_some((key.code(), i32::from(glyph.width) + 1));
        }
        if matches!(
            glyph.ink,
            Ink::Mask(_) | Ink::Dense(_) | Ink::Rgba(_) | Ink::DenseRgba(_)
        ) {
            self.ids.get(&key(glyph.clone()))
        } else {
            self.ids.get(glyph)
        }
        .copied()
    }

    /// Test whether an optimized stamp is present without constructing a diagnostic.
    pub fn contains(&self, glyph: &Glyph) -> bool {
        self.get(glyph).is_some()
    }

    /// Look up the character and advance for an exact glyph description.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::MissingGlyph`] if the glyph was never compiled.
    pub fn measure(&self, glyph: &Glyph) -> Result<(char, i32), EngineError> {
        self.get(glyph).ok_or_else(|| {
            EngineError::MissingGlyph(match glyph.ink {
                Ink::Mask(_) | Ink::Rgba(_) | Ink::DenseRgba(_) => format!(
                    "mask {}x{} at {:?}",
                    glyph.width, glyph.height, glyph.placement
                ),
                _ => format!("{glyph:?}"),
            })
        })
    }

    /// Serialize the runtime index for storage alongside the pack.
    ///
    /// # Errors
    ///
    /// Reports an invalid index or a serialization failure.
    pub fn encode(&self) -> Result<Vec<u8>, EngineError> {
        let file = FileRef {
            tiles: self.tiles.entries.keys().copied().collect(),
            sampling: &self.sampling,
            native_fonts: &self.native_fonts,
            samples: self
                .samples
                .iter()
                .enumerate()
                .filter_map(|(index, sample)| {
                    let (is_rgba, bytes) = match sample.pixels.as_ref()? {
                        SamplePixels::Alpha(alpha) => (false, alpha),
                        SamplePixels::Rgba(rgba) => (true, rgba),
                    };
                    Some((index, is_rgba, Runs(bytes)))
                })
                .collect(),
            version: INDEX_VERSION,
            material_format: "rgba-wave",
            text_format: TEXT_FORMAT,
            cursor_format: CURSOR_FORMAT,
            layers: self
                .layers
                .iter()
                .map(|(key, layer)| (key.as_str(), layer))
                .collect(),
            materials: &self.materials,
            values: &self.values,
            objects: &self.objects,
            resources: &self.resources,
            text: self
                .text
                .iter()
                .map(|(key, value)| (key, value.as_ref()))
                .collect(),
            glyphs: self
                .ordered()
                .into_iter()
                .map(|(glyph, advance)| {
                    (
                        &glyph.ink,
                        glyph.width,
                        glyph.height,
                        glyph.placement,
                        advance,
                    )
                })
                .collect(),
            slices: self
                .slices
                .iter()
                .map(|(key, parts)| (key, parts.as_slice()))
                .collect(),
            vector_support: self.vector_support,
        };
        serde_json::to_vec(&file).map_err(|error| EngineError::Layout(error.to_string()))
    }

    /// Decode and validate a packaged runtime index.
    ///
    /// # Errors
    ///
    /// Rejects malformed or unsupported data and inconsistent resource references.
    pub fn decode(bytes: &[u8]) -> Result<Self, EngineError> {
        let file: File = serde_json::from_slice(bytes).map_err(|error| {
            EngineError::Layout(format!("invalid glyph index; repackage: {error}"))
        })?;
        // A native-only surface can have a complete index with no custom glyphs.
        // Validate the format and every reference independently of the entry count.
        if file.text_format != TEXT_FORMAT
            || file.cursor_format != CURSOR_FORMAT
            || file.material_format != "rgba-wave"
            || file.version != INDEX_VERSION
            || file.resources.bitmaps.values().any(|v| !v.valid(4))
            || file.resources.masks.values().any(|v| !v.valid(1))
            || file.objects.len() > crate::positioning::ObjectTemplate::LIMIT
            || file.objects.iter().any(|o| !o.valid())
            || file.values.len() > crate::positioning::VALUE_LIMIT
            || file
                .values
                .iter()
                .any(|v| v.bounds.intersect(Material::default().clip) != Some(v.bounds))
            || file.glyphs.len() > LIMIT
        {
            return Err(EngineError::Layout(
                "unsupported glyph index version or size; repackage".into(),
            ));
        }
        for (position, material) in file.materials.iter().enumerate() {
            MaterialId::try_from(position)?;
            material.validate()?;
        }
        let mut index = Self {
            native_fonts: file.native_fonts,
            samples: Vec::with_capacity(file.glyphs.len()),
            materials: file.materials,
            values: file.values,
            objects: file.objects,
            retained_images: file
                .resources
                .bitmaps
                .values()
                .chain(file.resources.masks.values())
                .filter(|r| r.retained())
                .count(),
            sampling: file.sampling,
            resources: file.resources,
            vector_support: file.vector_support,
            ..Self::default()
        };
        for code in file.tiles {
            if !index.tiles.insert(code)
                || !index.valid_placement(index.tiles.entries[&code].0.placement)
            {
                return Err(EngineError::Field("invalid standard rectangle".into()));
            }
        }
        for (name, layer) in file.layers {
            let target = forma_model::StaticLayerRef::owned(name, layer.width, layer.height);
            layer.validate(&target)?;
            index.validate_layer(&layer)?;
            if index
                .layers
                .insert(target.name.into_owned(), layer)
                .is_some()
            {
                return Err(EngineError::InvalidState("duplicate static layer"));
            }
        }
        for (key, paragraph) in file.text {
            if paragraph.width < 0
                || paragraph.height < 0
                || index.text.insert(key, paragraph).is_some()
            {
                return Err(EngineError::Layout(
                    "invalid text catalog; repackage".into(),
                ));
            }
        }
        for (key, parts) in file.slices {
            index.validate_slice(&key)?;
            key.validate_parts(&parts, |code| {
                if let Some((g, _)) = index.tiles.entries.get(&code) {
                    return Some((g.width, g.height, g.placement, g.advance()?));
                }
                let position = u32::from(code).checked_sub(GLYPH_START)? as usize;
                file.glyphs
                    .get(position)
                    .map(|entry| (entry.1, entry.2, entry.3, entry.4))
            })?;
            if index.slices.insert(key, parts).is_some() {
                return Err(EngineError::Layout("duplicate slice".into()));
            }
        }
        let mut formats = Vec::with_capacity(file.glyphs.len());
        for (position, (ink, width, height, placement, advance)) in
            file.glyphs.into_iter().enumerate()
        {
            let glyph = Glyph {
                ink,
                width,
                height,
                placement,
            };
            let code = char::from_u32(GLYPH_START + position as u32)
                .ok_or_else(|| EngineError::Layout("invalid code point".into()))?;
            formats.push((
                glyph.ink.is_rgba(),
                match glyph.ink {
                    Ink::Coverage(a) => Some(a),
                    _ => None,
                },
            ));
            index.samples.push(Sample {
                width,
                height,
                pixels: None,
                solid: glyph.ink == Ink::Solid,
                uniform: None,
            });
            if crate::tiles::TileKey::from_glyph(&glyph).is_some()
                || !(1..=256).contains(&width)
                || !(1..=256).contains(&height)
                || !index.valid_placement(placement)
                || !(1..=i32::from(width) + 1).contains(&advance)
                || (matches!(glyph.ink, Ink::Dense(_) | Ink::DenseRgba(_))
                    && (width > 256 / crate::DENSITY
                        || glyph.texture_height() > 256 / crate::DENSITY))
                || (!matches!(glyph.ink, Ink::Dense(_) | Ink::DenseRgba(_))
                    && glyph.advance() != Some(advance))
                || (matches!(glyph.ink, Ink::RoundEdge { .. }) && width * 2 > height)
                || matches!(
                    &glyph.ink,
                    Ink::Mask(hash) | Ink::Dense(hash) | Ink::Rgba(hash) | Ink::DenseRgba(hash)
                        if hash.len() != 20
                )
                || (glyph.ink == Ink::Hit && advance != i32::from(width))
                || index.ids.insert(glyph, (code, advance)).is_some()
            {
                return Err(EngineError::Layout(format!(
                    "invalid glyph index entry {position}"
                )));
            }
        }
        for (position, is_rgba, runs) in file.samples {
            let invalid = || EngineError::Layout("invalid composition sample; repackage".into());
            let sample = index.samples.get_mut(position).ok_or_else(invalid)?;
            let size = usize::from(sample.width)
                * usize::from(sample.height)
                * if is_rgba { 4 } else { 1 };
            if sample.solid || sample.pixels.is_some() || formats[position].0 != is_rgba {
                return Err(invalid());
            }
            let mut data = Vec::with_capacity(size);
            for (count, value) in runs {
                if count == 0 || data.len() + usize::from(count) > size {
                    return Err(invalid());
                }
                data.extend(std::iter::repeat_n(value, usize::from(count)));
            }
            if data.len() != size
                || formats[position]
                    .1
                    .is_some_and(|alpha| data.iter().any(|&v| v != alpha))
            {
                return Err(invalid());
            }
            sample.pixels = Some(if is_rgba {
                SamplePixels::Rgba(data.into())
            } else {
                SamplePixels::Alpha(data.into())
            });
        }
        let mut seen = std::collections::BTreeSet::new();
        for &target in &index.sampling {
            if !seen.insert(target)
                || matches!(target,crate::SamplingTarget::Hud(id) if index.material_at(id).is_none())
            {
                return Err(EngineError::Field("invalid sampling target".into()));
            }
            if index.has_runtime_images() {
                for glyph in sampling_glyphs(target) {
                    let (code, _) = index.measure(&glyph)?;
                    let sample = index.sample(code)?;
                    if sample.uniform.is_none() && !sample.solid && sample.pixels.is_none() {
                        return Err(EngineError::Field("missing sampling coverage".into()));
                    }
                }
            }
        }
        Ok(index)
    }
}

pub(super) fn sampling_glyphs(target: crate::SamplingTarget) -> impl Iterator<Item = Glyph> {
    use crate::SamplingTarget::*;
    let count = match target {
        Dialog => 9,
        World => 10,
        Hud(_) => 1,
    };
    (0..count).flat_map(move |row| match target {
        Hud(id) => crate::TileSet::Full.glyphs(GlyphPlacement::Hud(id)),
        _ => crate::TileSet::Strips.glyphs(GlyphPlacement::Flat(row)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_rejects_unknown_fields_inside_render_records() {
        use forma_model::{Font, Typography};
        use forma_projection::{Constraint, PreparedLine};

        let key = TextKey(
            "Hi".into(),
            Typography {
                font: Font::baked(),
                ..Typography::default()
            },
            Constraint::MaxContent,
        );
        let paragraph = Paragraph {
            width: 20,
            height: 16,
            baseline: Some(12),
            lines: vec![PreparedLine {
                id: 0,
                text: "Hi".into(),
                bounds: Rect::new(0, 0, 20, 16),
                baseline: 12,
                rtl: false,
                truncated: false,
                alpha: None,
            }],
        };
        let index = GlyphIndex {
            materials: vec![Material::default()],
            text: TextCatalog::from([(key, Arc::new(paragraph))]),
            ..GlyphIndex::default()
        };
        let bytes = index.encode().unwrap();
        assert!(GlyphIndex::decode(&bytes).is_ok());
        let file: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        for path in [
            "/materials/0",
            "/materials/0/clip",
            "/vector_support",
            "/text/0/0/1",
            "/text/0/0/1/font/Baked",
            "/text/0/1",
            "/text/0/1/lines/0",
        ] {
            let mut invalid = file.clone();
            invalid.pointer_mut(path).unwrap()["extra"] = true.into();
            assert!(
                GlyphIndex::decode(&serde_json::to_vec(&invalid).unwrap()).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn index_requires_the_current_version_and_complete_render_settings() {
        let index = GlyphIndex {
            materials: vec![Material::default()],
            ..GlyphIndex::default()
        };
        let bytes = index.encode().unwrap();
        let mut file: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(file["version"], INDEX_VERSION);
        assert!(GlyphIndex::decode(&bytes).is_ok());
        for version in [0, INDEX_VERSION + 1, 7] {
            file["version"] = version.into();
            assert!(GlyphIndex::decode(&serde_json::to_vec(&file).unwrap()).is_err());
        }
        file["version"] = INDEX_VERSION.into();
        let mut corrupted = file.clone();
        corrupted["resources"]["bitmaps"]["test"] =
            serde_json::json!({"size":[4,4],"density":1,"pixels":[255,255,255,255]});
        assert!(GlyphIndex::decode(&serde_json::to_vec(&corrupted).unwrap()).is_err());
        let mut unexpected = file.clone();
        unexpected["extra"] = true.into();
        assert!(GlyphIndex::decode(&serde_json::to_vec(&unexpected).unwrap()).is_err());
        let mut stale_cursor = file.clone();
        stale_cursor["cursor_format"] = "unknown".into();
        assert!(GlyphIndex::decode(&serde_json::to_vec(&stale_cursor).unwrap()).is_err());
        stale_cursor
            .as_object_mut()
            .unwrap()
            .remove("cursor_format");
        assert!(GlyphIndex::decode(&serde_json::to_vec(&stale_cursor).unwrap()).is_err());
        let mut missing_opacity = file.clone();
        missing_opacity["materials"][0]
            .as_object_mut()
            .unwrap()
            .remove("opacity");
        assert!(GlyphIndex::decode(&serde_json::to_vec(&missing_opacity).unwrap()).is_err());
        file.as_object_mut().unwrap().remove("vector_support");
        assert!(GlyphIndex::decode(&serde_json::to_vec(&file).unwrap()).is_err());
    }
}
