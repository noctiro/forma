//! Project a final, unobscured value layer into a short client-side segment.
//! The cached host frame remains usable for input, fallback and subsequent edits.
use super::CanvasFrame;
use crate::{DisplayList, FramePatch, GlyphRun, motion::Tracks};
use forma_assets::{GlyphIndex, RunFont, positioning};
use forma_model::{Node, ValuePaint, ValueShape};
use forma_projection::BoxInfo;
use std::{sync::Arc, time::Duration};

fn terminal(mut node: &Node, boxes: &[BoxInfo]) -> Option<ValuePaint> {
    loop {
        if node
            .transition
            .as_ref()
            .is_some_and(|s| s.interpolation == forma_model::Interpolation::Host || s.reduced)
            || !node.variants.is_empty()
            || node.scroll.is_some()
            || !node.foregrounds.is_empty()
            || node.layer.is_some_and(|l| {
                !l.visible || l.opacity != 255 || l.transform != forma_model::Affine2::IDENTITY
            })
            || node.children.iter().any(|c| c.style.z_layer.is_some())
        {
            return None;
        }
        let Some(last) = node.children.last() else {
            break;
        };
        node = last;
    }
    let spec = node.transition.as_ref()?;
    let forma_model::ValueBinding {
        paint: Some(target),
        progress,
    } = **spec.value.as_ref()?
    else {
        return None;
    };
    if !progress.timed()
        || spec.reduced
        || node.action.is_some()
        || node.paint.is_some()
        || node.draws.len() > 1
    {
        return None;
    }
    let info = boxes.last().filter(|b| b.key == node.key)?;
    let content = node.style.content_rect(info.bounds);
    let mut paint = target.resolve(content.width, content.height);
    let rect = &mut paint.bounds;
    rect.left = rect.left.checked_add(content.left)?;
    rect.top = rect.top.checked_add(content.top)?;
    let canvas = positioning::Material::default().clip;
    let visible = canvas.intersect(info.clip)?.intersect(content)?;
    if visible.intersect(*rect) != Some(*rect) {
        return None;
    }
    if let ValueShape::Offset([x, y]) = paint.shape {
        let mut end = *rect;
        end.left += i32::from(x);
        end.top += i32::from(y);
        if visible.intersect(end) != Some(end) {
            return None;
        }
    }
    Some(paint)
}
pub(super) fn collect(
    transaction: &mut forma_assets::GlyphTransaction<'_>,
    tree: &Node,
    boxes: &[BoxInfo],
) {
    if let Some(paint) = terminal(tree, boxes) {
        transaction.value_template(paint)
    }
}

impl<A: Clone> CanvasFrame<A> {
    /// Build a presentation-only frame for an eligible clock. Keep the host frame
    /// for subsequent patches. The delay is the next required calibration.
    pub fn client_segment(
        &self,
        index: &GlyphIndex,
        tree: &Node,
        tracks: &Tracks,
        now: Duration,
        tick: u16,
    ) -> Option<(Self, Duration)> {
        if self.motion.reduced
            || self.motion.interpolation == forma_model::Interpolation::Host
            || !self.targets.hits.is_empty()
        {
            return None;
        }
        let paint = terminal(tree, &self.boxes)?;
        let code = index.value_template(paint)?;
        let key = &self.boxes.last()?.key;
        let (from, to, ticks) = tracks.segment(key, now)?;
        let (pen, bits) = positioning::value_segment(tick, ticks, from, to)?;
        let mut next = self
            .patched(
                index,
                FramePatch::default().redraw(key, DisplayList::default()),
            )
            .ok()?;
        let stream = Arc::make_mut(&mut next.stream);
        if stream.advance != 0 {
            return None;
        }
        let text: String = positioning::spacing(pen)
            .map(|p| p.0)
            .chain([code])
            .chain(positioning::spacing(-pen - 3).map(|p| p.0))
            .collect();
        stream.glyphs += text.chars().count();
        stream.runs.push(GlyphRun::text(text, bits, RunFont::Ui));
        stream.bytes = stream.component_bytes();
        if stream.glyphs > self.budget.glyphs || stream.bytes > self.budget.component_bytes {
            return None;
        }
        Some((next, Duration::from_millis(50 * u64::from(ticks.min(10)))))
    }
}

#[test]
fn active_clock_uses_a_bounded_segment_then_restores_static_ink() {
    use crate::{Anchor, Atlas, Engine, HudPlacement};
    use forma_model::{Progress, Rect};
    let t = Duration::from_millis;
    let paint = ValuePaint {
        color: 0xf6f7f8,
        bounds: Rect::new(0, 0, 148, 2),
        shape: ValueShape::Bar {
            radius: 0,
            reverse: false,
        },
    };
    let root = HudPlacement {
        anchor: Anchor::BottomLeft,
        margin: 10,
        ..Default::default()
    }
    .place(
        Node::stack("strip").size(232, 76).child(
            Node::new("fill")
                .size(148, 2)
                .at(60, 56)
                .value_paint(paint, Progress::playback(t(0), t(24000))),
        ),
    )
    .unwrap();
    let tracks = Tracks::default().retarget(&root, t(0), false).unwrap();
    let mut atlas = Atlas::default();
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, root.clone()).unwrap();
    let index = atlas.index();
    let (window, delay) = frame
        .client_segment(index, &root, &tracks, t(0), 23999)
        .expect("accelerated segment");
    let host = root.clone().interpolation(forma_model::Interpolation::Host);
    assert!(
        frame
            .client_segment(index, &host, &tracks, t(0), 0)
            .is_none()
    );
    assert!(
        frame
            .client_segment(index, &root, &tracks, t(23951), 0)
            .is_none()
    );
    assert_eq!(delay, t(500));
    assert_eq!(window.stream().advance, 0);
    assert_ne!(window.stream(), frame.stream());
    let end = frame
        .patched(index, tracks.patch(t(24000)).unwrap().unwrap())
        .unwrap();
    assert_ne!(end.stream(), frame.stream());
    assert!(
        end.client_segment(index, &root, &tracks, t(24000), 479)
            .is_none()
    );
}

#[test]
fn reduced_countdown_survives_redraw_and_stops_at_zero() {
    use forma_model::{Progress, Rect};
    let ms = Duration::from_millis;
    let mut root: Node = Node::new("timer").size(100, 4).value_paint(
        ValuePaint {
            color: 0xffffff,
            bounds: Rect::new(0, 0, 100, 4),
            shape: ValueShape::Bar {
                radius: 0,
                reverse: false,
            },
        },
        Progress::countdown(ms(2000), ms(2000)),
    );
    root.reduce_motion();
    let tracks = Tracks::default()
        .retarget(&root, ms(250), true)
        .unwrap()
        .retarget(&root, ms(750), true)
        .unwrap();
    assert_eq!(tracks.next_change(ms(750)), Some(ms(1000)));
    assert_eq!(tracks.next_change(ms(2100)), Some(ms(150)));
    assert!(tracks.segment("timer", ms(750)).is_none());
    tracks.sample(&mut root, ms(1250)).unwrap();
    assert_eq!(root.draws[0].bounds.width, 50);
    tracks.sample(&mut root, ms(2250)).unwrap();
    assert!(tracks.retains_sample());
    assert!(!tracks.playing(ms(2250)));
    assert!(
        matches!(&root.draws[0].paint, forma_model::Paint::Image(spec) if matches!(spec.source(),forma_model::ImageSource::Vector(graphic) if graphic.commands.is_empty()))
    );
}

#[test]
fn content_relative_values_replay_against_the_measured_box_and_fixed_paints_stay_local() {
    use crate::{Atlas, Engine};
    use forma_model::{Progress, Rect, ValueTarget};
    let ms = Duration::from_millis;
    let color = 0xee5522;
    let bar = ValueShape::Bar {
        radius: 2,
        reverse: true,
    };
    let fixed = ValuePaint {
        bounds: Rect::new(2, 1, 37, 6),
        color,
        shape: bar,
    };
    for (target, expected) in [
        (
            ValueTarget::Content { shape: bar, color },
            Rect::new(14, 24, 96, 16),
        ),
        (
            ValueTarget::Content {
                shape: ValueShape::Ring(3),
                color,
            },
            Rect::new(54, 24, 16, 16),
        ),
        (ValueTarget::Fixed(fixed), Rect::new(16, 25, 37, 6)),
    ] {
        let mut tree: Node = Node::stack("root").child(
            Node::new("meter")
                .at(10, 20)
                .size(104, 24)
                .padding(4)
                .value_target(target, Progress::playback(ms(0), ms(1000))),
        );
        let engine = Engine::default();
        let mut atlas = Atlas::default();
        let initial = CanvasFrame::compile(&engine, &mut atlas, tree.clone()).unwrap();
        let paint = terminal(&tree, &initial.layout_boxes()).unwrap();
        assert_eq!(paint.bounds, expected);
        let tracks = Tracks::default().retarget(&tree, ms(0), false).unwrap();
        tracks.sample(&mut tree, ms(500)).unwrap();
        let full = CanvasFrame::compile(&engine, &mut atlas, tree).unwrap();
        let patched = initial
            .patched(atlas.index(), tracks.patch(ms(500)).unwrap().unwrap())
            .unwrap();
        assert_eq!(patched.stream(), full.stream());
        assert_eq!(patched.layout_boxes(), full.layout_boxes());
    }
}
