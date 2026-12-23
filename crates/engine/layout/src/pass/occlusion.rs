//! Find potential blockers in the active modal without changing paint order.
use super::compose::HitArea;
use forma_model::Rect;
use forma_projection::{HitSource, LayerState};
use std::ops::Index;

struct Entry {
    paint: usize,
    clip: Rect,
    max_end: i32,
}

/// Sort clips along the axis on which their origins are spread furthest.
/// The running maximum keeps long intervals that start before shorter ones.
pub(super) struct Occlusion {
    entries: Vec<Entry>,
    horizontal: bool,
    pub(super) candidates: usize,
}

impl Occlusion {
    pub(super) fn new(
        sources: &[HitSource],
        modal: Option<usize>,
        layers: Option<&(impl Index<usize, Output = LayerState> + ?Sized)>,
    ) -> Self {
        let mut entries = Vec::with_capacity(sources.len());
        let mut candidates = 0;
        let (mut left, mut top) = (i32::MAX, i32::MAX);
        let (mut right, mut bottom) = (i32::MIN, i32::MIN);
        for (paint, source) in sources.iter().enumerate() {
            let clip = HitArea::new(source, layers).clip;
            if source.id.is_none() || source.modal != modal || clip.width <= 0 || clip.height <= 0 {
                continue;
            }
            candidates += usize::from(source.is_actionable() || source.has_tooltip);
            left = left.min(clip.left);
            right = right.max(clip.left);
            top = top.min(clip.top);
            bottom = bottom.max(clip.top);
            entries.push(Entry {
                paint,
                clip,
                max_end: i32::MIN,
            });
        }
        let horizontal = right.saturating_sub(left) > bottom.saturating_sub(top);
        entries.sort_unstable_by_key(|entry| start(entry.clip, horizontal));
        let mut end = i32::MIN;
        for entry in &mut entries {
            end = end.max(limit(entry.clip, horizontal));
            entry.max_end = end;
        }
        Self {
            entries,
            horizontal,
            candidates,
        }
    }

    pub(super) fn above(&self, paint: usize, clip: Rect) -> impl Iterator<Item = usize> + '_ {
        let low = start(clip, self.horizontal);
        let high = limit(clip, self.horizontal);
        let end = self
            .entries
            .partition_point(|entry| start(entry.clip, self.horizontal) < high);
        self.entries[..end]
            .iter()
            .rev()
            .take_while(move |entry| entry.max_end > low)
            .filter(move |entry| entry.paint > paint && entry.clip.intersect(clip).is_some())
            .map(|entry| entry.paint)
    }
}

fn start(clip: Rect, horizontal: bool) -> i32 {
    if horizontal { clip.left } else { clip.top }
}

fn limit(clip: Rect, horizontal: bool) -> i32 {
    if horizontal {
        clip.right()
    } else {
        clip.bottom()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;
    use forma_model::{ActionId, Node, Profile};

    #[test]
    fn indexed_blockers_match_paint_order_scan_on_both_axes() {
        let view = Node::new("button").size(32, 32).on_click(ActionId(0));
        let projection = Engine::default()
            .project(&view, Profile::new(40, 40))
            .unwrap();
        let mut sources = vec![projection.sources[0].clone(); 257];
        for horizontal in [true, false] {
            for (i, source) in sources.iter_mut().enumerate() {
                let x = (i as i32 * 97) % 400 - 200;
                let y = (i as i32 * 53) % 60 - 30;
                let width = if i % 19 == 0 { 400 } else { i as i32 % 27 };
                let height = i as i32 % 13;
                source.area.clip = if horizontal {
                    Rect::new(x, y, width, height)
                } else {
                    Rect::new(y, x, height, width)
                };
                source.modal = (i % 3 == 0).then_some(4);
            }
            for modal in [None, Some(4), Some(7)] {
                let index = Occlusion::new(&sources, modal, None::<&[LayerState]>);
                for (paint, source) in sources.iter().enumerate() {
                    let clip = source.area.clip;
                    let mut found: Vec<_> = index.above(paint, clip).collect();
                    found.sort_unstable();
                    let expected: Vec<_> = sources
                        .iter()
                        .enumerate()
                        .skip(paint + 1)
                        .filter(|(_, other)| {
                            other.modal == modal && other.area.clip.intersect(clip).is_some()
                        })
                        .map(|(id, _)| id)
                        .collect();
                    assert_eq!(found, expected);
                }
            }
        }
    }
}
