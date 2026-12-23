//! A viewport shift wraps the first and last text runs. A native object
//! needs a separate spacing run so its own object fields stay intact.
use crate::text;
use forma::{drawing::RunFont, projection::SmolStr};
use forma_render::{Anchor, ComponentSize, GlyphRun, spacing, viewport_offset};
use pumpkin_nbt::serializer::NbtWriteHelper;
use std::sync::OnceLock;

struct Shift {
    lead: GlyphRun,
    trail: GlyphRun,
    glyphs: usize,
}

impl Shift {
    fn for_anchor(anchor: Anchor) -> &'static Self {
        // The offsets are immutable protocol constants, independent of the
        // resource pack, player and runtime. Build each pair at most once.
        static SHIFTS: [OnceLock<Shift>; Anchor::Right as usize + 1] =
            [const { OnceLock::new() }; Anchor::Right as usize + 1];
        SHIFTS[anchor as usize].get_or_init(|| {
            let offset = |dx| spacing(dx).map(|(c, _)| c).collect::<SmolStr>();
            let dx = viewport_offset(anchor);
            let lead = offset(dx);
            let trail = offset(-dx);
            Self {
                glyphs: lead.chars().count() + trail.chars().count(),
                lead: GlyphRun::text(lead, 0xffffff, RunFont::Ui),
                trail: GlyphRun::text(trail, 0xffffff, RunFont::Ui),
            }
        })
    }
}

// The underlying glyph run supplies the style. Each slice is borrowed
// either from the frame or from the immutable spacing runs above.
#[derive(Clone, Copy)]
pub(super) struct Run<'a> {
    run: &'a GlyphRun,
    before: &'a str,
    after: &'a str,
}

impl<'a> Run<'a> {
    fn plain(run: &'a GlyphRun) -> Self {
        Self {
            run,
            before: "",
            after: "",
        }
    }

    fn write(self, out: &mut impl NbtWriteHelper) -> pumpkin_nbt::serializer::Result<()> {
        if let Some(value) = self.run.as_text() {
            return text::write_text_run(self.run, [self.before, value, self.after], out);
        }
        text::write_runs([self.run], out)
    }

    fn bytes(self, text: &'a str) -> impl Iterator<Item = u8> {
        self.before
            .bytes()
            .chain(text.bytes())
            .chain(self.after.bytes())
    }
}

impl PartialEq for Run<'_> {
    fn eq(&self, other: &Self) -> bool {
        if self.before == other.before && self.after == other.after {
            return self.run == other.run;
        }
        let (Some(a), Some(b)) = (self.run.as_text(), other.run.as_text()) else {
            return false;
        };
        self.run.font == other.run.font
            && self.run.color == other.run.color
            && self.run.style() == other.run.style()
            && self.bytes(a).eq(other.bytes(b))
    }
}

pub(super) struct Runs<'a> {
    first: Option<Run<'a>>,
    middle: &'a [GlyphRun],
    last: Option<Run<'a>>,
    pub offset_glyphs: usize,
}

impl<'a> Runs<'a> {
    pub fn new(runs: &'a [GlyphRun], anchor: Option<Anchor>) -> Self {
        let mut parts = Self {
            first: None,
            middle: runs,
            last: None,
            offset_glyphs: 0,
        };
        let (Some(anchor), Some((head, rest))) = (anchor, runs.split_first()) else {
            return parts;
        };
        if viewport_offset(anchor) == 0 {
            return parts;
        }
        let shift = Shift::for_anchor(anchor);
        parts.offset_glyphs = shift.glyphs;
        let can_join = |r: &GlyphRun| r.as_text().is_some() && r.style() == Default::default();
        let mut first = if can_join(head) {
            parts.middle = rest;
            Run {
                before: shift.lead.as_text().unwrap_or_default(),
                ..Run::plain(head)
            }
        } else {
            Run::plain(&shift.lead)
        };
        let trail = shift.trail.as_text().unwrap_or_default();
        if let Some((tail, rest)) = parts.middle.split_last() {
            parts.last = Some(if can_join(tail) {
                parts.middle = rest;
                Run {
                    after: trail,
                    ..Run::plain(tail)
                }
            } else {
                Run::plain(&shift.trail)
            });
        } else {
            first.after = trail;
        }
        parts.first = Some(first);
        parts
    }

    pub fn size(&self) -> ComponentSize {
        let mut size = ComponentSize::of(self.middle);
        for edge in self.first.iter().chain(&self.last) {
            size.append(ComponentSize::of([edge.run]));
            size.append_text(edge.before);
            size.append_text(edge.after);
        }
        size
    }

    pub fn write(&self, out: &mut impl NbtWriteHelper) -> pumpkin_nbt::serializer::Result<()> {
        if let Some(edge) = self.first {
            edge.write(out)?;
        }
        text::write_runs(self.middle, out)?;
        if let Some(edge) = self.last {
            edge.write(out)?;
        }
        Ok(())
    }

    pub fn iter(self) -> impl Iterator<Item = Run<'a>> {
        self.first
            .into_iter()
            .chain(self.middle.iter().map(Run::plain))
            .chain(self.last)
    }
}
