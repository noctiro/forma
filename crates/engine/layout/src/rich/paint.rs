//! Project measured text into visible drawing operations and inspection lines.
//! Build-only charset samples stay separate from the visible content.
use super::{Atom, Layout, Line, layout, span_style};
use crate::{Engine, arrange::offset};
use forma_model::{Align, EngineError, Font, Rect, RichText, TextAlign, TextRun, Typography};
use forma_projection::{
    Constraint, DrawOp, PreparedLine, Primitive, Projection, TextLine, native_metrics,
};

pub(crate) struct TextBox {
    pub(crate) node: usize,
    pub(crate) bounds: Rect,
    pub(crate) clip: Rect,
    pub(crate) justify: Align,
}

impl TextBox {
    pub(crate) fn paint(
        self,
        engine: &Engine<'_>,
        rich: &RichText,
        style: &Typography,
        out: &mut Projection,
    ) -> Result<(), EngineError> {
        self.preload(engine, rich, style, &mut out.preload)?;
        let content = layout(engine, rich, style, Constraint::Wrap(self.bounds.width))?;
        let slack = (self.bounds.height - content.measure().height).max(0);
        let mut top = self.bounds.top + offset(self.justify, slack);
        match content {
            Layout::Paragraph { paragraph, color } => {
                for line in &paragraph.lines {
                    self.baked(out, line, self.bounds.left, top, color);
                }
            }
            Layout::Inline { atoms, lines } => {
                for line in lines {
                    self.inline(out, &atoms[line.range.clone()], &line, top, style.align)?;
                    top += line.height;
                }
            }
        }
        Ok(())
    }

    fn preload(
        &self,
        engine: &Engine<'_>,
        rich: &RichText,
        base: &Typography,
        preload: &mut Vec<Primitive>,
    ) -> Result<(), EngineError> {
        let Ok(provider) = engine.text() else {
            return Ok(());
        };
        if !provider.prepares_assets() {
            return Ok(());
        }
        if let Some(alternatives) = &rich.alternatives {
            for &text in &alternatives.literals {
                let mut inline = base.clone();
                inline.direction = Some(forma_model::LayoutDirection::Ltr);
                inline.align = TextAlign::Start;
                for style in [base, &inline] {
                    provider.paragraph(text, style, Constraint::MinContent)?;
                    let natural = provider
                        .paragraph(text, style, Constraint::MaxContent)?
                        .width
                        .max(1);
                    for width in [self.bounds.width, natural] {
                        let paragraph = provider.paragraph(text, style, Constraint::Wrap(width))?;
                        let top = self.bounds.top
                            + offset(self.justify, (self.bounds.height - paragraph.height).max(0));
                        for line in &paragraph.lines {
                            let mut item = self.text_run(line, self.bounds.left, top, 0xffffff);
                            // An auto-sized label may grow when a different branch is selected.
                            // Collect the whole run rather than clipping to the sampled value.
                            if width == natural {
                                item.clip = item.bounds;
                            }
                            preload.push(item);
                        }
                    }
                }
            }
        }
        let extra = rich
            .alternatives
            .as_ref()
            .and_then(|r| r.alphabet)
            .map(|alphabet| {
                forma_model::TextSpan::new("").font(base.font.clone().with_charset(alphabet))
            });
        for span in rich
            .runs
            .iter()
            .filter_map(|r| match r {
                TextRun::Span(s) => Some(s),
                TextRun::Image(_) => None,
            })
            .chain(extra.as_ref())
        {
            let mut style = span_style(base, span);
            let Font::Baked {
                charset: Some(allowed),
                ..
            } = &style.font
            else {
                continue;
            };
            style.direction = Some(forma_model::LayoutDirection::Ltr);
            style.align = TextAlign::Start;
            let cell = Constraint::Wrap(i32::from(style.size) * 2);
            let color = span.color.unwrap_or(0xffffff);
            for letter in allowed.chars() {
                let mut buf = [0_u8; 4];
                let paragraph = provider.paragraph(letter.encode_utf8(&mut buf), &style, cell)?;
                if paragraph.width <= self.bounds.width {
                    for line in &paragraph.lines {
                        let top = self.bounds.top
                            + offset(self.justify, (self.bounds.height - paragraph.height).max(0));
                        preload.push(self.text_run(line, self.clip.left, top, color));
                    }
                }
            }
        }
        Ok(())
    }

    fn primitive(&self, bounds: Rect, op: DrawOp) -> Primitive {
        Primitive {
            scope: None,
            unsupported: None,
            local_clip: false,
            options: Default::default(),
            node: self.node,
            bounds,
            clip: self.clip,
            op,
        }
    }

    fn text_run(&self, line: &PreparedLine, left: i32, top: i32, color: u32) -> Primitive {
        let bounds = Rect {
            left: left + line.bounds.left,
            top: top + line.bounds.top,
            ..line.bounds
        };
        self.primitive(
            bounds,
            DrawOp::TextRun {
                id: line.id,
                alpha: line.alpha.clone(),
                color,
            },
        )
    }

    fn baked(&self, out: &mut Projection, line: &PreparedLine, left: i32, top: i32, color: u32) {
        let run = self.text_run(line, left, top, color);
        if run.bounds.intersect(self.clip).is_none() {
            return;
        }
        out.layout.lines.push(TextLine {
            node: self.node,
            text: line.text.clone(),
            bounds: run.bounds,
            baseline: top + line.baseline,
            rtl: line.rtl,
            truncated: line.truncated,
        });
        out.display_list.push(run);
    }

    fn inline(
        &self,
        out: &mut Projection,
        atoms: &[Atom<'_>],
        line: &Line,
        top: i32,
        align: TextAlign,
    ) -> Result<(), EngineError> {
        let slack = (self.bounds.width - line.width).max(0);
        let left = self.bounds.left
            + match align {
                TextAlign::Center => slack / 2,
                TextAlign::End if !line.rtl => slack,
                TextAlign::Start if line.rtl => slack,
                TextAlign::End | TextAlign::Start | TextAlign::Justify => 0,
            };
        let mut pen = native_metrics::TextAdvance::pixels(left);
        let baseline = top + line.baseline;
        let mut rest = atoms;
        while let Some((atom, tail)) = rest.split_first() {
            let left = pen.floor();
            let y = baseline - atom.baseline();
            rest = tail;
            match atom {
                Atom::NativeGlyph { ch, width, style } => {
                    let mut text = String::from(*ch);
                    let mut width = *width;
                    while let [
                        Atom::NativeGlyph {
                            ch,
                            width: advance,
                            style: next,
                        },
                        tail @ ..,
                    ] = rest
                        && next == style
                    {
                        text.push(*ch);
                        width += *advance;
                        rest = tail;
                    }
                    let phase = pen.fraction();
                    pen += width;
                    let bounds = Rect::new(left, y, pen.ceil() - left, native_metrics::LINE_HEIGHT);
                    if bounds.intersect(self.clip).is_none() {
                        continue;
                    }
                    out.layout.lines.push(TextLine {
                        node: self.node,
                        text: text.clone(),
                        bounds,
                        baseline,
                        rtl: line.rtl,
                        truncated: false,
                    });
                    out.display_list.push(self.primitive(
                        bounds,
                        DrawOp::NativeText {
                            phase,
                            text,
                            color: style.color,
                            uniform: style.uniform,
                            bold: style.bold,
                            italic: style.italic,
                            underline: style.underline,
                            strikethrough: style.strikethrough,
                        },
                    ));
                }
                Atom::BakedGlyph { para, color, .. } | Atom::BakedBlock { para, color } => {
                    for part in &para.lines {
                        self.baked(out, part, pen.round(), y, *color);
                    }
                    pen += native_metrics::TextAdvance::pixels(para.width);
                }
                Atom::Image(i, _) => {
                    let [w, h] = i.dimensions.map(i32::from);
                    crate::pass::paint::project_image(
                        out,
                        self.node,
                        Rect::new(pen.round(), y, w, h),
                        self.clip,
                        &i.image,
                    )?;
                    pen += native_metrics::TextAdvance::pixels(w + i32::from(i.gap));
                }
                Atom::Newline => {}
            }
        }
        Ok(())
    }
}
