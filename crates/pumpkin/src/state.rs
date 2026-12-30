use crate::{
    Key,
    declaration::BoundView,
    lock,
    schedule::{Inbox, Subscribers, Subscription},
};
use forma_model::{EngineError, Node};
use forma_render::HudPlacement;
use forma_runtime::{ChangeSet, Dependencies, Store};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Default)]
struct Listeners {
    groups: Mutex<Vec<Weak<Subscribers>>>,
    // Writers advance this under the group lock. Readers sample it before
    // taking the model snapshot, so no group switch can miss a publication.
    generation: AtomicUsize,
}

#[derive(Default)]
pub(crate) struct Observation<'a> {
    listeners: Option<&'a Listeners>,
    generation: usize,
    fields: Dependencies,
}

impl Observation<'_> {
    pub(crate) fn subscribe(self, key: Key, inbox: &Arc<Inbox>) -> Option<Subscription> {
        let mut current = None;
        self.install(key, inbox, &mut current);
        current
    }

    // The mount installs a read only after validating its version.
    // A late reader cannot overwrite the dependencies of a newer frame.
    pub(crate) fn install(self, key: Key, inbox: &Arc<Inbox>, current: &mut Option<Subscription>) {
        let Some(listeners) = self.listeners else {
            return;
        };
        // An unchanged subscription already received all relevant wake-ups.
        if current
            .as_ref()
            .is_some_and(|sub| sub.fields() == &self.fields)
        {
            return;
        }
        if self.fields.is_empty() {
            // A later session or locale change can start observing fields again.
            if current.is_some() {
                inbox.switch_model(current, key, None);
            }
            return;
        }
        let mut groups = lock(&listeners.groups);
        let group = groups
            .iter()
            .filter_map(Weak::upgrade)
            .find(|g| g.belongs_to(inbox) && g.fields == self.fields)
            .unwrap_or_else(|| {
                groups.retain(|group| group.strong_count() > 0);
                let group = Arc::new(Subscribers::for_model(inbox, self.fields));
                groups.push(Arc::downgrade(&group));
                group
            });
        inbox.switch_model(current, key, Some(&group));
        let stale = listeners.generation.load(Ordering::Relaxed) != self.generation;
        drop(groups);
        if stale {
            // A newly observed field may have changed before we joined its group.
            inbox.schedule(
                key,
                crate::schedule::Task::Render,
                std::time::Instant::now(),
            );
        }
    }
}

/// An explicitly shared display model. Reads take a snapshot before calling user code.
pub struct State<T> {
    value: Arc<Mutex<Arc<T>>>,
    listeners: Arc<Listeners>,
}
impl<T> Clone for State<T> {
    fn clone(&self) -> Self {
        Self {
            value: Arc::clone(&self.value),
            listeners: Arc::clone(&self.listeners),
        }
    }
}
impl<T> State<T> {
    pub(crate) fn new(value: T) -> Self {
        Self {
            value: Arc::new(Mutex::new(Arc::new(value))),
            listeners: Arc::default(),
        }
    }
    /// Publish a new snapshot and schedule each mounted binding for rendering.
    /// Multiple writes before the next render share one scheduled read.
    pub fn replace(&self, value: T) {
        let old = std::mem::replace(&mut *lock(&self.value), Arc::new(value));
        drop(old);
        self.notify(None);
    }

    /// Publish a snapshot and wake bindings only when the value changes.
    ///
    /// Returns `true` if this call published a new snapshot. Use [`Self::replace`]
    /// when equal values should also refresh the view. Equality runs outside
    /// the state lock and may run again if another writer publishes first.
    ///
    /// # Examples
    ///
    /// ```
    /// use forma_pumpkin::Forma;
    ///
    /// fn sample_clock(ui: &Forma) {
    ///     let seconds = ui.state(60_u32);
    ///     assert!(!seconds.set(60));
    ///     assert!(seconds.set(59));
    /// }
    /// ```
    pub fn set(&self, value: T) -> bool
    where
        T: PartialEq,
    {
        loop {
            let before = Arc::clone(&lock(&self.value));
            // Equality linearizes at the snapshot read. Only a writer needs
            // to reacquire the lock and validate its proposed replacement.
            if *before == value {
                return false;
            }
            let mut current = lock(&self.value);
            if !Arc::ptr_eq(&current, &before) {
                continue;
            }
            // The old snapshot stays alive in `before` until the guard drops.
            *current = Arc::new(value);
            break;
        }
        self.notify(None);
        true
    }
    fn notify(&self, fields: Option<&ChangeSet>) {
        let mut groups = lock(&self.listeners.groups);
        self.listeners.generation.fetch_add(1, Ordering::Release);
        groups.retain(|weak| {
            weak.upgrade().is_some_and(|group| {
                fields.is_some_and(|changes| !group.fields.intersects(changes))
                    || group.invalidate_model()
            })
        });
    }
    /// Read a single snapshot without holding the state lock during the callback.
    pub fn read<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let snapshot = Arc::clone(&lock(&self.value));
        f(&snapshot)
    }
}
impl<S> State<Store<S>> {
    // Check the snapshot even for read-only actions. A navigation command can
    // depend on a shared value that changed while the reducer was running.
    pub(crate) fn try_update<R>(
        &self,
        update: impl FnOnce(&Store<S>) -> Result<(Option<Store<S>>, R), crate::Error>,
    ) -> Result<R, crate::Error> {
        self.try_update_checked(update, || Ok(()))
    }

    // Admission may check the route or publish an already prepared retained
    // frame. Reducers, bindings and external handlers always run outside this lock.
    pub(crate) fn try_update_checked<R>(
        &self,
        update: impl FnOnce(&Store<S>) -> Result<(Option<Store<S>>, R), crate::Error>,
        admit: impl FnOnce() -> Result<(), crate::Error>,
    ) -> Result<R, crate::Error> {
        let before = Arc::clone(&lock(&self.value));
        let (next, result) = update(&before)?;
        let fields = {
            let mut current = lock(&self.value);
            if !Arc::ptr_eq(&current, &before) {
                return Err(crate::Error::Expired);
            }
            admit()?;
            let Some(next) = next else {
                return Ok(result);
            };
            *current = Arc::new(next);
            current.changes().clone()
        };
        self.notify(Some(&fields));
        Ok(result)
    }
}
impl<T: Send + Sync + 'static> State<T> {
    /// Derive a view from this model on mount and after publication.
    /// Multiple publications before the next render share a single read.
    pub fn bind<A>(&self, view: impl Fn(&T) -> Node<A> + Send + Sync + 'static) -> Binding<A> {
        self.try_bind(move |state| Ok(view(state)))
    }
    /// Bind a view whose construction can fail, for example when drawing a path.
    pub fn try_bind<A>(
        &self,
        view: impl Fn(&T) -> Result<Node<A>, EngineError> + Send + Sync + 'static,
    ) -> Binding<A> {
        let mut binding = self
            .bind_snapshot(move |snapshot, placement| BoundView::new(view(snapshot)?, placement));
        binding.track_fields = false;
        binding
    }
    pub(crate) fn bind_snapshot<A>(
        &self,
        read: impl Fn(&Arc<T>, Option<HudPlacement>) -> Result<BoundView<A>, EngineError>
        + Send
        + Sync
        + 'static,
    ) -> Binding<A> {
        let value = Arc::clone(&self.value);
        Binding {
            read: Box::new(move |placement| {
                let snapshot = Arc::clone(&lock(&value));
                read(&snapshot, placement)
            }),
            listeners: Some(Arc::clone(&self.listeners)),
            track_fields: true,
        }
    }
}
type Read<A> = dyn Fn(Option<HudPlacement>) -> Result<BoundView<A>, EngineError> + Send + Sync;
/// A deferred view declaration subscribed to one [`State`] while mounted.
pub struct Binding<A> {
    pub(crate) read: Box<Read<A>>,
    listeners: Option<Arc<Listeners>>,
    track_fields: bool,
}
impl<A> Binding<A> {
    pub(crate) fn observe(
        &self,
        placement: Option<HudPlacement>,
    ) -> (Result<BoundView<A>, EngineError>, Observation<'_>) {
        let listeners = self.listeners.as_deref();
        let generation = listeners.map_or(0, |shared| shared.generation.load(Ordering::Acquire));
        let mut view = (self.read)(placement);
        // A failed declaration may have taken a new branch. Its dependencies
        // are incomplete, so any commit can repair it until a read succeeds.
        let fields = match &mut view {
            Ok(view) => std::mem::take(&mut view.dependencies),
            Err(_) => Dependencies::all(),
        };
        (
            view,
            Observation {
                listeners,
                generation,
                fields,
            },
        )
    }

    // A plain binding always sees every publication. The initial observation
    // closes the read/subscribe race. Later reads need only the view callback.
    pub(crate) fn tracks_fields(&self) -> bool {
        self.track_fields && self.listeners.is_some()
    }

    pub(crate) fn once(mut self) -> Self {
        self.listeners = None;
        self
    }
}
/// The two sources accepted by canvases, dialogs, overlays and world panels.
/// Pass a [`Node`] or a [`Binding`] directly to a surface constructor.
pub enum Content<A> {
    /// A declaration supplied once.
    Static(Box<Node<A>>),
    /// A declaration derived from a shared model.
    Bound(Binding<A>),
}
impl<A> Content<A> {
    pub(crate) fn live(&self) -> bool {
        matches!(self, Self::Bound(binding) if binding.listeners.is_some())
    }
}
impl<A> From<Node<A>> for Content<A> {
    fn from(view: Node<A>) -> Self {
        Self::Static(Box::new(view))
    }
}
impl<A> From<Binding<A>> for Content<A> {
    fn from(value: Binding<A>) -> Self {
        Self::Bound(value)
    }
}

#[cfg(test)]
mod benchmarks;
#[cfg(test)]
mod tests;
