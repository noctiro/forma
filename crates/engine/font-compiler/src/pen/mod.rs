mod flat;
mod focus;
mod hud;
mod image;
mod nine_slice;
mod recipe;
mod sampling;
mod vector;

use crate::{GlyphRun, GlyphStream, GlyphStyle, RunContent, spacing};
pub use flat::{
    append_rows, append_rows_reusing, compile, compile_dialog_base, compile_in, compile_world,
    render, render_dialog_base, render_world, render_world_at, same_image_row,
};
pub use focus::{WorldMarker, compile_focus, world_focus};
use forma_assets::{
    Glyph, GlyphIndex, GlyphPlacement, GlyphTransaction, Ink, MaterialId, RunFont, SlicePart,
    positioning::Material,
};
use forma_model::{EngineError, Profile, Rect};
use forma_projection::{DrawOp, Primitive, SmolStr, native_metrics};
pub use hud::{HudWriter, assemble};
use nine_slice::{tile, tiles};
pub use recipe::{GlyphRecipe, RecipeRecorder, Stamp, StampKind};

fn strip_width(remaining: i32) -> i32 {
    1 << remaining.ilog2().min(8)
}

/// Safety limit for intermediate drawings before composition.
pub const MAX_RECIPE_STAMPS: usize = 65_536;
/// Text metrics for surfaces laid out in horizontal lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatMetrics {
    /// Use the native dialog line grid.
    Dialog,
    /// Use the world text display line grid.
    World,
}
impl FlatMetrics {
    /// Explain why a projected client object cannot be drawn on this grid.
    pub fn unsupported_image(
        self,
        quad: forma_assets::positioning::ObjectQuad,
    ) -> Option<&'static str> {
        if self == Self::Dialog
            && (quad.bounds.width != native_metrics::ASSET_SIZE
                || quad.bounds.height != native_metrics::ASSET_SIZE
                || quad.angle != 0
                || quad.alpha != 255)
        {
            Some("transformed dialog image")
        } else if quad.visible != quad.bounds {
            Some("partial native image clip")
        } else {
            None
        }
    }

    /// Return the vertical distance between consecutive lines in logical pixels.
    pub const fn stride(self) -> u16 {
        match self {
            Self::Dialog => 9,
            Self::World => 10,
        }
    }

    // Native components cannot encode a per-glyph ascent. Choose the nearest
    // complete line on the destination grid, including for retained content.
    /// Snap a native line to the client row grid.
    pub fn native_row(self, top: i32, height: u16) -> u16 {
        let stride = i32::from(self.stride());
        let last = (i32::from(height) - native_metrics::LINE_HEIGHT).max(0) / stride;
        (top.saturating_add(stride / 2) / stride).clamp(0, last) as u16
    }
}
/// Logical line height of a native dialog.
pub const LINE_HEIGHT: u16 = FlatMetrics::Dialog.stride();
/// Supported tile side lengths in ascending order.
pub use forma_assets::TILE_SIZES;

/// Partition a rectangle into supported tile dimensions in row-major order.
///
/// # Errors
///
/// Stops at the first error returned by the tile callback.
pub fn tile_rect(
    bounds: Rect,
    mut emit: impl FnMut(Rect) -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let block = |remaining: i32| 1 << (remaining.ilog2().min(8) & !1);
    let mut top = bounds.top;
    while top < bounds.bottom() {
        let height = block(bounds.bottom() - top);
        let mut left = bounds.left;
        while left < bounds.right() {
            let width = block(bounds.right() - left);
            emit(Rect::new(left, top, width, height))?;
            left += width;
        }
        top += height;
    }
    Ok(())
}

enum Glyphs<'transaction, 'atlas> {
    Collect(&'transaction mut GlyphTransaction<'atlas>),
    Read(&'transaction GlyphIndex),
}

struct FlatRow {
    row: i32,
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
    kind: StampKind,
    advance: i32,
    color: u32,
    font: RunFont,
    style: GlyphStyle,
}

struct Pen<'transaction, 'atlas> {
    retained: Option<Rect>,
    atlas: Glyphs<'transaction, 'atlas>,
    output: Output<'transaction>,
    capture: Option<(Rect, Vec<SlicePart>)>,
    recipe: Option<GlyphRecipe>,
    material: Option<MaterialId>,
    prepared: Vec<MaterialId>,
    prepared_vectors: Vec<MaterialId>,
    flat_metrics: Option<FlatMetrics>,
    transform: forma_model::Affine2,
    clip_override: Option<Rect>,
}

struct Output<'a> {
    anchor: forma_model::Anchor,
    profile: Profile,
    stream: GlyphStream,
    image: Option<crate::WorldImage>,
    previous: &'a [GlyphRun],
    text: String,
    stamps: usize,
    fraction: i32,
    grid: native_metrics::PenGrid,
    trace: Option<Vec<Stamp>>,
    ordered: bool,
    image_step: i32,
    flat_rows: Vec<FlatRow>,
}
impl<'a> Output<'a> {
    fn new(profile: Profile) -> Self {
        Self {
            profile,
            anchor: Default::default(),
            stream: GlyphStream::default(),
            image: None,
            previous: &[],
            text: String::new(),
            stamps: 0,
            fraction: 0,
            grid: native_metrics::PenGrid::Flat,
            trace: None,
            ordered: false,
            image_step: 1,
            flat_rows: Vec::new(),
        }
    }

    fn reuse(&mut self, previous: Option<&'a GlyphStream>) {
        if let Some(previous) = previous {
            self.previous = &previous.runs;
            self.stream
                .runs
                .reserve_exact(previous.runs.len().saturating_sub(self.stream.runs.len()));
        }
    }

    // Only the last run can be open. Compare its bytes once, when its
    // boundary is known. Formatting and advance always come from this frame.
    fn flush_text(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let position = self.stream.runs.len() - 1;
        let text = match self.previous.get(position).map(|run| &run.content) {
            Some(RunContent::Text(old)) if old == &self.text => old.clone(),
            _ => SmolStr::new(&self.text),
        };
        self.stream.runs[position].content = RunContent::Text(text);
        self.text.clear();
    }
    fn emit(&mut self, code: char, color: u32, delta: i32) -> Result<(), EngineError> {
        self.emit_styled(
            StampKind::Char(code),
            color,
            RunFont::Ui,
            GlyphStyle::default(),
            delta,
        )
    }
    fn advance(&mut self, delta: i32) -> Result<(), EngineError> {
        let stream = &mut self.stream;
        stream.advance += delta;
        stream.peak = stream.peak.max(stream.advance);
        if stream.peak > self.profile.line_width.into() {
            return Err(EngineError::Budget {
                kind: "prefix width",
                actual: stream.peak as usize,
                limit: self.profile.line_width.into(),
            });
        }
        stream.glyphs += 1;
        if stream.glyphs > self.profile.budget.glyphs {
            return Err(EngineError::Budget {
                kind: "glyphs",
                actual: stream.glyphs,
                limit: self.profile.budget.glyphs,
            });
        }
        Ok(())
    }
    fn begin_text(&mut self, color: u32, font: RunFont, style: GlyphStyle) {
        if let Some(last) = self.stream.runs.last().filter(|run| {
            run.anchor == self.anchor
                && run.color == color
                && run.font == font
                && run.style() == style
                && matches!(run.content, RunContent::Text(_))
        }) {
            // A flat overlay may extend a precompiled prefix.
            if self.text.is_empty()
                && let Some(prefix) = last.as_text()
            {
                self.text.push_str(prefix);
            }
        } else {
            self.flush_text();
            self.stream.runs.push(GlyphRun {
                anchor: self.anchor,
                content: RunContent::Text(SmolStr::default()),
                color,
                font,
                bold: style.bold,
                italic: style.italic,
                underline: style.underline,
                strikethrough: style.strikethrough,
            });
        }
    }
    fn emit_styled(
        &mut self,
        kind: StampKind,
        color: u32,
        font: RunFont,
        style: GlyphStyle,
        delta: i32,
    ) -> Result<(), EngineError> {
        if let StampKind::Native { ch, units, .. } = kind {
            if native_metrics::sanitize(ch) != Some(ch)
                || !(0..=4112 << 16).contains(&units)
                || !matches!(font, RunFont::Native | RunFont::Uniform)
            {
                return Err(EngineError::InvalidState("invalid native glyph"));
            }
            self.advance_fraction(units)?;
        } else {
            if matches!(kind, StampKind::Char(_))
                && matches!(font, RunFont::Native | RunFont::Uniform)
            {
                return Err(EngineError::InvalidState("missing native metrics"));
            }
            self.advance(delta)?;
        }
        let color = color & 0xffffff;
        match kind {
            StampKind::CanvasFill(code, _)
            | StampKind::Char(code)
            | StampKind::Native { ch: code, .. } => {
                self.begin_text(color, font, style);
                self.text.push(code);
                // Undo any unrepresentable tail immediately, before a long
                // seek changes floating-point precision. Vanilla needs none.
                let correction = self.grid.correction(self.fraction);
                if let Some(code) = forma_assets::positioning::correction_code(correction) {
                    self.begin_text(0xffffff, RunFont::Ui, GlyphStyle::default());
                    self.advance_fraction(correction)?;
                    self.text.push(code);
                }
            }
            StampKind::Asset { asset, .. } => {
                self.flush_text();
                self.stream.runs.push(GlyphRun {
                    anchor: self.anchor,
                    content: RunContent::from_asset(asset),
                    color,
                    font: RunFont::Native,
                    bold: false,
                    italic: false,
                    underline: false,
                    strikethrough: false,
                });
            }
        }
        Ok(())
    }
    fn seek(&mut self, target: i32, color: u32) -> Result<(), EngineError> {
        self.seek_with_font(target, color, RunFont::Ui, None)
    }
    fn advance_fraction(&mut self, units: i32) -> Result<(), EngineError> {
        let total = self.fraction + units;
        self.fraction = total.rem_euclid(65536);
        self.advance(total.div_euclid(65536))?;
        if self.fraction > 0 {
            self.stream.peak = self.stream.peak.max(self.stream.advance + 1);
            self.profile.check_budget(
                "prefix width",
                self.stream.peak as usize,
                self.profile.line_width.into(),
            )?;
        }
        Ok(())
    }
    fn seek_with_font(
        &mut self,
        target: i32,
        color: u32,
        font: RunFont,
        kind: Option<&StampKind>,
    ) -> Result<(), EngineError> {
        let phase = match kind {
            Some(StampKind::Native { phase, .. }) => i32::from(*phase),
            _ => 0,
        };
        self.seek_phase(target, color, font, phase)
    }
    fn seek_phase(
        &mut self,
        target: i32,
        color: u32,
        font: RunFont,
        phase: i32,
    ) -> Result<(), EngineError> {
        let adjust = phase + self.grid.correction(phase) - self.fraction;
        let delta = target - self.stream.advance + adjust.div_euclid(65536);
        if delta != 0 || adjust != 0 {
            // Every spacing glyph belongs to the same unstyled run.
            self.begin_text(color & 0xffffff, font, GlyphStyle::default());
            for (code, advance) in spacing(delta) {
                self.advance(advance)?;
                self.text.push(code);
            }
            if adjust != 0 {
                for (i, code) in forma_assets::positioning::FRACTIONS.into_iter().enumerate() {
                    if adjust & (32768 >> i) != 0 {
                        self.advance_fraction(32768 >> i)?;
                        self.text.push(code);
                    }
                }
            }
        }
        Ok(())
    }
    // Spacing and line breaks have no ink. Both UI and carrier fonts
    // include the spacing provider, so reuse an adjacent unstyled run.
    fn cursor_style(&self) -> (RunFont, u32) {
        self.stream
            .runs
            .last()
            .filter(|run| {
                matches!(run.font, RunFont::Ui | RunFont::Carrier(_))
                    && run.style() == GlyphStyle::default()
                    && matches!(run.content, RunContent::Text(_))
            })
            .map_or((RunFont::Ui, 0xffffff), |run| (run.font, run.color))
    }
    fn finish(mut self, end: i32) -> Result<GlyphStream, EngineError> {
        if !self.flat_rows.is_empty() {
            let mut rows = std::mem::take(&mut self.flat_rows);
            // Stable sort by row preserves paint order within each row.
            rows.sort_by_key(|entry| entry.row);
            let mut current = 0_i32;
            let mut cursor = 0_usize;
            // Bucket by horizontal spans within each client line. Exact
            // subpixel bounds still decide every overlap.
            let mut placed =
                std::collections::BTreeMap::<i64, Vec<(i64, i64, i32, i32, usize)>>::new();
            let mut grouped: Vec<(usize, usize)> = Vec::new();
            while cursor < rows.len() {
                let row = rows[cursor].row;
                let end_idx = rows[cursor..].partition_point(|entry| entry.row == row) + cursor;
                let slice = &mut rows[cursor..end_idx];
                // Assign minimal non-overlapping depth group per interval to preserve
                // painter's order while grouping matching (font, color) runs.
                placed.clear();

                grouped.clear();
                grouped.reserve(slice.len());
                for (idx, entry) in slice.iter().enumerate() {
                    // Compare actual pen intervals so adjacent half pixels never overlap.
                    let origin = i64::from(entry.left) << 16;
                    let (left, right) = match entry.kind {
                        StampKind::Native { phase, units, .. } => {
                            let start = origin + i64::from(phase);
                            (start, start + i64::from(units))
                        }
                        _ => (origin, i64::from(entry.right) << 16),
                    };
                    let first = left >> 20;
                    let last = (right - 1) >> 20;
                    let group = placed
                        .range(first..=last.max(first))
                        .flat_map(|(_, entries)| entries)
                        .filter(|&&(l, r, t, b, _)| {
                            left < r && right > l && entry.top < b && entry.bottom > t
                        })
                        .map(|&(_, _, _, _, g)| g + 1)
                        .max()
                        .unwrap_or(0);
                    for bucket in first..=last {
                        placed.entry(bucket).or_default().push((
                            left,
                            right,
                            entry.top,
                            entry.bottom,
                            group,
                        ));
                    }
                    grouped.push((group, idx));
                }
                grouped.sort_by_key(|&(group, idx)| {
                    let e = &slice[idx];
                    (group, e.font, e.color, e.style, e.left)
                });
                if row > current {
                    let (font, color) = self.cursor_style();
                    self.seek_with_font(end, color, font, None)?;
                    for _ in current..row {
                        self.emit_styled(
                            StampKind::Char('\n'),
                            color,
                            font,
                            GlyphStyle::default(),
                            -self.stream.advance,
                        )?;
                    }
                    current = row;
                }
                for &(_, idx) in &grouped {
                    let entry = &slice[idx];
                    self.seek_with_font(entry.left, entry.color, entry.font, Some(&entry.kind))?;
                    self.emit_styled(
                        entry.kind.clone(),
                        entry.color,
                        entry.font,
                        entry.style,
                        entry.advance,
                    )?;
                }
                cursor = end_idx;
            }
        }
        let (font, color) = self.cursor_style();
        self.seek_with_font(end, color, font, None)?;
        self.flush_text();
        if self.stream.runs.len() < self.stream.runs.capacity() / 2 {
            self.stream.runs.shrink_to_fit();
        }
        self.stream.bytes = self.stream.component_bytes();
        self.profile.check_budget(
            "component JSON",
            self.stream.bytes,
            self.profile.budget.component_bytes,
        )?;
        Ok(self.stream)
    }
    fn place(
        &mut self,
        destination: &mut Option<GlyphRecipe>,
        left: i32,
        top: i32,
        code: char,
        advance: i32,
        color: u32,
    ) -> Result<(), EngineError> {
        self.place_styled(
            destination,
            left,
            top,
            StampKind::Char(code),
            advance,
            color,
            RunFont::Ui,
            GlyphStyle::default(),
        )
    }
    #[expect(clippy::too_many_arguments, reason = "internal glyph emitter")]
    fn place_styled(
        &mut self,
        destination: &mut Option<GlyphRecipe>,
        left: i32,
        top: i32,
        kind: StampKind,
        advance: i32,
        color: u32,
        font: RunFont,
        style: GlyphStyle,
    ) -> Result<(), EngineError> {
        if let Some(recipe) = destination {
            self.profile
                .check_budget("recipe stamps", self.stamps + 1, MAX_RECIPE_STAMPS)?;
            self.stamps += 1;
            recipe.0.push(Stamp {
                hide_unsupported: false,
                anchor: self.anchor,
                left,
                top,
                kind,
                advance,
                color,
                font,
                style,
            });
            return Ok(());
        }
        if let Some(trace) = &mut self.trace {
            trace.push(Stamp {
                hide_unsupported: false,
                anchor: self.anchor,
                left,
                top,
                kind: kind.clone(),
                advance,
                color,
                font,
                style,
            });
        }
        self.seek_with_font(left, color, font, Some(&kind))?;
        self.emit_styled(kind, color, font, style, advance)
    }
}
impl Pen<'_, '_> {
    fn placement(&self, top: i32) -> Result<GlyphPlacement, EngineError> {
        match self.material {
            Some(id) => Ok(GlyphPlacement::Hud(id)),
            None => u16::try_from(top)
                .map(GlyphPlacement::Flat)
                .map_err(|_| EngineError::Layout("invalid flat glyph position".into())),
        }
    }
    fn stamp(&mut self, rect: Rect, ink: Ink, color: u32) -> Result<(), EngineError> {
        let glyph = Glyph {
            ink,
            width: rect
                .width
                .try_into()
                .map_err(|_| EngineError::Layout("width".into()))?,
            height: rect
                .height
                .try_into()
                .map_err(|_| EngineError::Layout("height".into()))?,
            placement: self.placement(rect.top)?,
        };
        let (code, advance) = match &mut self.atlas {
            Glyphs::Collect(transaction) => transaction.intern_measured(glyph)?,
            Glyphs::Read(atlas) => atlas.measure(&glyph)?,
        };
        if let Some((origin, parts)) = &mut self.capture {
            parts.push(SlicePart(
                rect.left - origin.left,
                rect.top - origin.top,
                code,
                advance,
            ));
        }
        self.place_glyph(rect.left, rect.top, code, advance, color)
    }
    fn prepare_tiles(&mut self, tag: MaterialId) -> Result<(), EngineError> {
        if let Glyphs::Collect(atlas) = &mut self.atlas
            && !self.prepared.contains(&tag)
        {
            atlas.require_tiles(GlyphPlacement::Hud(tag), forma_assets::TileSet::Opaque)?;
            self.prepared.push(tag);
        }
        Ok(())
    }
    fn tiles(&mut self, bounds: Rect, color: u32, alpha: u8) -> Result<(), EngineError> {
        self.prepare_tiles(
            self.material
                .ok_or(EngineError::InvalidState("missing tile material"))?,
        )?;
        tile_rect(bounds, |tile| {
            self.stamp(
                tile,
                if alpha == 255 {
                    Ink::Solid
                } else {
                    Ink::Coverage(alpha)
                },
                color,
            )
        })
    }
    // The fast path uses two round edges and power-of-two strips. A live
    // width may need strips or a reduced radius absent from the initial pack.
    // Test the entire recipe before writing a single stamp to the stream.
    fn supports_rounded(&self, bounds: Rect, radius: u16) -> Result<bool, EngineError> {
        let Glyphs::Read(index) = &self.atlas else {
            return Ok(true);
        };
        let placement = self.placement(bounds.top)?;
        let has = |width, ink| {
            index.contains(&Glyph {
                width,
                height: bounds.height as u16,
                placement,
                ink,
            })
        };
        if radius > 0
            && ![true, false]
                .into_iter()
                .all(|right| has(radius, Ink::RoundEdge { right }))
        {
            return Ok(false);
        }
        let mut remaining = bounds.width - 2 * i32::from(radius);
        while remaining > 0 {
            let width = strip_width(remaining);
            if !has(width as u16, Ink::Solid) {
                return Ok(false);
            }
            remaining -= width;
        }
        Ok(true)
    }

    fn fill(&mut self, bounds: Rect, color: u32) -> Result<(), EngineError> {
        let mut top = bounds.top;
        while top < bounds.bottom() {
            let height = (bounds.bottom() - top).min(256);
            let mut left = bounds.left;
            while left < bounds.right() {
                let width = strip_width(bounds.right() - left);
                self.stamp(Rect::new(left, top, width, height), Ink::Solid, color)?;
                left += width;
            }
            top += height;
        }
        Ok(())
    }
    fn mask(
        &mut self,
        bounds: Rect,
        visible: Rect,
        alpha: &[u8],
        color: u32,
        density: i32,
    ) -> Result<(), EngineError> {
        let stride = bounds.width as usize * density as usize;
        if stride.checked_mul(bounds.height as usize * density as usize) != Some(alpha.len()) {
            return Err(EngineError::Layout("invalid mask dimensions".into()));
        }
        let sample = |column: i32, row: i32| {
            alpha[(row - bounds.top * density) as usize * stride
                + (column - bounds.left * density) as usize]
        };
        for part in tiles(visible, density) {
            if let Some((rect, ink)) = tile(part, density, sample) {
                self.stamp(rect, ink, color)?;
            }
        }
        Ok(())
    }
    fn draw(&mut self, item: &Primitive) -> Result<(), EngineError> {
        self.output.anchor = item.options.anchor;
        let bounds = item.bounds;
        // Runtime sampling can clip the pixels directly, without a new shader material.
        let local_clip = if let DrawOp::Image { image, .. } = &item.op {
            let index = match &self.atlas {
                Glyphs::Read(i) => *i,
                Glyphs::Collect(tx) => tx.index(),
            };
            let resource = index.resource(image)?;
            item.local_clip && !resource.retained()
        } else {
            item.local_clip
        };
        let transformed_vector = self.transform != forma_model::Affine2::IDENTITY
            && matches!(item.op, DrawOp::Vector { .. });
        let Some(mut visible) = (if transformed_vector {
            self.retained.or(Some(item.clip))
        } else if self.retained.is_some() {
            bounds.intersect(item.clip)
        } else if local_clip
            && self.recipe.is_some()
            && !matches!(item.op, DrawOp::Fill(_) | DrawOp::NativeAsset { .. })
        {
            Some(bounds)
        } else {
            bounds
                .intersect(item.clip)
                .and_then(|area| area.intersect(self.output.profile.bounds()))
        }) else {
            return Ok(());
        };
        if self.recipe.is_some()
            && !matches!(
                item.op,
                DrawOp::NativeText { .. } | DrawOp::NativeAsset { .. }
            )
        {
            let mut material = Material {
                effect: item.options.effect,
                fit: item.options.fit,
                ..Material::default()
            };
            if local_clip
                && !matches!(item.op, DrawOp::Fill(_))
                && item.clip.intersect(material.clip) == Some(item.clip)
            {
                let Some(clip) = item.clip.intersect(self.retained.unwrap_or(material.clip)) else {
                    return Ok(());
                };
                material.clip = clip;
                visible = bounds;
            } else if let Some(fixed) = self.retained {
                material.clip = fixed;
            } else if bounds.intersect(material.clip) == Some(visible)
                && bounds.width <= 256
                && bounds.height <= 256
            {
                visible = bounds;
            }
            let canvas = Material::default().clip;
            let fill = if bounds == canvas
                && visible == canvas
                && item.clip.intersect(canvas) == Some(canvas)
                && material.clip == canvas
                && self.transform == forma_model::Affine2::IDENTITY
            {
                match &item.op {
                    DrawOp::Fill(rgb) => Some(forma_model::Rgba::rgb(*rgb)),
                    DrawOp::Vector { graphic, .. } => {
                        if let [forma_model::VectorCommand::Fill { path, fill }] =
                            graphic.commands.as_slice()
                            && let forma_model::VectorPaint::Solid(argb) = fill.paint
                            && graphic.view_box
                                == [
                                    forma_model::Fx::ZERO,
                                    forma_model::Fx::ZERO,
                                    forma_model::Fx::from_i32(canvas.width),
                                    forma_model::Fx::from_i32(canvas.height),
                                ]
                            && **path == forma_model::Path::rect(canvas)
                        {
                            Some(forma_model::Rgba(argb))
                        } else {
                            None
                        }
                    }
                    _ => None,
                }
            } else {
                None
            };
            material.canvas_fill = fill.is_some();
            self.material = Some(match &mut self.atlas {
                Glyphs::Collect(transaction) => transaction.material(material)?,
                Glyphs::Read(index) => index.material(material)?,
            });
            if let Some(rgba) = fill {
                self.stamp(Rect::new(0, 0, 2, 2), Ink::Solid, rgba.rgb_bits())?;
                let Some(stamp) = self.recipe.as_mut().and_then(|r| r.0.last_mut()) else {
                    return Err(EngineError::InvalidState("missing canvas fill"));
                };
                if let StampKind::Char(code) = stamp.kind {
                    stamp.kind = StampKind::CanvasFill(code, rgba.alpha());
                }
                return Ok(());
            }
        } else if item.options != forma_model::PaintOptions::DEFAULT
            && !(self.recipe.is_some()
                && item.options.effect == forma_model::Effect::NONE
                && item.options.fit == forma_model::ViewportFit::Contain)
        {
            return Err(EngineError::Unavailable("local effects require HUD"));
        }
        match &item.op {
            DrawOp::Fill(color) if self.retained.is_some() => self.tiles(visible, *color, 255)?,
            DrawOp::Fill(color) => self.fill(visible, *color)?,
            DrawOp::TextRun { id, alpha, color } => {
                let key = forma_assets::SliceKey::new(
                    forma_assets::SliceSource::Text(*id),
                    bounds,
                    visible,
                    self.placement(visible.top)?,
                );
                if !self.replay(&key, bounds, *color)? {
                    self.capture = Some((bounds, Vec::new()));
                    self.mask(
                        bounds,
                        visible,
                        alpha
                            .as_deref()
                            .ok_or(EngineError::Unavailable("missing text pixels"))?,
                        *color,
                        i32::from(forma_assets::DENSITY),
                    )?;
                    self.record(key)?;
                }
            }
            DrawOp::NativeText {
                phase,
                text,
                color,
                uniform,
                bold,
                italic,
                underline,
                strikethrough,
            } => {
                if bounds.top < visible.top
                    || bounds.top + native_metrics::LINE_HEIGHT > visible.bottom()
                {
                    return Ok(());
                }
                let font = if *uniform {
                    RunFont::Uniform
                } else {
                    RunFont::Native
                };
                let style = GlyphStyle {
                    bold: *bold,
                    italic: *italic,
                    underline: *underline,
                    strikethrough: *strikethrough,
                };
                let fonts = match &self.atlas {
                    Glyphs::Collect(a) => a.index().native_fonts(),
                    Glyphs::Read(a) => a.native_fonts(),
                };
                let mut pen = native_metrics::TextAdvance::pixels(bounds.left)
                    + native_metrics::TextAdvance::fractional(*phase);
                for ch in text.chars() {
                    if native_metrics::sanitize(ch) != Some(ch) {
                        return Err(EngineError::InvalidState("unsanitized native text"));
                    }
                    let width = fonts.glyph(ch, *uniform).advance(*bold);
                    let x = pen.floor();
                    let kind = StampKind::Native {
                        ch,
                        phase: pen.fraction(),
                        units: width.units() as i32,
                    };
                    pen += width;
                    let next_x = pen.ceil();
                    let adv = next_x - x;
                    if adv > 0 && x >= visible.left && next_x <= visible.right() {
                        if let Some(metrics) = self.flat_metrics {
                            let row = metrics.native_row(bounds.top, self.output.profile.height);
                            let top = i32::from(row) * i32::from(metrics.stride());
                            self.output.flat_rows.push(FlatRow {
                                row: i32::from(row),
                                left: x,
                                right: next_x,
                                top,
                                bottom: top + native_metrics::LINE_HEIGHT,
                                kind,
                                advance: adv,
                                color: *color,
                                font,
                                style,
                            });
                        } else {
                            self.output.place_styled(
                                &mut self.recipe,
                                x,
                                bounds.top,
                                kind,
                                adv,
                                *color,
                                font,
                                style,
                            )?;
                        }
                    }
                }
            }
            DrawOp::NativeAsset { asset, .. } => {
                if let Some(metrics) = self.flat_metrics {
                    if let Some(reason) =
                        metrics.unsupported_image(forma_assets::positioning::ObjectQuad {
                            bounds,
                            visible,
                            angle: 0,
                            alpha: 255,
                        })
                    {
                        if item.unsupported == Some(forma_model::UnsupportedPolicy::Hide) {
                            return Ok(());
                        }
                        return Err(EngineError::Unavailable(reason));
                    }
                    let row = metrics.native_row(bounds.top, self.output.profile.height);
                    let top = i32::from(row) * i32::from(metrics.stride());
                    self.output.flat_rows.push(FlatRow {
                        row: i32::from(row),
                        left: bounds.left,
                        right: bounds.left + native_metrics::ASSET_SIZE,
                        top,
                        bottom: top + native_metrics::ASSET_SIZE,
                        kind: StampKind::Asset {
                            asset: asset.as_ref().clone(),
                            size: [bounds.width, bounds.height],
                            angle: 0,
                            alpha: 255,
                            crop: [0; 4],
                        },
                        advance: native_metrics::ASSET_ADVANCE,
                        color: 0xffffff,
                        font: RunFont::Native,
                        style: GlyphStyle::default(),
                    });
                } else {
                    let crop = [
                        visible.left - bounds.left,
                        visible.top - bounds.top,
                        bounds.right() - visible.right(),
                        bounds.bottom() - visible.bottom(),
                    ];
                    self.output.place_styled(
                        &mut self.recipe,
                        bounds.left,
                        bounds.top,
                        StampKind::Asset {
                            asset: asset.as_ref().clone(),
                            size: [bounds.width, bounds.height],
                            angle: 0,
                            alpha: 255,
                            crop,
                        },
                        native_metrics::ASSET_ADVANCE,
                        0xffffff,
                        RunFont::Native,
                        GlyphStyle::default(),
                    )?;
                }
            }
            DrawOp::Mask { alpha, color } => self.mask(bounds, visible, alpha, *color, 1)?,
            DrawOp::Image {
                image,
                source,
                sampling,
                tint,
                animation,
            } => {
                if let Some(sheet) = animation {
                    self.collect_frames(sheet, bounds, visible, *source, *tint)?;
                }
                self.pixels(bounds, visible, image, *source, *sampling, *tint)?;
            }
            DrawOp::Vector {
                graphic,
                rounded_fill,
            } => {
                if let Some((radius, color)) = rounded_fill
                    && !transformed_vector
                    && bounds == visible
                    && bounds.height <= 256
                {
                    let radius = (*radius).min((bounds.width.min(bounds.height) / 2) as u16);
                    if self.supports_rounded(bounds, radius)? {
                        if let Some(material) = self.material {
                            self.prepare_vector_tiles(material)?;
                        }
                        return if radius == 0 {
                            self.fill(bounds, *color)
                        } else {
                            self.rounded_fill(bounds, radius, *color)
                        };
                    }
                }
                let classify_clip = self.clip_override.unwrap_or(visible);
                self.draw_vector(graphic, bounds, classify_clip, self.transform)?;
            }
        }
        Ok(())
    }
}

impl<'transaction, 'atlas> Pen<'transaction, 'atlas> {
    fn new(
        atlas: Glyphs<'transaction, 'atlas>,
        profile: Profile,
        recipe: Option<GlyphRecipe>,
    ) -> Self {
        Self {
            retained: None,
            capture: None,
            atlas,
            output: Output::new(profile),
            recipe,
            material: None,
            prepared: Vec::new(),
            prepared_vectors: Vec::new(),
            flat_metrics: None,
            transform: forma_model::Affine2::IDENTITY,
            clip_override: None,
        }
    }
}
