pub use forma_motion::{
    AnimationCommand, AnimationOutcome, Bezier, Decay, Easing, Motion, Repeat, Spring, Timeline,
};
impl From<forma_motion::MotionError> for EngineError {
    fn from(error: forma_motion::MotionError) -> Self {
        match error {
            forma_motion::MotionError::Field(name) => Self::Field(name),
            forma_motion::MotionError::Layout(reason) => Self::Layout(reason),
        }
    }
}
use crate::EngineError;
use serde::{Deserialize, Serialize};
/// Independently timed retained properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionProperty {
    /// Normalized drawing value.
    Value,
    /// Layer transform.
    Transform,
    /// Layer opacity.
    Opacity,
    /// Text or image tint.
    Color,
    /// Background fill.
    Background,
    /// Corner radii.
    Corners,
    /// Interpolate explicit pixel or relative sizes before layout.
    /// Requires an explicit property timing.
    Size,
    /// Outline.
    Border,
    /// Shadow.
    Shadow,
}

/// The mounted clip at a stable, fully scoped node path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimationId(pub crate::NodeId);

/// Sparse animation declarations shared by resolved snapshots.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct MotionSpec {
    /// Continuous input for an editable drawing.
    pub value: Option<Arc<crate::ValueBinding>>,
    /// Local preference for presentation of a continuous value.
    pub interpolation: crate::Interpolation,
    /// Keep clip completion observable while suppressing visual playback for this layer.
    pub reduced: bool,
    /// Transition applied to changes of the resolved layout box.
    pub layout: Option<Motion>,
    /// Optional cross-declaration identity for matching different node keys.
    pub shared_element: Option<Arc<str>>,
    /// Default timing for changes.
    pub default: Option<Motion>,
    /// Property overrides.
    pub properties: Vec<(MotionProperty, Motion)>,
    /// Ordered one-shot playback requests with their session sequence numbers.
    pub requests: Vec<(u64, AnimationCommand)>,
    /// Explicit clip.
    pub animation: Option<Arc<Animation>>,
    /// Initial presentation.
    pub enter: Option<Arc<Animation>>,
    /// Presentation while hiding a retained node.
    pub exit: Option<Arc<Animation>>,
}
impl MotionSpec {
    /// Effective timing.
    pub fn timing(&self, key: MotionProperty) -> Motion {
        self.properties
            .iter()
            .find(|p| p.0 == key)
            .map(|p| p.1)
            .or(if key == MotionProperty::Size {
                None
            } else {
                self.default
            })
            .unwrap_or(Motion::immediate())
    }
}

use std::{sync::Arc, time::Duration};
#[derive(Clone, Debug, PartialEq, Eq)]
enum Clip {
    Scale([u16; 2]),
    Leaf {
        fade: Option<bool>,
        x: [i32; 2],
        y: [i32; 2],
        turns: i32,
    },
    Group {
        span: Duration,
        serial: bool,
        items: Arc<[Animation]>,
    },
}
/// Relative layer animation. Groups reuse immutable child clips.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct Animation {
    clip: Clip,
    timing: Option<Motion>,
    delay: Duration,
    cycles: Option<std::num::NonZeroU32>,
    alternate: bool,
}
impl Animation {
    fn leaf(fade: Option<bool>, x: i32, y: i32, turns: i32) -> Self {
        Self {
            clip: Clip::Leaf {
                fade,
                x: [0, x],
                y: [0, y],
                turns,
            },
            timing: Some(Motion::new()),
            delay: Duration::ZERO,
            cycles: Some(std::num::NonZeroU32::MIN),
            alternate: false,
        }
    }
    /// Fade from transparent to the declared opacity.
    pub fn fade_in() -> Self {
        Self::leaf(Some(true), 0, 0, 0)
    }
    /// Fade to transparent.
    pub fn fade_out() -> Self {
        Self::leaf(Some(false), 0, 0, 0)
    }
    /// Scale uniformly between percentages of the declared size. 100 is the original size.
    pub fn scale_percent(from: u16, to: u16) -> Self {
        Self {
            clip: Clip::Scale([from, to]),
            ..Self::leaf(None, 0, 0, 0)
        }
    }
    /// Rotate by signed full turns.
    pub fn rotate_turns(turns: i32) -> Self {
        Self::leaf(None, 0, 0, turns)
    }
    /// Slide horizontally by logical pixels.
    pub fn slide_to_x(x: i32) -> Self {
        Self::leaf(None, x, 0, 0)
    }
    /// Slide vertically by logical pixels.
    pub fn slide_to_y(y: i32) -> Self {
        Self::leaf(None, 0, y, 0)
    }
    /// Slide from a horizontal displacement toward the declared pose.
    pub fn slide_from_x(x: i32) -> Self {
        Self::slide([x, 0], [0, 0])
    }
    /// Slide from a vertical displacement toward the declared pose.
    pub fn slide_from_y(y: i32) -> Self {
        Self::slide([0, y], [0, 0])
    }
    /// Interpolate between two offsets in logical pixels.
    pub fn slide(from: [i32; 2], to: [i32; 2]) -> Self {
        Self {
            clip: Clip::Leaf {
                fade: None,
                x: [from[0], to[0]],
                y: [from[1], to[1]],
                turns: 0,
            },
            ..Self::leaf(None, 0, 0, 0)
        }
    }
    /// Play children successively.
    pub fn sequence(items: impl Into<Arc<[Self]>>) -> Self {
        let items = items.into();
        Self {
            clip: Clip::Group {
                serial: true,
                span: items
                    .iter()
                    .fold(Duration::ZERO, |t, item| t.saturating_add(item.length())),
                items,
            },
            timing: None,
            ..Self::fade_in()
        }
    }
    /// Play children simultaneously.
    pub fn parallel(items: impl Into<Arc<[Self]>>) -> Self {
        let mut items = items.into();
        if !items.is_sorted_by_key(|item| item.delay) {
            Arc::make_mut(&mut items).sort_by_key(|item| item.delay);
        }
        Self {
            clip: Clip::Group {
                serial: false,
                span: items.iter().map(Self::length).max().unwrap_or_default(),
                items,
            },
            timing: None,
            ..Self::fade_in()
        }
    }
    /// Space successive child start times.
    pub fn stagger(delay: Duration, items: impl IntoIterator<Item = Self>) -> Self {
        let mut offset = Duration::ZERO;
        Self::parallel(
            items
                .into_iter()
                .map(|mut a| {
                    a.delay = a.delay.saturating_add(offset);
                    offset = offset.saturating_add(delay);
                    a
                })
                .collect::<Vec<_>>(),
        )
    }
    /// Set the cycle duration.
    pub fn duration_ms(mut self, ms: u32) -> Self {
        self.timing
            .get_or_insert_with(|| Motion::new().easing(Easing::Linear))
            .duration_ms = ms;
        self
    }
    /// Set the cycle curve.
    pub fn easing(mut self, e: Easing) -> Self {
        let ms = self.span().as_millis().min(u128::from(u32::MAX)) as u32;
        self.timing
            .get_or_insert_with(|| Motion::ease_out_ms(ms))
            .easing = e;
        self
    }
    /// Delay the first cycle.
    pub fn delay(mut self, d: Duration) -> Self {
        self.delay = d;
        self
    }
    /// Alternate playback direction.
    pub fn alternate(mut self) -> Self {
        self.alternate = true;
        self
    }
    /// Repeat until removed.
    pub fn repeat_forever(mut self) -> Self {
        self.cycles = None;
        self
    }
    /// Run a finite number of cycles.
    pub fn repeat(mut self, count: std::num::NonZeroU32) -> Self {
        self.cycles = Some(count);
        self
    }
    fn span(&self) -> Duration {
        match &self.clip {
            Clip::Leaf { .. } | Clip::Scale(_) => Duration::ZERO,
            Clip::Group { span, .. } => *span,
        }
    }
    fn cycle(&self) -> Duration {
        self.timing.map_or_else(
            || self.span(),
            |m| Duration::from_millis(m.duration_ms.into()),
        )
    }
    fn timeline(&self) -> Timeline {
        Timeline {
            duration: self.cycle(),
            delay: self.delay,
            repeat: self.cycles.map_or(Repeat::Forever, Repeat::Times),
            alternate: self.alternate,
            easing: self.timing.map_or(Easing::Linear, |m| m.easing),
        }
    }
    /// Playback length, saturated for unbounded timelines.
    pub fn length(&self) -> Duration {
        self.timeline().length().unwrap_or(Duration::MAX)
    }
    /// Delay to the next changing sample. Zero requests the next available visual frame.
    pub fn next_change(&self, elapsed: Duration) -> Option<Duration> {
        if elapsed >= self.length() {
            return None;
        }
        if elapsed < self.delay {
            return Some(self.delay.saturating_sub(elapsed));
        }
        let time = elapsed.saturating_sub(self.delay);
        let cycle = self.cycle().as_nanos().max(1);
        let at = time.as_nanos() % cycle;
        if let Some(Motion {
            easing: Easing::Steps(steps),
            ..
        }) = self.timing
        {
            let n = u128::from(steps.get());
            let next = if self.alternate && (time.as_nanos() / cycle) % 2 == 1 {
                (at * n).div_ceil(cycle) * cycle / n + 1
            } else {
                ((at * n / cycle + 1) * cycle).div_ceil(n)
            };
            return Some(Duration::from_nanos(
                next.saturating_sub(at).min(cycle - at) as u64,
            ));
        }
        if self.timing.is_none()
            && !self.alternate
            && let Clip::Group { serial, items, .. } = &self.clip
        {
            let mut local = Duration::new((at / 1_000_000_000) as u64, (at % 1_000_000_000) as u32);
            let mut pending = None;
            for item in items.iter() {
                if let Some(delay) = item.next_change(local) {
                    if *serial {
                        return Some(delay);
                    }
                    pending = Some(pending.map_or(delay, |d: Duration| d.min(delay)));
                }
                if *serial {
                    local = local.saturating_sub(item.length());
                }
            }
            return pending.or_else(|| Some(self.cycle().saturating_sub(local)));
        }
        Some(Duration::ZERO)
    }
    /// Reject conflicting channels and unreachable sequence children.
    /// # Errors
    /// Rejects overlapping tracks and unbounded predecessors.
    pub fn validate(&self) -> Result<(), EngineError> {
        self.channels(0, &mut 4096).map(drop)
    }
    fn channels(&self, depth: u8, remaining: &mut usize) -> Result<u8, EngineError> {
        if depth > 32 || *remaining == 0 {
            return Err(EngineError::Field(
                "invalid animation depth or cycle".into(),
            ));
        }
        *remaining -= 1;
        let channels = match &self.clip {
            Clip::Scale(_) => 16,
            Clip::Leaf { fade, x, y, turns } => {
                u8::from(fade.is_some())
                    | (u8::from(*x != [0, 0]) * 2)
                    | (u8::from(*y != [0, 0]) * 4)
                    | (u8::from(*turns != 0) * 8)
            }
            Clip::Group { serial, items, .. } => {
                let mut mask = 0;
                let mut intervals = Vec::new();
                for (i, item) in items.iter().enumerate() {
                    let bits = item.channels(depth + 1, remaining)?;
                    if !serial {
                        intervals.push((item.delay, item.length(), bits));
                    }
                    if *serial && i + 1 < items.len() && item.length() == Duration::MAX {
                        return Err(EngineError::Field(
                            "conflicting or unreachable animation".into(),
                        ));
                    }
                    mask |= bits;
                }
                intervals.sort_unstable();
                let mut ends = [Duration::ZERO; 5];
                for (start, end, bits) in intervals {
                    for (i, previous) in ends.iter_mut().enumerate() {
                        if bits & (1 << i) != 0 {
                            if start < *previous {
                                return Err(EngineError::Field(
                                    "overlapping animation channels".into(),
                                ));
                            }
                            *previous = end;
                        }
                    }
                }
                if self.span() == Duration::MAX
                    && (self.timing.is_some()
                        || self.alternate
                        || self.cycles != Some(std::num::NonZeroU32::MIN))
                {
                    return Err(EngineError::Field(
                        "cannot retime an unbounded group".into(),
                    ));
                }
                mask
            }
        };
        if self.cycles.is_some() && self.timeline().length().is_none() {
            return Err(EngineError::Field("animation duration overflow".into()));
        }
        if self.cycle().is_zero() && self.cycles.is_none() {
            return Err(EngineError::Field("empty repeating animation".into()));
        }
        Ok(channels)
    }
    /// Apply relative values at the supplied playback time.
    /// # Errors
    /// Returns an error for unrepresentable composed transforms.
    pub fn sample(&self, time: Duration, layer: &mut crate::Layer) -> Result<(), EngineError> {
        self.sample_channels(time, layer, 0).map(drop)
    }
    fn sample_channels(
        &self,
        time: Duration,
        layer: &mut crate::Layer,
        skip: u8,
    ) -> Result<u8, EngineError> {
        let mut used = 0;
        let timeline = self.timeline();
        let (t, done) = timeline.sample(time, false);
        let time = time.saturating_sub(self.delay);
        let n = timeline.duration.as_nanos().max(1);
        let reverse = self.alternate && (time.as_nanos() / n) % 2 == 1;
        match &self.clip {
            Clip::Scale([from, to]) => {
                if skip & 16 != 0 {
                    return Ok(0);
                }
                used = 16;
                let scale = (f64::from(*from) * (1. - t) + f64::from(*to) * t).max(0.) / 100.;
                layer.transform = layer.transform.then(crate::Affine2::scale(scale, scale)?)?;
            }
            Clip::Leaf { fade, x, y, turns } => {
                if let Some(enter) = fade
                    && skip & 1 == 0
                {
                    used |= 1;
                    layer.opacity =
                        (f64::from(layer.opacity) * if *enter { t } else { 1. - t }).round() as u8
                }
                if *turns != 0 && skip & 8 == 0 {
                    used |= 8;
                    let rotate =
                        crate::Affine2::rotation(f64::from(*turns) * std::f64::consts::TAU * t)?;
                    layer.transform = layer.transform.then(rotate)?;
                }
                let x = if skip & 2 == 0 { *x } else { [0, 0] };
                let y = if skip & 4 == 0 { *y } else { [0, 0] };
                if x != [0, 0] || y != [0, 0] {
                    used |= (u8::from(x != [0, 0]) * 2) | (u8::from(y != [0, 0]) * 4);
                    let offset = |v: [i32; 2]| {
                        (f64::from(v[0]) * (1. - t) + f64::from(v[1]) * t).round() as i32
                    };
                    layer.transform = layer
                        .transform
                        .then(crate::Affine2::translation(offset(x), offset(y)))?;
                }
            }
            Clip::Group { serial, items, .. } => {
                let span = self.span();
                let mut at = if self.timing.is_none() && !reverse && !done {
                    {
                        let rem = time.as_nanos() % n;
                        Duration::new((rem / 1_000_000_000) as u64, (rem % 1_000_000_000) as u32)
                    }
                } else if t >= 1. {
                    span
                } else {
                    Duration::try_from_secs_f64(span.as_secs_f64() * t.max(0.)).unwrap_or(span)
                };
                if *serial {
                    let mut current = 0;
                    for item in items.iter().take(items.len().saturating_sub(1)) {
                        let length = item.length();
                        if at < length {
                            break;
                        }
                        at = at.saturating_sub(length);
                        current += 1;
                    }
                    for (i, item) in items.iter().enumerate().take(current + 1).rev() {
                        used |= item.sample_channels(
                            if i == current { at } else { item.length() },
                            layer,
                            skip | used,
                        )?;
                    }
                } else {
                    // Active channels replace completed predecessors, even in unordered groups.
                    for item in items.iter().rev().filter(|a| at >= a.delay) {
                        used |= item.sample_channels(at, layer, skip | used)?;
                    }
                    for item in items.iter().filter(|a| at < a.delay) {
                        used |= item.sample_channels(at, layer, skip | used)?;
                    }
                }
            }
        }
        Ok(used)
    }
}

#[test]
fn groups_validate_and_stop_at_exact_boundaries() {
    let fade = Animation::fade_in().duration_ms(100).easing(Easing::Linear);
    let slide = Animation::slide_from_y(20)
        .duration_ms(100)
        .easing(Easing::Linear);
    let clip = Animation::parallel([fade.clone(), slide])
        .alternate()
        .repeat(2.try_into().unwrap());
    clip.validate().unwrap();
    let mut layer = crate::Layer::default();
    clip.sample(Duration::from_millis(150), &mut layer).unwrap();
    assert_eq!(layer.opacity, 128);
    assert_eq!(layer.transform, crate::Affine2::translation(0, 10));
    assert!(
        Animation::parallel([fade.clone(), Animation::fade_out()])
            .validate()
            .is_err()
    );
    assert!(
        Animation::sequence([fade.repeat_forever(), Animation::fade_out()])
            .validate()
            .is_err()
    );
}

#[test]
fn springs_start_at_the_supplied_velocity_and_converge() {
    for damping in [0.5, 1., 2.] {
        let s = Spring::try_from([16., damping]).unwrap();
        assert_eq!(s.sample(0., 2.), (0., 2.));
        let (mid, speed) = s.sample(0.1, 2.);
        let (continued, _) = s.advance(mid, 1., speed, 0.1);
        assert!((continued - s.sample(0.2, 2.).0).abs() < 1e-10);
        let (same, v) = s.advance(mid, mid, speed, 0.);
        assert_eq!((same, v), (mid, speed));
        let (x, v) = s.sample(5., 2.);
        assert!((x - 1.).abs() < 1e-7 && v.abs() < 1e-7);
    }
    assert!(Spring::try_from([f64::NAN, 1.]).is_err());
}

#[test]
fn groups_hold_finished_channels_until_replaced() {
    let ms = Duration::from_millis;
    let fade = Animation::fade_in().duration_ms(100).easing(Easing::Linear);
    let stagger = Animation::stagger(ms(150), [fade.clone(), fade.clone()]);
    stagger.validate().unwrap();
    for (at, alpha) in [(50, 128), (125, 255), (150, 0), (200, 128)] {
        let mut layer = crate::Layer::default();
        stagger.sample(ms(at), &mut layer).unwrap();
        assert_eq!(layer.opacity, alpha);
    }
    let mut layer = crate::Layer::default();
    Animation::sequence([Animation::slide_to_x(50).duration_ms(100), fade])
        .sample(ms(100), &mut layer)
        .unwrap();
    assert_eq!(layer.transform, crate::Affine2::translation(50, 0));
}
/// How a managed viewport follows scroll input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScrollBehavior {
    /// Apply the entire distance immediately.
    #[default]
    Immediate,
    /// Animate to the accumulated target with a finite curve.
    Smooth(Motion),
    /// Exponentially approach the accumulated target.
    Inertia(Decay),
}
#[test]
fn grouped_delays_and_discrete_frames_do_not_busy_tick() {
    let ms = Duration::from_millis;
    let steps = Easing::Steps(std::num::NonZeroU32::new(4).unwrap());
    let clip = Animation::sequence([
        Animation::fade_in()
            .duration_ms(100)
            .easing(steps)
            .delay(ms(50)),
        Animation::fade_out().duration_ms(100).delay(ms(30)),
    ]);
    assert_eq!(clip.next_change(ms(0)), Some(ms(50)));
    assert_eq!(clip.next_change(ms(50)), Some(ms(25)));
    assert_eq!(clip.next_change(ms(150)), Some(ms(30)));
    assert_eq!(clip.next_change(ms(280)), None);
}
