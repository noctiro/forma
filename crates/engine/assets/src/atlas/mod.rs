mod transaction;

use crate::{
    DENSITY, GLYPH_START, Glyph, GlyphIndex, Image, Ink, LIMIT, Mask, VectorSupport,
    glyph::{reduce, round_edge},
    image::reduce_rgba,
    positioning,
};
use forma_model::EngineError;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
pub use transaction::GlyphTransaction;

/// SHA-1 digest of the client resource archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackHash(pub(super) [u8; 20]);

impl std::str::FromStr for PackHash {
    type Err = EngineError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.len() != 40 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(EngineError::Field("invalid resource pack SHA-1".into()));
        }
        let mut hash = [0; 20];
        for (i, byte) in hash.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
                .map_err(|_| EngineError::Field("invalid resource pack SHA-1".into()))?;
        }
        Ok(Self(hash))
    }
}

impl std::fmt::Display for PackHash {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// Build-time registry of glyphs, images, text and material definitions.
#[derive(Debug, Default)]
pub struct Atlas {
    models: crate::models::ModelCatalog,
    frame_limit: Option<usize>,
    index: Arc<GlyphIndex>,
    glyphs: Vec<Glyph>,
    sprites: BTreeMap<String, Mask>,

    images: BTreeMap<String, (u16, Image)>,
    sealed: bool,
    pub(super) published: Option<PackHash>,
}

impl Atlas {
    /// Public geometry included only in browser resources.
    pub fn preview_models(&self) -> &crate::models::ModelCatalog {
        &self.models
    }
    /// Register preprocessed preview geometry.
    /// # Errors
    /// Rejects duplicate or empty identifiers, invalid models and sealed atlases.
    pub fn preview_model(
        &mut self,
        id: impl Into<String>,
        model: Arc<crate::models::StaticModel>,
    ) -> Result<(), EngineError> {
        let id = id.into();
        if self.sealed || id.is_empty() || self.models.contains_key(&id) {
            return Err(EngineError::Field(format!(
                "cannot register preview model {id}"
            )));
        }
        model
            .validate()
            .map_err(|e| EngineError::Field(format!("{id}: {e}")))?;
        self.models.insert(id, model);
        Ok(())
    }

    /// Create a new atlas with its final client font configuration.
    pub fn with_native_fonts(native_fonts: crate::NativeFonts) -> Self {
        let mut atlas = Self::default();
        Arc::make_mut(&mut atlas.index).native_fonts = native_fonts;
        atlas
    }
    /// Register local drawing commands before collecting the views that use them.
    ///
    /// # Errors
    ///
    /// Rejects invalid layer data, duplicate registrations or an atlas that no longer
    /// permits registration.
    pub fn register_layer(
        &mut self,
        target: &forma_model::StaticLayerRef,
        layer: forma_projection::StaticLayer,
    ) -> Result<(), EngineError> {
        layer.validate(target)?;
        self.index.validate_layer(&layer)?;
        let name = target.name.as_ref();
        if self.sealed || self.index.layers.contains_key(name) {
            return Err(EngineError::Layout(format!(
                "duplicate or sealed static layer '{name}'"
            )));
        }
        Arc::make_mut(&mut self.index)
            .layers
            .insert(name.to_owned(), layer);
        Ok(())
    }

    /// Register physical mask samples and return their logical reference.
    /// # Errors
    /// Rejects malformed data, duplicate names or sealed writes.
    pub fn register_mask(
        &mut self,
        target: impl Into<crate::PixelTarget<forma_model::SpriteRef>>,
        source: impl Into<crate::PixelRegistration<Mask>>,
    ) -> Result<forma_model::SpriteRef, EngineError> {
        let reg = source.into();
        let m = &reg.data;
        let size = reg.dimensions(m.width, m.height)?;
        let name = target.into().resolve(size)?;
        if self.sealed
            || self.sprites.contains_key(&name)
            || m.alpha.len() != usize::from(m.width) * usize::from(m.height)
        {
            return Err(EngineError::Layout(format!("invalid mask: {name}")));
        }
        let entry = self.prepare_resource(size, reg.density, reg.strategy, &m.alpha)?;
        Arc::make_mut(&mut self.index)
            .resources
            .masks
            .insert(name.clone(), entry);
        self.sprites.insert(name.clone(), reg.data);
        Ok(forma_model::SpriteRef::new(name, size[0], size[1]))
    }
    /// Register physical bitmap samples.
    /// # Errors
    /// Rejects malformed data, duplicate names or sealed writes.
    pub fn register_image(
        &mut self,
        target: impl Into<crate::PixelTarget<forma_model::ImageRef>>,
        source: impl Into<crate::PixelRegistration<Image>>,
    ) -> Result<(), EngineError> {
        let reg = source.into();
        let m = &reg.data;
        let size = reg.dimensions(m.width, m.height)?;
        let name = target.into().resolve(size)?;
        if self.sealed
            || self.images.contains_key(&name)
            || m.rgba.len() as u64 != 4 * u64::from(m.width) * u64::from(m.height)
        {
            return Err(EngineError::Layout(format!("invalid image: {name}")));
        }
        let entry = self.prepare_resource(size, reg.density, reg.strategy, &m.rgba)?;
        Arc::make_mut(&mut self.index)
            .resources
            .bitmaps
            .insert(name.clone(), entry);
        self.images.insert(name, (reg.density, reg.data));
        Ok(())
    }
    fn prepare_resource(
        &mut self,
        size: [u16; 2],
        density: u16,
        strategy: crate::PixelStrategy,
        data: &[u8],
    ) -> Result<crate::RuntimeImage, EngineError> {
        if strategy != crate::PixelStrategy::Precompile {
            if !self.index.has_runtime_images() {
                self.transaction(|tx| tx.activate_sampling())?;
            }
            Arc::make_mut(&mut self.index).retained_images += 1;
        };
        Ok(crate::RuntimeImage::new(size, density, strategy, data))
    }
    /// Borrow an image together with its sampling density.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::MissingGlyph`] for an unknown name.
    pub fn image(&self, name: &str) -> Result<(u16, &Image), EngineError> {
        self.images
            .get(name)
            .map(|(density, image)| (*density, image))
            .ok_or_else(|| EngineError::MissingGlyph(name.into()))
    }

    /// Set the maximum extra animation recipes per transaction.
    pub fn set_image_frame_budget(&mut self, limit: usize) {
        self.frame_limit = Some(limit);
    }
    /// Configure vector carriers for the requested presentation modes.
    ///
    /// # Errors
    ///
    /// Rejects a sealed atlas or incompatible carrier resources.
    pub fn enable_vectors(&mut self, support: VectorSupport) -> Result<(), EngineError> {
        if self.sealed {
            return Err(EngineError::Unavailable("sealed atlas"));
        }
        let index = Arc::make_mut(&mut self.index);
        let hud = if support.hud {
            let default = positioning::Material::default();
            let slot = index
                .materials
                .iter()
                .position(|m| *m == default)
                .unwrap_or(index.materials.len());
            let id = crate::MaterialId::try_from(slot)?;
            if slot == index.materials.len() {
                index.materials.push(default);
            }
            Some(id)
        } else {
            None
        };
        index.vector_support = support;
        if let Some(tag) = hud {
            for glyph in crate::TileSet::Full.glyphs(crate::GlyphPlacement::Hud(tag)) {
                self.intern(glyph)?;
            }
        }
        if support.world || support.dialog {
            for row in 0..if support.world { 10 } else { 9 } {
                for g in crate::TileSet::Full.glyphs(crate::GlyphPlacement::Flat(row)) {
                    self.intern(g)?;
                }
            }
        }
        Ok(())
    }

    /// Return the number of source samples per logical pixel on each axis.
    pub fn density(&self, glyph: &Glyph) -> u16 {
        glyph.density()
    }

    /// Get straight-alpha texture pixels, borrowing compatible RGBA storage when possible.
    pub fn rgba<'source>(&'source self, glyph: &'source Glyph) -> Cow<'source, [u8]> {
        let density = self.density(glyph);
        if let Ink::Rgba(data) | Ink::DenseRgba(data) = &glyph.ink {
            let mut pixels = Cow::Borrowed(data.as_ref());
            let expected = usize::from(glyph.width * density)
                * usize::from(glyph.texture_height() * density)
                * 4;
            if pixels.len() != expected {
                pixels.to_mut().resize(expected, 0);
            }
            return pixels;
        }
        let alpha = self.texture(glyph);
        let mut out = Vec::with_capacity(alpha.len() * 4);
        for &a in alpha.iter() {
            out.extend_from_slice(&[255, 255, 255, a]);
        }
        Cow::Owned(out)
    }

    /// Produce an owned RGBA bitmap at logical resolution.
    pub fn logical_rgba(&self, glyph: &Glyph) -> Vec<u8> {
        match &glyph.ink {
            Ink::Rgba(data) => data.to_vec(),
            Ink::DenseRgba(data) => {
                reduce_rgba(glyph.width * DENSITY, glyph.height * DENSITY, data)
            }
            _ => {
                let size = usize::from(glyph.width) * usize::from(glyph.height);
                let alpha = self.alpha(glyph);
                let mut out = Vec::with_capacity(size * 4);
                for &a in &alpha[..size] {
                    out.extend_from_slice(&[255, 255, 255, a]);
                }
                out
            }
        }
    }

    /// Get the alpha texture at the glyph's sampling density.
    pub fn texture<'source>(&'source self, glyph: &'source Glyph) -> Cow<'source, [u8]> {
        if self.density(glyph) == 1 {
            return self.alpha(glyph);
        }
        let mut alpha = if let Ink::RoundEdge { right } = glyph.ink {
            Cow::Owned(round_edge(
                glyph.width * DENSITY,
                glyph.height * DENSITY,
                right,
            ))
        } else if let Ink::Dense(data) = &glyph.ink {
            Cow::Borrowed(data.as_ref())
        } else if let Ink::DenseRgba(data) = &glyph.ink {
            Cow::Owned(data.as_chunks::<4>().0.iter().map(|px| px[3]).collect())
        } else {
            return self.alpha(glyph);
        };
        if glyph.texture_height() > glyph.height {
            alpha.to_mut().resize(
                usize::from(glyph.width * DENSITY) * usize::from(glyph.texture_height() * DENSITY),
                0,
            );
        }
        alpha
    }

    /// Install paragraphs prepared by the layout engine.
    ///
    /// # Errors
    ///
    /// Rejects a sealed atlas or an invalid text catalog.
    pub fn set_text(&mut self, catalog: forma_projection::TextCatalog) -> Result<(), EngineError> {
        if self.sealed {
            return Err(EngineError::Unavailable("sealed atlas"));
        }
        if catalog
            .values()
            .any(|paragraph| paragraph.width < 0 || paragraph.height < 0)
        {
            return Err(EngineError::Layout("invalid text catalog".into()));
        }
        Arc::make_mut(&mut self.index).text = catalog;
        Ok(())
    }
    /// Freeze the registry so subsequent rendering can only reuse known resources.
    pub fn seal(&mut self) {
        self.sealed = true;
    }
    /// Whether additional recipes can no longer be registered.
    pub fn is_sealed(&self) -> bool {
        self.sealed
    }
    /// Borrow the current mapping from drawing resources to glyphs and advances.
    pub fn index(&self) -> &GlyphIndex {
        &self.index
    }
    /// Share the current index. Later atlas edits leave this snapshot intact.
    pub fn shared_index(&self) -> Arc<GlyphIndex> {
        Arc::clone(&self.index)
    }

    /// Return the archive hash after successful publication.
    pub fn published(&self) -> Option<PackHash> {
        self.published
    }
    /// Borrow registered glyphs in character allocation order.
    pub fn glyphs(&self) -> &[Glyph] {
        &self.glyphs
    }
    /// Look up the physical alpha mask of a sprite.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::MissingGlyph`] for an unknown sprite.
    pub fn sprite(&self, name: &str) -> Result<&Mask, EngineError> {
        self.sprites
            .get(name)
            .ok_or_else(|| EngineError::MissingGlyph(name.into()))
    }
    /// Find the glyph associated with an allocated character.
    pub fn lookup(&self, code: char) -> Option<&Glyph> {
        if let Some((g, _)) = self.index.tiles.entries.get(&code) {
            return Some(g);
        }
        self.glyphs
            .get(u32::from(code).checked_sub(GLYPH_START)? as usize)
    }
    /// Reuse a glyph or allocate a character for it.
    ///
    /// # Errors
    ///
    /// Reports invalid glyph data, missing resources or exhausted atlas capacity.
    pub fn intern(&mut self, glyph: Glyph) -> Result<char, EngineError> {
        self.intern_measured(glyph).map(|(code, _)| code)
    }
    /// Intern a glyph and return its character and horizontal advance.
    ///
    /// # Errors
    ///
    /// Rejects absent glyphs in a sealed atlas, invalid placement or pixel data,
    /// missing sprites and allocations beyond the glyph budget.
    pub fn intern_measured(&mut self, glyph: Glyph) -> Result<(char, i32), EngineError> {
        if self.sealed {
            return self.index.measure(&glyph);
        }
        if let Some(pair) = self.index.get(&glyph) {
            return Ok(pair);
        }
        if let Some(key) = crate::tiles::TileKey::from_glyph(&glyph) {
            if !self.index.valid_placement(glyph.placement) {
                return Err(EngineError::Layout("invalid tile material".into()));
            }
            Arc::make_mut(&mut self.index).tiles.insert(key.code());
            return Ok((key.code(), i32::from(glyph.width) + 1));
        }
        if self.glyphs.len() >= LIMIT {
            return Err(EngineError::Budget {
                kind: "atlas",
                actual: self.glyphs.len() + 1,
                limit: LIMIT,
            });
        }
        if !self.index.valid_placement(glyph.placement) {
            return Err(EngineError::Layout("invalid glyph placement".into()));
        }
        if glyph.width == 0
            || glyph.height == 0
            || glyph.width > 256
            || glyph.texture_height() > 256
        {
            return Err(EngineError::Layout("invalid bitmap dimensions".into()));
        }
        match &glyph.ink {
            Ink::RoundEdge { .. } if glyph.width * 2 > glyph.height => {
                return Err(EngineError::Layout("invalid rounded edge".into()));
            }
            Ink::Mask(alpha)
                if alpha.len() != usize::from(glyph.width) * usize::from(glyph.height)
                    || !alpha
                        .chunks_exact(usize::from(glyph.width))
                        .any(|row| row.last() != Some(&0)) =>
            {
                return Err(EngineError::Layout(
                    "invalid mask dimensions or trailing transparency".into(),
                ));
            }
            Ink::Dense(alpha)
                if glyph.width * DENSITY > 256
                    || glyph.texture_height() * DENSITY > 256
                    || alpha.len()
                        != usize::from(glyph.width * DENSITY)
                            * usize::from(glyph.height * DENSITY) =>
            {
                return Err(EngineError::Layout("invalid dense texture".into()));
            }
            Ink::Rgba(rgba)
                if rgba.len() != usize::from(glyph.width) * usize::from(glyph.height) * 4
                    || !rgba
                        .chunks_exact(usize::from(glyph.width) * 4)
                        .any(|row| row[row.len() - 1] != 0) =>
            {
                return Err(EngineError::Layout(
                    "invalid RGBA dimensions or trailing transparency".into(),
                ));
            }
            Ink::DenseRgba(rgba)
                if glyph.width * DENSITY > 256
                    || glyph.texture_height() * DENSITY > 256
                    || rgba.len()
                        != usize::from(glyph.width * DENSITY)
                            * usize::from(glyph.height * DENSITY)
                            * 4
                    || !rgba
                        .chunks_exact(usize::from(glyph.width * DENSITY) * 4)
                        .any(|row| {
                            row.as_chunks::<4>()
                                .0
                                .iter()
                                .rev()
                                .take(usize::from(DENSITY))
                                .any(|px| px[3] != 0)
                        }) =>
            {
                return Err(EngineError::Layout("invalid dense RGBA texture".into()));
            }
            _ => {}
        }
        let code = char::from_u32(GLYPH_START + self.glyphs.len() as u32)
            .ok_or_else(|| EngineError::Layout("code point".into()))?;
        let advance = glyph
            .advance()
            .ok_or_else(|| EngineError::MissingGlyph(format!("{:?}", glyph.ink)))?;
        Arc::make_mut(&mut self.index).insert(&glyph, code, advance);
        self.glyphs.push(glyph);
        Ok((code, advance))
    }
    /// Return coverage at logical resolution, borrowing existing masks when possible.
    pub fn alpha<'source>(&'source self, glyph: &'source Glyph) -> Cow<'source, [u8]> {
        let mut pixels: Cow<'_, [u8]> = match &glyph.ink {
            Ink::Coverage(value) => Cow::Owned(vec![
                *value;
                usize::from(glyph.width)
                    * usize::from(glyph.height)
            ]),
            Ink::Hit => {
                let mut pixels = vec![0; usize::from(glyph.width) * usize::from(glyph.height)];
                if glyph.width > 1 {
                    pixels[usize::from(glyph.width) - 2] = 1;
                }
                Cow::Owned(pixels)
            }
            Ink::Mask(alpha) => Cow::Borrowed(alpha),
            Ink::RoundEdge { right } => Cow::Owned(round_edge(glyph.width, glyph.height, *right)),
            Ink::Dense(data) => Cow::Owned(reduce(glyph.width * DENSITY, data, |alpha| *alpha)),
            Ink::Solid => Cow::Owned(vec![
                255;
                usize::from(glyph.width) * usize::from(glyph.height)
            ]),
            Ink::Rgba(rgba) => Cow::Owned(rgba.as_chunks::<4>().0.iter().map(|px| px[3]).collect()),
            Ink::DenseRgba(rgba) => Cow::Owned(reduce(
                glyph.width * DENSITY,
                rgba.as_chunks::<4>().0,
                |px| px[3],
            )),
        };
        let size = usize::from(glyph.width) * usize::from(glyph.texture_height());
        if pixels.len() != size {
            pixels.to_mut().resize(size, 0);
        }
        pixels
    }
    /// Return the horizontal advance of a registered character when known.
    pub fn advance(&self, code: char) -> Option<i32> {
        if let Some(glyph) = self.lookup(code) {
            return glyph.advance();
        }
        positioning::advance(code)
    }
}
