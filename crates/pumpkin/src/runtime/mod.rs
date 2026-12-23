mod game_clock;
mod page;
mod registry;
mod update;

use crate::{
    Connection, Error, Key, NativeDialogFrame, Revision, events, lock,
    resources::Packs,
    schedule::{Event, Inbox},
    screen::compositor::Compositor,
    world::Panels,
};
pub(crate) use page::{ActivePage, Close, PageState, Prepared};
use pumpkin::{entity::player::Player, plugin::Context};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub(super) struct LiveNativeDialog<A> {
    pub frame: Arc<NativeDialogFrame<A>>,
    pub revision: Revision,
    pub player: Weak<Player>,
}
impl<A> LiveNativeDialog<A> {
    pub fn new(frame: Arc<NativeDialogFrame<A>>, player: Weak<Player>) -> Self {
        Self {
            frame,
            revision: Revision::default(),
            player,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Capture {
    pub key: Key,
    pub ticket: forma_runtime::world::WorldInput,
    pub inbox: Weak<Inbox>,
}

pub(crate) struct Runtime {
    pub captures: Mutex<HashMap<Connection, Arc<Capture>>>,
    pub context: Weak<Context>,
    pub(crate) game_clock: Mutex<game_clock::GameClock>,
    sequence: AtomicU64,
    pub pages: registry::Registry<usize>,
    pub(crate) cursor_expiry: Mutex<HashMap<Connection, std::time::Duration>>,
    pub compositor: Arc<Compositor>,
    pub panels: Panels,
    pub packs: Packs,
    pub index: Arc<crate::GlyphIndex>,
    pub host: bool,
    routes: Mutex<HashMap<Key, Weak<Inbox>>>,
    pending: Mutex<HashMap<Connection, crate::PageId>>,
    clients: Mutex<Vec<Weak<Inbox>>>,
    pub stopped: AtomicBool,
}
impl Runtime {
    pub fn install(
        context: &Arc<Context>,
        packs: Packs,
        index: Arc<crate::GlyphIndex>,
        host: bool,
    ) -> Arc<Self> {
        let runtime = Arc::new(Self {
            context: Arc::downgrade(context),
            sequence: AtomicU64::new(uuid::Uuid::new_v4().as_u64_pair().0),
            pages: registry::Registry::new(),
            game_clock: Mutex::default(),
            cursor_expiry: Mutex::default(),
            compositor: Arc::default(),
            panels: Panels::default(),
            packs,
            index,
            host,
            captures: Mutex::default(),
            pending: Mutex::default(),
            routes: Mutex::default(),
            clients: Mutex::default(),
            stopped: AtomicBool::new(false),
        });
        events::register(context, &runtime);
        runtime
    }
    pub fn next(&self) -> Result<u64, Error> {
        if self.stopped.load(Ordering::Acquire) {
            return Err(Error::Expired);
        }
        self.sequence
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| Error::Exhausted("surface sequence"))
    }
    pub fn connect(&self, inbox: &Arc<Inbox>) {
        let mut clients = lock(&self.clients);
        clients.retain(|c| c.strong_count() > 0);
        clients.push(Arc::downgrade(inbox));
    }
    pub fn broadcast(&self, event: impl Fn() -> Event) {
        lock(&self.clients).retain(|client| {
            if let Some(inbox) = client.upgrade() {
                inbox.push(event());
                true
            } else {
                false
            }
        });
    }
    pub fn register(&self, key: Key, inbox: &Arc<Inbox>) {
        lock(&self.routes).insert(key, Arc::downgrade(inbox));
    }
    pub fn route(&self, key: Key) -> Result<Weak<Inbox>, Error> {
        lock(&self.routes).get(&key).cloned().ok_or(Error::Expired)
    }
    pub fn pending(&self, user: Connection, next: Option<crate::PageId>) {
        let mut pending = lock(&self.pending);
        let old = match next {
            Some(id) => pending.insert(user, id),
            None => pending.remove(&user),
        };
        drop(pending);
        if let Some(id) = old {
            self.retire_route(Key::Page(id));
        }
    }
    pub fn clear_pending(&self, user: Connection, id: crate::PageId) -> bool {
        let mut pending = lock(&self.pending);
        if pending.get(&user) != Some(&id) {
            return false;
        }
        pending.remove(&user);
        true
    }
    pub fn resume(&self, key: Key) {
        if let Some(inbox) = lock(&self.routes).get(&key).and_then(Weak::upgrade) {
            inbox.schedule(
                key,
                crate::schedule::Task::Render,
                std::time::Instant::now(),
            );
        }
    }
    pub fn retire_route(&self, key: Key) {
        if let Some(inbox) = lock(&self.routes).remove(&key).and_then(|r| r.upgrade()) {
            inbox.cancel(key);
            inbox.push(Event::Removed(key));
        }
    }
    pub fn dispatch(&self, input: crate::Interaction) -> Result<(), Error> {
        let inbox = lock(&self.routes)
            .get(&input.key)
            .and_then(Weak::upgrade)
            .ok_or(Error::Expired)?;
        inbox.push(Event::Input(input));
        Ok(())
    }
    pub fn left(&self, user: Connection) {
        lock(&self.captures).remove(&user);
        let _ = self.pages.remove(user);
        self.pending(user, None);
        self.packs.remove(user);
        self.panels.forget(user);
        self.compositor.forget(user);
        self.broadcast(|| Event::Left(user));
    }
    pub fn shutdown(&self) -> Result<(), Error> {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let pages = self.pages.shutdown(ActivePage::shutdown);
        self.panels.shutdown();
        for (key, route) in std::mem::take(&mut *lock(&self.routes)) {
            if let Some(inbox) = route.upgrade() {
                inbox.push(Event::Removed(key));
            }
        }
        let clear = self.compositor.shutdown();
        pages.map(drop).and(clear)
    }
}
