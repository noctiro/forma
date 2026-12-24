//! Typed, mount-local drafts. Only values, never callbacks, live in session state.
use super::{Context, NodeId, Response};
use std::{
    any::{Any, TypeId},
    collections::BTreeMap,
    marker::PhantomData,
    sync::Arc,
};

/// Internal ordinal selected once when constructing a surface.
#[doc(hidden)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct DesignIndex(pub usize);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key(usize, NodeId, TypeId);

#[derive(Clone, Debug)]
struct Value(Arc<dyn Any + Send + Sync>);
impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Value {}

/// One replacement or removal scoped to an owner and a Rust type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalChange(Key, Option<Value>);

/// State associated with an independently mounted view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalState {
    entries: Option<Arc<BTreeMap<Key, Value>>>,
    discovering: bool,
}

/// Owners observed during composition and alternate states for pack discovery.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LocalDeclaration {
    observed: Vec<Key>,
    /// Explicit alternate states, populated only during resource discovery.
    pub samples: Vec<LocalChange>,
}

impl LocalState {
    /// Record local alternatives in the next pack sample, including samples
    /// with explicit scroll offsets or no localization catalog.
    pub fn discover(&mut self) {
        self.discovering = true;
    }
    /// Whether the current mount holds any drafts.
    pub fn is_empty(&self) -> bool {
        self.entries.is_none()
    }
    /// Apply an accepted update to the staged session.
    pub fn apply(&mut self, change: LocalChange) {
        let LocalChange(key, value) = change;
        if let Some(value) = value {
            Arc::make_mut(self.entries.get_or_insert_with(Arc::default)).insert(key, value);
        } else if let Some(entries) = &mut self.entries {
            Arc::make_mut(entries).remove(&key);
            if entries.is_empty() {
                self.entries = None;
            }
        }
    }
    /// Release drafts no longer consumed by an active owner after a successful publication.
    pub fn retain<'a>(&mut self, lookup: impl Fn(&str) -> Option<&'a LocalDeclaration>) {
        let Some(entries) = &mut self.entries else {
            return;
        };
        let keep = |key: &Key| lookup(key.1.as_str()).is_some_and(|d| d.observed.contains(key));
        if entries.keys().all(keep) {
            return;
        }
        Arc::make_mut(entries).retain(|key, _| keep(key));
        if entries.is_empty() {
            self.entries = None;
        }
    }
}

/// Owned handle for bindings belonging to this control. Use a distinct draft
/// type for each independent value under one key.
#[derive(Debug)]
pub struct Local<T>(Key, PhantomData<fn(T)>);
impl<T> Clone for Local<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), PhantomData)
    }
}
impl<T: Send + Sync + 'static> Local<T> {
    /// Replace the temporary value without calling the application reducer.
    pub fn set<M>(&self, value: T) -> Response<M> {
        Response::Local(self.change(Some(value)), None)
    }
    /// Discard this draft.
    pub fn clear<M>(&self) -> Response<M> {
        Response::Local(self.change(None), None)
    }
    /// Discard this draft and submit a single message.
    pub fn commit<M>(&self, message: M) -> Response<M> {
        Response::Local(self.change(None), Some(message))
    }
    /// Construct a change that can accompany an optional message.
    pub fn change(&self, value: Option<T>) -> LocalChange {
        LocalChange(self.0.clone(), value.map(|v| Value(Arc::new(v))))
    }
}

impl Context<'_> {
    /// Read an optional draft and obtain a handle for subsequent inputs.
    pub fn local<T: Send + Sync + 'static>(&self) -> (Local<T>, Option<&T>) {
        let key = Key(self.design.0, self.id.clone(), TypeId::of::<T>());
        let value = self
            .locals
            .and_then(|s| s.entries.as_ref())
            .and_then(|s| s.get(&key))
            .filter(|_| self.control.interactive())
            .and_then(|v| v.0.downcast_ref());
        if value.is_some() {
            self.declarations.borrow_mut().observed.push(key.clone());
        }
        (Local(key, PhantomData), value)
    }

    /// Whether this mount currently contains any drafts.
    pub fn has_drafts(&self) -> bool {
        self.locals.is_some_and(|s| !s.is_empty())
    }

    /// Compile another visual state without executing any input callbacks.
    /// Register each resource-bearing branch from the initial declaration.
    pub fn sample_local<T: Send + Sync + 'static>(
        &self,
        local: &Local<T>,
        make: impl FnOnce() -> T,
    ) {
        if self.sampling || self.locals.is_some_and(|s| s.discovering) {
            self.declarations
                .borrow_mut()
                .samples
                .push(local.change(Some(make())));
        }
    }

    /// Resolve a composed implementation at this control's existing key.
    /// The caller retains the surrounding modifiers and inherited availability.
    /// # Errors
    /// Propagates errors from the replacement view.
    pub fn compose<M: 'static>(
        &self,
        body: super::View<'_, M>,
    ) -> Result<crate::Node<super::Binding<M>>, crate::EngineError> {
        body.resolve_with_id(self, self.id.clone(), self.capabilities, true)
    }
}
