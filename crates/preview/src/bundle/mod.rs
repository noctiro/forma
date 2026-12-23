//! Runtime assets for native and offline previews.
mod codec;

use crate::PreviewError;
use forma_assets::models::ModelCatalog;
use forma_assets::{Atlas, Glyph, GlyphIndex, GlyphPlacement, Ink};
use forma_model::EngineError;
use std::sync::Arc;

// Native textures share atlas data. Packed textures inflate into their final storage.
#[derive(Debug)]
enum Pixels {
    Shared(Arc<[u8]>),
    Owned(Box<[u8]>),
    Uniform(u8),
}

#[derive(Clone, Copy)]
pub(crate) enum Samples<'a> {
    Alpha(&'a [u8]),
    Rgba(&'a [u8]),
    Uniform(u8),
}

fn uniform(ink: &Ink) -> Option<u8> {
    match ink {
        Ink::Solid => Some(255),
        Ink::Coverage(alpha) => Some(*alpha),
        _ => None,
    }
}

fn stored_size(glyph: &Glyph, density: u16, rgba: bool) -> usize {
    usize::from(glyph.width * density)
        * usize::from(glyph.texture_height() * density)
        * if rgba { 4 } else { 1 }
}

#[derive(Debug)]
pub(crate) struct Texture {
    pub width: u16,
    pub height: u16,
    pub placement: GlyphPlacement,
    pub density: u16,
    rgba: bool,
    pub advance: i32,
    pixels: Pixels,
}

/// Decoded glyph index and sample textures for offline or native rasterization.
#[derive(Debug)]
pub struct PreviewBundle {
    pub(crate) models: Arc<ModelCatalog>,
    pub(crate) post: Arc<crate::post::Resources>,
    index: Arc<GlyphIndex>,
    textures: Vec<Texture>,
    tiles: std::collections::BTreeMap<usize, Texture>,
}

impl PreviewBundle {
    /// Public static meshes, keyed by model resource name.
    pub fn models(&self) -> &ModelCatalog {
        &self.models
    }

    /// Stream the index and texture records into a compressed offline bundle.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization or compression fails, or if the
    /// uncompressed records exceed the decoder's 128 MiB limit.
    pub fn encode(atlas: &Atlas) -> Result<Vec<u8>, EngineError> {
        Self::encode_with_post(atlas, &Default::default())
    }

    /// Attach a precompiled effect library to a live preview.
    #[must_use]
    pub fn with_post(mut self, resources: crate::post::Resources) -> Self {
        self.post = Arc::new(resources);
        self
    }

    /// Encode an atlas with the same library used for live playback.
    /// # Errors
    /// Rejects resources exceeding the bundle budget.
    pub fn encode_with_post(
        atlas: &Atlas,
        post: &crate::post::Resources,
    ) -> Result<Vec<u8>, EngineError> {
        Self::encode_index(atlas, &atlas.index().encode()?, post)
    }
    /// Encode a staged pack without serializing its index a second time.
    /// # Errors
    /// Reports bundle size or compression errors.
    #[cfg(all(feature = "build", not(target_arch = "wasm32")))]
    pub fn prepared(pack: &forma_assets::PreparedPack<'_>) -> Result<Vec<u8>, EngineError> {
        Self::prepared_with_post(pack, &Default::default())
    }

    /// Encode the staged index and effect library together.
    /// # Errors
    /// Rejects resources exceeding the bundle budget.
    #[cfg(all(feature = "build", not(target_arch = "wasm32")))]
    pub fn prepared_with_post(
        pack: &forma_assets::PreparedPack<'_>,
        post: &crate::post::Resources,
    ) -> Result<Vec<u8>, EngineError> {
        Self::encode_index(pack.atlas(), pack.index_bytes(), post)
    }
    fn encode_index(
        atlas: &Atlas,
        index: &[u8],
        post: &crate::post::Resources,
    ) -> Result<Vec<u8>, EngineError> {
        let mut encoder = codec::Encoder::new();
        let len = u32::try_from(index.len())
            .map_err(|_| EngineError::Unavailable("preview index size overflow"))?;
        encoder.write(&len.to_le_bytes())?;
        encoder.write(index)?;
        let library = if !atlas.preview_models().is_empty() {
            serde_json::to_vec(&(post, atlas.preview_models()))
                .map_err(|e| EngineError::Field(e.to_string()))?
        } else if post.is_empty() {
            Vec::new()
        } else {
            serde_json::to_vec(post).map_err(|e| EngineError::Field(e.to_string()))?
        };
        let len = u32::try_from(library.len())
            .map_err(|_| EngineError::Unavailable("post library size overflow"))?;
        encoder.write(&len.to_le_bytes())?;
        encoder.write(&library)?;
        let mut fill = Vec::new();
        for glyph in atlas.glyphs() {
            let density = atlas.density(glyph);
            let is_rgba = glyph.ink.is_rgba();
            encoder.write(&[density as u8 | if is_rgba { 0x80 } else { 0 }])?;
            if let Some(value) = uniform(&glyph.ink) {
                fill.clear();
                fill.resize(usize::from(glyph.width) * usize::from(glyph.height), value);
                fill.resize(stored_size(glyph, density, is_rgba), 0);
                encoder.write(&fill)?;
            } else if is_rgba {
                encoder.write(&atlas.rgba(glyph))?;
            } else {
                encoder.write(&atlas.texture(glyph))?;
            }
        }
        encoder.finish()
    }

    /// Share the atlas index and source textures with a native preview.
    /// The bundle remains valid after the atlas is changed or dropped.
    ///
    /// # Errors
    ///
    /// Reports invalid atlas entries, glyph data or unavailable resources.
    pub fn from_atlas(atlas: &Atlas) -> Result<Self, PreviewError> {
        let index = atlas.shared_index();
        let mut textures = Vec::with_capacity(atlas.glyphs().len());
        for (glyph, (_, advance)) in atlas.glyphs().iter().zip(index.ordered()) {
            let density = atlas.density(glyph);
            let is_rgba = glyph.ink.is_rgba();
            // The rasterizer reads the logical glyph height, excluding the
            // extra transparent rows required by the packaged font format.
            let pixels = match &glyph.ink {
                Ink::Mask(data) | Ink::Dense(data) | Ink::Rgba(data) | Ink::DenseRgba(data) => {
                    Pixels::Shared(Arc::clone(data))
                }
                Ink::Solid => Pixels::Uniform(255),
                Ink::Coverage(value) => Pixels::Uniform(*value),
                Ink::Hit | Ink::RoundEdge { .. } => {
                    Pixels::Owned(atlas.texture(glyph).into_owned().into_boxed_slice())
                }
            };
            textures.push(Texture {
                width: glyph.width,
                height: glyph.height,
                placement: glyph.placement,
                density,
                rgba: is_rgba,
                advance,
                pixels,
            });
        }
        let mut bundle = Self::with_tiles(index, textures)?;
        bundle.models = Arc::new(atlas.preview_models().clone());
        Ok(bundle)
    }

    fn with_tiles(index: Arc<GlyphIndex>, textures: Vec<Texture>) -> Result<Self, PreviewError> {
        let tiles = index
            .tiles()
            .map(|(c, g)| {
                Ok((
                    (u32::from(c) - forma_assets::GLYPH_START) as usize,
                    Texture {
                        width: g.width,
                        height: g.height,
                        placement: g.placement,
                        density: 1,
                        rgba: false,
                        advance: i32::from(g.width) + 1,
                        pixels: Pixels::Uniform(
                            uniform(&g.ink).ok_or(PreviewError::InvalidBundle)?,
                        ),
                    },
                ))
            })
            .collect::<Result<_, PreviewError>>()?;
        Ok(Self {
            index,
            textures,
            tiles,
            post: Arc::default(),
            models: Arc::default(),
        })
    }
    /// Load a compressed bundle without retaining the raw archive.
    ///
    /// # Errors
    ///
    /// Rejects malformed records, trailing input and streams above 128 MiB
    /// of uncompressed data.
    pub fn decode(bundle: &[u8]) -> Result<Self, PreviewError> {
        Self::decode_checked(bundle, None)
    }

    /// Verify an offline document against its pack and, when available,
    /// the exact texture stream generated from the same atlas.
    /// # Errors
    /// Rejects damaged offline pages, missing or duplicate resources and stale indexes.
    #[cfg(all(feature = "build", not(target_arch = "wasm32")))]
    pub fn verify_html(
        html: &str,
        index: &[u8],
        expected: Option<&[u8]>,
    ) -> Result<(), PreviewError> {
        use base64::prelude::{BASE64_STANDARD, Engine as _};
        let (page, footer) = html
            .rfind("<!--")
            .map(|pos| html.split_at(pos))
            .ok_or(PreviewError::InvalidBundle)?;
        if !page.contains(r#"id="wasm" data-module="data:application/wasm;base64,"#)
            || !page.contains("await wasm_bindgen(")
            || footer != page_footer(page)
        {
            return Err(PreviewError::InvalidBundle);
        }
        let mut parts = page.split(r#"id="resources">"#);
        parts.next();
        let encoded = parts
            .next()
            .and_then(|s| s.split_once('<'))
            .ok_or(PreviewError::InvalidBundle)?
            .0;
        if parts.next().is_some() {
            return Err(PreviewError::InvalidBundle);
        }
        let bytes = BASE64_STANDARD
            .decode(encoded)
            .map_err(|_| PreviewError::InvalidBundle)?;
        if expected.is_some_and(|want| want != bytes) {
            return Err(PreviewError::InvalidBundle);
        }
        Self::decode_checked(&bytes, Some(index)).map(drop)
    }
    fn decode_checked(bundle: &[u8], expected: Option<&[u8]>) -> Result<Self, PreviewError> {
        let mut decoder = codec::Decoder::new(bundle);
        let raw = decoder.record()?;
        if expected.is_some_and(|want| want != raw) {
            return Err(PreviewError::InvalidBundle);
        }
        let index = Arc::new(GlyphIndex::decode(&raw)?);
        drop(raw);
        let library = decoder.record()?;
        let (post, models): (crate::post::Resources, ModelCatalog) = if library.is_empty() {
            Default::default()
        } else if library.first() == Some(&b'[') {
            serde_json::from_slice(&library).map_err(|_| PreviewError::InvalidBundle)?
        } else {
            (
                serde_json::from_slice(&library).map_err(|_| PreviewError::InvalidBundle)?,
                ModelCatalog::default(),
            )
        };
        for model in models.values() {
            model.validate().map_err(|_| PreviewError::InvalidBundle)?;
        }
        drop(library);
        let mut scratch = Vec::new();
        let ordered = index.ordered();
        let mut textures = Vec::with_capacity(ordered.len());
        for (glyph, advance) in ordered {
            let mut tag = [0];
            decoder.fill(&mut tag)?;
            let [flags] = tag;
            let is_rgba = (flags & 0x80) != 0;
            let density = u16::from(flags & 0x7f);
            if density != glyph.density() || is_rgba != glyph.ink.is_rgba() {
                return Err(PreviewError::InvalidBundle);
            }
            let size = stored_size(glyph, density, is_rgba);
            let storage = if density == 1 && !is_rgba && uniform(&glyph.ink).is_some() {
                scratch.resize(size, 0);
                decoder.fill(&mut scratch)?;
                let logical = usize::from(glyph.width) * usize::from(glyph.height);
                let value = uniform(&glyph.ink).ok_or(PreviewError::InvalidBundle)?;
                if !scratch[..logical].iter().all(|&v| v == value)
                    || scratch[logical..].iter().any(|&v| v != 0)
                {
                    return Err(PreviewError::InvalidBundle);
                }
                Pixels::Uniform(value)
            } else {
                let mut pixels = vec![0; size].into_boxed_slice();
                decoder.fill(&mut pixels)?;
                Pixels::Owned(pixels)
            };
            textures.push(Texture {
                width: glyph.width,
                height: glyph.height,
                placement: glyph.placement,
                density,
                rgba: is_rgba,
                advance,
                pixels: storage,
            });
        }
        decoder.finish()?;
        let mut bundle = Self::with_tiles(index, textures)?.with_post(post);
        bundle.models = Arc::new(models);
        Ok(bundle)
    }

    /// Borrow the glyph and text index used to render this bundle.
    pub fn index(&self) -> &GlyphIndex {
        &self.index
    }

    pub(crate) fn texture(&self, index: usize) -> Option<(&Texture, Samples<'_>)> {
        let entry = self
            .textures
            .get(index)
            .or_else(|| self.tiles.get(&index))?;
        let bytes = match &entry.pixels {
            Pixels::Shared(data) => data.as_ref(),
            Pixels::Owned(data) => data.as_ref(),
            Pixels::Uniform(value) => return Some((entry, Samples::Uniform(*value))),
        };
        Some((
            entry,
            if entry.rgba {
                Samples::Rgba(bytes)
            } else {
                Samples::Alpha(bytes)
            },
        ))
    }
}

#[cfg(all(
    any(feature = "build", feature = "server"),
    not(target_arch = "wasm32")
))]
pub(crate) fn page_footer(page: &str) -> String {
    use base64::prelude::{BASE64_STANDARD, Engine as _};
    use sha1::{Digest, Sha1};
    let checksum = BASE64_STANDARD.encode(Sha1::digest(page.as_bytes()));
    format!("<!--forma-page:{checksum}-->")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_texture_outlives_the_atlas_without_copying_its_pixels() {
        let data: Arc<[u8]> = Arc::from([255, 90, 175, 210]);
        let mut atlas = Atlas::default();
        atlas
            .intern(Glyph {
                ink: Ink::Rgba(Arc::clone(&data)),
                width: 1,
                height: 1,
                placement: GlyphPlacement::Flat(0),
            })
            .unwrap();
        let direct = PreviewBundle::from_atlas(&atlas).unwrap();
        let encoded = PreviewBundle::encode(&atlas).unwrap();
        drop(atlas);
        let (_, Samples::Rgba(native)) = direct.texture(0).unwrap() else {
            unreachable!()
        };
        assert!(std::ptr::eq(native, data.as_ref()));
        let decoded = PreviewBundle::decode(&encoded).unwrap();
        let (_, Samples::Rgba(packed)) = decoded.texture(0).unwrap() else {
            unreachable!()
        };
        assert_eq!(packed.len(), 7 * 4);
        assert_eq!(&packed[..4], native);
        assert!(packed[4..].iter().all(|&value| value == 0));
    }

    #[test]
    fn index_and_samples_are_shared_until_an_atlas_mutation() {
        let mut atlas = Atlas::default();
        let data: Arc<[u8]> = Arc::from([80, 255]);
        let glyph = Glyph {
            ink: Ink::Mask(Arc::clone(&data)),
            width: 2,
            height: 1,
            placement: GlyphPlacement::Flat(0),
        };
        let code = atlas.intern(glyph).unwrap();
        atlas.transaction(|tx| tx.retain_sample(code)).unwrap();
        let direct = PreviewBundle::from_atlas(&atlas).unwrap();
        assert!(std::ptr::eq(atlas.index(), direct.index()));
        let sample = direct.index().sample(code).unwrap();
        let Some(forma_assets::SamplePixels::Alpha(stored)) = &sample.pixels else {
            unreachable!()
        };
        assert!(Arc::ptr_eq(stored, &data));
        atlas.transaction(|tx| tx.retain_sample(code)).unwrap();
        assert!(std::ptr::eq(atlas.index(), direct.index()));
        let extra = Glyph {
            ink: Ink::Solid,
            width: 3,
            height: 4,
            placement: GlyphPlacement::Flat(0),
        };
        let result = atlas.transaction(|tx| {
            tx.intern(extra.clone())?;
            Err::<(), _>(EngineError::InvalidState("rollback"))
        });
        assert!(result.is_err());
        assert!(!atlas.index().contains(&extra));
        atlas.intern(extra.clone()).unwrap();
        assert!(atlas.index().contains(&extra));
        assert!(!direct.index().contains(&extra));
    }

    #[test]
    fn streaming_decoder_rejects_truncation_extra_records_and_oversized_headers() {
        let atlas = Atlas::default();
        let encoded = PreviewBundle::encode(&atlas).unwrap();
        let mut raw = miniz_oxide::inflate::decompress_to_vec(&encoded).unwrap();
        assert!(PreviewBundle::decode(&encoded).is_ok());
        for end in [0, 1, encoded.len() / 2, encoded.len() - 1] {
            assert!(PreviewBundle::decode(&encoded[..end]).is_err());
        }
        raw.push(0);
        let compress = |raw: &[u8]| miniz_oxide::deflate::compress_to_vec(raw, 6);
        assert!(PreviewBundle::decode(&compress(&raw)).is_err());
        assert!(PreviewBundle::decode(&compress(&u32::MAX.to_le_bytes())).is_err());
        let mut trailing = encoded;
        trailing.extend_from_slice(&[0xde, 0xad]);
        assert!(PreviewBundle::decode(&trailing).is_err());
    }

    #[cfg(all(feature = "build", not(target_arch = "wasm32")))]
    #[test]
    fn release_checks_the_entire_texture_stream() {
        use base64::prelude::{BASE64_STANDARD, Engine as _};
        let mut a = Atlas::default();
        a.intern(Glyph {
            ink: Ink::Rgba(Arc::from([20, 30, 40, 255])),
            width: 1,
            height: 1,
            placement: GlyphPlacement::Flat(0),
        })
        .unwrap();
        let expected = PreviewBundle::encode(&a).unwrap();
        let index = a.index().encode().unwrap();
        let mut raw = miniz_oxide::inflate::decompress_to_vec(&expected).unwrap();
        let html = |b: &[u8]| {
            let page = format!(
                r#"<script id="resources">{}</script><script id="wasm" data-module="data:application/wasm;base64,AGFzbQEAAAA="></script><script>await wasm_bindgen()</script>"#,
                BASE64_STANDARD.encode(b)
            );
            format!("{page}{}", super::page_footer(&page))
        };
        let verify = |b: &[u8]| {
            PreviewBundle::verify_html(
                &html(&miniz_oxide::deflate::compress_to_vec(b, 6)),
                &index,
                None,
            )
        };
        let page = html(&expected);
        PreviewBundle::verify_html(&page, &index, Some(&expected)).unwrap();
        assert!(
            PreviewBundle::verify_html(page.split_once("<!--").unwrap().0, &index, None).is_err()
        );
        for broken in ["AGFzbQEAAAA", "await wasm_bindgen(", "id=\"wasm\""] {
            assert!(PreviewBundle::verify_html(&page.replace(broken, ""), &index, None).is_err());
        }
        let end = 8 + index.len();
        assert!(verify(&raw[..end]).is_err());
        raw[end + 1] ^= 1;
        let changed = miniz_oxide::deflate::compress_to_vec(&raw, 6);
        assert!(PreviewBundle::verify_html(&html(&changed), &index, Some(&expected)).is_err());
        for tag in [1, 0x83, 0] {
            raw[end] = tag;
            assert!(verify(&raw).is_err());
        }
        raw[end] = 0x81;
        raw.push(0);
        assert!(verify(&raw).is_err());
    }

    #[test]
    fn long_sample_runs_keep_the_wire_format_and_uniform_texture_padding() {
        let mut atlas = Atlas::default();
        let data: Arc<[u8]> = vec![91; 256 * 256].into();
        let code = atlas
            .intern(Glyph {
                ink: Ink::Mask(Arc::clone(&data)),
                width: 256,
                height: 256,
                placement: GlyphPlacement::Flat(0),
            })
            .unwrap();
        atlas.transaction(|tx| tx.retain_sample(code)).unwrap();
        atlas
            .intern(Glyph {
                ink: Ink::Coverage(88),
                width: 3,
                height: 1,
                placement: GlyphPlacement::Flat(0),
            })
            .unwrap();
        let encoded = PreviewBundle::encode(&atlas).unwrap();
        let raw = miniz_oxide::inflate::decompress_to_vec(&encoded).unwrap();
        let mut expected = vec![1, 88, 88, 88];
        expected.resize(22, 0);
        assert!(raw.ends_with(&expected));
        let decoded = PreviewBundle::decode(&encoded).unwrap();
        let sample = decoded.index().sample(code).unwrap();
        assert_eq!(sample.pixels, Some(forma_assets::SamplePixels::Alpha(data)));
        assert!(matches!(
            decoded.texture(1).unwrap().1,
            Samples::Uniform(88)
        ));
    }
}
