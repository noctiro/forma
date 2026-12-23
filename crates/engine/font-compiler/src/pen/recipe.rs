use super::{Glyphs, Pen};
use crate::GlyphStyle;
use forma_assets::{GlyphIndex, GlyphTransaction, RunFont, positioning::Material};
use forma_model::{EngineError, NativeAsset, Profile, Rect};
use forma_projection::Primitive;

/// Ordered glyph placements that can be replayed with a new offset or clip.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct GlyphRecipe(pub Vec<Stamp>);

/// Content at a recorded glyph position.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StampKind {
    /// Full logical canvas carried by a white 2×2 bitmap.
    CanvasFill(char, u8),
    /// A character interpreted by the stamp's font.
    Char(char),
    /// An ordinary client character with a measured subpixel position and advance.
    Native {
        /// Sanitized client text.
        ch: char,
        /// Fractional part of the horizontal origin.
        phase: u16,
        /// Advance in 1/65536 pixel units.
        units: i32,
    },
    /// A native sprite or player head.
    Asset {
        /// Client object.
        asset: NativeAsset,
        /// Unrotated logical dimensions.
        size: [i32; 2],
        /// Clockwise rotation in 64ths of a turn.
        angle: u8,
        /// Composited opacity.
        alpha: u8,
        /// Local crop distances from left, top, right and bottom.
        crop: [i32; 4],
    },
}

/// One positioned character or asset before stream assembly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    /// Omit an asset whose final geometry cannot be represented.
    pub hide_unsupported: bool,
    /// Viewport alignment of the containing overlay.
    pub anchor: forma_model::Anchor,
    /// Horizontal placement in logical pixels.
    pub left: i32,
    /// Vertical placement in logical pixels.
    pub top: i32,
    /// Character or client-rendered object.
    pub kind: StampKind,
    /// Horizontal pen movement after this stamp.
    pub advance: i32,
    /// RGB foreground or tint.
    pub color: u32,
    /// Font used to interpret the character.
    pub font: RunFont,
    /// Text decorations applied to the stamp.
    pub style: GlyphStyle,
}

impl Stamp {
    /// Objects requiring an independently positioned world display.
    pub fn world_image(&self) -> Option<(Rect, u8, u8)> {
        let StampKind::Asset {
            size: [w, h],
            angle,
            alpha,
            ..
        } = self.kind
        else {
            return None;
        };
        Some((Rect::new(self.left, self.top, w, h), angle, alpha))
    }
}

/// Records reusable placements while collecting or looking up glyphs.
pub struct RecipeRecorder<'transaction, 'atlas>(Pen<'transaction, 'atlas>);

impl<'transaction, 'atlas> RecipeRecorder<'transaction, 'atlas> {
    fn new(glyphs: Glyphs<'transaction, 'atlas>, profile: Profile) -> Self {
        Self(Pen::new(glyphs, profile, Some(GlyphRecipe::default())))
    }
    /// Record and assemble a static HUD, retrying only image sampling on output overflow.
    /// # Errors
    /// Reports invalid resources, geometry or a frame exceeding the final budget.
    pub fn assemble_static(
        &mut self,
        items: &[Primitive],
    ) -> Result<crate::GlyphStream, EngineError> {
        let start = self.stamps();
        crate::retry_sampling(|step| {
            self.0.output.stream.downsample = None;
            self.0.output.image_step = step;
            let result = self.record(items).and_then(|recipe| {
                super::assemble(
                    self.index(),
                    self.0.output.profile,
                    [(&recipe, [0, 0], None)],
                )
            });
            self.0.output.image_step = 1;
            if result.is_err() {
                self.0.output.stamps = start;
                self.take_recipe()?;
            }
            result.map(|mut stream| {
                stream.downsample = self.0.output.stream.downsample.take();
                stream
            })
        })
    }
    /// Record recipes and allocate missing glyphs in a transaction.
    pub fn collect(atlas: &'transaction mut GlyphTransaction<'atlas>, profile: Profile) -> Self {
        Self::new(Glyphs::Collect(atlas), profile)
    }
    /// Collect resources for an item without charging the visible stamp count.
    ///
    /// # Errors
    ///
    /// Reports drawing or glyph allocation failures during collection.
    pub fn preload(&mut self, item: &Primitive, fixed: Option<Rect>) -> Result<(), EngineError> {
        if matches!(self.0.atlas, Glyphs::Collect(_)) {
            let stamps = std::mem::take(&mut self.0.output.stamps);
            let items = std::slice::from_ref(item);
            let result = match fixed {
                Some(clip) => self.record_layer(items, clip, |_, _| {}),
                None => self.record(items),
            };
            self.0.output.stamps = stamps;
            result?;
        }
        Ok(())
    }
    /// Record an alternate drawing using the same resources and an independent stamp budget.
    pub fn alternative<T>(&mut self, record: impl FnOnce(&mut Self) -> T) -> T {
        let visible = std::mem::take(&mut self.0.output.stamps);
        let result = record(self);
        self.0.output.stamps = visible;
        result
    }
    /// Read packaged glyphs and start the budget with `retained` existing stamps.
    pub fn replacing(index: &'transaction GlyphIndex, profile: Profile, retained: usize) -> Self {
        let mut recorder = Self::read(index, profile);
        recorder.0.output.stamps = retained;
        recorder
    }
    /// Return the number of stamps charged to the current recording budget.
    pub fn stamps(&self) -> usize {
        self.0.output.stamps
    }
    /// Move out the recorded stamps without resetting the budget or
    /// releasing the recording buffer. Used for streaming composition.
    pub fn drain(&mut self) -> impl Iterator<Item = Stamp> + '_ {
        self.0
            .recipe
            .iter_mut()
            .flat_map(|recipe| recipe.0.drain(..))
    }
    /// Record using only resources available in a packaged index.
    pub fn read(index: &'transaction GlyphIndex, profile: Profile) -> Self {
        Self::new(Glyphs::Read(index), profile)
    }
    /// Borrow the active transaction or runtime index.
    pub fn index(&self) -> &GlyphIndex {
        match &self.0.atlas {
            Glyphs::Collect(atlas) => atlas.index(),
            Glyphs::Read(index) => index,
        }
    }
    /// Prepare coverage tiles for compositing with a client effect.
    ///
    /// # Errors
    ///
    /// Reports unavailable materials or failed tile allocation.
    pub fn prepare_composition(
        &mut self,
        options: forma_model::PaintOptions,
    ) -> Result<(), EngineError> {
        if let Glyphs::Collect(atlas) = &mut self.0.atlas {
            let tag = atlas.material(Material {
                effect: options.effect,
                fit: options.fit,
                ..Material::default()
            })?;
            self.0.prepare_vector_tiles(tag)?;
        }
        Ok(())
    }
    /// Emit coverage tiles for a colored rectangle.
    ///
    /// # Errors
    ///
    /// Reports unavailable materials, missing tiles or exceeded stamp limits.
    pub fn coverage(
        &mut self,
        bounds: Rect,
        color: u32,
        alpha: u8,
        options: forma_model::PaintOptions,
    ) -> Result<(), EngineError> {
        self.0.material = Some(self.index().material(Material {
            effect: options.effect,
            fit: options.fit,
            ..Material::default()
        })?);
        self.0.output.anchor = options.anchor;
        self.0.tiles(bounds, color, alpha)
    }
    /// Reserve sampling for replacements, even when the initial list is empty.
    /// # Errors
    /// Reports material or glyph capacity errors.
    pub fn prepare_editable(&mut self, clip: Rect) -> Result<(), EngineError> {
        if let Glyphs::Collect(tx) = &mut self.0.atlas {
            let tag = tx.material(Material {
                clip,
                ..Material::default()
            })?;
            tx.require_sampling(forma_assets::SamplingTarget::Hud(tag))?;
        }
        Ok(())
    }
    /// Record a clipped layer and report each primitive's nonempty stamp range.
    ///
    /// # Errors
    ///
    /// Reports failed drawing, sample retention, glyph allocation or budget checks.
    pub fn record_layer(
        &mut self,
        items: &[Primitive],
        fixed: Rect,
        mut recorded: impl FnMut(&Primitive, std::ops::Range<usize>),
    ) -> Result<GlyphRecipe, EngineError> {
        if let Glyphs::Collect(atlas) = &mut self.0.atlas {
            let tag = atlas.material(Material {
                clip: fixed,
                ..Material::default()
            })?;

            if items.iter().any(|item| item.op.uses_vectors()) {
                self.0.prepare_vector_tiles(tag)?;
            } else {
                self.0.prepare_tiles(tag)?;
            }
        }
        self.0.retained = Some(fixed);
        let base = self.stamps();
        let result = items.iter().try_for_each(|item| {
            let start = self.stamps();
            self.0.draw(item)?;
            let end = self.stamps();
            if start < end
                && matches!(item.op, forma_projection::DrawOp::NativeAsset { .. })
                && let Some(recipe) = &mut self.0.recipe
            {
                recipe.0[end - base - 1].hide_unsupported =
                    item.unsupported == Some(forma_model::UnsupportedPolicy::Hide);
            }
            if start < end {
                recorded(item, start - base..end - base);
            }
            Ok::<_, EngineError>(())
        });
        self.0.retained = None;
        result?;
        let recipe = self.take_recipe()?;
        if let Glyphs::Collect(atlas) = &mut self.0.atlas {
            for stamp in &recipe.0 {
                if matches!(stamp.font, RunFont::Ui | RunFont::Hud)
                    && let StampKind::Char(code) = stamp.kind
                {
                    atlas.retain_sample(code)?;
                }
            }
        }
        Ok(recipe)
    }
    /// Record vector commands with an additional transform and explicit clipping.
    ///
    /// # Errors
    ///
    /// Reports invalid geometry, missing resources or exceeded drawing limits.
    pub fn record_vector_transformed(
        &mut self,
        items: &[Primitive],
        clip: Rect,
        fixed: Rect,
        extra_transform: forma_model::Affine2,
    ) -> Result<GlyphRecipe, EngineError> {
        self.0.retained = Some(fixed);
        self.0.clip_override = Some(clip);
        self.0.transform = extra_transform;
        let result = items.iter().try_for_each(|item| self.0.draw(item));
        self.0.transform = forma_model::Affine2::IDENTITY;
        self.0.clip_override = None;
        self.0.retained = None;
        result?;
        self.take_recipe()
    }
    /// Record an ordered list of primitives as a reusable recipe.
    ///
    /// # Errors
    ///
    /// Propagates drawing, glyph lookup and stamp budget failures.
    pub fn record(&mut self, items: &[Primitive]) -> Result<GlyphRecipe, EngineError> {
        for item in items {
            self.0.draw(item)?;
        }
        self.take_recipe()
    }
    fn take_recipe(&mut self) -> Result<GlyphRecipe, EngineError> {
        Ok(std::mem::take(self.0.recipe.as_mut().ok_or(
            EngineError::InvalidState("missing glyph recipe"),
        )?))
    }
}
