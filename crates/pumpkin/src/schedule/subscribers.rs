//! A pending render often has just one waiter. Store that key inline until
//! another mount joins the same model or job.
use super::{Inbox, Task, sparse};
use crate::{Key, lock};
use forma_runtime::Dependencies;
use rustc_hash::FxHashMap;
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(super) enum Members {
    #[default]
    Empty,
    One(Key, usize),
    Many(FxHashMap<Key, usize>),
}

impl Members {
    fn insert(&mut self, key: Key) {
        match self {
            Self::Empty => *self = Self::One(key, 1),
            Self::One(first, count) => {
                if *first == key {
                    *count += 1;
                } else {
                    *self = Self::Many([(*first, *count), (key, 1)].into_iter().collect());
                }
            }
            Self::Many(keys) => *keys.entry(key).or_default() += 1,
        }
    }

    fn remove(&mut self, key: Key) {
        match self {
            Self::Empty => {}
            Self::One(first, count) => {
                if *first == key {
                    *count -= 1;
                    if *count == 0 {
                        *self = Self::Empty;
                    }
                }
            }
            Self::Many(keys) => {
                let Some(n) = keys.get_mut(&key) else { return };
                *n -= 1;
                if *n != 0 {
                    return;
                }
                keys.remove(&key);
                if keys.len() == 1 {
                    if let Some((&last, &count)) = keys.iter().next() {
                        *self = Self::One(last, count);
                    }
                } else if sparse(keys.len(), keys.capacity()) {
                    keys.shrink_to_fit();
                }
            }
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(..) => 1,
            Self::Many(keys) => keys.len(),
        }
    }

    pub fn for_each(&self, mut visit: impl FnMut(Key)) {
        match self {
            Self::Empty => {}
            Self::One(key, _) => visit(*key),
            Self::Many(keys) => keys.keys().copied().for_each(visit),
        }
    }

    pub fn append_renders(&self, ready: &mut Vec<(Key, Task)>) {
        match self {
            Self::Empty => {}
            Self::One(key, _) => ready.push((*key, Task::Render)),
            Self::Many(keys) => ready.extend(keys.keys().map(|&key| (key, Task::Render))),
        }
    }
}

/// Dropping a mount or abandoning a pending frame removes its wake-up.
pub(crate) struct Subscription {
    group: Arc<Subscribers>,
    key: Key,
}
impl Subscription {
    pub(crate) fn fields(&self) -> &Dependencies {
        &self.group.fields
    }
}
impl Inbox {
    // The tick expands model groups under this lock. A switch, including a
    // detour through a model-independent view, must not deliver a key twice.
    pub(crate) fn switch_model(
        self: &Arc<Self>,
        current: &mut Option<Subscription>,
        key: Key,
        next: Option<&Arc<Subscribers>>,
    ) {
        debug_assert!(
            current
                .as_ref()
                .is_none_or(|sub| sub.key == key && sub.group.belongs_to(self))
        );
        debug_assert!(next.is_none_or(|group| group.belongs_to(self)));
        let _queue = lock(&self.0);
        *current = next.map(|group| group.subscribe(key));
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        let mut keys = lock(&self.group.keys);
        keys.remove(self.key);
        if matches!(*keys, Members::Empty) {
            self.group.waiting.store(false, Ordering::Release);
        }
    }
}

/// One notification per model or pending job. Expand to live keys only
/// when draining a tick, regardless of how many writes preceded it.
pub(crate) struct Subscribers {
    inbox: Weak<Inbox>,
    // All members observe the same fields. Keep a single mask per group,
    // including when the mask owns storage for a large model.
    pub(crate) fields: Dependencies,
    pub(super) keys: Mutex<Members>,
    // Published under the key lock. Workers only need to know whether
    // there are waiters. The tick still reads the live set under its lock.
    waiting: AtomicBool,
}
impl Subscribers {
    pub fn new(inbox: &Arc<Inbox>) -> Self {
        Self::for_model(inbox, Dependencies::all())
    }
    pub(crate) fn for_model(inbox: &Arc<Inbox>, fields: Dependencies) -> Self {
        Self {
            inbox: Arc::downgrade(inbox),
            fields,
            keys: Mutex::default(),
            waiting: AtomicBool::new(false),
        }
    }
    pub fn belongs_to(&self, inbox: &Arc<Inbox>) -> bool {
        self.inbox.as_ptr() == Arc::as_ptr(inbox)
    }
    pub fn subscribe(self: &Arc<Self>, key: Key) -> Subscription {
        let mut keys = lock(&self.keys);
        keys.insert(key);
        if keys.len() == 1 {
            self.waiting.store(true, Ordering::Release);
        }
        Subscription {
            group: Arc::clone(self),
            key,
        }
    }
    pub fn wake(self: &Arc<Self>) {
        if self.waiting.load(Ordering::Acquire) {
            self.enqueue(true);
        }
    }
    pub(crate) fn invalidate_model(self: &Arc<Self>) -> bool {
        self.enqueue(false)
    }
    fn enqueue(self: &Arc<Self>, job: bool) -> bool {
        let Some(inbox) = self.inbox.upgrade() else {
            return false;
        };
        let mut queue = lock(&inbox.0);
        queue.has_jobs |= job;
        queue
            .dirty
            .entry(Arc::as_ptr(self) as usize)
            .or_insert_with(|| Arc::downgrade(self));
        true
    }
}
