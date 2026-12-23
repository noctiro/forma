use super::{FlatMetrics, Glyphs, Output, Pen, Stamp, StampKind, TILE_SIZES};
use crate::GlyphStream;
use forma_assets::{Atlas, Glyph, GlyphIndex, GlyphPlacement, GlyphTransaction, Ink, RunFont};
use forma_model::{EngineError, Profile, Rect};
use forma_projection::StaticBatch;

/// Compile static drawing within an existing glyph transaction.
///
/// # Errors
///
/// Reports invalid primitives, failed allocations or exceeded rendering limits.
pub fn compile_in(
    atlas: &mut GlyphTransaction<'_>,
    batch: StaticBatch<'_>,
) -> Result<GlyphStream, EngineError> {
    draw(Glyphs::Collect(atlas), batch, None, None)
}

/// Append coverage tiles and native stamps to a flat stream in row order.
///
/// # Errors
///
/// Rejects invalid tile geometry, missing glyphs or budget violations.
pub fn append_rows(
    index: &GlyphIndex,
    profile: Profile,
    stream: GlyphStream,
    metrics: FlatMetrics,
    rows: impl IntoIterator<Item = (Rect, u8, u32)>,
    native: &[Stamp],
) -> Result<GlyphStream, EngineError> {
    append_rows_reusing(index, profile, stream, metrics, rows, native, None)
}

/// Append a flat overlay, sharing unchanged text with a previous frame.
///
/// # Errors
///
/// Returns an error for invalid tile geometry, missing glyphs or a budget violation.
pub fn append_rows_reusing(
    index: &GlyphIndex,
    profile: Profile,
    stream: GlyphStream,
    metrics: FlatMetrics,
    rows: impl IntoIterator<Item = (Rect, u8, u32)>,
    native: &[Stamp],
    previous: Option<&GlyphStream>,
) -> Result<GlyphStream, EngineError> {
    let mut output = Output {
        stream,
        ..Output::new(profile)
    };
    output.reuse(previous);
    if metrics == FlatMetrics::World && native.first().and_then(Stamp::world_image).is_some() {
        for stamp in native {
            let Some((rect, angle, alpha)) = stamp.world_image() else {
                return Err(EngineError::InvalidState("mixed world image row"));
            };
            push_image(&mut output, rect, stamp.kind.clone(), angle, alpha)?;
        }
        let end = output.stream.peak;
        return output.finish(end);
    }
    let stride = metrics.stride();
    let mut current = 0;
    let mut native = native.iter().peekable();
    let mut tiles =
        [[[[None; TILE_SIZES.len()]; TILE_SIZES.len()]; 4]; FlatMetrics::World.stride() as usize];
    for (rect, alpha, color) in rows {
        let top =
            u16::try_from(rect.top).map_err(|_| EngineError::Field("flat tile position".into()))?;
        let row = top / stride;
        while let Some(stamp) =
            native.next_if(|stamp| metrics.native_row(stamp.top, profile.height) < row)
        {
            emit_native(&mut output, profile, &mut current, metrics, stamp)?;
        }
        seek_row(&mut output, profile, &mut current, row)?;
        let offset = top % stride;
        let dimension = |value: i32| {
            TILE_SIZES
                .iter()
                .position(|&length| i32::from(length) == value)
                .ok_or_else(|| EngineError::Field("flat tile size".into()))
        };
        let coverage = match alpha {
            64 => 0,
            128 => 1,
            192 => 2,
            255 => 3,
            _ => return Err(EngineError::Field("flat tile coverage".into())),
        };
        let cached = &mut tiles[usize::from(offset)][coverage][dimension(rect.width)?]
            [dimension(rect.height)?];
        let (code, advance) = if let Some(pair) = *cached {
            pair
        } else {
            let pair = index.measure(&Glyph {
                ink: if alpha == 255 {
                    Ink::Solid
                } else {
                    Ink::Coverage(alpha)
                },
                width: rect.width as u16,
                height: rect.height as u16,
                placement: GlyphPlacement::Flat(offset),
            })?;
            *cached = Some(pair);
            pair
        };
        output.seek(rect.left, color)?;
        output.emit(code, color, advance)?;
    }
    for stamp in native {
        emit_native(&mut output, profile, &mut current, metrics, stamp)?;
    }
    output.finish(profile.width.into())
}

fn seek_row(
    output: &mut Output,
    profile: Profile,
    current: &mut u16,
    row: u16,
) -> Result<(), EngineError> {
    if row > *current {
        output.seek(profile.width.into(), 0xffffff)?;
        for _ in *current..row {
            output.emit('\n', 0xffffff, -output.stream.advance)?;
        }
        *current = row;
    }
    Ok(())
}

fn emit_native(
    output: &mut Output,
    profile: Profile,
    current: &mut u16,
    metrics: FlatMetrics,
    stamp: &Stamp,
) -> Result<(), EngineError> {
    let row = if matches!(stamp.font, RunFont::Native | RunFont::Uniform) {
        metrics.native_row(stamp.top, profile.height)
    } else {
        stamp.top as u16 / metrics.stride()
    };
    seek_row(output, profile, current, row)?;
    output.seek_with_font(stamp.left, stamp.color, stamp.font, Some(&stamp.kind))?;
    output.emit_styled(
        stamp.kind.clone(),
        stamp.color,
        stamp.font,
        stamp.style,
        stamp.advance,
    )
}

/// Collect glyphs for a static batch in a new atlas transaction.
///
/// # Errors
///
/// Rolls back the batch on drawing, glyph allocation or budget errors.
pub fn compile(atlas: &mut Atlas, batch: StaticBatch<'_>) -> Result<GlyphStream, EngineError> {
    atlas.transaction(|atlas| compile_in(atlas, batch))
}

/// Render a static batch using only the packaged index.
///
/// # Errors
///
/// Reports missing glyphs, invalid placements or exceeded rendering limits.
pub fn render(index: &GlyphIndex, batch: StaticBatch<'_>) -> Result<GlyphStream, EngineError> {
    draw(Glyphs::Read(index), batch, None, None)
}

/// Compile a dialog prefix, optionally deferring native rows for a retained overlay.
///
/// # Errors
///
/// Reports drawing, allocation or budget failures.
pub fn compile_dialog_base(
    atlas: &mut GlyphTransaction<'_>,
    batch: StaticBatch<'_>,
    trace: Option<(Rect, &mut Vec<(usize, Stamp)>)>,
    native: Option<&mut Vec<Stamp>>,
) -> Result<GlyphStream, EngineError> {
    draw(
        Glyphs::Collect(atlas),
        batch,
        trace.map(|(area, stamps)| Trace {
            stamps,
            sample_area: area,
        }),
        native,
    )
}

/// Replay a dialog prefix with the same row and visibility policy as compilation.
///
/// # Errors
///
/// Reports invalid geometry, missing resources or budget violations.
pub fn render_dialog_base(
    index: &GlyphIndex,
    batch: StaticBatch<'_>,
    trace: Option<(Rect, &mut Vec<(usize, Stamp)>)>,
    native: Option<&mut Vec<Stamp>>,
) -> Result<GlyphStream, EngineError> {
    draw(
        Glyphs::Read(index),
        batch,
        trace.map(|(area, stamps)| Trace {
            stamps,
            sample_area: area,
        }),
        native,
    )
}

struct Trace<'a> {
    stamps: &'a mut Vec<(usize, Stamp)>,
    sample_area: Rect,
}

fn prepare<'a, 'b>(
    atlas: Glyphs<'a, 'b>,
    batch: StaticBatch<'_>,
    metrics: FlatMetrics,
    trace: Option<&Trace<'_>>,
    ordered: bool,
) -> Result<Pen<'a, 'b>, EngineError> {
    let profile = batch.profile();
    if profile.width == 0 || profile.height == 0 || profile.line_width == 0 {
        return Err(EngineError::Layout("invalid canvas".into()));
    }
    let mut pen = Pen::new(atlas, profile, None);
    pen.flat_metrics = Some(metrics);
    pen.output.ordered = ordered;
    pen.output.trace = trace.map(|_| Vec::new());
    if matches!(pen.atlas, Glyphs::Collect(_)) {
        let sample_area = trace.map(|trace| trace.sample_area);
        for item in batch.preload() {
            pen.draw(item)?;
            pen.output.stream = GlyphStream::default();
            pen.output.text.clear();
            pen.output.flat_rows.clear();
            if let (Glyphs::Collect(atlas), Some(stamps)) = (&mut pen.atlas, &mut pen.output.trace)
            {
                if sample_area.is_some_and(|area| area.intersect(item.clip).is_some()) {
                    for stamp in stamps.iter() {
                        if matches!(stamp.font, RunFont::Ui | RunFont::Hud)
                            && let StampKind::Char(code) = stamp.kind
                        {
                            atlas.retain_sample(code)?;
                        }
                    }
                }
                stamps.clear();
            }
        }
    }
    Ok(pen)
}

fn draw(
    atlas: Glyphs<'_, '_>,
    batch: StaticBatch<'_>,
    mut trace: Option<Trace<'_>>,
    native: Option<&mut Vec<Stamp>>,
) -> Result<GlyphStream, EngineError> {
    let mut atlas = atlas;
    let mut native = native;
    let start = trace.as_ref().map_or(0, |t| t.stamps.len());
    let n = native.as_ref().map_or(0, |v| v.len());
    crate::retry_sampling(|step| {
        if let Some(t) = &mut trace {
            t.stamps.truncate(start);
        }
        if let Some(rows) = &mut native {
            rows.truncate(n);
        }
        let glyphs = match &mut atlas {
            Glyphs::Read(i) => Glyphs::Read(i),
            Glyphs::Collect(tx) => Glyphs::Collect(tx),
        };
        draw_at(glyphs, batch, trace.as_mut(), native.as_deref_mut(), step)
    })
}
fn draw_at(
    atlas: Glyphs<'_, '_>,
    batch: StaticBatch<'_>,
    mut trace: Option<&mut Trace<'_>>,
    native: Option<&mut Vec<Stamp>>,
    step: i32,
) -> Result<GlyphStream, EngineError> {
    // Only mixed batches can require promotion from absolute glyphs to rows.
    let index = match &atlas {
        Glyphs::Read(i) => *i,
        Glyphs::Collect(tx) => tx.index(),
    };
    let mut rows = false;
    let mut absolute = false;
    for item in batch.items() {
        use forma_projection::DrawOp;
        match &item.op {
            DrawOp::Vector { .. } | DrawOp::NativeText { .. } | DrawOp::NativeAsset { .. } => {
                rows = true
            }
            DrawOp::Image { image, .. } if index.runtime_image(image).is_some() => {
                rows = true;
                absolute |= index.resource(image)?.strategy()
                    == forma_assets::PixelStrategy::PrecompileAndRetain;
            }
            _ => absolute = true,
        }
    }
    let ordered = rows && absolute;
    let mut pen = prepare(atlas, batch, FlatMetrics::Dialog, trace.as_deref(), ordered)?;
    let protected = trace.as_ref().map(|t| t.sample_area);
    if ordered && let Glyphs::Collect(tx) = &mut pen.atlas {
        tx.require_sampling(forma_assets::SamplingTarget::Dialog)?;
        if !tx.index().has_runtime_images() {
            for row in 0..FlatMetrics::Dialog.stride() {
                tx.require_tiles(GlyphPlacement::Flat(row), forma_assets::TileSet::Strips)?;
            }
        }
    }
    for item in batch.items() {
        pen.output.image_step =
            if protected.is_some_and(|area| area.intersect(item.bounds).is_some()) {
                1
            } else {
                step
            };
        pen.draw(item)?;
        if let (Some(trace), Some(stamps)) = (&mut trace, &mut pen.output.trace) {
            trace
                .stamps
                .extend(stamps.drain(..).map(|stamp| (item.node, stamp)));
        }
    }
    // A component stream cannot move back up after a newline. Merge the
    // prefix's native ink with retained rows before emitting any line breaks.
    if let Some(native) = native {
        native.extend(pen.output.flat_rows.drain(..).map(|entry| Stamp {
            hide_unsupported: false,
            anchor: Default::default(),
            left: entry.left,
            top: entry.row * i32::from(FlatMetrics::Dialog.stride()),
            kind: entry.kind,
            advance: entry.advance,
            color: entry.color,
            font: entry.font,
            style: entry.style,
        }));
    }
    pen.output.finish(batch.profile().width.into())
}

/// Collect glyphs and split overlapping world content into depth planes.
///
/// # Errors
///
/// Reports invalid primitives, unavailable glyphs or exceeded rendering limits.
pub fn compile_world(
    atlas: &mut GlyphTransaction<'_>,
    batch: StaticBatch<'_>,
) -> Result<Vec<crate::WorldRow>, EngineError> {
    planes(Glyphs::Collect(atlas), batch)
}

/// Render world depth planes in back-to-front order from a packaged index.
///
/// # Errors
///
/// Reports invalid placement, missing glyphs or budget violations.
pub fn render_world(
    index: &GlyphIndex,
    batch: StaticBatch<'_>,
) -> Result<Vec<crate::WorldRow>, EngineError> {
    planes(Glyphs::Read(index), batch)
}

/// Check the 1/32 pixel spacing grid against half an HD pixel.
pub fn same_image_row(first: Rect, next: Rect) -> bool {
    if first.top != next.top
        || first.width != next.width
        || first.height != next.height
        || first.width <= 0
        || next.left < first.left
    {
        return false;
    }
    let dx = i64::from(next.left - first.left) * 256;
    let w = i64::from(first.width);
    let error = dx % w;
    error.min(w - error) * 6 <= 256
}

fn push_image(
    output: &mut Output<'_>,
    bounds: Rect,
    kind: StampKind,
    angle: u8,
    alpha: u8,
) -> Result<(), EngineError> {
    let first = output
        .image
        .get_or_insert(crate::WorldImage {
            bounds,
            angle,
            alpha,
        })
        .bounds;
    output.profile.line_width = u16::MAX;
    let x = ((bounds.left - first.left) * 256 + first.width / 2) / first.width;
    output.seek_phase(x / 32, 0xffffff, RunFont::Ui, (x % 32) * 2048)?;
    output.emit_styled(kind, 0xffffff, RunFont::Native, Default::default(), 9)
}

/// Java puts all glyphs of one TextDisplay on the same depth plane. Place
/// each primitive just above the foremost ink it overlaps, preserving paint
/// order while sharing one stream across disjoint controls.
fn planes(
    atlas: Glyphs<'_, '_>,
    batch: StaticBatch<'_>,
) -> Result<Vec<crate::WorldRow>, EngineError> {
    let mut atlas = atlas;
    crate::retry_sampling(|step| {
        let glyphs = match &mut atlas {
            Glyphs::Read(i) => Glyphs::Read(i),
            Glyphs::Collect(tx) => Glyphs::Collect(tx),
        };
        let rows = planes_at(glyphs, batch, step)?;
        let profile = batch.profile();
        profile.check_budget(
            "world glyphs",
            rows.iter().map(|r| r.stream.glyphs).sum(),
            profile.budget.glyphs,
        )?;
        profile.check_budget(
            "world component JSON",
            rows.iter().map(|r| r.stream.bytes).sum(),
            profile.budget.component_bytes,
        )?;
        Ok(rows)
    })
}
/// Rebuild the static planes when retained content pushes the panel over budget.
/// # Errors
/// Reports missing resources, invalid geometry or budget failures.
pub fn render_world_at(
    index: &GlyphIndex,
    batch: StaticBatch<'_>,
    step: i32,
) -> Result<Vec<crate::WorldRow>, EngineError> {
    if !matches!(step, 1 | 2 | 4 | 8) {
        return Err(EngineError::Field("sampling step".into()));
    }
    planes_at(Glyphs::Read(index), batch, step)
}
fn planes_at(
    atlas: Glyphs<'_, '_>,
    batch: StaticBatch<'_>,
    step: i32,
) -> Result<Vec<crate::WorldRow>, EngineError> {
    let profile = batch.profile();
    let mut pen = prepare(atlas, batch, FlatMetrics::World, None, false)?;
    let mut planes: Vec<(Vec<Rect>, Output, bool)> = Vec::new();
    for item in batch.items() {
        let Some(area) = item
            .bounds
            .intersect(item.clip)
            .and_then(|r| r.intersect(profile.bounds()))
        else {
            continue;
        };
        let native = matches!(
            item.op,
            forma_projection::DrawOp::NativeText { .. }
                | forma_projection::DrawOp::NativeAsset { .. }
        );
        let scaled = matches!(item.op, forma_projection::DrawOp::NativeAsset { .. });
        if scaled
            && let Some(reason) =
                FlatMetrics::World.unsupported_image(forma_assets::positioning::ObjectQuad {
                    bounds: item.bounds,
                    visible: area,
                    angle: 0,
                    alpha: 255,
                })
        {
            if item.unsupported == Some(forma_model::UnsupportedPolicy::Hide) {
                continue;
            }
            return Err(EngineError::Unavailable(reason));
        }
        let area = if native && !scaled {
            let metrics = FlatMetrics::World;
            Rect {
                top: i32::from(metrics.native_row(item.bounds.top, profile.height))
                    * i32::from(metrics.stride()),
                ..area
            }
        } else {
            area
        };
        let first = planes
            .iter()
            .rposition(|(occupied, _, _)| occupied.iter().any(|r| r.intersect(area).is_some()))
            .map_or(0, |last| last + 1);
        let depth = (first..planes.len())
            .find(|&d| {
                planes[d].2 == native
                    && match planes[d].1.image {
                        Some(first) => scaled && same_image_row(first.bounds, area),
                        None => !scaled,
                    }
            })
            .unwrap_or(planes.len());
        if depth == planes.len() {
            planes.push((Vec::new(), Output::new(profile), native));
        }
        let (occupied, output, _) = &mut planes[depth];
        if scaled && let forma_projection::DrawOp::NativeAsset { asset, .. } = &item.op {
            occupied.push(area);
            push_image(
                output,
                area,
                StampKind::Asset {
                    asset: asset.as_ref().clone(),
                    size: [area.width, area.height],
                    angle: 0,
                    alpha: 255,
                    crop: [0; 4],
                },
                0,
                255,
            )?;
            continue;
        }
        output.image_step = step;
        let before = output.stream.glyphs;
        let before_rows = output.flat_rows.len();
        std::mem::swap(&mut pen.output, output);
        pen.draw(item)?;
        std::mem::swap(&mut pen.output, output);
        if output.stream.glyphs != before || output.flat_rows.len() != before_rows {
            occupied.push(area);
        }
    }
    planes
        .into_iter()
        .filter(|(occupied, _, _)| !occupied.is_empty())
        .map(|(_, output, _)| {
            let end = if output.image.is_some() {
                output.stream.peak
            } else {
                profile.width.into()
            };
            Ok(crate::WorldRow {
                image: output.image,
                stream: output.finish(end)?,
            })
        })
        .collect()
}
