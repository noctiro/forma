//! Queues contain only owned data. Callbacks stay in the plugin that registered them.
mod subscribers;
use crate::{Connection, Interaction, Key, lock};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{
    collections::BTreeSet,
    sync::{Mutex, Weak},
    time::Instant,
};
pub(crate) use subscribers::{Subscribers, Subscription};

pub(crate) enum Event {
    Input(Interaction),
    Spatial {
        key: Key,
        player: Weak<pumpkin::entity::player::Player>,
        entity_id: i32,
        button: forma_model::MouseButton,
    },
    CancelPickup(Connection, std::sync::Arc<crate::runtime::Capture>),
    Removed(Key),
    Left(Connection),
    Ready(Connection),
    Failed(Connection),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Task {
    Render,
    Animation,
    Wake,
}

// Count live entries for the reuse limit. A hash table can reserve almost
// twice as many slots as requested, even at exactly MAX_RETAINED keys.
const MAX_RETAINED: usize = 1024;

fn sparse(len: usize, capacity: usize) -> bool {
    capacity > MAX_RETAINED * 2 && len <= capacity / 4
}

#[derive(Default)]
struct Queue {
    dirty: FxHashMap<usize, Weak<Subscribers>>,
    // A mount owns one model subscription. Only a pending job can enqueue
    // the same mount through a second group.
    has_jobs: bool,
    events: Vec<Event>,
    ready: Vec<(Key, Task)>,
    // Only internally assigned mount IDs reach this set.
    seen: FxHashSet<Key>,
    active: FxHashMap<(Key, Task), Instant>,
    due: BTreeSet<(Instant, Key, Task)>,
}
impl Queue {
    fn trim_timers(&mut self) {
        if sparse(self.active.len(), self.active.capacity()) {
            self.active.shrink_to_fit();
        }
    }
}
#[derive(Default)]
pub(crate) struct Inbox(Mutex<Queue>);
impl Inbox {
    pub fn push(&self, event: Event) {
        lock(&self.0).events.push(event);
    }
    // A second packet may arrive before the first proposal is published,
    // including a reversal at what is still an end stop on the visible frame.
    pub fn queue_wheel(
        &self,
        player: &Weak<pumpkin::entity::player::Player>,
        key: Key,
        generation: u64,
        route: forma_render::ScrollRoute,
        point: [i32; 2],
        delta: [i32; 2],
    ) -> bool {
        use crate::InteractionEvent::Wheel;
        let mut queue = lock(&self.0);
        if let Some(Event::Input(previous)) = queue.events.last_mut()
            && previous.key == key
            && previous.generation == generation
            && previous.player.ptr_eq(player)
            && let Wheel { target, deltas, .. } = &mut previous.event
            && *target == route.target
        {
            if !route.can_scroll
                && !deltas
                    .iter()
                    .any(|d| (0..2).any(|i| d[i].signum() * delta[i].signum() < 0))
            {
                return false;
            }
            if let Some(last) = deltas.last_mut()
                && last.map(i32::signum) == delta.map(i32::signum)
                && let (Some(x), Some(y)) =
                    (last[0].checked_add(delta[0]), last[1].checked_add(delta[1]))
            {
                *last = [x, y];
            } else {
                deltas.push(delta);
            }
            return true;
        }
        if !route.requires_dispatch {
            return false;
        }
        queue.events.push(Event::Input(Interaction {
            player: Weak::clone(player),
            key,
            generation,
            event: Wheel {
                target: route.target,
                point,
                deltas: smallvec::SmallVec::from([delta]),
            },
        }));
        true
    }

    pub fn dispatch_events(&self, visit: impl FnMut(Event)) {
        let mut events = {
            let mut queue = lock(&self.0);
            if queue.events.is_empty() {
                return;
            }
            std::mem::take(&mut queue.events)
        };
        events.drain(..).for_each(visit);
        let mut queue = lock(&self.0);
        // A callback may already have enqueued the next tick's events.
        if queue.events.is_empty() && events.capacity() <= MAX_RETAINED {
            queue.events = events;
        }
    }
    pub fn schedule(&self, key: Key, task: Task, at: Instant) {
        let mut queue = lock(&self.0);
        // Render reads the latest state. A burst of writes must not postpone it.
        if let Some(&old) = queue.active.get(&(key, task))
            && (old == at || (matches!(task, Task::Render | Task::Animation) && old < at))
        {
            return;
        }
        if let Some(old) = queue.active.insert((key, task), at) {
            queue.due.remove(&(old, key, task));
        }
        queue.due.insert((at, key, task));
    }
    pub fn unschedule(&self, key: Key, task: Task) {
        let mut queue = lock(&self.0);
        if let Some(old) = queue.active.remove(&(key, task)) {
            queue.due.remove(&(old, key, task));
            queue.trim_timers();
        }
    }
    pub fn cancel(&self, key: Key) {
        let mut queue = lock(&self.0);
        for task in [Task::Render, Task::Animation, Task::Wake] {
            if let Some(old) = queue.active.remove(&(key, task)) {
                queue.due.remove(&(old, key, task));
            }
        }
        queue.trim_timers();
    }
    pub fn dispatch_due(&self, now: Instant, visit: impl FnOnce(&[(Key, Task)])) {
        let mut queue = lock(&self.0);
        if queue.dirty.is_empty() && queue.due.first().is_none_or(|(at, ..)| *at > now) {
            drop(queue);
            visit(&[]);
            return;
        }
        let mut ready = std::mem::take(&mut queue.ready);
        let Queue {
            dirty,
            has_jobs,
            active,
            due,
            seen,
            ..
        } = &mut *queue;
        let groups = dirty.len();
        let deduplicate = std::mem::take(has_jobs) && groups > 1;
        for group in dirty.drain().filter_map(|(_, group)| group.upgrade()) {
            let keys = lock(&group.keys);
            if !deduplicate && active.is_empty() {
                keys.append_renders(&mut ready);
                continue;
            }
            if deduplicate {
                // A completion can cover the same full set as a model update.
                ready.reserve(keys.len().saturating_sub(ready.len()));
                seen.reserve(keys.len().saturating_sub(seen.len()));
            } else {
                ready.reserve(keys.len());
            }
            keys.for_each(|key| {
                if deduplicate && !seen.insert(key) {
                    return;
                }
                if active.is_empty() {
                    ready.push((key, Task::Render));
                    return;
                }
                for task in [Task::Render, Task::Animation] {
                    if let Some(&at) = active.get(&(key, task))
                        && (task == Task::Render || at <= now)
                    {
                        active.remove(&(key, task));
                        due.remove(&(at, key, task));
                    }
                }
                ready.push((key, Task::Render));
            });
        }
        if groups > MAX_RETAINED {
            *dirty = FxHashMap::default();
        }
        let groups_end = ready.len();
        if deduplicate {
            if seen.len() > MAX_RETAINED {
                *seen = FxHashSet::default();
            } else {
                seen.clear();
            }
        }
        while let Some(&(at, key, task)) = queue.due.first()
            && at <= now
        {
            queue.due.pop_first();
            queue.active.remove(&(key, task));
            // A fresh declaration also samples running transitions.
            let other = match task {
                Task::Animation => Some(Task::Render),
                Task::Render => Some(Task::Animation),
                Task::Wake => None,
            };
            if let Some(other) = other
                && let Some(&due) = queue.active.get(&(key, other))
                && due <= now
            {
                queue.due.remove(&(due, key, other));
                queue.active.remove(&(key, other));
                ready.push((key, Task::Render));
            } else {
                ready.push((key, task));
            }
        }
        queue.trim_timers();
        drop(queue);
        // A model change and a frame completion can reach the same mount.
        // Keep the timed tasks in deadline order after the group reads.
        if deduplicate {
            ready[..groups_end].sort_unstable_by_key(|&(key, _)| key);
        }
        visit(&ready);
        if ready.len() <= MAX_RETAINED && ready.capacity() != 0 {
            ready.clear();
            // Uneven groups can make Vec double past the limit even when
            // every live key fits. Keep that batch reusable on the next tick.
            ready.shrink_to(MAX_RETAINED);
            lock(&self.0).ready = ready;
        }
    }

    #[cfg(test)]
    pub fn due(&self, now: Instant) -> Vec<(Key, Task)> {
        let mut result = Vec::new();
        self.dispatch_due(now, |tasks| result.extend_from_slice(tasks));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, time::Duration};

    #[test]
    fn wheel_bursts_keep_turns_and_stop_at_unrelated_input() {
        let inbox = Inbox::default();
        let key = Key::Page(crate::PageId(1));
        let player = Weak::new();
        let append = |generation, target, delta: i32| {
            let route = forma_render::ScrollRoute {
                target,
                can_scroll: delta > 0,
                requires_dispatch: delta > 0,
            };
            inbox.queue_wheel(&player, key, generation, route, [4, 5], [0, delta])
        };
        assert!(!append(1, 0, -24));
        assert!(append(1, 0, 24));
        assert!(append(1, 0, 24));
        assert!(append(1, 0, -24));
        assert!(!append(1, 1, -24));
        assert!(!append(2, 0, -24));
        assert!(append(2, 0, 24));
        assert!(append(2, 1, 24));
        inbox.push(Event::Removed(key));
        assert!(!append(2, 1, -24));
        let mut bursts = Vec::new();
        inbox.dispatch_events(|event| {
            if let Event::Input(input) = event
                && let crate::InteractionEvent::Wheel { deltas, .. } = input.event
            {
                bursts.push(deltas.into_vec());
            }
        });
        assert_eq!(
            bursts,
            [vec![[0, 48], [0, -24]], vec![[0, 24]], vec![[0, 24]]]
        );
    }

    #[test]
    fn callbacks_can_enqueue_more_work_without_changing_the_active_batch() {
        let inbox = Inbox::default();
        let first = Key::Page(crate::PageId(1));
        let next = Key::Page(crate::PageId(2));
        inbox.push(Event::Removed(first));
        inbox.dispatch_events(|event| {
            assert!(matches!(event, Event::Removed(key) if key == first));
            inbox.push(Event::Removed(next));
        });
        let mut received = Vec::new();
        inbox.dispatch_events(|event| {
            if let Event::Removed(key) = event {
                received.push(key);
            }
        });
        assert_eq!(received, [next]);
        let now = Instant::now();
        inbox.schedule(first, Task::Render, now);
        inbox.dispatch_due(now, |tasks| {
            assert_eq!(tasks, [(first, Task::Render)]);
            inbox.schedule(next, Task::Wake, now);
        });
        assert_eq!(inbox.due(now), [(next, Task::Wake)]);
    }

    #[test]
    fn dropping_one_waiter_keeps_the_same_mount_subscribed() {
        let inbox = Arc::new(Inbox::default());
        let group = Arc::new(Subscribers::new(&inbox));
        let key = Key::World(crate::WorldId(1));
        let first = group.subscribe(key);
        let second = group.subscribe(key);
        drop(first);
        group.wake();
        assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
        drop(second);
        group.wake();
        assert!(lock(&inbox.0).dirty.is_empty());
    }

    #[test]
    fn waking_a_group_reads_live_subscriptions_and_skips_empty_groups() {
        let inbox = Arc::new(Inbox::default());
        let group = Arc::new(Subscribers::new(&inbox));
        let first = Key::Page(crate::PageId(1));
        let second = Key::Hud(crate::HudId(2));
        group.wake();
        assert!(lock(&inbox.0).dirty.is_empty());
        let a = group.subscribe(first);
        let b = group.subscribe(second);
        std::thread::scope(|scope| {
            scope.spawn(|| group.wake());
        });
        drop(a);
        assert_eq!(inbox.due(Instant::now()), [(second, Task::Render)]);
        drop(b);
        group.wake();
        assert!(lock(&inbox.0).dirty.is_empty());
        let _again = group.subscribe(first);
        group.wake();
        assert_eq!(inbox.due(Instant::now()), [(first, Task::Render)]);
    }

    #[test]
    fn concurrent_model_group_switches_deliver_a_key_once_per_tick_without_a_seen_set() {
        let inbox = Arc::new(Inbox::default());
        let a = Arc::new(Subscribers::new(&inbox));
        let b = Arc::new(Subscribers::new(&inbox));
        let key = Key::Page(crate::PageId(1));
        let mut watch = Some(a.subscribe(key));
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                for _ in 0..1024 {
                    inbox.switch_model(&mut watch, key, Some(&b));
                    inbox.switch_model(&mut watch, key, Some(&a));
                }
            });
            start.wait();
            for _ in 0..1024 {
                a.invalidate_model();
                b.invalidate_model();
                assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
            }
        });
        assert_eq!(lock(&inbox.0).seen.capacity(), 0);
        // The same key can also be waiting for an asynchronous frame.
        let job = Arc::new(Subscribers::new(&inbox));
        let _pending = job.subscribe(key);
        a.invalidate_model();
        b.invalidate_model();
        job.wake();
        assert_eq!(inbox.due(Instant::now()), [(key, Task::Render)]);
        assert!(!lock(&inbox.0).has_jobs);
    }

    #[test]
    fn uneven_model_groups_reuse_one_bounded_batch() {
        let inbox = Arc::new(Inbox::default());
        let a = Arc::new(Subscribers::new(&inbox));
        let b = Arc::new(Subscribers::new(&inbox));
        let _mounted: Vec<_> = (0..MAX_RETAINED)
            .map(|i| {
                let group = if i < MAX_RETAINED * 3 / 4 { &a } else { &b };
                group.subscribe(Key::Page(crate::PageId(i as u64)))
            })
            .collect();
        a.invalidate_model();
        assert_eq!(inbox.due(Instant::now()).len(), MAX_RETAINED * 3 / 4);
        for _ in 0..3 {
            a.invalidate_model();
            b.invalidate_model();
            assert_eq!(inbox.due(Instant::now()).len(), MAX_RETAINED);
            assert_eq!(lock(&inbox.0).ready.capacity(), MAX_RETAINED);
        }
    }

    #[test]
    fn a_full_batch_reuses_storage_until_the_number_of_live_keys_exceeds_the_limit() {
        let inbox = Arc::new(Inbox::default());
        let model = Arc::new(Subscribers::new(&inbox));
        let job = Arc::new(Subscribers::new(&inbox));
        let _subscriptions: Vec<_> = (0..MAX_RETAINED as u64)
            .map(|id| {
                let key = Key::Page(crate::PageId(id));
                (model.subscribe(key), job.subscribe(key))
            })
            .collect();
        let mut first = None;
        for _ in 0..3 {
            model.wake();
            job.wake();
            inbox.dispatch_due(Instant::now(), |tasks| {
                assert_eq!(tasks.len(), MAX_RETAINED);
                assert!(tasks.windows(2).all(|pair| pair[0] < pair[1]));
                assert_eq!(*first.get_or_insert(tasks.as_ptr()), tasks.as_ptr());
            });
            let queue = lock(&inbox.0);
            assert!(queue.seen.is_empty());
            assert!(queue.seen.capacity() >= MAX_RETAINED);
            assert_eq!(queue.ready.capacity(), MAX_RETAINED);
        }
    }

    #[test]
    fn disconnects_and_completed_jobs_release_large_tables_without_losing_a_timer() {
        let inbox = Arc::new(Inbox::default());
        let model = Arc::new(Subscribers::new(&inbox));
        let now = Instant::now();
        let count = MAX_RETAINED as u64 * 4;
        let key = |id| Key::World(crate::WorldId(id));
        let jobs: Vec<_> = (0..count)
            .map(|id| {
                let job = Arc::new(Subscribers::new(&inbox));
                let pending = job.subscribe(key(id));
                job.wake();
                inbox.schedule(key(id), Task::Wake, now);
                (pending, model.subscribe(key(id)))
            })
            .collect();
        for id in 1..count {
            inbox.cancel(key(id));
        }
        drop(jobs);
        assert!(matches!(*lock(&model.keys), subscribers::Members::Empty));
        assert_eq!(inbox.due(now), [(key(0), Task::Wake)]);
        let queue = lock(&inbox.0);
        assert_eq!(queue.dirty.capacity(), 0);
        assert!(queue.active.capacity() <= MAX_RETAINED * 2);
        assert!(queue.due.is_empty());
    }

    #[test]
    fn overlapping_groups_keep_timers_ordered_and_release_burst_storage() {
        let inbox = Arc::new(Inbox::default());
        let model = Arc::new(Subscribers::new(&inbox));
        let job = Arc::new(Subscribers::new(&inbox));
        let key = |id| Key::Page(crate::PageId(id));
        let _subscriptions: Vec<_> = (0..=MAX_RETAINED as u64)
            .map(|id| {
                (
                    model.subscribe(key(id)),
                    (id % 2 == 0).then(|| job.subscribe(key(id))),
                )
            })
            .collect();
        let now = Instant::now();
        let later = now + Duration::from_millis(1);
        model.wake();
        job.wake();
        inbox.schedule(key(1), Task::Wake, later);
        inbox.schedule(key(2), Task::Wake, now);
        inbox.schedule(key(0), Task::Animation, now);
        inbox.schedule(key(4), Task::Animation, later + Duration::from_millis(1));
        inbox.dispatch_due(later, |tasks| {
            let (renders, timers) = tasks.split_at(MAX_RETAINED + 1);
            assert!(
                renders
                    .iter()
                    .enumerate()
                    .all(|(i, &task)| task == (key(i as u64), Task::Render))
            );
            assert_eq!(timers, [(key(2), Task::Wake), (key(1), Task::Wake)]);
        });
        let queue = lock(&inbox.0);
        assert_eq!(queue.seen.capacity(), 0);
        assert_eq!(queue.ready.capacity(), 0);
        drop(queue);
        assert_eq!(
            inbox.due(later + Duration::from_millis(1)),
            [(key(4), Task::Animation)]
        );
        for _ in 0..=MAX_RETAINED {
            inbox.push(Event::Removed(key(5)));
        }
        inbox.dispatch_events(|_| {});
        assert_eq!(lock(&inbox.0).events.capacity(), 0);
    }

    #[test]
    fn frame_completion_and_model_change_trigger_one_read() {
        let inbox = Arc::new(Inbox::default());
        let state = Arc::new(Subscribers::new(&inbox));
        let job = Arc::new(Subscribers::new(&inbox));
        let key = Key::Page(crate::PageId(1));
        let _mounted = state.subscribe(key);
        let _waiting = job.subscribe(key);
        let now = Instant::now();
        for timed in [false, true] {
            if timed {
                inbox.schedule(key, Task::Animation, now);
                inbox.schedule(key, Task::Render, now);
            }
            state.invalidate_model();
            job.wake();
            assert_eq!(inbox.due(now), [(key, Task::Render)]);
            assert!(inbox.due(now).is_empty());
        }
    }

    #[test]
    fn writes_share_the_earliest_render_but_timers_can_be_replaced() {
        let inbox = Inbox::default();
        let key = Key::Page(crate::PageId(1));
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        inbox.schedule(key, Task::Wake, now);
        inbox.schedule(key, Task::Wake, later);
        inbox.schedule(key, Task::Render, later);
        for offset in 0..128 {
            inbox.schedule(key, Task::Render, now + Duration::from_millis(offset));
        }
        inbox.schedule(key, Task::Animation, now);
        assert!(inbox.due(now) == [(key, Task::Render)]);
        assert!(inbox.due(later) == [(key, Task::Wake)]);
        assert!(inbox.due(later).is_empty());
    }
}
