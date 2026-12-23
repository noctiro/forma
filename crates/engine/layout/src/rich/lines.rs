//! Store each inline atom once. Wrapped lines reference ranges in that buffer.
use super::{Layout, span_style};
use crate::Engine;
use forma_model::{EngineError, Font, RichText, TextAlign, TextRun, Typography};
use forma_projection::native_metrics::TextAdvance;
use forma_projection::{Constraint, Paragraph, native_metrics};
use std::{ops::Range, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct NativeStyle {
    pub(super) color: u32,
    pub(super) uniform: bool,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) underline: bool,
    pub(super) strikethrough: bool,
}

pub(super) enum Atom<'a> {
    NativeGlyph {
        ch: char,
        width: TextAdvance,
        style: NativeStyle,
    },
    BakedGlyph {
        ch: char,
        para: Arc<Paragraph>,
        color: u32,
    },
    BakedBlock {
        para: Arc<Paragraph>,
        color: u32,
    },
    Image(&'a forma_model::InlineImage, i32),
    Newline,
}

impl Atom<'_> {
    fn advance(&self) -> TextAdvance {
        match self {
            Self::NativeGlyph { width, .. } => *width,
            Self::BakedGlyph { para, .. } | Self::BakedBlock { para, .. } => {
                TextAdvance::pixels(para.width)
            }
            Self::Image(i, _) => TextAdvance::pixels(i32::from(i.dimensions[0]) + i32::from(i.gap)),
            Self::Newline => TextAdvance::default(),
        }
    }

    fn height(&self) -> i32 {
        match self {
            Self::Image(i, _) => i32::from(i.dimensions[1]),
            Self::NativeGlyph { .. } | Self::Newline => native_metrics::LINE_HEIGHT,
            Self::BakedGlyph { para, .. } | Self::BakedBlock { para, .. } => para.height.max(1),
        }
    }

    pub(super) fn baseline(&self) -> i32 {
        match self {
            Self::BakedGlyph { para, .. } | Self::BakedBlock { para, .. } => {
                para.baseline.unwrap_or(para.height).clamp(0, self.height())
            }
            Self::Image(_, baseline) => *baseline,
            Self::NativeGlyph { .. } | Self::Newline => native_metrics::BASELINE,
        }
    }

    fn is_space(&self) -> bool {
        matches!(
            self,
            Self::NativeGlyph { ch: ' ', .. } | Self::BakedGlyph { ch: ' ', .. }
        )
    }

    fn is_breakable(&self) -> bool {
        match self {
            Self::Image(..) | Self::Newline | Self::BakedBlock { .. } => true,
            Self::NativeGlyph { ch, .. } | Self::BakedGlyph { ch, .. } => {
                ch.is_whitespace() || (*ch as u32) >= 0x2e80
            }
        }
    }
}

fn tokenize<'a>(
    engine: &Engine<'_>,
    rich: &'a RichText,
    base: &Typography,
    constraint: Constraint,
) -> Result<Vec<Atom<'a>>, EngineError> {
    let mut atoms = Vec::new();
    for run in &rich.runs {
        match run {
            TextRun::Image(i) => {
                use forma_model::InlineAlign;
                let h = i32::from(i.dimensions[1]);
                let ascent = match i.alignment {
                    InlineAlign::Baseline => h,
                    InlineAlign::Center => (h + 5) / 2,
                    InlineAlign::Top => native_metrics::BASELINE,
                    InlineAlign::Bottom => h - 2,
                } + i32::from(i.offset);
                atoms.push(Atom::Image(i, ascent));
            }
            TextRun::Span(span) => {
                let color = span.color.unwrap_or(0xffffff) & 0xff_ffff;
                let mut typo = span_style(base, span);
                // Inline placement supplies the physical origin. A shaped block
                // must not add the available line slack a second time.
                typo.direction = Some(forma_model::LayoutDirection::Ltr);
                typo.align = TextAlign::Start;
                match &typo.font {
                    Font::Native | Font::Uniform => {
                        let uniform = typo.font.is_uniform();
                        let bold = span.bold || typo.weight >= 700;
                        let style = NativeStyle {
                            color,
                            uniform,
                            bold,
                            italic: typo.italic,
                            underline: typo.underline,
                            strikethrough: typo.strikethrough,
                        };
                        for ch in span.text.chars() {
                            if ch == '\n' {
                                atoms.push(Atom::Newline);
                            } else if let Some(ch) = native_metrics::sanitize(ch) {
                                atoms.push(Atom::NativeGlyph {
                                    ch,
                                    width: engine.native_fonts.glyph(ch, uniform).advance(bold),
                                    style,
                                });
                            }
                        }
                    }
                    Font::Baked {
                        charset: Some(allowed),
                        ..
                    } => {
                        let provider = engine.text()?;
                        let cell = i32::from(typo.size) * 2;
                        for ch in span.text.chars() {
                            if ch == '\n' {
                                atoms.push(Atom::Newline);
                                continue;
                            }
                            if !allowed.contains(ch) {
                                return Err(EngineError::MissingGlyph(ch.to_string()));
                            }
                            let mut buf = [0_u8; 4];
                            let para = provider.paragraph(
                                ch.encode_utf8(&mut buf),
                                &typo,
                                Constraint::Wrap(cell),
                            )?;
                            atoms.push(Atom::BakedGlyph { ch, para, color });
                        }
                    }
                    Font::Baked { charset: None, .. } => {
                        let provider = engine.text()?;
                        let para = provider.paragraph(&span.text, &typo, constraint)?;
                        atoms.push(Atom::BakedBlock { para, color });
                    }
                }
            }
        }
    }
    Ok(atoms)
}

pub(super) struct Line {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) baseline: i32,
    pub(super) range: Range<usize>,
    pub(super) rtl: bool,
}

impl Line {
    fn new(atoms: &[Atom<'_>], mut range: Range<usize>) -> Self {
        while atoms[range.clone()].last().is_some_and(Atom::is_space) {
            range.end -= 1;
        }
        if range.is_empty() {
            return Self {
                width: 0,
                height: native_metrics::LINE_HEIGHT,
                baseline: native_metrics::BASELINE,
                rtl: false,
                range,
            };
        }
        // The tallest ascent and deepest descent can come from different runs.
        let (mut width, mut baseline, mut descent) = (TextAdvance::default(), 0, 0);
        for atom in &atoms[range.clone()] {
            let ascent = atom.baseline();
            width += atom.advance();
            baseline = baseline.max(ascent);
            descent = descent.max(atom.height() - ascent);
        }
        Self {
            width: width.ceil(),
            height: baseline + descent,
            baseline,
            rtl: false,
            range,
        }
    }
}

pub(super) fn layout<'a>(
    engine: &Engine<'_>,
    rich: &'a RichText,
    base: &Typography,
    constraint: Constraint,
) -> Result<Layout<'a>, EngineError> {
    let mut atoms = tokenize(engine, rich, base, constraint)?;
    let wrap_limit = match constraint {
        Constraint::MaxContent => i32::MAX,
        Constraint::MinContent => 1,
        Constraint::Wrap(w) => w.max(1),
    };
    let breaks = if atoms
        .iter()
        .any(|a| matches!(a,Atom::NativeGlyph{ch,..}|Atom::BakedGlyph{ch,..} if !ch.is_ascii()))
    {
        Some(super::bidi::breaks(&atoms))
    } else {
        None
    };
    let max_lines = base.max_lines.map_or(usize::MAX, usize::from);
    let mut lines = Vec::new();
    let mut start = 0;
    let mut width = TextAdvance::default();
    let mut i = 0;
    while i < atoms.len() {
        let mut end = i + 1;
        if let Some(breaks) = &breaks {
            if !matches!(atoms[i], Atom::Newline) {
                while end < atoms.len() && !breaks[end] && !matches!(atoms[end], Atom::Newline) {
                    end += 1
                }
            }
        } else if !atoms[i].is_breakable() {
            while end < atoms.len() && !atoms[end].is_breakable() {
                end += 1;
            }
        }
        let word: TextAdvance = atoms[i..end].iter().map(Atom::advance).sum();
        let newline = matches!(atoms[i], Atom::Newline);
        if newline || (i > start && width + word > TextAdvance::pixels(wrap_limit)) {
            lines.push(Line::new(&atoms, start..i));
            if lines.len() == max_lines {
                start = i;
                break;
            }
            width = TextAdvance::default();
            if newline || atoms[i].is_space() {
                start = end;
                i = end;
                continue;
            }
            start = i;
        }
        width += word;
        i = end;
    }
    if start < i || lines.is_empty() {
        lines.push(Line::new(&atoms, start..i));
    }
    if matches!(constraint, Constraint::Wrap(_)) {
        for line in &mut lines {
            line.rtl = super::bidi::order(&mut atoms[line.range.clone()], base.direction);
        }
    }
    Ok(Layout::Inline { atoms, lines })
}
