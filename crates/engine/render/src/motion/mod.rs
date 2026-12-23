mod layout;
pub use layout::LayoutMotion;
mod scroll;
use forma_model::EngineError;
pub use scroll::ScrollMotion;
use std::time::Duration;
mod tracks;
pub use tracks::{MotionLayout, MotionPlan, Tracks};

pub use forma_model::{
    Animation, AnimationCommand, AnimationId, AnimationOutcome, Bezier, Decay, Easing,
    Interpolation, Motion, MotionProperty, MotionSettings, MotionSpec, Progress, Repeat,
    ScrollBehavior, Spring, Timeline, ValuePaint, ValueShape,
};

pub use forma_motion::{Animator, FixedStep, Interpolate, Keyframes, Playback, Tween};
/// Packed RGB color interpolated independently per channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u32);

impl Interpolate for Rgb {
    fn mix(self, end: Self, progress: f64) -> Self {
        let channel = |shift: u32| {
            let start = ((self.0 >> shift) & 255) as i32;
            let finish = ((end.0 >> shift) & 255) as i32;
            (start.mix(finish, progress).clamp(0, 255) as u32) << shift
        };
        Self(channel(16) | channel(8) | channel(0))
    }
}

/// Position, scale and rotation for a two-dimensional animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Horizontal and vertical translation in logical pixels.
    pub position: [f64; 2],
    /// Independent scale factors for each axis.
    pub scale: [f64; 2],
    /// Rotation angle in radians.
    pub radians: f64,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            position: [0.; 2],
            scale: [1.; 2],
            radians: 0.,
        }
    }
}

impl Pose {
    /// Combine scale, rotation and translation into an affine matrix.
    ///
    /// # Errors
    ///
    /// Rejects non-finite or out-of-range matrix coefficients.
    pub fn transform(self) -> Result<forma_model::Affine2, EngineError> {
        let (sin, cos) = self.radians.sin_cos();
        let [horizontal, vertical] = self.scale;
        let [left, top] = self.position;
        forma_model::Affine2::try_from([
            cos * horizontal,
            sin * horizontal,
            -sin * vertical,
            cos * vertical,
            left,
            top,
        ])
    }
    /// Interpolate along the shortest angle plus the requested number of full turns.
    pub fn mix_turns(self, end: Self, progress: f64, turns: i32) -> Self {
        use std::f64::consts::{PI, TAU};
        let delta = (end.radians - self.radians + PI).rem_euclid(TAU) - PI;
        Self {
            position: std::array::from_fn(|axis| {
                self.position[axis].mix(end.position[axis], progress)
            }),
            scale: std::array::from_fn(|axis| self.scale[axis].mix(end.scale[axis], progress)),
            radians: self.radians + (delta + f64::from(turns) * TAU) * progress,
        }
    }
}

impl Interpolate for Pose {
    fn mix(self, end: Self, progress: f64) -> Self {
        self.mix_turns(end, progress, 0)
    }
}
#[test]
fn paused_retarget_keeps_the_clock_frozen_and_tracks_share_time() {
    let millis = Duration::from_millis;
    let timeline = Timeline {
        duration: millis(100),
        ..Default::default()
    };
    let mut change = Animator::new(0, 100, Duration::ZERO, timeline);
    change.pause(millis(40));
    change.retarget(millis(100), 140);
    assert_eq!(change.sample(millis(150), false), (40, false));
    change.resume(millis(150));
    assert_eq!(change.sample(millis(200), false), (90, false));
    assert_eq!(
        Timeline::parallel(
            [timeline, timeline.after(timeline).unwrap()],
            millis(150),
            false
        ),
        [(1., true), (0.5, false)]
    );
    assert_eq!(Rgb(0xff0000).mix(Rgb(0x0000ff), 0.5), Rgb(0x800080));
    let start = Pose {
        radians: 350_f64.to_radians(),
        ..Default::default()
    };
    let end = Pose {
        radians: 10_f64.to_radians(),
        ..Default::default()
    };
    assert!((start.mix(end, 0.5).radians.to_degrees() - 360.).abs() < 1e-8);
    assert!((start.mix_turns(end, 0.5, 1).radians.to_degrees() - 540.).abs() < 1e-8);
}

#[test]
fn alternating_keyframes_and_cancellation() {
    let millis = Duration::from_millis;
    let timeline = Timeline {
        delay: millis(10),
        duration: millis(100),
        repeat: Repeat::Times(2.try_into().unwrap()),
        alternate: true,
        easing: Easing::cubic_bezier([0.42, 0., 0.58, 1.]).unwrap(),
    };
    let keys = Keyframes::new(vec![(0., 0), (0.5, 40), (1., 60)]).unwrap();
    for (time, expected, complete) in [
        (5, 0, false),
        (60, 40, false),
        (110, 60, false),
        (160, 40, false),
        (210, 0, true),
    ] {
        let (phase, done) = timeline.sample(millis(time), false);
        assert_eq!((keys.sample(phase), done), (expected, complete));
    }
    let mut transition = Animator::new(0, 100, Duration::ZERO, timeline);
    transition.cancel(millis(60));
    assert_eq!(transition.sample(millis(500), false), (50, false));
    assert!(Keyframes::new(vec![(0., 1), (0., 2), (1., 3)]).is_err());
    assert!(Easing::cubic_bezier([-1., 0., 0., 1.]).is_err());
}

#[test]
fn deterministic_playback_and_bounded_catch_up() {
    let millis = Duration::from_millis;
    let mut motion = Animator::new(
        0,
        80,
        millis(0),
        Timeline {
            duration: millis(100),
            easing: Easing::EaseOut,
            ..Timeline::default()
        },
    );
    motion.pause(millis(50));
    assert_eq!(motion.sample(millis(400), false), (70, false));
    motion.resume(millis(400));
    motion.retarget(millis(400), 150);
    assert_eq!(motion.sample(millis(450), false), (140, false));
    assert_eq!(motion.sample(millis(451), true), (150, true));
    assert_eq!(motion.sample(millis(501), false), (150, false));
    let mut clock = FixedStep::default();
    assert_eq!(clock.advance(millis(2050), millis(150)), 4);
    assert_eq!(clock.until_next(millis(150)), millis(50));
}

/// Cadence of visual-only refreshes. Input and application deadlines are independent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MotionPolicy {
    /// Skip transitions and use the first sprite frame.
    Reduced,
    /// Sample at most once per game tick.
    #[default]
    Tick,
    /// Share updates every two ticks.
    Economy,
    /// Live native dialogs allow one refresh per 200 milliseconds.
    NativeDialog,
}
impl MotionPolicy {
    /// Clamp the earliest pending visual change to the surface cadence.
    pub fn next(self, playing: bool, image_delay: Option<Duration>) -> Option<Duration> {
        let cadence = Duration::from_millis(match self {
            Self::Reduced => return None,
            Self::Tick => 50,
            Self::Economy => 100,
            Self::NativeDialog => 200,
        });
        if playing {
            Some(cadence)
        } else {
            image_delay.map(|delay| delay.max(cadence))
        }
    }
}

#[test]
fn seek_and_replay_preserve_endpoints() {
    let ms = Duration::from_millis;
    let mut a = Animator::new(
        0,
        100,
        ms(0),
        Timeline {
            duration: ms(100),
            ..Default::default()
        },
    );
    a.pause(ms(10));
    a.seek(ms(20), ms(75));
    assert_eq!(a.sample(ms(100), false), (75, false));
    a.cancel(ms(101));
    assert_eq!(a.sample(ms(200), false), (75, false));
    a.replay(ms(300));
    assert_eq!(a.sample(ms(325), false), (25, false));
    assert_eq!(a.finish(), 100);
    assert_eq!(a.sample(ms(330), false), (100, false));
}
