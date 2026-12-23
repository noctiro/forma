mod visibility;

use super::plan::RenderPlan;
use forma_assets::{GlyphIndex, RunFont, Sample, SamplePixels};
use forma_font_compiler::{GlyphStream, HudWriter, RecipeRecorder, Stamp, StampKind};
use forma_model::{EngineError, Rect};
use forma_projection::native_metrics;
pub(super) use visibility::VisibleAction;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Pixel([u8; 4]);

impl Pixel {
    fn new(color: u32, alpha: u8) -> Self {
        let [_, red, green, blue] = color.to_be_bytes();
        Self([red, green, blue, alpha])
    }
    fn color(self) -> u32 {
        u32::from_be_bytes(self.0) >> 8
    }
    fn alpha(self) -> u8 {
        self.0[3]
    }
    fn quantize(&mut self) {
        self.0[3] = match self.alpha() {
            0 => 0,
            1..=95 => 64,
            96..=159 => 128,
            160..=223 => 192,
            _ => 255,
        };
    }
    fn over(self, base: &mut Self) {
        if self.alpha() == 0 {
            return;
        }
        if self.alpha() == 255 || base.alpha() == 0 {
            *base = self;
            return;
        }
        let front = u32::from(self.alpha());
        let back = (u32::from(base.alpha()) * (255 - front) + 127) / 255;
        let total = front + back;
        for (channel, value) in base.0[..3].iter_mut().zip(self.0) {
            *channel =
                ((u32::from(value) * front + u32::from(*channel) * back + total / 2) / total) as u8;
        }
        base.0[3] = total as u8;
    }
}

#[derive(Clone, Copy)]
enum StampSource<'a> {
    Uniform(u8),
    Atlas(&'a Sample),
    Carrier {
        size: u8,
        template: u16,
        opacity: u8,
    },
    Solid,
}

fn sample_bounds(stamp: &Stamp, sample: &Sample) -> Rect {
    Rect::new(
        stamp.left,
        stamp.top,
        sample.width.into(),
        sample.height.into(),
    )
}

fn stamp_source<'a>(
    index: &'a GlyphIndex,
    stamp: &Stamp,
) -> Result<(StampSource<'a>, Rect), EngineError> {
    match (&stamp.kind, stamp.font) {
        (StampKind::CanvasFill(_, alpha), _) => Ok((
            StampSource::Uniform(*alpha),
            forma_assets::positioning::Material::default().clip,
        )),
        (StampKind::Asset { size: [w, h], .. }, _) => {
            Ok((StampSource::Solid, Rect::new(stamp.left, stamp.top, *w, *h)))
        }
        (StampKind::Char(_), RunFont::Native | RunFont::Uniform) => {
            Err(EngineError::InvalidState("missing native metrics"))
        }
        (StampKind::Native { .. }, _) => Ok((
            StampSource::Solid,
            Rect::new(
                stamp.left,
                stamp.top,
                stamp.advance.max(1),
                native_metrics::LINE_HEIGHT,
            ),
        )),
        (StampKind::Char(code), RunFont::Carrier(cf)) => {
            let (template, opacity_level) = forma_vector::decode_char(*code)
                .ok_or(EngineError::Unavailable("invalid carrier codepoint"))?;
            let bounds = Rect::new(stamp.left, stamp.top, cf.size.into(), cf.size.into());
            Ok((
                StampSource::Carrier {
                    size: cf.size,
                    template,
                    opacity: forma_vector::opacity_from_level(opacity_level),
                },
                bounds,
            ))
        }
        (StampKind::Char(code), RunFont::Ui | RunFont::Hud) => {
            let sample = index.sample(*code)?;
            let source = if let Some(a) = sample.uniform {
                StampSource::Uniform(a)
            } else if sample.solid {
                StampSource::Solid
            } else {
                StampSource::Atlas(sample)
            };
            Ok((source, sample_bounds(stamp, sample)))
        }
    }
}

fn sample_pixel(
    source: StampSource<'_>,
    bounds: Rect,
    left: i32,
    top: i32,
    tint: u32,
    override_rgb: bool,
) -> Result<Pixel, EngineError> {
    let sample = match source {
        StampSource::Atlas(sample) => sample,
        StampSource::Uniform(a) => return Ok(Pixel::new(tint, a)),
        StampSource::Solid => return Ok(Pixel::new(tint, 255)),
        StampSource::Carrier {
            size,
            template,
            opacity,
        } => {
            let sf = f32::from(size);
            let ox = (left - bounds.left) as f32;
            let oy = (top - bounds.top) as f32;
            let mut inside = 0_u16;
            for sy in [0.25_f32, 0.75] {
                for sx in [0.25_f32, 0.75] {
                    let nx = (ox + sx) / sf;
                    let ny = (oy + sy) / sf;
                    if forma_vector::eval_half_plane(template, [nx, ny]) <= 0.0 {
                        inside += 1;
                    }
                }
            }
            let a = ((u16::from(opacity) * inside + 2) / 4) as u8;
            return Ok(Pixel::new(tint, a));
        }
    };
    let offset = ((top - bounds.top) * bounds.width + left - bounds.left) as usize;
    match sample
        .pixels
        .as_ref()
        .ok_or(EngineError::Unavailable("missing composition sample"))?
    {
        SamplePixels::Alpha(values) => {
            let coverage = values
                .get(offset)
                .copied()
                .ok_or(EngineError::Unavailable("missing composition sample"))?;
            Ok(Pixel::new(tint, coverage))
        }
        SamplePixels::Rgba(rgba) => {
            let base = offset * 4;
            let px = rgba
                .get(base..base + 4)
                .ok_or(EngineError::Unavailable("missing composition sample"))?;
            if override_rgb {
                return Ok(Pixel::new(tint, px[3]));
            }
            let [_, tr, tg, tb] = tint.to_be_bytes();
            let r = ((u16::from(px[0]) * u16::from(tr) + 127) / 255) as u8;
            let g = ((u16::from(px[1]) * u16::from(tg) + 127) / 255) as u8;
            let b = ((u16::from(px[2]) * u16::from(tb) + 127) / 255) as u8;
            Ok(Pixel([r, g, b, px[3]]))
        }
    }
}

struct Draw<'a> {
    layer: usize,
    bounds: Rect,
    area: Rect,
    local: Rect,
    source: StampSource<'a>,
    color: u32,
    options: forma_model::PaintOptions,
}

impl<'a> Draw<'a> {
    // The font encoder tiles a single fill into several glyphs. Rejoin
    // adjacent opaque tiles only when their union is an exact rectangle
    // in local space. Never cross a clip, effect or native run boundary.
    fn push(mut self, draws: &mut Vec<Self>, start: usize) {
        if matches!(self.source, StampSource::Solid) {
            while draws.len() > start
                && let Some(previous) = draws.last()
            {
                let a = previous.local;
                let b = self.local;
                if previous.color != self.color
                    || !matches!(previous.source, StampSource::Solid)
                    || !((a.top == b.top && a.height == b.height && a.right() == b.left)
                        || (a.left == b.left && a.width == b.width && a.bottom() == b.top))
                {
                    break;
                }
                self.local = union(a, b);
                self.bounds = self.local;
                self.area = union(previous.area, self.area);
                draws.pop();
            }
        }
        draws.push(self);
    }
}

fn union(first: Rect, second: Rect) -> Rect {
    let left = first.left.min(second.left);
    let top = first.top.min(second.top);
    Rect::new(
        left,
        top,
        first.right().max(second.right()) - left,
        first.bottom().max(second.bottom()) - top,
    )
}

pub(super) enum DialogSegment<'a> {
    Span(Rect, u32, u8),
    Stamp(&'a Stamp),
}
pub(super) struct Raster<'a> {
    plan: &'a RenderPlan,
    draws: Vec<Draw<'a>>,
    pub native: Vec<Stamp>,
    breaks: Vec<usize>,
    pub native_layer: Option<usize>,
    text: bool,
    pub(super) protected: Option<Rect>,
}

impl<'a> Raster<'a> {
    pub(super) fn can_reduce(&self) -> bool {
        !self.text && !self.draws.is_empty()
    }

    pub fn flat(
        plan: &'a RenderPlan,
        index: &'a GlyphIndex,
        prefix: &[Stamp],
    ) -> Result<Self, EngineError> {
        let mut breaks = vec![0; prefix.len()];
        let mut raster = Self::collect(
            plan,
            index,
            0..plan.fragments.len(),
            Some(forma_font_compiler::FlatMetrics::Dialog),
            prefix.to_vec(),
            |at, _| breaks.push(at),
        )?;
        raster.breaks = breaks;
        Ok(raster)
    }

    // Keep client text out of raster streams. Only an overlapping draw of
    // the other kind creates a depth barrier, so interleaved labels do not
    // allocate an entity per row. Keep the original order within each group.
    pub fn world(plan: &'a RenderPlan, index: &'a GlyphIndex) -> Result<Vec<Self>, EngineError> {
        let mut breaks = Vec::new();
        let raster = Self::collect(
            plan,
            index,
            0..plan.fragments.len(),
            Some(forma_font_compiler::FlatMetrics::World),
            Vec::new(),
            |at, layer| breaks.push((at, layer)),
        )?;
        if raster.native.is_empty() {
            return Ok(if raster.draws.is_empty() {
                Vec::new()
            } else {
                vec![raster]
            });
        }
        let mut planes: Vec<(Rect, bool, Self)> = Vec::new();
        enum Ink<'a> {
            Graphic(Draw<'a>),
            Native(Stamp),
        }
        let mut add = |area: Rect, ink: Ink<'a>, native_layer| {
            let image = match &ink {
                Ink::Native(stamp) => stamp.world_image(),
                Ink::Graphic(_) => None,
            };
            let native = matches!(ink, Ink::Native(_));
            let min = planes
                .iter()
                .rposition(|(bounds, kind, p)| {
                    (*kind != native
                        || image.is_some()
                        || p.native.first().and_then(Stamp::world_image).is_some())
                        && area.intersect(*bounds).is_some()
                })
                .map_or(0, |d| d + 1);
            let depth = (min..planes.len())
                .find(|&i| {
                    let (_, is_native, plane) = &planes[i];
                    if *is_native != native {
                        return false;
                    }
                    match (plane.native.first().and_then(Stamp::world_image), image) {
                        (None, None) => true,
                        (Some((first, 0, a)), Some((next, 0, b))) => {
                            a == b && forma_font_compiler::same_image_row(first, next)
                        }
                        _ => false,
                    }
                })
                .unwrap_or(planes.len());
            if depth == planes.len() {
                planes.push((
                    area,
                    native,
                    Self {
                        plan,
                        draws: Vec::new(),
                        native: Vec::new(),
                        breaks: Vec::new(),
                        native_layer,
                        text: raster.text,
                        protected: None,
                    },
                ));
            }
            let (bounds, _, plane) = &mut planes[depth];
            *bounds = union(*bounds, area);
            match ink {
                Ink::Graphic(draw) => plane.draws.push(draw),
                Ink::Native(stamp) => plane.native.push(stamp),
            }
        };
        let mut draws = raster.draws.into_iter().enumerate().peekable();
        for ((end, layer), stamp) in breaks.into_iter().zip(raster.native) {
            while let Some((_, draw)) = draws.next_if(|(i, _)| *i < end) {
                add(draw.area, Ink::Graphic(draw), None);
            }
            let (_, bounds) = stamp_source(index, &stamp)?;
            // Transient paint scopes have no persistent world-plane identity.
            let owner = std::iter::successors(Some(layer), |&id| plan.nodes[id].parent)
                .find(|&id| plan.nodes[id].group.is_none());
            add(bounds, Ink::Native(stamp), owner);
        }
        for (_, draw) in draws {
            add(draw.area, Ink::Graphic(draw), None);
        }
        Ok(planes
            .into_iter()
            .map(|(_, _, mut plane)| {
                plane.native.sort_by_key(|s| (s.top, s.left));
                plane
            })
            .collect())
    }

    // The client owns native glyphs and item textures. Keep them in the
    // component stream, between the sampled draws below and above each run.
    fn write_hud(
        plan: &'a RenderPlan,
        index: &'a GlyphIndex,
        parts: std::ops::Range<usize>,
        recorder: &mut RecipeRecorder<'_, '_>,
        writer: &mut HudWriter<'_>,
        step: i32,
    ) -> Result<(), EngineError> {
        let mut breaks = Vec::new();
        let mut raster = Self::collect(plan, index, parts, None, Vec::new(), |at, _| {
            breaks.push(at)
        })?;
        let native = std::mem::take(&mut raster.native);
        let mut start = 0;
        let mut write_until = |end, writer: &mut HudWriter<'_>| {
            if start < end {
                raster.draw_spans(
                    &raster.draws[start..end],
                    step,
                    |rect, color, alpha, effect| {
                        recorder.coverage(rect, color, alpha, effect)?;
                        recorder.drain().try_for_each(|stamp| writer.push(stamp))
                    },
                )?;
                start = end;
            }
            Ok::<_, EngineError>(())
        };
        for (end, stamp) in breaks.into_iter().zip(native) {
            write_until(end, writer)?;
            writer.push(stamp)?;
        }
        write_until(raster.draws.len(), writer)
    }

    fn collect(
        plan: &'a RenderPlan,
        index: &'a GlyphIndex,
        parts: std::ops::Range<usize>,
        grid: Option<forma_font_compiler::FlatMetrics>,
        mut native: Vec<Stamp>,
        mut before_native: impl FnMut(usize, usize),
    ) -> Result<Self, EngineError> {
        let mut draws = Vec::new();
        let mut text = false;
        let mut parts = parts.map(|id| &plan.fragments[id]);
        while let Some(part) = parts.next() {
            let layer = part
                .layer
                .ok_or(EngineError::InvalidState("composite fragment has no layer"))?;
            let world = &plan.layer_states[layer];
            let Some(visible) = world.visible else {
                continue;
            };
            text |= part.text;
            let plain = super::plan::StampRun {
                range: 0..part.recipe.0.len(),
                clip: None,
                options: forma_model::PaintOptions::DEFAULT,
            };
            for run in part
                .runs
                .as_deref()
                .unwrap_or_else(|| std::slice::from_ref(&plain))
            {
                let mut start = draws.len();
                for stamp in &part.recipe.0[run.range.clone()] {
                    let (source, bounds) = stamp_source(index, stamp)?;
                    let Some(local) = bounds.intersect(run.clip.unwrap_or(bounds)) else {
                        continue;
                    };
                    let Some(area) = world.matrix.bounds(local)?.intersect(visible) else {
                        continue;
                    };
                    if matches!(stamp.font, RunFont::Native | RunFont::Uniform) {
                        let original = world.matrix.bounds(bounds)?;
                        let mut grouped = false;
                        let mut isolate = false;
                        for id in std::iter::successors(Some(layer), |&i| plan.nodes[i].parent) {
                            if let Some(group) = &plan.nodes[id].group {
                                grouped = true;
                                isolate |= matches!(
                                    group,
                                    forma_model::GroupEffect::Opacity(_)
                                        | forma_model::GroupEffect::Clip(..)
                                );
                            }
                        }
                        if grouped
                            && !matches!(stamp.kind, StampKind::Asset { .. })
                            && (isolate || world.matrix.offset().is_none())
                        {
                            return Err(crate::images::error(
                                grid,
                                plan.nodes[layer].key.to_string(),
                                "native text in a composited painter group requires a baked font",
                            ));
                        }
                        let mut projected = original;
                        if let StampKind::Asset {
                            asset,
                            crop: [l, t, r, bottom],
                            ..
                        } = &stamp.kind
                        {
                            let cropped = Rect::new(
                                bounds.left + l,
                                bounds.top + t,
                                bounds.width - l - r,
                                bounds.height - t - bottom,
                            );
                            let Some(shown) = world.matrix.bounds(cropped)?.intersect(area) else {
                                continue;
                            };

                            let [a, b, c, d, ..] = world.matrix.coefficients();
                            let w = (a.hypot(b) * f64::from(bounds.width)).round() as i32;
                            let h = (c.hypot(d) * f64::from(bounds.height)).round() as i32;
                            let angle = ((b.atan2(a) / std::f64::consts::TAU * 64.).round() as i32)
                                .rem_euclid(64) as u8;
                            let mut alpha = 255u16;
                            let mut parent = Some(layer);
                            while let Some(i) = parent {
                                alpha = (alpha * u16::from(plan.layer_states[i].pose.opacity)
                                    + 127)
                                    / 255;
                                parent = plan.nodes[i].parent;
                            }
                            let destination = Rect::new(
                                original.left + (original.width - w) / 2,
                                original.top + (original.height - h) / 2,
                                w,
                                h,
                            );
                            let quad = forma_assets::positioning::ObjectQuad {
                                bounds: destination,
                                visible: if shown == original {
                                    destination
                                } else {
                                    shown
                                },
                                angle,
                                alpha: alpha as u8,
                            };
                            let reason = if isolate {
                                Some("native content in a composited group")
                            } else if a * d - b * c <= 0.
                                || (a * c + b * d).abs() > 1e-5 * a.hypot(b) * c.hypot(d)
                            {
                                Some("mirrored or sheared native image")
                            } else if angle != 0 && shown != original {
                                Some("rotated native image clip")
                            } else {
                                crate::images::unsupported(index.object_templates(), grid, quad)
                            };
                            if let Some(reason) = reason {
                                if stamp.hide_unsupported {
                                    continue;
                                }
                                return Err(crate::images::error(
                                    grid,
                                    plan.nodes[layer].key.to_string(),
                                    reason,
                                ));
                            }
                            if grid != Some(forma_font_compiler::FlatMetrics::Dialog) {
                                before_native(draws.len(), layer);
                                start = draws.len();
                                native.push(Stamp {
                                    left: original.left + (original.width - w) / 2,
                                    top: original.top + (original.height - h) / 2,
                                    kind: StampKind::Asset {
                                        asset: asset.clone(),
                                        size: [w, h],
                                        angle,
                                        alpha: alpha as u8,
                                        crop: [
                                            shown.left - original.left,
                                            shown.top - original.top,
                                            original.right() - shown.right(),
                                            original.bottom() - shown.bottom(),
                                        ],
                                    },
                                    ..stamp.clone()
                                });
                                continue;
                            }
                        }
                        if let Some(grid) = grid {
                            projected.top =
                                i32::from(grid.native_row(projected.top, plan.profile.height))
                                    * i32::from(grid.stride());
                        }
                        if local == bounds
                            && area == original
                            && world
                                .inherited_clip
                                .and_then(|clip| projected.intersect(clip))
                                == Some(projected)
                        {
                            before_native(draws.len(), layer);
                            start = draws.len();
                            native.push(Stamp {
                                left: projected.left,
                                top: projected.top,
                                ..stamp.clone()
                            });
                        }
                        continue;
                    }
                    if draws.capacity() == 0 {
                        // Allow one partial strip while joining adjacent tiles.
                        draws.reserve_exact(2 + parts.len());
                    }
                    Draw {
                        layer,
                        bounds,
                        area,
                        local,
                        source,
                        color: stamp.color,
                        options: run.options,
                    }
                    .push(&mut draws, start);
                }
            }
        }
        Ok(Self {
            plan,
            draws,
            native,
            breaks: Vec::new(),
            native_layer: None,
            text,
            protected: None,
        })
    }
    fn paint(
        &self,
        draws: &[Draw<'_>],
        band: Rect,
        filter: Filter<'_>,
        buffers: &mut [Vec<Pixel>],
        parent: Option<usize>,
    ) -> Result<(), EngineError> {
        let (pixels, rest) = buffers
            .split_first_mut()
            .ok_or(EngineError::InvalidState("missing composite buffer"))?;
        pixels.clear();
        pixels.resize((band.width * band.height) as usize, Pixel::default());
        let mut remaining = draws;
        while let Some((draw, tail)) = remaining.split_first() {
            let mut ancestor = Some(draw.layer);
            let mut group = None;
            while ancestor != parent {
                let layer =
                    ancestor.ok_or(EngineError::InvalidState("missing composite ancestor"))?;
                if self.plan.layer_states[layer].pose.opacity != 255 {
                    group = Some(layer);
                }
                ancestor = self.plan.nodes[layer].parent;
            }
            if let Some(group) = group {
                let count = remaining
                    .iter()
                    .take_while(|draw| descends(self.plan, draw.layer, group))
                    .count();
                self.paint(&remaining[..count], band, filter, rest, Some(group))?;
                let opacity = u16::from(self.plan.layer_states[group].pose.opacity);
                for (base, mut pixel) in pixels.iter_mut().zip(rest[0].iter().copied()) {
                    pixel.0[3] = ((u16::from(pixel.alpha()) * opacity + 127) / 255) as u8;
                    pixel.over(base);
                }
                remaining = &remaining[count..];
                continue;
            }
            remaining = tail;
            let Some(area) = draw.area.intersect(band) else {
                continue;
            };
            let (color, override_rgb) = match filter {
                Filter::Effect(effect) if effect != draw.options => continue,
                Filter::EffectContribution => (
                    if draw.options.effect.animated() {
                        0xffffff
                    } else {
                        0
                    },
                    true,
                ),
                Filter::Contribution(owners) => (
                    if owners[self.plan.nodes[draw.layer].node] {
                        0xffffff
                    } else {
                        0
                    },
                    true,
                ),
                Filter::Effect(_) => (draw.color, false),
            };
            let world = &self.plan.layer_states[draw.layer];
            let masks = std::iter::successors(Some(draw.layer), |&i| self.plan.nodes[i].parent)
                .filter_map(|i| match &self.plan.nodes[i].group {
                    Some(forma_model::GroupEffect::Clip(path, rule)) => Some((i, path, *rule)),
                    _ => None,
                });
            if masks.clone().next().is_none()
                && world.geometry.clips.is_empty()
                && let Some([offset_x, offset_y]) = world.matrix.offset()
            {
                for row in area.top..area.bottom() {
                    let start = ((row - band.top) * band.width + area.left - band.left) as usize;
                    let segment = &mut pixels[start..start + area.width as usize];
                    match draw.source {
                        StampSource::Uniform(a) => {
                            for pixel in segment {
                                Pixel::new(color, a).over(pixel);
                            }
                        }
                        StampSource::Solid => {
                            segment.fill(Pixel::new(color, 255));
                        }
                        StampSource::Atlas(sample) => {
                            let start =
                                ((row - offset_y - draw.bounds.top) * draw.bounds.width + area.left
                                    - offset_x
                                    - draw.bounds.left) as usize;
                            match sample
                                .pixels
                                .as_ref()
                                .ok_or(EngineError::Unavailable("missing composition sample"))?
                            {
                                SamplePixels::Alpha(samples) => {
                                    for (base, &coverage) in
                                        segment.iter_mut().zip(&samples[start..])
                                    {
                                        Pixel::new(color, coverage).over(base);
                                    }
                                }
                                SamplePixels::Rgba(rgba) => {
                                    let [_, tr, tg, tb] = color.to_be_bytes();
                                    for (base, px) in segment
                                        .iter_mut()
                                        .zip(rgba[start * 4..].as_chunks::<4>().0.iter())
                                    {
                                        let pixel = if override_rgb {
                                            Pixel::new(color, px[3])
                                        } else {
                                            let r = ((u16::from(px[0]) * u16::from(tr) + 127) / 255)
                                                as u8;
                                            let g = ((u16::from(px[1]) * u16::from(tg) + 127) / 255)
                                                as u8;
                                            let b = ((u16::from(px[2]) * u16::from(tb) + 127) / 255)
                                                as u8;
                                            Pixel([r, g, b, px[3]])
                                        };
                                        pixel.over(base);
                                    }
                                }
                            }
                        }
                        StampSource::Carrier { .. } => {
                            for (dx, base) in segment.iter_mut().enumerate() {
                                let pixel = sample_pixel(
                                    draw.source,
                                    draw.bounds,
                                    area.left + dx as i32 - offset_x,
                                    row - offset_y,
                                    color,
                                    override_rgb,
                                )?;
                                pixel.over(base);
                            }
                        }
                    }
                }
                continue;
            }
            for top in area.top..area.bottom() {
                for left in area.left..area.right() {
                    let point = [f64::from(left) + 0.5, f64::from(top) + 0.5];
                    let Some([horizontal, vertical]) = world.geometry.unproject(point) else {
                        continue;
                    };
                    if masks.clone().any(|(i, path, rule)| {
                        let [x, y] = self.plan.layer_states[i].geometry.inverse.map(point);
                        let origin = self.plan.nodes[i].origin;
                        !path.contains_point(
                            [x - f64::from(origin.left), y - f64::from(origin.top)],
                            rule,
                        )
                    }) {
                        continue;
                    }
                    if !draw.local.contains(horizontal, vertical) {
                        continue;
                    }
                    let pixel = sample_pixel(
                        draw.source,
                        draw.bounds,
                        horizontal.floor() as i32,
                        vertical.floor() as i32,
                        color,
                        override_rgb,
                    )?;
                    let offset = ((top - band.top) * band.width + left - band.left) as usize;
                    pixel.over(&mut pixels[offset]);
                }
            }
        }
        Ok(())
    }
    fn buffers(&self) -> Vec<Vec<Pixel>> {
        self.buffers_for(&self.draws)
    }

    fn buffers_for(&self, draws: &[Draw<'_>]) -> Vec<Vec<Pixel>> {
        let mut depth = 0;
        for draw in draws {
            let mut parent = Some(draw.layer);
            let mut count = 0;
            while let Some(layer) = parent {
                count += usize::from(self.plan.layer_states[layer].pose.opacity != 255);
                parent = self.plan.nodes[layer].parent;
            }
            depth = depth.max(count);
        }
        vec![Vec::new(); depth + 1]
    }
    // A native glyph cannot be rasterized. Keep its original position
    // between the sampled fragments on either side of it.
    pub fn dialog_segments(
        &self,
        step: i32,
        mut emit: impl FnMut(DialogSegment<'_>) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let mut start = 0;
        for (end, stamp) in self.breaks.iter().copied().zip(&self.native) {
            self.draw_spans(&self.draws[start..end], step, |r, c, a, _| {
                emit(DialogSegment::Span(r, c, a))
            })?;
            emit(DialogSegment::Stamp(stamp))?;
            start = end;
        }
        self.draw_spans(&self.draws[start..], step, |r, c, a, _| {
            emit(DialogSegment::Span(r, c, a))
        })
    }
    pub fn spans(
        &self,
        step: i32,
        emit: impl FnMut(Rect, u32, u8, forma_model::PaintOptions) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        self.draw_spans(&self.draws, step, emit)
    }

    fn draw_spans(
        &self,
        mut remaining: &[Draw<'_>],
        step: i32,
        mut emit: impl FnMut(Rect, u32, u8, forma_model::PaintOptions) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let step = if self.text { 1 } else { step };
        let mut buffers = self.buffers_for(remaining);
        let mut spans: Vec<(Rect, Pixel, forma_model::PaintOptions)> = Vec::new();
        let mut next = Vec::new();
        while let Some(first) = remaining.first() {
            let count = if buffers.len() > 1 {
                remaining.len()
            } else {
                remaining
                    .iter()
                    .take_while(|item| item.options == first.options)
                    .count()
            };
            let count = remaining[..count]
                .iter()
                .take_while(|d| {
                    d.options.fit == first.options.fit && d.options.anchor == first.options.anchor
                })
                .count();
            let (draws, tail) = remaining.split_at(count);
            remaining = tail;
            let area = draws
                .iter()
                .map(|draw| draw.area)
                .reduce(union)
                .ok_or(EngineError::InvalidState("empty draw group"))?;
            let plain = forma_model::PaintOptions {
                effect: forma_model::Effect::NONE,
                ..first.options
            };
            let mixed = draws.iter().any(|draw| draw.options != first.options);
            let animated = draws
                .iter()
                .map(|d| d.options)
                .find(|e| *e != plain)
                .unwrap_or_default();
            if mixed
                && draws
                    .iter()
                    .any(|d| d.options != plain && d.options != animated)
            {
                return Err(EngineError::Unavailable(
                    "multiple client effects in one translucent group",
                ));
            }
            let mut effect = Vec::new();
            let mut contribution = Vec::new();
            for top in (area.top..area.bottom()).step_by(16) {
                let band = Rect::new(area.left, top, area.width, (area.bottom() - top).min(16));
                self.paint(
                    draws,
                    band,
                    Filter::Effect(if mixed { plain } else { first.options }),
                    &mut buffers,
                    None,
                )?;
                if mixed {
                    std::mem::swap(&mut effect, &mut buffers[0]);
                    self.paint(draws, band, Filter::Effect(animated), &mut buffers, None)?;
                    std::mem::swap(&mut effect, &mut buffers[0]);
                    let mut checked = false;
                    for (offset, (base, animated_pixel)) in
                        buffers[0].iter_mut().zip(&mut effect).enumerate()
                    {
                        if animated_pixel.alpha() == 0 {
                            continue;
                        }
                        if base.alpha() == 0 {
                            *base = *animated_pixel;
                            continue;
                        }
                        if !checked {
                            if contribution.is_empty() {
                                contribution = self.buffers_for(draws);
                            }
                            self.paint(
                                draws,
                                band,
                                Filter::EffectContribution,
                                &mut contribution,
                                None,
                            )?;
                            checked = true;
                        }
                        if contribution[0][offset].color() != 0 {
                            return Err(EngineError::Unavailable(
                                "overlapping animated and ordinary ink in a translucent group",
                            ));
                        }
                        *animated_pixel = Pixel::default();
                    }
                }
                // Live dialogs have no client effects. For bands crossing
                // the exit, reduce only cells entirely outside its bounds,
                // then emit the band with the ordinary exact span merger.
                let step = if step > 1
                    && let Some(exit) = self.protected.and_then(|rect| rect.intersect(band))
                {
                    let w = band.width as usize;
                    let side = step as usize;
                    for (y, block) in buffers[0][..w * band.height as usize]
                        .chunks_mut(w * side)
                        .enumerate()
                    {
                        for x in (0..w).step_by(side) {
                            let cell = Rect::new(
                                band.left + x as i32,
                                top + (y * side) as i32,
                                step,
                                step,
                            );
                            if cell.intersect(exit).is_some() {
                                continue;
                            }
                            let end = (x + side).min(w);
                            let sample = block[(block.len() / w / 2) * w + (x + end) / 2];
                            for line in block.chunks_exact_mut(w) {
                                line[x..end].fill(sample);
                            }
                        }
                    }
                    1
                } else {
                    step
                };
                for row in (0..band.height).step_by(step as usize) {
                    let height = step.min(band.height - row);
                    let start = ((row + height / 2) * area.width) as usize;
                    let line = &buffers[0][start..start + area.width as usize];
                    if step == 1
                        && !mixed
                        && row > 0
                        && line == &buffers[0][start - area.width as usize..start]
                    {
                        for (rect, ..) in &mut spans {
                            rect.height += 1;
                        }
                        continue;
                    }
                    let mut prior = spans.drain(..).peekable();
                    let mut extend = |left: i32,
                                      width: i32,
                                      pixel: Pixel,
                                      span_effect: forma_model::PaintOptions|
                     -> Result<(), EngineError> {
                        let mut rect = Rect::new(area.left + left, top + row, width, height);
                        while let Some((old, color, effect)) =
                            prior.next_if(|(old, ..)| old.left <= rect.left)
                        {
                            if old.left == rect.left
                                && old.width == rect.width
                                && color == pixel
                                && effect == span_effect
                            {
                                rect.top = old.top;
                                rect.height += old.height;
                            } else {
                                emit(old, color.color(), color.alpha(), effect)?;
                            }
                        }
                        next.push((rect, pixel, span_effect));
                        Ok(())
                    };
                    if step == 1 && !mixed {
                        let mut left = 0;
                        for run in line.chunk_by(|first, second| first == second) {
                            let mut pixel = run[0];
                            if pixel.alpha() != 0 {
                                pixel.quantize();
                                extend(left, run.len() as i32, pixel, first.options)?;
                            }
                            left += run.len() as i32;
                        }
                    } else {
                        let sample = |left: i32| {
                            let offset = (left + step / 2).min(area.width - 1) as usize;
                            let mut pixel = line[offset];
                            let span_effect = if mixed {
                                if effect[start + offset].alpha() != 0 {
                                    animated
                                } else {
                                    plain
                                }
                            } else {
                                first.options
                            };
                            pixel.quantize();
                            if step > 1 {
                                for channel in &mut pixel.0[..3] {
                                    *channel &= 0xf8;
                                }
                            }
                            (pixel, span_effect)
                        };
                        let mut left = 0;
                        while left < area.width {
                            let (pixel, span_effect) = sample(left);
                            let mut right = left + step;
                            while right < area.width && sample(right) == (pixel, span_effect) {
                                right += step;
                            }
                            right = right.min(area.width);
                            if pixel.alpha() != 0 {
                                extend(left, right - left, pixel, span_effect)?;
                            }
                            left = right;
                        }
                    }
                    for (rect, pixel, span_effect) in prior {
                        emit(rect, pixel.color(), pixel.alpha(), span_effect)?;
                    }
                    std::mem::swap(&mut spans, &mut next);
                }
            }
            for (rect, pixel, span_effect) in spans.drain(..) {
                emit(rect, pixel.color(), pixel.alpha(), span_effect)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Filter<'a> {
    Effect(forma_model::PaintOptions),
    EffectContribution,
    Contribution(&'a [bool]),
}

fn descends(plan: &RenderPlan, layer: usize, root: usize) -> bool {
    let mut current = Some(layer);
    while let Some(index) = current {
        if index == root {
            return true;
        }
        current = plan.nodes[index].parent;
    }
    false
}

pub(super) fn render(
    plan: &RenderPlan,
    index: &GlyphIndex,
    previous: Option<&GlyphStream>,
) -> Result<GlyphStream, EngineError> {
    forma_font_compiler::retry_sampling(|step| {
        let attempt = (|| {
            let mut writer = HudWriter::new(index, plan.profile, previous);
            let mut recorder = RecipeRecorder::read(index, plan.profile);
            let mut cursor = 0;
            let len = plan.fragments.len();
            while cursor < len {
                let start = cursor;
                let part = &plan.fragments[cursor];
                cursor += 1;
                let Some(layer) = part.layer else {
                    writer.append(&part.recipe, [0, 0], None)?;
                    continue;
                };
                let world = &plan.layer_states[layer];
                let Some(visible) = world.visible else {
                    continue;
                };
                if let [stamp] = part.recipe.0.as_slice()
                    && let StampKind::CanvasFill(_, alpha) = stamp.kind
                    && world.matrix == forma_model::Affine2::IDENTITY
                    && visible == plan.profile.bounds()
                    && world.geometry.clips.is_empty()
                    && std::iter::successors(plan.nodes[layer].parent, |&i| plan.nodes[i].parent)
                        .all(|i| plan.layer_states[i].pose.opacity == 255)
                {
                    writer.canvas_fill(
                        stamp,
                        ((u16::from(alpha) * u16::from(world.pose.opacity) + 127) / 255) as u8,
                    )?;
                    continue;
                }
                if !world.composite && !plan.requires_clip(part) {
                    writer.append(
                        &part.recipe,
                        world
                            .matrix
                            .offset()
                            .ok_or(EngineError::InvalidState("expected integer translation"))?,
                        Some(visible),
                    )?;
                    continue;
                }
                let mut root = None;
                let mut current = Some(layer);
                while let Some(id) = current {
                    if plan.layer_states[id].pose.opacity != 255 || plan.nodes[id].group.is_some() {
                        root = Some(id);
                    }
                    current = plan.nodes[id].parent;
                }
                if root.is_none()
                    && world.geometry.clips.is_empty()
                    && world.matrix.offset().is_none()
                    && let Some(vectors) = &part.vectors
                {
                    let recipe = recorder.record_vector_transformed(
                        vectors,
                        visible,
                        plan.nodes[layer].fixed,
                        world.matrix,
                    )?;
                    writer.append(&recipe, [0, 0], Some(visible))?;
                    continue;
                }
                if let Some(root) = root {
                    while cursor < len
                        && plan.fragments[cursor]
                            .layer
                            .is_some_and(|id| descends(plan, id, root))
                    {
                        cursor += 1;
                    }
                }
                Raster::write_hud(plan, index, start..cursor, &mut recorder, &mut writer, step)?;
            }
            writer.finish()
        })();
        attempt.map(|mut stream| {
            stream.downsample = (step > 1).then_some(step as u8);
            stream
        })
    })
}
