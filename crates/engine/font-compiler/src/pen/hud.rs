use super::Output;
use crate::{GlyphRecipe, GlyphStream, Stamp, StampKind};
use forma_assets::{GlyphIndex, RunFont, positioning};
use forma_model::{EngineError, Profile, Rect};
use forma_projection::native_metrics;

/// Combine ordered recipes with their offsets and clips into a HUD stream.
///
/// # Errors
///
/// Reports invalid placement, missing glyphs or a profile budget violation.
pub fn assemble<'frame>(
    index: &GlyphIndex,
    profile: Profile,
    recipes: impl IntoIterator<Item = (&'frame GlyphRecipe, [i32; 2], Option<Rect>)>,
) -> Result<GlyphStream, EngineError> {
    let mut writer = HudWriter::new(index, profile, None);
    for (recipe, offset, clip) in recipes {
        writer.append(recipe, offset, clip)?;
    }
    writer.finish()
}

/// Assemble a HUD in paint order without retaining intermediate recipes.
pub struct HudWriter<'a> {
    index: &'a GlyphIndex,
    output: Output<'a>,
}

impl<'a> HudWriter<'a> {
    /// Borrow the previous frame's text as a reuse hint for the new stream.
    pub fn new(index: &'a GlyphIndex, profile: Profile, previous: Option<&'a GlyphStream>) -> Self {
        let mut output = Output::new(profile);
        output.grid = native_metrics::PenGrid::Hud;
        output.reuse(previous);
        Self { index, output }
    }

    /// Move a fully positioned stamp into the output in paint order.
    ///
    /// # Errors
    ///
    /// Returns a rendering budget error. Discard the writer on failure.
    pub fn push(&mut self, stamp: Stamp) -> Result<(), EngineError> {
        self.place(stamp, None)
    }
    fn place(&mut self, mut stamp: Stamp, clip: Option<Rect>) -> Result<(), EngineError> {
        self.output.anchor = stamp.anchor;
        if let StampKind::Asset {
            size: [w, h],
            angle,
            alpha,
            crop: [l, t, r, b],
            ..
        } = stamp.kind
        {
            let bounds = Rect::new(stamp.left, stamp.top, w, h);
            let Some(visible) = Rect::new(bounds.left + l, bounds.top + t, w - l - r, h - t - b)
                .intersect(clip.unwrap_or_else(|| self.output.profile.bounds()))
                .and_then(|v| v.intersect(self.output.profile.bounds()))
            else {
                return Ok(());
            };
            let (target, color) = positioning::ObjectQuad {
                bounds,
                visible,
                angle,
                alpha,
            }
            .encode_with(self.index.object_templates())?;
            stamp.color = color;
            self.output
                .seek_with_font(target, color, stamp.font, Some(&stamp.kind))?;
            return self.output.emit_styled(
                stamp.kind,
                color,
                stamp.font,
                stamp.style,
                stamp.advance,
            );
        }
        if let Ok(target) = positioning::encode(stamp.left, stamp.top) {
            self.output
                .seek_with_font(target, stamp.color, stamp.font, Some(&stamp.kind))?;
            self.output.emit_styled(
                stamp.kind,
                stamp.color,
                stamp.font,
                stamp.style,
                stamp.advance,
            )?;
        }
        Ok(())
    }

    /// Emit a uniform canvas with an exact alpha byte, independent of RGB and page fades.
    ///
    /// # Errors
    ///
    /// Returns a rendering budget error. Discard the writer on failure.
    pub fn canvas_fill(&mut self, stamp: &Stamp, alpha: u8) -> Result<(), EngineError> {
        if alpha == 0 {
            return Ok(());
        }
        self.push(Stamp {
            left: i32::from(alpha) * 3,
            ..stamp.clone()
        })
    }
    /// Append a layer at its current translation and clip.
    ///
    /// # Errors
    ///
    /// Returns a glyph lookup or rendering budget error. Discard the writer on failure.
    pub fn append(
        &mut self,
        recipe: &GlyphRecipe,
        [horizontal, vertical]: [i32; 2],
        clip: Option<Rect>,
    ) -> Result<(), EngineError> {
        for stamp in &recipe.0 {
            self.output.anchor = stamp.anchor;
            if let StampKind::CanvasFill(_, alpha) = stamp.kind {
                self.canvas_fill(stamp, alpha)?;
                continue;
            }
            let left = stamp.left.saturating_add(horizontal);
            let top = stamp.top.saturating_add(vertical);
            if matches!(stamp.kind, StampKind::Asset { .. }) {
                self.place(
                    Stamp {
                        left,
                        top,
                        ..stamp.clone()
                    },
                    clip,
                )?;
                continue;
            }
            if let Some(clip) = clip {
                let (width, height) = match (&stamp.kind, stamp.font) {
                    (StampKind::CanvasFill(..) | StampKind::Asset { .. }, _) => unreachable!(),
                    (StampKind::Char(_), RunFont::Native | RunFont::Uniform) => {
                        return Err(EngineError::InvalidState("missing native metrics"));
                    }
                    (StampKind::Native { .. }, _) => {
                        (stamp.advance.max(1), native_metrics::LINE_HEIGHT)
                    }
                    (StampKind::Char(_), RunFont::Carrier(carrier)) => {
                        (i32::from(carrier.size), i32::from(carrier.size))
                    }
                    (StampKind::Char(code), RunFont::Ui | RunFont::Hud) => {
                        let sample = self.index.sample(*code)?;
                        (sample.width.into(), sample.height.into())
                    }
                };
                let bounds = Rect::new(left, top, width, height);
                let visible = clip.intersect(bounds);
                let native = matches!(stamp.font, RunFont::Native | RunFont::Uniform);
                if visible.is_none() || (native && visible != Some(bounds)) {
                    continue;
                }
            }
            let Ok(target) = positioning::encode(left, top) else {
                continue;
            };
            let output = &mut self.output;
            output.seek_with_font(target, stamp.color, stamp.font, Some(&stamp.kind))?;
            output.emit_styled(
                stamp.kind.clone(),
                stamp.color,
                stamp.font,
                stamp.style,
                stamp.advance,
            )?;
        }
        Ok(())
    }

    /// Return the completed component with the pen back at the origin.
    ///
    /// # Errors
    ///
    /// Returns a rendering budget error if the completed component is too large.
    pub fn finish(self) -> Result<GlyphStream, EngineError> {
        self.output.finish(0)
    }
}
