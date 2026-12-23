use crate::TextProvider;
use cosmic_text::{
    Align, Attrs, Buffer, CacheKey, Ellipsize, EllipsizeHeightLimit, Family, FontSystem, LayoutRun,
    Metrics, PhysicalGlyph, Shaping, SwashCache, SwashContent, Weight, Wrap, fontdb,
};
use forma_model::{DENSITY, EngineError, Rect, TextAlign, Typography};
use forma_projection::{Constraint, Paragraph, PreparedLine, TextCatalog, TextKey};
use std::{cell::RefCell, collections::HashMap, sync::Arc};
#[derive(Debug)]
struct Line {
    text: String,
    bounds: Rect,
    baseline: i32,
    rtl: bool,
    truncated: bool,
    glyphs: Vec<PhysicalGlyph>,
}

impl Line {
    fn from_run(run: &LayoutRun<'_>) -> Result<Self, EngineError> {
        let mut start = run.text.len();
        let mut end = 0;
        let mut left = i32::MAX;
        let mut truncated = false;
        let mut glyphs = Vec::with_capacity(run.glyphs.len());
        for glyph in run.glyphs {
            left = left.min(glyph.x.floor() as i32);
            let cluster = if glyph.start == glyph.end {
                truncated = true;
                "…"
            } else {
                start = start.min(glyph.start);
                end = end.max(glyph.end);
                &run.text[glyph.start..glyph.end]
            };
            if cluster.trim().is_empty() {
                continue;
            }
            if glyph.glyph_id == 0 {
                return Err(EngineError::MissingGlyph(cluster.into()));
            }
            glyphs.push(glyph.physical((0., 0.), f32::from(DENSITY)));
        }
        let mut text = run.text[start.min(end)..end].to_owned();
        if truncated {
            text.push('…');
        }
        Ok(Self {
            text,
            bounds: Rect::new(
                if run.glyphs.is_empty() { 0 } else { left },
                run.line_top.round() as i32,
                run.line_w.ceil() as i32,
                run.line_height.round() as i32,
            ),
            baseline: run.line_y.round() as i32,
            rtl: run.rtl,
            truncated,
            glyphs,
        })
    }
}

struct Shaped {
    width: i32,
    height: i32,
    lines: Vec<Line>,
}
#[derive(Debug, Clone)]
struct Bitmap {
    offset: Rect,
    alpha: Arc<[u8]>,
}

#[derive(Debug)]
struct Cache {
    fonts: FontSystem,
    raster: SwashCache,
    masks: HashMap<CacheKey, Option<Bitmap>>,
    mask_bytes: usize,
    paragraphs: TextCatalog,
    next_line: u32,
}

/// Build-time text provider that caches shaped paragraphs and glyph masks.
#[derive(Debug)]
pub struct FontBook(RefCell<Cache>);

impl FontBook {
    /// Consume the font book and retain its prepared paragraphs for runtime lookup.
    pub fn into_catalog(self) -> TextCatalog {
        let mut paragraphs = self.0.into_inner().paragraphs;
        for paragraph in paragraphs.values_mut() {
            for line in &mut Arc::make_mut(paragraph).lines {
                line.alpha = None;
            }
        }
        paragraphs
    }
    /// Use the embedded Inter family and register additional project fonts.
    ///
    /// # Errors
    ///
    /// Rejects malformed font data and collections with no usable family.
    pub fn new(
        locale: &str,
        sources: impl IntoIterator<Item = Vec<u8>>,
    ) -> Result<Self, EngineError> {
        let mut database = fontdb::Database::new();
        static INTER: &[u8] = include_bytes!("../fonts/Inter.ttf");
        database.load_font_source(fontdb::Source::Binary(Arc::new(INTER)));
        for source in sources {
            let count = database.len();
            database.load_font_data(source);
            if database.len() == count {
                return Err(EngineError::Layout(format!(
                    "invalid font after {count} faces"
                )));
            }
        }
        let default = database
            .faces()
            .find_map(|face| face.families.first())
            .ok_or(EngineError::Unavailable("empty font collection"))?
            .0
            .clone();
        database.set_sans_serif_family(default);
        Ok(Self(RefCell::new(Cache {
            fonts: FontSystem::new_with_locale_and_db(locale.into(), database),
            raster: SwashCache::new(),
            masks: HashMap::default(),
            mask_bytes: 0,
            paragraphs: TextCatalog::default(),
            next_line: 0,
        })))
    }
}
impl TextProvider for FontBook {
    fn prepares_assets(&self) -> bool {
        true
    }
    fn paragraph(
        &self,
        text: &str,
        style: &Typography,
        constraint: Constraint,
    ) -> Result<Arc<Paragraph>, EngineError> {
        if !(1..=192).contains(&style.size)
            || style.line_height < style.size
            || style.line_height > 256
            || style.tracking.unsigned_abs() > style.size
            || !(1..=1000).contains(&style.weight)
            || style.max_lines == Some(0)
        {
            return Err(EngineError::Layout("invalid font metrics".into()));
        }
        if text.len() > 65536 {
            return Err(EngineError::Budget {
                kind: "paragraph UTF-8 bytes",
                actual: text.len(),
                limit: 65536,
            });
        }
        let mut cache = self.0.borrow_mut();
        let key = TextKey(text.to_owned(), style.clone(), constraint);
        if let Some(found) = cache.paragraphs.get(&key) {
            return Ok(Arc::clone(found));
        }
        let shaped = shape(&mut cache.fonts, text, style, constraint)?;
        let mut paragraph = Paragraph {
            width: shaped.width,
            height: shaped.height,
            baseline: shaped.lines.first().map(|line| line.baseline),
            lines: Vec::new(),
        };
        if matches!(constraint, Constraint::Wrap(_)) {
            for line in shaped.lines {
                let alpha = cache.raster_line(&line, style)?;
                let id = cache.next_line;
                cache.next_line = cache
                    .next_line
                    .checked_add(1)
                    .ok_or(EngineError::Unavailable("too many lines"))?;
                paragraph.lines.push(PreparedLine {
                    id,
                    text: line.text,
                    bounds: line.bounds,
                    baseline: line.baseline,
                    rtl: line.rtl,
                    truncated: line.truncated,
                    alpha: Some(alpha),
                });
            }
        }
        let paragraph = Arc::new(paragraph);
        cache.paragraphs.insert(key, Arc::clone(&paragraph));
        Ok(paragraph)
    }
}

impl Cache {
    fn raster_line(&mut self, line: &Line, style: &Typography) -> Result<Arc<[u8]>, EngineError> {
        let scale = i32::from(DENSITY);
        let width = line.bounds.width * scale;
        let height = line.bounds.height * scale;
        if width > 4096 * scale {
            return Err(EngineError::Layout("text line exceeds canvas".into()));
        }
        let mut alpha = vec![0u8; (width * height) as usize];
        for glyph in &line.glyphs {
            let Some(bitmap) = self.bitmap(glyph.cache_key)? else {
                continue;
            };
            let x0 = glyph.x + bitmap.offset.left - line.bounds.left * scale;
            let y0 = (line.baseline - line.bounds.top) * scale + glyph.y + bitmap.offset.top;
            for (row, source) in bitmap
                .alpha
                .chunks_exact(bitmap.offset.width as usize)
                .enumerate()
            {
                let top = y0 + row as i32;
                if !(0..height).contains(&top) {
                    continue;
                }
                for (column, &value) in source.iter().enumerate() {
                    let left = x0 + column as i32;
                    if (0..width).contains(&left) {
                        let pixel = &mut alpha[(top * width + left) as usize];
                        *pixel = (*pixel).max(value);
                    }
                }
            }
        }
        let baseline = (line.baseline - line.bounds.top) * scale;
        for (enabled, row) in [
            (style.underline, baseline + scale / 2),
            (
                style.strikethrough,
                baseline - i32::from(style.size) * scale / 3,
            ),
        ] {
            if enabled && row >= 0 && row < height {
                let end = (row + scale).min(height);
                alpha[(row * width) as usize..(end * width) as usize].fill(255);
            }
        }
        Ok(alpha.into())
    }
    fn bitmap(&mut self, key: CacheKey) -> Result<Option<Bitmap>, EngineError> {
        if let Some(hit) = self.masks.get(&key) {
            return Ok(hit.clone());
        }
        let bitmap = self
            .raster
            .get_image_uncached(&mut self.fonts, key)
            .map(|image| {
                let placement = image.placement;
                let width = placement.width as usize;
                if width == 0 || placement.height == 0 {
                    return Ok(None);
                }
                let mut data = match image.content {
                    SwashContent::Mask => image.data,
                    SwashContent::Color => image
                        .data
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|pixel| pixel[3])
                        .collect(),
                    SwashContent::SubpixelMask => {
                        return Err(EngineError::Unavailable("subpixel font mask"));
                    }
                };
                let Some(last) = data
                    .chunks_exact(width)
                    .filter_map(|row| row.iter().rposition(|alpha| *alpha != 0))
                    .max()
                else {
                    return Ok(None);
                };
                let trimmed = last + 1;
                if trimmed < width {
                    for row in 1..placement.height as usize {
                        data.copy_within(row * width..row * width + trimmed, row * trimmed);
                    }
                    data.truncate(trimmed * placement.height as usize);
                }
                Ok(Some(Bitmap {
                    offset: Rect::new(
                        placement.left,
                        -placement.top,
                        trimmed as i32,
                        placement.height as i32,
                    ),
                    alpha: data.into(),
                }))
            })
            .transpose()?
            .flatten();
        let bytes = bitmap.as_ref().map_or(0, |item| item.alpha.len());
        if self.masks.len() >= 8192 || self.mask_bytes + bytes > 4 * 1024 * 1024 {
            self.masks.clear();
            self.mask_bytes = 0;
        }
        self.mask_bytes += bytes;
        self.masks.insert(key, bitmap.clone());
        Ok(bitmap)
    }
}

fn shape(
    fonts: &mut FontSystem,
    text: &str,
    style: &Typography,
    constraint: Constraint,
) -> Result<Shaped, EngineError> {
    let (wrap, width) = match constraint {
        Constraint::MaxContent => (Wrap::None, None),
        Constraint::MinContent => (Wrap::Word, Some(1.)),
        Constraint::Wrap(width) => (Wrap::WordOrGlyph, Some(width.max(1) as f32)),
    };
    let alignment = match style.align {
        TextAlign::Start | TextAlign::End if style.direction.is_some() => {
            let right = style
                .direction
                .is_some_and(forma_model::LayoutDirection::is_rtl)
                != (style.align == TextAlign::End);
            Some(if right { Align::Right } else { Align::Left })
        }
        TextAlign::Start => None,
        TextAlign::Center => Some(Align::Center),
        TextAlign::End => Some(Align::End),
        TextAlign::Justify => Some(Align::Justified),
    };
    let attrs = Attrs::new()
        .family(match &style.font {
            forma_model::Font::Baked {
                family: Some(name), ..
            } => Family::Name(name.as_str()),
            _ => Family::SansSerif,
        })
        .weight(Weight(style.weight))
        .style(if style.italic {
            cosmic_text::Style::Italic
        } else {
            cosmic_text::Style::Normal
        })
        .letter_spacing(f32::from(style.tracking) / f32::from(style.size));
    let metrics = Metrics::new(f32::from(style.size), f32::from(style.line_height));
    let mut buffer = Buffer::new_empty(metrics);
    buffer.set_wrap(wrap);
    let limit = if matches!(constraint, Constraint::Wrap(_)) {
        style.max_lines
    } else {
        None
    };
    let height = limit.map(|count| (f32::from(count) + 1.) * metrics.line_height);
    buffer.set_size(width, height);
    if let Some(count) = limit {
        let lines = EllipsizeHeightLimit::Lines(usize::from(count));
        buffer.set_ellipsize(Ellipsize::End(lines));
    }
    buffer.set_text(text, &attrs, Shaping::Advanced, alignment);
    buffer.shape_until_scroll(fonts, false);
    let mut runs = buffer.layout_runs();
    let mut lines = runs
        .by_ref()
        .take(limit.map_or(usize::MAX, usize::from))
        .map(|run| Line::from_run(&run))
        .collect::<Result<Vec<_>, _>>()?;
    if runs.next().is_some()
        && let Some(last) = lines.last_mut()
        && !last.truncated
    {
        last.text.truncate(last.text.trim_end().len());
        last.text.push('…');
        buffer.set_wrap(Wrap::None);
        buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)));
        buffer.set_text(&last.text, &attrs, Shaping::Advanced, alignment);
        buffer.shape_until_scroll(fonts, false);
        let run = buffer
            .layout_runs()
            .next()
            .ok_or_else(|| EngineError::Layout("ellipsis exceeds available width".into()))?;
        let mut cut = Line::from_run(&run)?;
        cut.bounds.top = last.bounds.top;
        cut.baseline += last.bounds.top;
        cut.truncated = true;
        *last = cut;
    }
    if let (Some(width), Some(last)) = (width, lines.last())
        && last.truncated
        && last.bounds.width > width as i32
    {
        return Err(EngineError::Layout(
            "ellipsis exceeds available width".into(),
        ));
    }
    let width = lines
        .iter()
        .map(|line| line.bounds.width)
        .max()
        .unwrap_or(0);
    let height = lines
        .last()
        .map_or_else(|| i32::from(style.line_height), |line| line.bounds.bottom());
    Ok(Shaped {
        lines,
        width,
        height,
    })
}
