//! Measure and paint from the same paragraph or wrapped inline content.
mod bidi;
mod lines;
mod paint;

use crate::{Engine, Measure};
use forma_model::{EngineError, Font, RichText, TextRun, TextSpan, Typography};
use forma_projection::{Constraint, Paragraph};
use lines::{Atom, Line};
pub(super) use paint::TextBox;
use std::sync::Arc;

fn span_style(base: &Typography, span: &TextSpan) -> Typography {
    Typography {
        font: span.font.clone().unwrap_or_else(|| base.font.clone()),
        size: span.size.unwrap_or(base.size),
        line_height: if let Some(size) = span.size {
            size.saturating_add(4)
        } else {
            base.line_height
        },
        weight: span.weight.unwrap_or_else(|| {
            if span.bold {
                base.weight.max(700)
            } else {
                base.weight
            }
        }),
        italic: span.italic || base.italic,
        underline: span.underline || base.underline,
        strikethrough: span.strikethrough || base.strikethrough,
        tracking: base.tracking,
        direction: base.direction,
        align: base.align,
        max_lines: base.max_lines,
    }
}

enum Layout<'a> {
    Paragraph {
        paragraph: Arc<Paragraph>,
        color: u32,
    },
    Inline {
        atoms: Vec<Atom<'a>>,
        lines: Vec<Line>,
    },
}

impl Layout<'_> {
    fn measure(&self) -> Measure {
        match self {
            Self::Paragraph { paragraph, .. } => Measure {
                width: paragraph.width,
                height: paragraph.height,
                baseline: paragraph.baseline,
            },
            Self::Inline { lines, .. } => Measure {
                width: lines.iter().map(|line| line.width).max().unwrap_or(0),
                height: lines.iter().map(|line| line.height).sum(),
                baseline: lines.first().map(|line| line.baseline),
            },
        }
    }
}

fn layout<'a>(
    engine: &Engine<'_>,
    rich: &'a RichText,
    base: &Typography,
    constraint: Constraint,
) -> Result<Layout<'a>, EngineError> {
    if base.max_lines == Some(0) {
        return Err(EngineError::Layout("invalid font metrics".into()));
    }
    // Let the shaping provider handle alignment and line breaking for an
    // entire paragraph. Mixed runs share a baseline set by the inline layout.
    if let [TextRun::Span(span)] = rich.runs.as_slice() {
        let style = span_style(base, span);
        if matches!(style.font, Font::Baked { charset: None, .. }) {
            return Ok(Layout::Paragraph {
                paragraph: engine.text()?.paragraph(&span.text, &style, constraint)?,
                color: span.color.unwrap_or(0xffffff),
            });
        }
    }
    lines::layout(engine, rich, base, constraint)
}

pub(super) fn measure(
    engine: &Engine<'_>,
    rich: &RichText,
    style: &Typography,
    constraint: Constraint,
) -> Result<Measure, EngineError> {
    Ok(layout(engine, rich, style, constraint)?.measure())
}
