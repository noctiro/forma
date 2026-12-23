//! Coalesce adjacent delayed commands and check mount liveness at delivery.
use crate::{Error, lock};
use forma_runtime::Timers;
use std::{sync::Mutex, time::Duration};

// Adjacent delays share one lock and wake registration. Stop before a command
// that may invoke user code, replace the wake or close this page.
pub(super) fn enqueue_timers<M>(
    timers: &Mutex<Timers<M>>,
    elapsed: Duration,
    batch: impl Iterator<Item = (Duration, M)>,
) -> bool {
    let mut timers = lock(timers);
    let previous = timers.next_due();
    for (delay, message) in batch {
        timers.schedule(elapsed, delay, message);
    }
    timers.next_due() != previous
}

// A callback can navigate or schedule more work. Never call it under the timer lock.
pub(super) fn deliver_due<M>(
    timers: &Mutex<Timers<M>>,
    elapsed: Duration,
    active: impl Fn() -> bool,
    mut deliver: impl FnMut(M) -> Result<(), Error>,
) -> Result<(), Error> {
    let due = lock(timers).take_due(elapsed);
    let mut result = Ok(());
    for message in due {
        if !active() {
            break;
        }
        let delivered = deliver(message);
        result = result.and(delivered);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn consecutive_delays_keep_tie_order() {
        #[derive(Debug, PartialEq)]
        struct Message(u32);
        let timers = Mutex::new(Timers::default());
        let now = Duration::from_millis(12);
        let delay = Duration::from_millis(4);
        enqueue_timers(&timers, now, (0..1024).map(|i| (delay, Message(i))));
        let mut queue = lock(&timers);
        assert_eq!(queue.next_due(), Some(now + delay));
        assert_eq!(
            queue.take_due(now + delay),
            (0..1024).map(Message).collect::<Vec<_>>()
        );
    }

    #[test]
    fn later_messages_do_not_rearm_or_postpone_the_queue_head() {
        let timers = Mutex::default();
        let enqueue = |now, delay| {
            enqueue_timers(
                &timers,
                Duration::from_millis(now),
                std::iter::once((Duration::from_millis(delay), now)),
            )
        };
        assert!(enqueue(0, 300));
        assert!(!enqueue(100, 200));
        assert!(!enqueue(200, 800));
        assert!(!enqueue(300, 1000));
        assert_eq!(lock(&timers).take_due(Duration::from_millis(300)), [0, 100]);
        assert!(enqueue(400, 10));
    }

    #[test]
    fn navigation_discards_the_rest_of_an_already_due_batch() {
        let timers = Mutex::new(Timers::default());
        for message in ["open", "stale"] {
            lock(&timers).schedule(Duration::ZERO, Duration::ZERO, message);
        }
        let live = Cell::new(true);
        let mut received = Vec::new();
        deliver_due(
            &timers,
            Duration::ZERO,
            || live.get(),
            |message| {
                received.push(message);
                live.set(false);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(received, ["open"]);
        assert!(lock(&timers).next_due().is_none());
    }

    #[test]
    fn a_failed_message_preserves_other_deadlines_and_new_work_waits_for_the_next_tick() {
        let timers = Mutex::new(Timers::default());
        for message in [1, 2] {
            lock(&timers).schedule(Duration::ZERO, Duration::ZERO, message);
        }
        let mut received = Vec::new();
        let result = deliver_due(
            &timers,
            Duration::ZERO,
            || true,
            |message| {
                received.push(message);
                if message == 1 {
                    return Err(Error::InvalidInput("rejected"));
                }
                timers
                    .try_lock()
                    .unwrap()
                    .schedule(Duration::ZERO, Duration::ZERO, 3);
                Ok(())
            },
        );
        assert!(matches!(result, Err(Error::InvalidInput("rejected"))));
        assert_eq!(received, [1, 2]);
        assert_eq!(lock(&timers).take_due(Duration::ZERO), [3]);
    }
}
