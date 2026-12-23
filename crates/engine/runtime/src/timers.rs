//! Timers are consumed in deadline order, with declaration order breaking ties.
use std::{collections::VecDeque, time::Duration};

/// An owned deadline queue. Messages can be moved out without implementing `Clone`.
#[derive(Clone, Debug)]
pub struct Timers<M>(VecDeque<(Duration, M)>);

impl<M> Default for Timers<M> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<M> Timers<M> {
    /// Queue a message for `now + delay`, preserving insertion order for ties.
    pub fn schedule(&mut self, now: Duration, delay: Duration, message: M) {
        self.insert(now.saturating_add(delay), message);
    }

    fn insert(&mut self, due: Duration, message: M) {
        if self.0.back().is_none_or(|(at, _)| *at <= due) {
            self.0.push_back((due, message));
        } else {
            let slot = self.0.partition_point(|(at, _)| *at <= due);
            self.0.insert(slot, (due, message));
        }
    }

    /// Return the earliest absolute deadline, if any.
    pub fn next_due(&self) -> Option<Duration> {
        self.0.front().map(|(at, _)| *at)
    }

    /// Remove messages due at or before `now` in delivery order.
    pub fn take_due(&mut self, now: Duration) -> Vec<M> {
        self.drain_due(now).collect()
    }

    fn drain_due(&mut self, now: Duration) -> impl ExactSizeIterator<Item = M> + '_ {
        // Count only the due prefix. Draining it advances the head without
        // moving the remaining messages, even when a single timer fires.
        let count = self.0.iter().take_while(|(at, _)| *at <= now).count();
        self.0.drain(..count).map(|(_, msg)| msg)
    }

    /// Keep matching messages without changing their deadline order.
    pub fn retain(&mut self, mut keep: impl FnMut(&M) -> bool) {
        self.0.retain(|(_, message)| keep(message));
    }

    /// Cancel every pending message.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_clone_messages_are_consumed_once_in_deadline_order() {
        struct Message(u8);
        let mut timers = Timers::default();
        for (deadline, value) in [(2, 3), (1, 1), (1, 2)] {
            timers.schedule(
                Duration::ZERO,
                Duration::from_millis(deadline),
                Message(value),
            );
        }
        let now = Duration::from_millis(1);
        let batch = timers.take_due(now);
        assert!(matches!(batch.as_slice(), [Message(1), Message(2)]));
        assert!(timers.take_due(now).is_empty());
        assert!(matches!(
            timers.take_due(Duration::MAX).as_slice(),
            [Message(3)]
        ));
    }

    #[test]
    fn deadlines_are_stable_across_wraparound_and_out_of_order_insertion() {
        let mut queue = Timers::default();
        let ms = Duration::from_millis;
        for i in 0..64 {
            queue.schedule(Duration::ZERO, ms(i), i);
        }
        assert_eq!(queue.take_due(ms(55)), (0..56).collect::<Vec<_>>());
        for i in 64..100 {
            queue.schedule(ms(56), ms(i - 56), i);
        }
        queue.schedule(ms(50), ms(20), 700);
        queue.schedule(ms(70), Duration::ZERO, 701);
        queue.schedule(ms(54), ms(1), 550);
        assert_eq!(queue.next_due(), Some(ms(55)));
        assert!(queue.take_due(ms(54)).is_empty());
        assert_eq!(queue.take_due(ms(55)), [550]);
        assert_eq!(queue.take_due(ms(69)), (56..70).collect::<Vec<_>>());
        assert_eq!(queue.take_due(ms(70)), [70, 700, 701]);
        assert_eq!(queue.next_due(), Some(ms(71)));
        queue.schedule(Duration::MAX, ms(1), 999);
        assert_eq!(queue.take_due(ms(100)), (71..100).collect::<Vec<_>>());
        assert_eq!(queue.next_due(), Some(Duration::MAX));
        queue.clear();
        assert_eq!(queue.next_due(), None);
    }
}
