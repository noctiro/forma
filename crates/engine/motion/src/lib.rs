//! Host-independent animation curves, oscillators and logical timelines.
use std::time::Duration;
/// Invalid motion parameters.
#[derive(Debug, thiserror::Error)]
pub enum MotionError {
    /// Invalid curve or physical constant.
    #[error("invalid {0}")]
    Field(String),
    /// Invalid sequencing.
    #[error("{0}")]
    Layout(String),
}
use serde::{Deserialize, Serialize};
/// Curve mapping elapsed time to interpolation progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Easing {
    /// Advance at a constant rate.
    #[default]
    Linear,
    /// Cubic acceleration.
    EaseIn,
    /// Symmetric cubic acceleration and deceleration.
    EaseInOut,
    /// Equal discrete intervals.
    Steps(std::num::NonZeroU32),
    /// Damped unit displacement.
    Spring(Spring),
    /// Decelerate along a cubic curve.
    EaseOut,
    /// Follow a custom cubic Bézier timing curve.
    Bezier(Bezier),
}

/// Validated control points between the endpoints `(0, 0)` and `(1, 1)`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[f64; 4]")]
pub struct Bezier([f64; 4]);

impl Eq for Bezier {}
impl TryFrom<[f64; 4]> for Bezier {
    type Error = MotionError;
    fn try_from(points: [f64; 4]) -> Result<Self, MotionError> {
        if !points.iter().all(|value| value.is_finite())
            || ![points[0], points[2]]
                .iter()
                .all(|value| (0.0..=1.0).contains(value))
        {
            return Err(MotionError::Field("cubic bezier".into()));
        }
        Ok(Self(points))
    }
}
impl Easing {
    /// Construct a curve from `[x1, y1, x2, y2]`.
    ///
    /// # Errors
    ///
    /// Rejects non-finite coordinates or x coordinates outside the unit interval.
    pub fn cubic_bezier(points: [f64; 4]) -> Result<Self, MotionError> {
        Ok(Self::Bezier(Bezier::try_from(points)?))
    }

    // Both values are nanoseconds within a nonempty cycle. Even Duration::MAX
    // times u32::MAX fits u128. Divide after multiplying so a step never lags
    // at a boundary such as 29 / 100.
    fn sample_phase(self, elapsed: u128, duration: u128) -> f64 {
        if let Self::Steps(count) = self {
            let step = elapsed * u128::from(count.get()) / duration;
            return step as f64 / f64::from(count.get());
        }
        self.apply(elapsed as f64 / duration as f64)
    }

    /// Evaluate the curve after clamping input progress to the unit interval.
    pub fn apply(self, progress: f64) -> f64 {
        let progress = progress.clamp(0., 1.);
        if progress == 0. || progress == 1. {
            return progress;
        }
        match self {
            Self::Linear => progress,
            Self::EaseIn => progress.powi(3),
            Self::EaseInOut if progress < 0.5 => 4. * progress.powi(3),
            Self::EaseInOut => 1. - 4. * (1. - progress).powi(3),
            Self::Steps(n) => (progress * f64::from(n.get())).floor() / f64::from(n.get()),
            Self::Spring(s) => s.sample(progress * s.seconds(), 0.).0,
            Self::EaseOut => 1. - (1. - progress).powi(3),
            Self::Bezier(Bezier([first_x, first_y, last_x, last_y])) => {
                let curve = |time: f64, first: f64, last: f64| {
                    3. * (1. - time) * time * ((1. - time) * first + time * last) + time.powi(3)
                };
                let (mut low, mut high) = (0., 1.);
                for _ in 0..22 {
                    let middle = (low + high) * 0.5;
                    if curve(middle, first_x, last_x) < progress {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                curve((low + high) * 0.5, first_y, last_y)
            }
        }
    }
}

/// Duration and easing for an animated change between retained frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[must_use]
pub struct Motion {
    /// Length of the transition in milliseconds.
    pub duration_ms: u32,
    /// Curve used to interpolate intermediate values.
    pub easing: Easing,
}
impl Motion {
    // Four steps at the default screen cadence. Start promptly, cover most
    // of the distance in the middle, then settle without overshooting.
    /// Default feedback transition.
    pub const STATE: Self = Self {
        duration_ms: 200,
        easing: Easing::Bezier(Bezier([1. / 3., 0.1, 2. / 3., 1.])),
    };

    /// Create a 150 millisecond ease-out transition.
    pub const fn new() -> Self {
        Self {
            duration_ms: 150,
            easing: Easing::EaseOut,
        }
    }
    /// Set the duration in milliseconds.
    pub const fn duration_ms(mut self, duration: u32) -> Self {
        self.duration_ms = duration;
        self
    }
    /// Choose the interpolation curve.
    pub const fn easing(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }
}
impl Default for Motion {
    fn default() -> Self {
        Self::new()
    }
}

/// Damped harmonic oscillator specified by natural angular frequency and damping ratio.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[f64; 2]")]
pub struct Spring([f64; 2]);
impl Eq for Spring {}
impl TryFrom<[f64; 2]> for Spring {
    type Error = MotionError;
    fn try_from([w, z]: [f64; 2]) -> Result<Self, MotionError> {
        if !(0.1..=1000.).contains(&w) || !(0.01..=10.).contains(&z) {
            return Err(MotionError::Field("spring frequency or damping".into()));
        }
        Ok(Self([w, z]))
    }
}
impl Spring {
    /// A slightly underdamped spring.
    pub const fn gentle() -> Self {
        Self([16., 0.85])
    }
    /// Natural settling time used when scaling a spring to a clip duration.
    pub fn seconds(self) -> f64 {
        let [w, z] = self.0;
        (8. / (w * if z > 1. {
            1. / (z + (z * z - 1.).sqrt())
        } else {
            z
        }))
        .min(10.)
    }
    /// Position and velocity toward one, from zero, in seconds.
    pub fn sample(self, seconds: f64, velocity: f64) -> (f64, f64) {
        self.advance(0., 1., velocity, seconds)
    }

    /// Advance a scalar toward a target, preserving velocity when the target changes.
    /// Return the new position and velocity in units per second.
    pub fn advance(self, position: f64, target: f64, velocity: f64, seconds: f64) -> (f64, f64) {
        let displacement = position - target;
        let [w, z] = self.0;
        let t = seconds.max(0.);
        let a = w * z;
        let (c, s) = if z == 1. {
            let e = (-a * t).exp();
            (e, t * e)
        } else if z < 1. {
            let b = w * (1. - z * z).sqrt();
            let e = (-a * t).exp();
            (e * (b * t).cos(), e * (b * t).sin() / b)
        } else {
            let b = w * (z * z - 1.).sqrt();
            let p = ((-a + b) * t).exp();
            let q = ((-a - b) * t).exp();
            ((p + q) * 0.5, (p - q) / (2. * b))
        };
        (
            target + displacement * c + (velocity + a * displacement) * s,
            velocity * c - (w * w * displacement + a * velocity) * s,
        )
    }
}
impl Motion {
    /// Finite ease-out transition in milliseconds.
    pub const fn ease_out_ms(ms: u32) -> Self {
        Self::new().duration_ms(ms)
    }
    /// Use the spring's settling time, capped at ten seconds.
    pub fn spring(s: Spring) -> Self {
        Self::ease_out_ms((s.seconds() * 1000.).ceil() as u32).easing(Easing::Spring(s))
    }
    /// Apply immediately.
    pub const fn immediate() -> Self {
        Self::ease_out_ms(0)
    }
    /// Set a duration, saturating at the supported millisecond range.
    pub fn duration(self, time: std::time::Duration) -> Self {
        self.duration_ms(time.as_millis().min(u128::from(u32::MAX)) as u32)
    }

    /// Return eased progress and whether the transition has reached its duration.
    /// Spring and Bézier curves can cross the target before completion.
    pub fn sample(self, elapsed: Duration) -> (f64, bool) {
        let duration = Duration::from_millis(self.duration_ms.into());
        if elapsed >= duration {
            return (1., true);
        }
        (
            self.easing
                .sample_phase(elapsed.as_nanos(), duration.as_nanos()),
            false,
        )
    }
}

/// Exponentially damped free motion, expressed in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f64")]
pub struct Decay(f64);
impl TryFrom<f64> for Decay {
    type Error = MotionError;
    fn try_from(value: f64) -> Result<Self, MotionError> {
        Self::new(value)
    }
}
impl Eq for Decay {}
impl Decay {
    /// # Errors
    /// Rejects nonpositive or non-finite friction.
    pub fn new(friction: f64) -> Result<Self, MotionError> {
        if !friction.is_finite() || friction <= 0. {
            return Err(MotionError::Field("decay friction".into()));
        }
        Ok(Self(friction))
    }
    /// Return displacement and current velocity.
    pub fn sample(self, velocity: f64, elapsed: Duration) -> (f64, f64) {
        let exponent = -self.0 * elapsed.as_secs_f64();
        (
            -velocity * (exponent.exp_m1() / self.0),
            velocity * exponent.exp(),
        )
    }
}

impl Decay {
    /// Fraction of the initial travel remaining at this time.
    pub fn remaining(self, elapsed: Duration) -> f64 {
        (-self.0 * elapsed.as_secs_f64()).exp()
    }
}

/// Number of cycles in a [`Timeline`].
#[derive(Clone, Copy, Debug, Default)]
pub enum Repeat {
    /// Run one cycle.
    #[default]
    Once,
    /// Run a nonzero, finite number of cycles.
    Times(std::num::NonZeroU32),
    /// Repeat without a cycle limit.
    Forever,
}

/// Timing and direction shared by one or more animation tracks.
#[derive(Clone, Copy, Debug, Default)]
pub struct Timeline {
    /// Length of one cycle.
    pub duration: Duration,
    /// Initial wait before the first cycle begins.
    pub delay: Duration,
    /// Curve applied to each cycle's progress.
    pub easing: Easing,
    /// Number of cycles to play.
    pub repeat: Repeat,
    /// Reverse direction on every second cycle.
    pub alternate: bool,
}

impl Timeline {
    /// Return total time including delay, or `None` for an unbounded or overflowing duration.
    pub fn length(self) -> Option<Duration> {
        let cycles = match self.repeat {
            Repeat::Once => 1,
            Repeat::Times(count) => count.get(),
            Repeat::Forever if self.duration.is_zero() => 0,
            Repeat::Forever => return None,
        };
        self.duration.checked_mul(cycles)?.checked_add(self.delay)
    }

    /// Delay this timeline until the preceding timeline has completed.
    ///
    /// # Errors
    ///
    /// Rejects an infinite predecessor or an unrepresentable combined delay.
    pub fn after(mut self, prior: Self) -> Result<Self, MotionError> {
        self.delay = prior
            .length()
            .and_then(|end| end.checked_add(self.delay))
            .ok_or_else(|| MotionError::Layout("sequence needs a finite predecessor".into()))?;
        Ok(self)
    }

    /// Sample several timelines against the same clock and motion preference.
    pub fn parallel<const COUNT: usize>(
        tracks: [Self; COUNT],
        elapsed: Duration,
        reduced: bool,
    ) -> [(f64, bool); COUNT] {
        tracks.map(|track| track.sample(elapsed, reduced))
    }
    /// Return eased progress and whether playback is complete. Reduced motion jumps to the end.
    pub fn sample(self, elapsed: Duration, reduced: bool) -> (f64, bool) {
        let cycles = match self.repeat {
            Repeat::Once => Some(1),
            Repeat::Times(count) => Some(count.get()),
            Repeat::Forever => None,
        };
        let end = if self.alternate && cycles.is_some_and(|count| count % 2 == 0) {
            0.
        } else {
            1.
        };
        if reduced {
            return (end, true);
        }
        let Some(time) = elapsed.checked_sub(self.delay) else {
            return (0., false);
        };
        if self.duration.is_zero() {
            return (end, true);
        }
        let duration = self.duration.as_nanos();
        let cycle = time.as_nanos() / duration;
        if cycles.is_some_and(|count| cycle >= u128::from(count)) {
            return (end, true);
        }
        let phase = time.as_nanos() % duration;
        let elapsed = if self.alternate && cycle % 2 == 1 {
            duration - phase
        } else {
            phase
        };
        (self.easing.sample_phase(elapsed, duration), false)
    }
}

/// A value that can be sampled between two endpoints.
pub trait Interpolate: Copy {
    /// Interpolate from this value toward `end` at the given progress.
    fn mix(self, end: Self, progress: f64) -> Self;
}

impl Interpolate for f64 {
    fn mix(self, end: Self, progress: f64) -> Self {
        self + (end - self) * progress
    }
}
impl Interpolate for i32 {
    fn mix(self, end: Self, progress: f64) -> Self {
        f64::from(self).mix(end.into(), progress).round() as Self
    }
}
/// An ordered curve of values over normalized time.
#[derive(Clone, Debug)]
pub struct Keyframes<Value>(Vec<(f64, Value)>);

impl<Value: Interpolate> Keyframes<Value> {
    /// Validate a series of progress and value pairs.
    ///
    /// # Errors
    ///
    /// Requires finite, strictly increasing positions starting at zero and ending at one.
    pub fn new(points: Vec<(f64, Value)>) -> Result<Self, MotionError> {
        if points.first().is_none_or(|point| point.0 != 0.)
            || points.last().is_none_or(|point| point.0 != 1.)
            || points
                .windows(2)
                .any(|pair| !pair[0].0.is_finite() || pair[0].0 >= pair[1].0)
        {
            return Err(MotionError::Field(
                "keyframes must increase from 0 to 1".into(),
            ));
        }
        Ok(Self(points))
    }
    /// Interpolate between the adjacent keyframes, clamping outside the endpoints.
    pub fn sample(&self, progress: f64) -> Value {
        let upper = self
            .0
            .partition_point(|point| point.0 < progress)
            .clamp(1, self.0.len() - 1);
        let (start, from) = self.0[upper - 1];
        let (end, to) = self.0[upper];
        from.mix(to, ((progress - start) / (end - start)).clamp(0., 1.))
    }
}

/// Immutable endpoints and timing for a continuously sampled value.
#[derive(Clone, Copy, Debug)]
pub struct Tween<T> {
    from: T,
    to: T,
    timeline: Timeline,
}
impl<T: Interpolate> Tween<T> {
    /// Declare a trajectory without allocating a playback clock.
    pub const fn new(from: T, to: T, timeline: Timeline) -> Self {
        Self { from, to, timeline }
    }
    /// Sample at a time relative to the start.
    pub fn sample(self, elapsed: Duration) -> T {
        self.from
            .mix(self.to, self.timeline.sample(elapsed, false).0)
    }
    /// Mount on a controllable clock.
    pub fn start(self, now: Duration) -> Animator<T> {
        Animator::new(self.from, self.to, now, self.timeline)
    }
}
/// Current state of a [`Animator`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    /// Advance according to the supplied clock.
    Playing,
    /// Sample at the stored pause time until resumed.
    Paused(Duration),
    /// Reached the final value.
    Finished,
    /// Stopped at the value sampled during cancellation.
    Cancelled,
}

/// Terminal outcome of one mounted clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationOutcome {
    /// Playback reached its endpoint or was finished explicitly.
    Finished,
    /// Playback was cancelled explicitly.
    Cancelled,
}

/// Playback operations applied in declaration order on the next accepted frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationCommand {
    /// Freeze the displayed sample.
    Pause,
    /// Continue from the frozen position.
    Resume,
    /// Move to an absolute playback position, including the initial delay.
    Seek(Duration),
    /// Start a fresh playback.
    Replay,
    /// Restore the declared state.
    Cancel,
    /// Show the final sample of a finite clip.
    Finish,
}

/// An interpolated value with a start time and controllable playback.
#[derive(Clone, Debug)]
pub struct Animator<Value> {
    from: Value,
    to: Value,
    timeline: Timeline,
    start: Duration,
    state: Playback,
    offset: Duration,
    held: Value,
}

impl<Value: Interpolate> Animator<Value> {
    /// Start at `from` and interpolate toward `to` using the supplied timeline.
    pub fn new(from: Value, to: Value, start: Duration, timeline: Timeline) -> Self {
        Self {
            from,
            to,
            start,
            timeline,
            state: Playback::Playing,
            offset: Duration::ZERO,
            held: from,
        }
    }
    /// Return the current playback state.
    pub fn state(&self) -> Playback {
        self.state
    }
    /// Freeze playback at `now` if it is running.
    pub fn pause(&mut self, now: Duration) {
        if self.state == Playback::Playing {
            self.state = Playback::Paused(now);
        }
    }
    /// Continue from the paused value without including time spent paused.
    pub fn resume(&mut self, now: Duration) {
        if let Playback::Paused(time) = self.state {
            self.start = self.start.saturating_add(now.saturating_sub(time));
            self.state = Playback::Playing;
        }
    }
    /// Stop playback and retain the value at `now`.
    pub fn cancel(&mut self, now: Duration) {
        self.held = self.sample(now, false).0;
        self.state = Playback::Cancelled;
    }
    /// Restart the original endpoints, including any delay.
    pub fn replay(&mut self, now: Duration) {
        self.seek(now, Duration::ZERO);
        self.state = Playback::Playing;
    }
    /// Seek from the start of the timeline, preserving a pause.
    pub fn seek(&mut self, now: Duration, elapsed: Duration) {
        self.offset = elapsed;
        self.start = now;
        self.state = if matches!(self.state, Playback::Paused(_)) {
            Playback::Paused(now)
        } else {
            Playback::Playing
        };
    }
    /// Stop at the timeline's terminal value, respecting alternating cycles.
    pub fn finish(&mut self) -> Value {
        self.held = self
            .from
            .mix(self.to, self.timeline.sample(Duration::ZERO, true).0);
        self.state = Playback::Finished;
        self.held
    }
    /// Restart from the current value toward a new destination, preserving the paused state.
    pub fn retarget(&mut self, now: Duration, to: Value) {
        let paused = matches!(self.state, Playback::Paused(_));
        let from = self.sample(now, false).0;
        *self = Self::new(from, to, now, self.timeline);
        if paused {
            self.pause(now);
        }
    }
    /// Return the value and whether this call reached completion.
    pub fn sample(&mut self, now: Duration, reduced: bool) -> (Value, bool) {
        let time = match self.state {
            Playback::Playing => now,
            Playback::Paused(time) => time,
            Playback::Finished | Playback::Cancelled => return (self.held, false),
        };
        let (phase, done) = self.timeline.sample(
            self.offset.saturating_add(time.saturating_sub(self.start)),
            reduced,
        );
        let value = self.from.mix(self.to, phase);
        if done {
            self.state = Playback::Finished;
            self.held = value;
        }
        (value, done)
    }
}

/// Accumulator for bounded simulation updates independent of frame rate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FixedStep(Duration);
impl FixedStep {
    /// Return up to four due steps, retaining the fractional remainder. Zero intervals yield zero.
    pub fn advance(&mut self, delta: Duration, interval: Duration) -> u8 {
        if interval.is_zero() {
            return 0;
        }
        let elapsed = self.0.saturating_add(delta);
        let remainder = elapsed.as_nanos() % interval.as_nanos();
        self.0 = Duration::new(
            (remainder / 1_000_000_000) as u64,
            (remainder % 1_000_000_000) as u32,
        );
        (elapsed.as_nanos() / interval.as_nanos()).min(4) as u8
    }
    /// Return the time remaining until the next simulation step.
    pub fn until_next(self, interval: Duration) -> Duration {
        interval.saturating_sub(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discrete_timeline_changes_on_the_exact_step() {
        let timeline = Timeline {
            duration: Duration::from_secs(1),
            easing: Easing::Steps(100.try_into().unwrap()),
            repeat: Repeat::Times(2.try_into().unwrap()),
            alternate: true,
            ..Default::default()
        };
        let boundary = Duration::from_millis(290);
        let before = boundary.checked_sub(Duration::from_nanos(1)).unwrap();
        assert_eq!(timeline.sample(before, false), (0.28, false));
        assert_eq!(timeline.sample(boundary, false), (0.29, false));
        let reverse = Duration::from_millis(1710);
        assert_eq!(timeline.sample(reverse, false), (0.29, false));
        assert_eq!(
            timeline.sample(reverse + Duration::from_nanos(1), false),
            (0.28, false)
        );
    }

    #[test]
    fn motion_samples_exact_boundaries_and_zero_duration() {
        assert_eq!(Motion::immediate().sample(Duration::ZERO), (1., true));
        let motion = Motion::new()
            .duration_ms(1000)
            .easing(Easing::Steps(100.try_into().unwrap()));
        for step in 0_u32..=100 {
            let elapsed = Duration::from_millis(u64::from(step) * 10);
            assert_eq!(
                motion.sample(elapsed),
                (f64::from(step) / 100., step == 100)
            );
        }
        assert_eq!(motion.sample(Duration::MAX), (1., true));
    }

    #[test]
    fn long_timeline_stays_below_the_final_step_until_completion() {
        let timeline = Timeline {
            duration: Duration::MAX,
            easing: Easing::Steps(std::num::NonZeroU32::MAX),
            ..Default::default()
        };
        let before = Duration::MAX.checked_sub(Duration::from_nanos(1)).unwrap();
        assert!(timeline.sample(before, false).0 < 1.);
        assert_eq!(timeline.sample(Duration::MAX, false), (1., true));
    }

    #[test]
    fn pause_seek_retarget_replay_and_cancel_use_logical_time() {
        let ms = Duration::from_millis;
        let timeline = Timeline {
            duration: ms(100),
            easing: Easing::Linear,
            ..Default::default()
        };
        let mut motion = Animator::new(0_i32, 100, ms(10), timeline);
        motion.pause(ms(40));
        assert_eq!(motion.sample(ms(120), false), (30, false));
        motion.seek(ms(150), ms(50));
        motion.retarget(ms(160), 150);
        assert_eq!(motion.sample(ms(250), false), (50, false));
        motion.resume(ms(260));
        assert_eq!(motion.sample(ms(310), false), (100, false));
        motion.cancel(ms(320));
        assert_eq!(motion.sample(ms(500), false), (110, false));
        motion.replay(ms(520));
        assert_eq!(motion.sample(ms(620), false), (150, true));
        assert_eq!(motion.sample(ms(700), false), (150, false));
    }

    #[test]
    fn finite_alternation_and_infinite_sequence_boundaries() {
        let ms = Duration::from_millis;
        let mut track = Timeline {
            duration: ms(10),
            delay: ms(5),
            alternate: true,
            repeat: Repeat::Times(2.try_into().unwrap()),
            easing: Easing::Linear,
        };
        assert_eq!(track.length(), Some(ms(25)));
        assert_eq!(track.sample(ms(15), false), (1., false));
        assert_eq!(track.sample(ms(25), false), (0., true));
        track.repeat = Repeat::Forever;
        assert!(Timeline::default().after(track).is_err());
        assert!(!track.sample(ms(1024), false).1);
    }
}
