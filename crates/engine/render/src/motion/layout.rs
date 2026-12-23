//! Layout transitions for retained frame hosts.
use super::{Interpolate, Motion};
use crate::FramePatch;
use forma_model::{Affine2, EngineError, Rect};
use forma_projection::BoxInfo;
use std::time::Duration;

/// A transition between resolved boxes, possibly in different views.
/// Use an untransformed, center-pivoted dynamic layer for the destination.
/// The source frame can be released immediately after matching.
#[derive(Debug, Clone)]
#[must_use]
pub struct LayoutMotion {
    key: String,
    from: Rect,
    to: Rect,
    motion: Motion,
}

impl LayoutMotion {
    /// Match a retained element by its resolved key in both frames.
    pub fn between(old: &[BoxInfo], new: &[BoxInfo], key: &str, motion: Motion) -> Option<Self> {
        Self::shared(old, key, new, key, motion)
    }

    /// Match different keys across two frames in the same coordinate system.
    /// Missing or collapsed boxes have no transition.
    pub fn shared(
        old: &[BoxInfo],
        source: &str,
        new: &[BoxInfo],
        destination: &str,
        motion: Motion,
    ) -> Option<Self> {
        let find = |boxes: &[BoxInfo], key: &str| {
            boxes
                .iter()
                .find(|b| b.key == key)
                .map(|b| b.bounds)
                .filter(|r| r.width > 0 && r.height > 0)
        };
        let from = find(old, source)?;
        let to = find(new, destination)?;
        (from != to && motion.duration_ms != 0).then(|| Self {
            key: destination.to_owned(),
            from,
            to,
            motion,
        })
    }

    /// Append a transform to a destination frame patch. Returns true while more frames are needed.
    /// Apply the last patch too, so the destination returns to its original geometry.
    ///
    /// # Errors
    /// Rejects transforms outside the renderer's numeric range.
    pub fn sample(
        &self,
        patch: FramePatch,
        elapsed: Duration,
        reduced: bool,
    ) -> Result<(FramePatch, bool), EngineError> {
        let duration = Duration::from_millis(self.motion.duration_ms.into());
        let running = !reduced && elapsed < duration;
        let transform = if running {
            let t = self
                .motion
                .easing
                .apply(elapsed.as_secs_f64() / duration.as_secs_f64());
            let axis = |a: i32, size: i32, b: i32, target: i32| {
                let scale = (f64::from(size) / f64::from(target)).mix(1., t).max(0.);
                let offset = (f64::from(a) - f64::from(b)
                    + (f64::from(size) - f64::from(target)) * 0.5)
                    * (1. - t);
                (scale, offset)
            };
            let (sx, x) = axis(self.from.left, self.from.width, self.to.left, self.to.width);
            let (sy, y) = axis(self.from.top, self.from.height, self.to.top, self.to.height);
            Affine2::try_from([sx, 0., 0., sy, x, y])?
        } else {
            Affine2::IDENTITY
        };
        Ok((patch.transform(&self.key, transform), running))
    }
}

#[test]
fn shared_geometry_updates_hit_bounds_and_settles() {
    use crate::{Atlas, CanvasFrame, Engine};
    use forma_model::Node;
    let mut atlas = Atlas::default();
    let mut frame = |key: &str, x, w| {
        CanvasFrame::compile(
            &Engine::default(),
            &mut atlas,
            Node::stack("root").child(
                Node::new(key)
                    .at(x, 10)
                    .size(w, 20)
                    .bg_rgb(0x778899)
                    .on_click(1)
                    .dynamic(),
            ),
        )
        .unwrap()
    };
    let old = frame("thumb", 10, 20u16);
    let next = frame("hero", 90, 40u16);
    let motion = LayoutMotion::shared(
        &old.layout_boxes(),
        "thumb",
        &next.layout_boxes(),
        "hero",
        Motion::ease_out_ms(200),
    )
    .unwrap();
    let (patch, running) = motion
        .sample(FramePatch::default(), Duration::ZERO, false)
        .unwrap();
    assert!(running);
    let first = next.patched(atlas.index(), patch).unwrap();
    assert_eq!(first.layout_boxes()[1].bounds, old.layout_boxes()[1].bounds);
    let (patch, running) = motion
        .sample(FramePatch::default(), Duration::from_millis(200), false)
        .unwrap();
    assert!(!running);
    let last = first.patched(atlas.index(), patch).unwrap();
    assert!(last.same_input_map(&next));
    assert_eq!(last.layout_boxes(), next.layout_boxes());
}
