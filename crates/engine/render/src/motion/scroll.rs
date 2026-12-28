//! Optional animated scrolling for model-owned virtual viewports.
use super::{Decay, Motion};
use forma_model::{ScrollTarget, VirtualWindow};
use std::{hash::Hash, time::Duration};

#[derive(Debug, Clone, Copy)]
enum Drive {
    Seek(u64, Motion),
    Fling(f64, Decay),
}

/// A vertical scroll operation. Keep one per viewport and sample on visual ticks.
/// Direct manipulation, restoration and changes to the scroll extent cancel playback.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct ScrollMotion {
    origin: u64,
    last: u64,
    maximum: u64,
    start: Duration,
    drive: Drive,
    finished: bool,
}

impl ScrollMotion {
    fn new<K: Eq + Hash>(window: &VirtualWindow<K>, start: Duration, drive: Drive) -> Self {
        Self {
            origin: window.scroll_offset(),
            last: window.scroll_offset(),
            maximum: window.scroll_extent().maximum[1],
            start,
            drive,
            finished: false,
        }
    }

    /// Resolve a destination against the shared row index without rendering intermediate rows.
    pub fn seek<K: Eq + Hash>(
        window: &VirtualWindow<K>,
        target: &ScrollTarget,
        now: Duration,
        motion: Motion,
    ) -> Option<Self> {
        let mut dest = window.clone();
        dest.seek(target)
            .then(|| Self::new(window, now, Drive::Seek(dest.scroll_offset(), motion)))
    }

    /// Launch with pixels per second. A non-finite or zero speed produces no operation.
    pub fn fling<K: Eq + Hash>(
        window: &VirtualWindow<K>,
        velocity: f64,
        decay: Decay,
        now: Duration,
    ) -> Option<Self> {
        (velocity.is_finite() && velocity != 0.)
            .then(|| Self::new(window, now, Drive::Fling(velocity, decay)))
    }

    /// Update the window and return whether another frame is needed.
    /// Reduced motion jumps to a requested destination and suppresses momentum.
    pub fn advance<K: Eq + Hash>(
        &mut self,
        window: &mut VirtualWindow<K>,
        now: Duration,
        reduced: bool,
    ) -> bool {
        if self.finished
            || window.scroll_offset() != self.last
            || window.scroll_extent().maximum[1] != self.maximum
        {
            self.finished = true;
            return false;
        }
        let elapsed = now.saturating_sub(self.start);
        let (next, done) = match self.drive {
            Drive::Seek(to, motion) => {
                let (t, done) = motion.sample(elapsed);
                if reduced || done || to == self.origin {
                    (to, true)
                } else {
                    let delta = (i128::from(to) - i128::from(self.origin)) as f64 * t;
                    (self.shift(delta), false)
                }
            }
            Drive::Fling(_, _) if reduced => (self.last, true),
            Drive::Fling(speed, decay) => {
                let (delta, v) = decay.sample(speed, elapsed);
                let offset = self.shift(delta);
                (
                    offset,
                    v.abs() < 1.
                        || (speed < 0. && offset == 0)
                        || (speed > 0. && offset == self.maximum),
                )
            }
        };
        window.scroll_to(next);
        self.last = window.scroll_offset();
        self.finished = done;
        !done
    }

    fn shift(&self, delta: f64) -> u64 {
        i128::from(self.origin)
            .saturating_add(delta.round() as i128)
            .clamp(0, i128::from(self.maximum)) as u64
    }
}

#[test]
fn stepped_scroll_advances_at_the_boundary_and_stops_at_the_target() {
    let list = forma_model::VirtualList::new((0..100).map(|i| (i, 20))).unwrap();
    let mut window = list.window(50).unwrap();
    let motion = Motion::new()
        .duration_ms(1000)
        .easing(forma_model::Easing::Steps(100.try_into().unwrap()));
    let target = ScrollTarget::Pixels([0, 1000]);
    let mut scroll = ScrollMotion::seek(&window, &target, Duration::ZERO, motion).unwrap();
    let ms = Duration::from_millis;
    assert!(scroll.advance(&mut window, ms(289), false));
    assert_eq!(window.scroll_offset(), 280);
    assert!(scroll.advance(&mut window, ms(290), false));
    assert_eq!(window.scroll_offset(), 290);
    assert!(!scroll.advance(&mut window, ms(1000), false));
    assert_eq!(window.scroll_offset(), 1000);
}

#[test]
fn fling_is_frame_independent_and_yields_to_input() {
    let list = forma_model::VirtualList::new((0..100).map(|i| (i, 20))).unwrap();
    let mut a = list.window(50).unwrap();
    let mut b = a.clone();
    let ms = Duration::from_millis;
    let mut first = ScrollMotion::fling(&a, 1000., Decay::new(3.).unwrap(), ms(0)).unwrap();
    let mut second = first;
    assert!(first.advance(&mut a, ms(50), false));
    assert!(first.advance(&mut a, ms(100), false));
    assert!(second.advance(&mut b, ms(100), false));
    assert_eq!(a.scroll_offset(), b.scroll_offset());
    a.scroll_to(400);
    assert!(!first.advance(&mut a, ms(150), false));
    assert_eq!(a.scroll_offset(), 400);
    assert!(!second.advance(&mut b, ms(150), true));
}
