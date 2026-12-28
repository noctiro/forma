use super::*;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
struct Step {
    path: Arc<[[f64; 3]]>,
    scale: f64,
    degrees: [f64; 3],
    motion: Motion,
    start: Duration,
}
/// A reusable program of relative transforms. Rotation amounts retain full turns.
#[derive(Clone, Debug, PartialEq)]
pub struct Animation3(Arc<[Step]>);

/// Translate in local coordinates.
pub fn translate_by(translation: [f64; 3]) -> Animation3 {
    Animation3(Arc::new([Step {
        path: Arc::from([[0.; 3], translation]),
        scale: 1.,
        degrees: [0.; 3],
        motion: Motion::new(),
        start: Duration::ZERO,
    }]))
}
/// Rotate in degrees, including additional full turns.
pub fn rotate_by(degrees: [f64; 3]) -> Animation3 {
    Animation3(Arc::new([Step {
        path: Arc::from([]),
        scale: 1.,
        degrees,
        motion: Motion::new(),
        start: Duration::ZERO,
    }]))
}
/// Interpolate local offsets, starting at the origin. Segments have equal duration.
pub fn follow_path(points: impl IntoIterator<Item = [f64; 3]>) -> Animation3 {
    let path = std::iter::once([0.; 3]).chain(points).collect::<Vec<_>>();
    Animation3(Arc::new([Step {
        path: path.into(),
        scale: 1.,
        degrees: [0.; 3],
        motion: Motion::new(),
        start: Duration::ZERO,
    }]))
}
/// Scale by a positive factor relative to the declared size.
pub fn scale_by(scale: f64) -> Animation3 {
    Animation3(Arc::new([Step {
        path: Arc::from([]),
        scale,
        degrees: [0.; 3],
        motion: Motion::new(),
        start: Duration::ZERO,
    }]))
}
/// Compose relative clips successively.
pub fn sequence(clips: impl IntoIterator<Item = Animation3>) -> Animation3 {
    arrange(clips, None)
}
/// Start clips together and compose their results in declaration order.
pub fn parallel(clips: impl IntoIterator<Item = Animation3>) -> Animation3 {
    stagger(Duration::ZERO, clips)
}
/// Start each clip a fixed interval after the preceding start.
pub fn stagger(interval: Duration, clips: impl IntoIterator<Item = Animation3>) -> Animation3 {
    arrange(clips, Some(interval))
}
fn arrange(clips: impl IntoIterator<Item = Animation3>, interval: Option<Duration>) -> Animation3 {
    let mut start = Duration::ZERO;
    let mut out = Vec::new();
    for clip in clips {
        for step in clip.0.iter() {
            out.push(Step {
                start: start.saturating_add(step.start),
                ..step.clone()
            });
        }
        start = start.saturating_add(interval.unwrap_or_else(|| clip.duration()));
    }
    Animation3(out.into())
}
impl Animation3 {
    /// Set the duration and easing of each step. Apply before sequencing.
    #[must_use]
    pub fn motion(mut self, motion: Motion) -> Self {
        for step in Arc::make_mut(&mut self.0) {
            step.motion = motion;
        }
        self
    }
    /// Time until the final step completes.
    pub fn duration(&self) -> Duration {
        self.0
            .iter()
            .map(|s| {
                s.start
                    .saturating_add(Duration::from_millis(s.motion.duration_ms.into()))
            })
            .max()
            .unwrap_or_default()
    }
    /// Maximum displacement and scale for a conservative visibility query.
    /// Overshooting curves need the full presentation to determine their extent.
    pub fn envelope(&self) -> Option<(f64, f64)> {
        let (mut travel, mut scale) = (0., 1.);
        for step in self.0.iter() {
            if matches!(
                step.motion.easing,
                forma_motion::Easing::Spring(_) | forma_motion::Easing::Bezier(_)
            ) {
                return None;
            }
            travel += scale
                * step
                    .path
                    .iter()
                    .map(|p| DVec3::from(*p).length())
                    .fold(0., f64::max);
            scale *= step.scale.max(1.);
        }
        Some((travel, scale))
    }
    /// Sample using absolute elapsed time, without replaying skipped ticks.
    /// # Errors
    /// Rejects invalid geometry and numerical overflow.
    pub fn sample(&self, elapsed: Duration) -> Result<Transform3, Invalid> {
        let mut pose = Transform3::IDENTITY;
        for s in self.0.iter() {
            if !s.scale.is_finite()
                || s.scale <= 0.
                || s.path
                    .iter()
                    .flatten()
                    .chain(s.degrees.iter())
                    .any(|v| !v.is_finite())
            {
                return Err(Invalid);
            }
            let Some(t) = elapsed.checked_sub(s.start) else {
                continue;
            };
            let p = if t >= Duration::from_millis(s.motion.duration_ms.into()) {
                1.
            } else {
                s.motion
                    .easing
                    .apply(t.as_secs_f64() * 1000. / f64::from(s.motion.duration_ms))
            };
            pose = pose.compose(Transform3::new(
                if s.path.len() < 2 {
                    [0.; 3]
                } else if p == 1. {
                    // A large penultimate offset can round away the final waypoint.
                    s.path[s.path.len() - 1]
                } else {
                    let segment = p * (s.path.len() - 1) as f64;
                    let i = (segment as usize).min(s.path.len() - 2);
                    DVec3::from(s.path[i])
                        .lerp_monotonic(s.path[i + 1].into(), segment - i as f64)
                        .to_array()
                },
                s.degrees.map(|x| x * p),
                s.scale.powf(p),
                [0.; 3],
            )?)?;
        }
        Ok(pose)
    }
}

#[test]
fn path_interpolates_each_segment_and_preserves_stationary_axes() {
    let path = follow_path([[0.1, 2., -1.], [0.1, 6., 3.]])
        .motion(Motion::ease_out_ms(100).easing(forma_motion::Easing::Linear));
    let position = |ms| path.sample(Duration::from_millis(ms)).unwrap().position();
    assert_eq!(position(25), [0.05, 1., -0.5]);
    assert_eq!(position(50), [0.1, 2., -1.]);
    assert_eq!(position(75), [0.1, 4., 1.]);
    assert_eq!(position(100), [0.1, 6., 3.]);
    for ms in 51..100 {
        assert_eq!(position(ms)[0], 0.1);
    }
}

#[test]
fn completed_path_lands_exactly_on_its_final_waypoint() {
    let last = [1., 0.1, -0.1];
    let path = follow_path([[1e16, 1., -1.], last])
        .motion(Motion::ease_out_ms(1001).easing(forma_motion::Easing::Linear));
    for ms in [1001, 1500] {
        let pose = path.sample(Duration::from_millis(ms)).unwrap();
        assert_eq!(pose.position(), last);
    }
}

#[test]
fn sequence_retains_turns_and_final_translation() {
    let ms = Duration::from_millis;
    let turn = rotate_by([360., 0., 0.])
        .motion(Motion::ease_out_ms(100).easing(forma_motion::Easing::Linear));
    let clip = sequence([
        translate_by([0., 1., 0.]),
        turn,
        translate_by([0., -1., 0.]),
    ]);
    assert_eq!(clip.duration(), ms(400));
    assert!(
        (clip.sample(ms(200)).unwrap().point(DVec3::Z) - DVec3::new(0., 1., -1.)).length() < 1e-12
    );
    assert_eq!(clip.sample(ms(800)).unwrap().position(), [0.; 3]);
}
