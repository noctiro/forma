//! State whose lifetime is one independently mounted surface.
use forma_model::{Binding, EngineError, Input, Node, NodeId, Response, Viewports};
use forma_render::CanvasFrame;
use std::{
    borrow::Cow,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

/// Local identity. Different hosts can use independent counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MountId(pub u64);

/// Redraws can leave the current input map intact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Revision {
    /// Generation of the published input targets and bindings.
    pub interaction: u64,
    /// Generation of the displayed drawing, independent of input validity.
    pub visual: u64,
}

impl Revision {
    /// Advance the input generation to invalidate stale events.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Unavailable`] if the counter is exhausted.
    pub fn bump_interaction(&mut self) -> Result<(), EngineError> {
        self.interaction = self
            .interaction
            .checked_add(1)
            .ok_or(EngineError::Unavailable("interaction revision exhausted"))?;
        Ok(())
    }

    /// Advance the drawing generation without invalidating input.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Unavailable`] if the counter is exhausted.
    pub fn bump_visual(&mut self) -> Result<(), EngineError> {
        self.visual = self
            .visual
            .checked_add(1)
            .ok_or(EngineError::Unavailable("visual revision exhausted"))?;
        Ok(())
    }
}

/// A one-shot request that could not be applied to the new declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionDiagnostic {
    /// The viewport was absent.
    MissingViewport(NodeId),
    /// A controlled component owns this position.
    Controlled(NodeId),
    /// The requested destination was absent.
    MissingTarget(NodeId, forma_model::ScrollTarget),
    /// The focus target was absent or inactive.
    MissingFocus(NodeId),
}
/// Requests observed when a host builds a declaration. Keep this token with
/// the declaration, separate from any reusable drawing or animation frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionSample {
    session: forma_model::SessionId,
    publication: u64,
    through: u64,
}

/// Local state for one mounted surface.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Session {
    pub(crate) sampling: bool,
    panels: Option<Arc<std::collections::HashMap<NodeId, Arc<Session>>>>,
    identity: Identity,
    request_sequence: u64,
    publication: u64,
    /// Last published canvas focus and modal stack, retained while a child is open.
    navigation: Option<Box<FocusState>>,
    locals: forma_model::LocalState,
    /// Retained scroll offsets and anchors keyed by viewport path.
    pub(crate) viewports: Viewports,
    retention: Option<usize>,
    inactive: std::collections::VecDeque<NodeId>,
    diagnostics: Vec<SessionDiagnostic>,
    pending_focus: Option<Box<(NodeId, u64)>>,
    animation_requests: Vec<(forma_model::AnimationId, u64, forma_model::AnimationCommand)>,
}

/// Persistent focus data. Pointer and press feedback are intentionally transient.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FocusState {
    /// Encoded key of the last focused control.
    pub key: Option<String>,
    /// Active modal scope.
    pub modal: Option<String>,
    /// Focus of covered scopes.
    pub memory: FocusMemory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity(u64);
impl Default for Identity {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
impl Session {
    /// Local state for resource discovery and deterministic replay.
    pub fn sample() -> Self {
        Self {
            sampling: true,
            ..Self::default()
        }
    }
    /// Stable identity for controlled requests. Preserved across navigation history.
    pub fn id(&self) -> forma_model::SessionId {
        forma_model::SessionId(self.identity.0)
    }
    /// Whether two sessions have equivalent inputs to a view factory.
    pub fn same_view(&self, other: &Self) -> bool {
        self.same_panels(other) && self.same_local_view(other)
    }
    pub(crate) fn same_local_view(&self, other: &Self) -> bool {
        self.locals == other.locals
            && self.viewports == other.viewports
            && self.pending_focus == other.pending_focus
            && self.animation_requests == other.animation_requests
    }
    /// Snapshot independent panel inputs for a single observer.
    pub fn world(panels: Arc<std::collections::HashMap<NodeId, Arc<Self>>>) -> Self {
        Self {
            panels: (!panels.is_empty()).then_some(panels),
            ..Self::default()
        }
    }
    /// Read the session associated with this logical canvas.
    pub fn panel(&self, namespace: &NodeId) -> Option<&Self> {
        self.panels.as_ref()?.get(namespace).map(AsRef::as_ref)
    }
    fn same_panels(&self, other: &Self) -> bool {
        match (&self.panels, &other.panels) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                Arc::ptr_eq(a, b)
                    || (a.len() == b.len()
                        && a.iter().all(|(id, x)| {
                            b.get(id)
                                .is_some_and(|y| Arc::ptr_eq(x, y) || x.same_view(y))
                        }))
            }
            _ => false,
        }
    }

    /// Whether the current declaration can depend on local input state.
    /// Hosts may reuse a stateless drawing without retaining a session copy.
    pub fn has_view_inputs(&self) -> bool {
        self.sampling
            || self.panels.is_some()
            || !self.locals.is_empty()
            || self.pending_focus.is_some()
            || !self.animation_requests.is_empty()
            || self.viewports != Viewports::default()
    }

    /// Whether successful publication needs to consume a focus, scroll or animation request.
    pub fn has_pending_requests(&self) -> bool {
        self.pending_focus.is_some()
            || !self.viewports.commands.is_empty()
            || !self.animation_requests.is_empty()
    }
    /// Previously published focus, including the history of covered modal scopes.
    pub fn navigation(&self) -> Option<&FocusState> {
        self.navigation.as_deref()
    }
    /// Remember the active control for a subsequent frame or back navigation.
    pub fn remember_focus(&mut self, key: Option<&str>, modal: Option<&str>, memory: &FocusMemory) {
        if key.is_none() && modal.is_none() && self.navigation.is_none() {
            return;
        }
        let nav = self.navigation.get_or_insert_with(Box::default);
        if nav.key.as_deref() != key {
            nav.key = key.map(str::to_owned);
        }
        if nav.modal.as_deref() != modal {
            nav.modal = modal.map(str::to_owned);
        }
        nav.memory.clone_from(memory);
    }
    /// Include alternate control states when compiling a pack.
    pub fn discover_locals(&mut self) {
        self.locals.discover();
    }
    /// Inspect the drafts owned by this mount.
    pub fn locals(&self) -> &forma_model::LocalState {
        &self.locals
    }
    /// Inspect published positions.
    pub fn viewports(&self) -> &Viewports {
        &self.viewports
    }
    /// Initialize a resource sample.
    pub fn set_position(&mut self, key: NodeId, position: forma_model::ScrollPosition) {
        self.viewports.commands.remove(&key);
        self.viewports.insert(key, position);
    }
    /// Set the maximum number of undeclared positions (default 32).
    pub fn set_retention(&mut self, count: usize) {
        self.retention = Some(count);
        self.trim();
    }
    /// Discard positions for absent viewports.
    pub fn clear_inactive(&mut self) {
        for key in self.inactive.drain(..) {
            self.viewports.remove(&key);
        }
    }
    fn trim(&mut self) {
        while self.inactive.len() > self.retention.unwrap_or(32) {
            if let Some(key) = self.inactive.pop_front() {
                self.viewports.remove(&key);
            }
        }
    }
    /// Diagnostics from the most recent publication.
    pub fn diagnostics(&self) -> &[SessionDiagnostic] {
        &self.diagnostics
    }
    /// Capture before composing the declaration, even if no requests are pending.
    pub fn sample_requests(&self) -> SessionSample {
        SessionSample {
            session: self.id(),
            publication: self.publication,
            through: self.request_sequence,
        }
    }
    /// Publish a screen and release drafts of unmounted or disabled controls.
    ///
    /// A late frame must not discard a more recent open request.
    pub fn publish_screen<A>(
        &mut self,
        sample: SessionSample,
        frame: &CanvasFrame<A>,
        focus: Option<&str>,
    ) -> bool {
        if !self.publish(sample, frame.declared_scroll_regions(), focus) {
            return false;
        }
        if sample.through == self.request_sequence && !self.locals.is_empty() {
            let boxes = frame.layout_boxes();
            self.locals.retain(|key| {
                frame
                    .locals
                    .as_deref()
                    .filter(|_| boxes.iter().any(|b| b.key == key))
            });
        }
        true
    }

    /// Publish all panels of one scene together so one panel cannot retire another's drafts.
    pub fn publish_panels<'a, A: 'a>(
        &mut self,
        sample: SessionSample,
        panels: impl IntoIterator<Item = &'a forma_render::WorldPanelFrame<A>, IntoIter: Clone>,
    ) -> bool {
        let panels = panels.into_iter();
        let regions: Vec<_> = panels
            .clone()
            .flat_map(|p| p.declared_scroll_regions().iter().cloned())
            .collect();
        if !self.publish(sample, &regions, None) {
            return false;
        }
        if sample.through == self.request_sequence {
            self.locals.retain(|key| {
                panels.clone().find_map(|frame| {
                    let declaration = frame.locals.as_deref()?;
                    frame
                        .layout_boxes()
                        .iter()
                        .any(|b| b.key == key)
                        .then_some(declaration)
                })
            });
        }
        true
    }

    /// Publish a live native dialog and retire unmounted local controls.
    pub fn publish_dialog<A>(
        &mut self,
        sample: SessionSample,
        frame: &forma_render::NativeDialogFrame<A>,
    ) -> bool {
        if !self.publish(sample, &[], None) {
            return false;
        }
        if sample.through == self.request_sequence && !self.locals.is_empty() {
            let boxes = frame.layout_boxes();
            self.locals.retain(|key| {
                frame
                    .locals
                    .as_deref()
                    .filter(|_| boxes.iter().any(|b| b.key == key))
            });
        }
        true
    }

    /// Commit the requests covered by one successfully published declaration.
    /// Later requests stay pending. Returns false without changing state if the
    /// sample belongs to another session or has already been superseded.
    /// A cache hit still publishes a declaration. A visual tick does not.
    pub fn publish(
        &mut self,
        sample: SessionSample,
        regions: &[forma_render::ScrollRegion],
        focus: Option<&str>,
    ) -> bool {
        if sample.session != self.id()
            || sample.publication != self.publication
            || sample.through > self.request_sequence
        {
            return false;
        }
        let Some(next) = self.publication.checked_add(1) else {
            return false;
        };
        self.publication = next;
        let sequence = sample.through;
        self.diagnostics.clear();
        self.animation_requests
            .retain(|(_, seq, _)| *seq > sequence);
        if let Some((key, seq)) = self.pending_focus.as_deref()
            && *seq <= sequence
        {
            if Some(key.as_str()) != focus {
                self.diagnostics
                    .push(SessionDiagnostic::MissingFocus(key.clone()));
            }
            self.pending_focus = None;
        }
        let index = (regions.len() > 8).then(|| {
            regions
                .iter()
                .map(|r| (r.key.as_str(), r))
                .collect::<std::collections::HashMap<_, _>>()
        });
        let lookup = |key: &NodeId| match &index {
            Some(i) => i.get(key.as_str()).copied(),
            None => regions.iter().find(|r| r.key == key.as_str()),
        };
        self.viewports.commands.retain(|key, ops| {
            if ops.first().is_some_and(|(seq, _)| *seq <= sequence) {
                match lookup(key) {
                    None => self
                        .diagnostics
                        .push(SessionDiagnostic::MissingViewport(key.clone())),
                    Some(r) if r.controlled => self
                        .diagnostics
                        .push(SessionDiagnostic::Controlled(key.clone())),
                    Some(r) => self.diagnostics.extend(
                        r.missing
                            .iter()
                            .cloned()
                            .map(|t| SessionDiagnostic::MissingTarget(key.clone(), t)),
                    ),
                }
            }
            ops.retain(|(seq, _)| *seq > sequence);
            !ops.is_empty()
        });
        self.inactive.retain(|key| lookup(key).is_none());
        for key in self.viewports.keys() {
            if lookup(key).is_none() && !self.inactive.contains(key) {
                self.inactive.push_back(key.clone());
            }
        }
        self.trim();
        self.viewports
            .bars
            .retain(|key, _| lookup(key).is_some_and(|r| !r.thumbs.is_empty() && r.enabled));
        for region in regions {
            self.record_region(region);
        }
        true
    }

    /// Synchronize a retained wheel movement without consuming requests queued
    /// for a future declaration. Lazy and controlled documents own their input.
    pub fn remember_retained(&mut self, region: &forma_render::ScrollRegion) {
        if !region.controlled
            && region.document.is_none()
            && !self.viewports.commands.contains_key(region.key.as_str())
        {
            self.record_region(region);
        }
    }

    fn record_region(&mut self, region: &forma_render::ScrollRegion) {
        let key = region.key.as_str();
        let extent = region.extent(region.offset);
        if !region.thumbs.is_empty() && region.enabled {
            let metrics = forma_model::ScrollMetrics {
                extent,
                visible: [region.clip.width, region.clip.height],
                route: region.bar_route,
                drag_origin: None,
            };
            if let Some(old) = self.viewports.bars.get_mut(key) {
                let origin = old.drag_origin.filter(|_| old.route == metrics.route);
                *old = forma_model::ScrollMetrics {
                    drag_origin: origin,
                    ..metrics
                };
            } else {
                self.viewports.bars.insert(NodeId::from_path(key), metrics);
            }
        }
        if region.controlled {
            if self.viewports.contains_key(key) {
                self.viewports.remove(&NodeId::from_path(key));
            }
            return;
        }
        if region.follow && extent.offset == extent.maximum {
            if !self.viewports.at_end.contains(key) {
                self.viewports.at_end.insert(NodeId::from_path(key));
            }
        } else {
            self.viewports.at_end.remove(key);
        }
        if let Some(pos) = self.viewports.get_mut(key) {
            pos.offset = extent.offset;
            if pos.anchor != region.anchor {
                pos.anchor.clone_from(&region.anchor);
            }
        } else if extent.offset != [0; 2] || region.anchor.is_some() || region.follow {
            self.viewports.insert(
                NodeId::from_path(key),
                forma_model::ScrollPosition {
                    offset: extent.offset,
                    anchor: region.anchor.clone(),
                },
            );
        }
    }
    fn queue(&mut self, key: NodeId, op: forma_model::ScrollOp) {
        self.request_sequence = self.request_sequence.saturating_add(1);
        self.viewports
            .commands
            .entry(key)
            .or_default()
            .push((self.request_sequence, op));
    }
    /// Schedule a managed scroll against the next document.
    pub fn scroll_to(&mut self, key: NodeId, target: impl Into<forma_model::ScrollTarget>) {
        self.queue(key, forma_model::ScrollOp::To(target.into()));
    }
    /// Move relative to the preceding request.
    pub fn scroll_by(&mut self, key: NodeId, delta: [i32; 2]) {
        self.queue(key, forma_model::ScrollOp::By(delta));
    }

    /// Route a binding. Scrolling a virtual viewport does not mutate the shared model.
    pub fn input<M>(&mut self, binding: &Binding<M>, input: &Input) -> Option<M> {
        self.apply(binding.dispatch_in(input, &self.viewports, self.id()))
    }

    /// Apply an already evaluated response without holding a host lock during user code.
    pub fn apply<M>(&mut self, response: Response<M>) -> Option<M> {
        Self::apply_to(response, || self)
    }

    /// Apply a response to a staged mount. Messages and ignored events keep the
    /// published viewport map shared. Only local edits need a writable session.
    pub fn apply_shared<M>(session: &mut Arc<Self>, response: Response<M>) -> Option<M> {
        Self::apply_to(response, || Arc::make_mut(session))
    }

    fn apply_to<'a, M>(response: Response<M>, write: impl FnOnce() -> &'a mut Self) -> Option<M> {
        match response {
            Response::Message(message) => Some(message),
            Response::Local(change, message) => {
                let session = write();
                session.request_sequence = session.request_sequence.saturating_add(1);
                session.locals.apply(change);
                message
            }
            Response::Scroll {
                viewport,
                position,
                focus,
            } => {
                let session = write();
                session.viewports.at_end.remove(&viewport);
                session.viewports.insert(viewport, position);
                if let Some(id) = focus {
                    session.request_focus(id);
                }
                None
            }
            Response::ScrollCapture { viewport } => {
                if let Some(bar) = write().viewports.bars.get_mut(&viewport) {
                    bar.drag_origin = Some(bar.extent.offset);
                }
                None
            }
            Response::Ignored => None,
        }
    }

    /// Schedule a one-shot focus request. Resolution is safe to repeat on a failed render.
    pub fn request_focus(&mut self, id: NodeId) {
        self.request_sequence = self.request_sequence.saturating_add(1);
        self.pending_focus = Some(Box::new((id, self.request_sequence)));
    }

    /// Queue a clip operation until publication acknowledges this sequence.
    pub fn animate(
        &mut self,
        id: forma_model::AnimationId,
        command: forma_model::AnimationCommand,
    ) {
        self.request_sequence = self.request_sequence.saturating_add(1);
        self.animation_requests
            .push((id, self.request_sequence, command));
    }

    pub(crate) fn prepare<A>(&self, tree: &mut Node<A>) {
        if !self.has_pending_requests() {
            return;
        };
        let mut pending = vec![tree];
        while let Some(node) = pending.pop() {
            if let Some(spec) = &mut node.transition
                && spec.animation.is_some()
            {
                for (id, seq, command) in &self.animation_requests {
                    if id.0.as_str() == node.key {
                        Arc::make_mut(spec).requests.push((*seq, *command));
                    }
                }
            }
            if let Some((id, seq)) = self.pending_focus.as_deref()
                && node.key == id.as_str()
            {
                node.focus.request = Some(*seq);
            }
            if matches!(node.style.overflow, forma_model::Overflow::Scroll(_))
                && let Some(&(seq, _)) = self
                    .viewports
                    .commands
                    .get(node.key.as_str())
                    .and_then(|ops| ops.last())
            {
                node.scroll_mut().request = seq;
            }
            pending.extend(node.children.iter_mut());
            pending.extend(node.variants.iter_mut().map(|(_, v)| v));
        }
    }
}

/// Focus history for nested modal scopes. Only persistent keys cross frame boundaries.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FocusMemory(Arc<Vec<FocusScope>>);
type FocusScope = (Option<String>, Option<String>);
impl FocusMemory {
    /// Update focus history from the surviving modal path, outermost first.
    /// Only ancestors of the active scope can receive focus on dismissal.
    pub fn retarget(
        &mut self,
        previous: Option<&str>,
        chain: &[&str],
        key: Option<&str>,
    ) -> Option<String> {
        let target = chain.last().copied();
        let restored = self.restore(previous, target, key).map(Cow::into_owned);
        if !self.0.is_empty() {
            Arc::make_mut(&mut self.0).retain(|(id, _)| {
                id.as_deref()
                    .is_none_or(|id| chain.contains(&id) && Some(id) != target)
            });
        }
        restored
    }

    fn restore<'a>(
        &mut self,
        previous: Option<&str>,
        next: Option<&str>,
        key: Option<&'a str>,
    ) -> Option<Cow<'a, str>> {
        if previous == next {
            return key.map(Cow::Borrowed);
        }
        if let Some(index) = self.0.iter().rposition(|(id, _)| id.as_deref() == next) {
            let stack = Arc::make_mut(&mut self.0);
            let restore = stack[index].1.take();
            stack.truncate(index);
            return restore.map(Cow::Owned);
        }
        if next.is_none() {
            self.0 = Arc::default();
        } else {
            Arc::make_mut(&mut self.0).push((previous.map(str::to_owned), key.map(str::to_owned)));
        }
        None
    }

    /// Drop removed siblings while keeping the focus of surviving ancestors.
    pub fn retarget_frame<A>(
        &mut self,
        previous: Option<&str>,
        next: &CanvasFrame<A>,
        key: Option<&str>,
    ) -> Option<String> {
        let target = next.modal.as_deref();
        if target == previous {
            return key.map(str::to_owned);
        }
        self.retarget(previous, &next.modal_chain(), key)
    }
    /// Reconcile a modal stack and restore a surviving focus key after reordering.
    pub fn reconcile<A>(
        &mut self,
        previous: Option<&CanvasFrame<A>>,
        next: &CanvasFrame<A>,
        focus: Option<usize>,
    ) -> Option<usize> {
        let key = previous
            .and_then(|f| f.target(focus?))
            .map(|h| h.area.key.as_str());
        let old = previous.and_then(|f| f.modal.as_deref());
        let restore = if old == next.modal.as_deref() {
            key.map(Cow::Borrowed)
        } else {
            self.retarget_frame(old, next, key).map(Cow::Owned)
        };
        next.requested_focus(previous)
            .or_else(|| restore.as_deref().and_then(|k| next.focus_by_key(k)))
            .or_else(|| next.initial_focus())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declaration_acknowledgement_does_not_consume_newer_or_foreign_requests() {
        use forma_model::{AnimationCommand, AnimationId};
        let mut session = Session::default();
        let old = NodeId::new("old");
        session.request_focus(old.clone());
        session.animate(AnimationId(old.clone()), AnimationCommand::Replay);
        session.scroll_by(old.clone(), [0, 10]);
        let sample = session.sample_requests();
        let newer = NodeId::new("next");
        session.animate(AnimationId(newer.clone()), AnimationCommand::Replay);
        session.scroll_by(newer.clone(), [0, 20]);
        session.request_focus(newer.clone());
        let pending = session.clone();
        assert!(!session.publish(Session::default().sample_requests(), &[], None));
        assert_eq!(session, pending);
        assert!(session.publish(sample, &[], None));
        assert_eq!(
            session.diagnostics(),
            &[SessionDiagnostic::MissingViewport(old)]
        );
        assert_eq!(session.animation_requests.len(), 1);
        assert_eq!(session.animation_requests[0].0.0, newer);
        assert_eq!(session.pending_focus.as_ref().unwrap().0, newer);
        let after = session.clone();
        assert!(!session.publish(sample, &[], None));
        assert_eq!(session, after);
        assert!(session.publish(session.sample_requests(), &[], Some(newer.as_str())));
        assert_eq!(
            session.diagnostics(),
            &[SessionDiagnostic::MissingViewport(newer)]
        );
        assert!(!session.has_pending_requests());
    }

    #[test]
    fn a_superseded_sample_cannot_change_viewport_retention_or_diagnostics() {
        let mut session = Session::default();
        session.set_retention(0);
        let stale = session.sample_requests();
        session.request_focus(NodeId::new("not-present"));
        assert!(session.publish(session.sample_requests(), &[], None));
        session.set_position(
            NodeId::new("new"),
            forma_model::ScrollPosition::new([10, 0]),
        );
        let accepted = session.clone();
        assert!(!session.publish(stale, &[], None));
        assert_eq!(session, accepted);
    }

    #[test]
    fn only_local_writes_detach_the_mounted_session() {
        let live = Arc::new(Session::default());
        let mut staged = Arc::clone(&live);
        assert_eq!(
            Session::apply_shared(&mut staged, Response::Message(7)),
            Some(7)
        );
        Session::apply_shared::<()>(&mut staged, Response::Ignored);
        assert!(Arc::ptr_eq(&live, &staged));
        let list = NodeId::new("users");
        let row = list.child(4);
        Session::apply_shared::<()>(
            &mut staged,
            Response::Scroll {
                viewport: list.clone(),
                position: forma_model::ScrollPosition {
                    offset: [0, 80],
                    anchor: None,
                },
                focus: Some(row.clone()),
            },
        );
        assert!(!Arc::ptr_eq(&live, &staged));
        assert_eq!(staged.viewports[&list].offset, [0, 80]);
        assert_eq!(staged.pending_focus.as_deref(), Some(&(row, 1)));
        assert!(live.viewports.is_empty());
        assert!(!live.has_pending_requests());
    }

    #[test]
    fn replacing_sibling_modals_only_remembers_surviving_ancestors() {
        let mut memory = FocusMemory::default();
        memory.retarget(None, &["parent"], Some("open"));
        memory.retarget(Some("parent"), &["parent", "child"], Some("edit"));
        for (old, new) in [("child", "next"), ("next", "last")] {
            memory.retarget(Some(old), &["parent", new], Some("close"));
            assert_eq!(memory.0.len(), 2);
        }
        assert_eq!(
            memory.retarget(Some("last"), &["parent"], None).as_deref(),
            Some("edit")
        );
        assert_eq!(
            memory.retarget(Some("parent"), &[], None).as_deref(),
            Some("open")
        );
    }

    #[test]
    fn unchanged_scope_borrows_the_key_and_popping_a_modal_moves_it_out() {
        let mut memory = FocusMemory::default();
        assert!(matches!(
            memory.restore(None, None, Some("save")),
            Some(Cow::Borrowed("save"))
        ));
        assert_eq!(memory.restore(None, Some("dialog"), Some("save")), None);
        let mut staged = memory.clone();
        assert!(Arc::ptr_eq(&memory.0, &staged.0));
        assert!(
            matches!(staged.restore(Some("dialog"),None,None),Some(Cow::Owned(key)) if key=="save")
        );
        assert_eq!(
            memory.retarget(Some("dialog"), &[], None).as_deref(),
            Some("save")
        );
    }
}
