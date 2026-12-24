//! Logical input and scoped identity independent of Minecraft packets.
use crate::{Direction, FormValues, Modifiers, MouseButton};
use serde::{Deserialize, Serialize};
use std::{fmt, sync::Arc};

/// Persistent identity, assembled from local segments. Separators in user keys are escaped.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(String);

impl std::borrow::Borrow<str> for NodeId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}
impl NodeId {
    /// Recover an already encoded path from a rendered node or hit.
    pub fn from_path(path: impl Into<String>) -> Self {
        Self(path.into())
    }

    /// Start a path with one explicit key.
    pub fn new(key: impl fmt::Display) -> Self {
        Self::default().child(key)
    }
    /// Enter a keyed subtree.
    #[must_use]
    pub fn child(&self, key: impl fmt::Display) -> Self {
        self.keyed(&key.to_string())
    }

    /// A widget-owned part, distinct from a user key or positional child.
    #[must_use]
    pub fn part(&self, name: &str) -> Self {
        self.segment("@:", name)
    }

    pub(super) fn keyed(&self, key: &str) -> Self {
        self.segment("", key)
    }
    fn segment(&self, prefix: &str, key: &str) -> Self {
        // Escape only the new segment. Existing paths may already contain %2F.
        let escapes = key
            .bytes()
            .filter(|b| matches!(b, b'%' | b'/' | b'@'))
            .count();
        let mut path =
            String::with_capacity(self.0.len() + 1 + prefix.len() + key.len() + 2 * escapes);
        if !self.0.is_empty() {
            path.push_str(&self.0);
            path.push('/');
        }
        path.push_str(prefix);
        if escapes == 0 {
            path.push_str(key);
        } else {
            let mut start = 0;
            for (i, delimiter) in key.match_indices(['%', '/', '@']) {
                path.push_str(&key[start..i]);
                path.push_str(match delimiter {
                    "%" => "%25",
                    "/" => "%2F",
                    _ => "%40",
                });
                start = i + 1;
            }
            path.push_str(&key[start..]);
        }
        Self(path)
    }

    pub(super) fn slot(&self, slot: usize) -> Self {
        if self.0.is_empty() {
            Self(format!("@{slot}"))
        } else {
            Self(format!("{}/@{slot}", self.0))
        }
    }

    pub(super) fn into_string(self) -> String {
        self.0
    }

    /// Match this path or a descendant at a segment boundary.
    pub fn contains_path(&self, path: &str) -> bool {
        path.strip_prefix(&self.0)
            .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('/'))
    }

    /// Move a descendant path to a sibling subtree, preserving its encoded suffix.
    pub fn rebase(&self, path: &str, destination: &Self) -> Option<Self> {
        self.contains_path(path)
            .then(|| Self(format!("{destination}{}", &path[self.0.len()..])))
    }

    /// Encoded path used by the inspector and frame patches.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A direction with an optional Shift modifier, representable by both hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Shortcut {
    /// Up without modifiers.
    Up,
    /// Left without modifiers.
    Left,
    /// Down without modifiers.
    Down,
    /// Right without modifiers.
    Right,
    /// Shift and Up together.
    ShiftUp,
    /// Shift and Left together.
    ShiftLeft,
    /// Shift and Down together.
    ShiftDown,
    /// Shift and Right together.
    ShiftRight,
    /// First document position.
    Home,
    /// Last document position.
    End,
    /// Previous viewport.
    PageUp,
    /// Next viewport.
    PageDown,
    /// Dismiss the active overlay.
    Escape,
}
impl Shortcut {
    /// Stable routing order for compiled controls.
    pub const ALL: [Self; 13] = [
        Self::Up,
        Self::Left,
        Self::Down,
        Self::Right,
        Self::ShiftUp,
        Self::ShiftLeft,
        Self::ShiftDown,
        Self::ShiftRight,
        Self::Home,
        Self::End,
        Self::PageUp,
        Self::PageDown,
        Self::Escape,
    ];
    /// Resolve a host key without relying on physical keyboard codes.
    pub const fn new(direction: Direction, shift: bool) -> Self {
        match (direction, shift) {
            (Direction::Up, false) => Self::Up,
            (Direction::Left, false) => Self::Left,
            (Direction::Down, false) => Self::Down,
            (Direction::Right, false) => Self::Right,
            (Direction::Up, true) => Self::ShiftUp,
            (Direction::Left, true) => Self::ShiftLeft,
            (Direction::Down, true) => Self::ShiftDown,
            (Direction::Right, true) => Self::ShiftRight,
        }
    }
}
impl From<Direction> for Shortcut {
    fn from(value: Direction) -> Self {
        Self::new(value, false)
    }
}

/// The part of a wheel or key movement routed to one viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollInput {
    /// Clamped document position before this movement, including earlier deltas in the batch.
    pub offset: [u64; 2],
    /// Pixels consumed on each axis by this viewport.
    pub delta: [i32; 2],
}

/// Phase of a captured pointer gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DragPhase {
    /// Pointer captured.
    Start,
    /// Latest sampled position.
    Move,
    /// Released normally.
    #[default]
    End,
    /// Capture lost.
    Cancel,
}
/// Local logical coordinates of a drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragEvent {
    /// Exact value when a range thumb was grabbed. Remains fixed across redraws.
    pub thumb_value: Option<u32>,
    /// Current phase.
    pub phase: DragPhase,
    /// Dimensions of the local input area.
    pub size: [i32; 2],
    /// Local origin.
    pub start: [i32; 2],
    /// Latest local position, potentially outside the control.
    pub position: [i32; 2],
}
/// A single accepted activation. Pointer and drag coordinates are local pixels.
/// For primary slider events, horizontal position and width are relative to the
/// measured pointer track, including both endpoints and any thumb grab offset.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// A published clip completed or was cancelled.
    Animation(crate::AnimationOutcome),
    /// A pointer activation inside a control.
    Press {
        /// Exact current value for a primary press on a range thumb.
        thumb_value: Option<u32>,
        /// Width and height of the input area before visual transforms.
        size: [i32; 2],
        /// Horizontal and vertical position in the input area.
        local: [i32; 2],
        /// Button that triggered the activation.
        button: MouseButton,
        /// Modifiers held during the press.
        modifiers: Modifiers,
    },
    /// Captured drag.
    Drag(DragEvent),
    /// Absolute document movement from a linked control.
    ScrollTo {
        /// Origin of the absolute movement.
        source: ScrollSource,
        /// Original logical offset.
        current: [u64; 2],
        /// Requested logical offset.
        target: [u64; 2],
    },
    /// A wheel movement relative to its starting document position.
    Scroll(ScrollInput),
    /// Move focus in a lazy viewport, using the current control's encoded path.
    Reveal {
        /// Encoded path of the currently focused control.
        from: String,
        /// Movement relative to the displayed position.
        scroll: ScrollInput,
    },
    /// A matching control, ancestor or page shortcut.
    Shortcut(Shortcut),
    /// Keyboard activation without pointer coordinates.
    Confirm,
    /// Validated native form values.
    Submit(FormValues),
    /// Dismissal of a native form without submitting values.
    Cancel,
    /// A scheduled callback, with no pointer or form data.
    Timer,
}
impl Input {
    /// Translate a validated native form response at the host boundary.
    pub fn form(values: Option<FormValues>) -> Self {
        values.map_or(Self::Cancel, Self::Submit)
    }

    /// Borrow submitted fields, or return `None` for other input.
    pub fn values(&self) -> Option<&FormValues> {
        if let Self::Submit(values) = self {
            Some(values)
        } else {
            None
        }
    }

    /// Allocated size before any visual transform.
    pub fn size(&self) -> Option<[i32; 2]> {
        match self {
            Self::Press { size, .. } | Self::Drag(DragEvent { size, .. }) => Some(*size),
            _ => None,
        }
    }

    /// Local activation point, when supplied by the host.
    pub fn local(&self) -> Option<[i32; 2]> {
        match self {
            Self::Press { local, .. } => Some(*local),
            Self::Drag(DragEvent { position: end, .. }) => Some(*end),
            _ => None,
        }
    }
}

/// An activation can update the originating session and emit an application message.
#[derive(Clone, Debug, PartialEq)]
pub enum Response<M> {
    /// Pass this message to the application update function.
    Message(M),
    /// Update one local draft and optionally submit an application message.
    Local(crate::LocalChange, Option<M>),
    /// Update only the originating mount's viewport and optional focus.
    Scroll {
        /// Path of the viewport to change.
        viewport: NodeId,
        /// New offset and anchor to retain across frames.
        position: ScrollPosition,
        /// Optional control to focus after the viewport moves.
        focus: Option<NodeId>,
    },
    /// Remember the document position at the start of a scrollbar gesture.
    ScrollCapture {
        /// The viewport whose thumb is being dragged.
        viewport: NodeId,
    },
    /// Leave the model and viewport unchanged.
    Ignored,
}

/// Logical document coordinates, independent of the rendered row window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScrollPosition {
    /// Distance from the left and top in pixels.
    pub offset: [u64; 2],
    /// Stable top row. If missing after an edit, fall back to the pixel offset.
    pub anchor: Option<crate::ScrollAnchor<String>>,
}
impl ScrollPosition {
    /// An absolute pixel position.
    pub const fn new(offset: [u64; 2]) -> Self {
        Self {
            offset,
            anchor: None,
        }
    }
    /// Move relative to the last resolved pixel position.
    #[must_use]
    pub fn shifted(&self, delta: [i32; 2]) -> Self {
        Self::new(std::array::from_fn(|i| {
            self.offset[i].saturating_add_signed(i64::from(delta[i]))
        }))
    }
    pub(super) fn local(&self) -> [i32; 2] {
        self.offset.map(|v| i32::try_from(v).unwrap_or(i32::MAX))
    }
}

/// Stable identity across navigation. Zero denotes an unmounted binding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(pub u64);
/// The input that produced a controlled viewport proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollSource {
    /// Pixel input from the host.
    Scroll,
    /// Keyboard traversal into a neighboring row.
    Reveal,
    /// Linked scrollbar.
    Bar,
}
/// A proposed change. A controlled viewport moves when its new position is declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollRequest {
    /// Opaque local session identity. Zero denotes a standalone binding.
    pub session: SessionId,
    /// Full path of the viewport.
    pub viewport: NodeId,
    /// Position before the event.
    pub current: ScrollPosition,
    /// New position including the new anchor for a lazy list.
    pub proposed: ScrollPosition,
    /// Pixels consumed by this viewport.
    pub delta: [i32; 2],
    /// Input that originated this request.
    pub source: ScrollSource,
    /// Optional keyboard target to pass to a focus command when accepting the request.
    pub focus: Option<NodeId>,
}

trait Handler<M>: Send + Sync {
    fn handle(
        &self,
        input: &Input,
        positions: &super::Viewports,
        session: SessionId,
    ) -> Response<M>;
    fn fixed(&self) -> Option<&M> {
        None
    }
}
struct Factory<F>(F);
impl<M, F: Fn(&Input, &super::Viewports, SessionId) -> Response<M> + Send + Sync> Handler<M>
    for Factory<F>
{
    fn handle(
        &self,
        input: &Input,
        positions: &super::Viewports,
        session: SessionId,
    ) -> Response<M> {
        (self.0)(input, positions, session)
    }
}
struct Fixed<M>(M);
impl<M: Clone + Send + Sync> Handler<M> for Fixed<M> {
    fn handle(&self, _: &Input, _: &super::Viewports, _: SessionId) -> Response<M> {
        Response::Message(self.0.clone())
    }
    fn fixed(&self) -> Option<&M> {
        Some(&self.0)
    }
}
/// An owned event factory separated from the resolved render tree.
pub struct Binding<M>(Arc<dyn Handler<M>>);
impl<M> Clone for Binding<M> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}
impl<M> fmt::Debug for Binding<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Binding(..)")
    }
}
impl<M> PartialEq for Binding<M> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl<M> Binding<M> {
    /// Store a message that is cloned for each accepted activation.
    pub fn constant(message: M) -> Self
    where
        M: Clone + Send + Sync + 'static,
    {
        Self(Arc::new(Fixed(message)))
    }
    /// Inspect a stored message without invoking any application code.
    pub fn fixed(&self) -> Option<&M> {
        self.0.fixed()
    }
    /// Bind a repeatable input handler.
    pub fn new(f: impl Fn(&Input) -> Response<M> + Send + Sync + 'static) -> Self {
        Self::with_viewports(move |input, _, _| f(input))
    }
    /// Resolve lazy input against the most recent local position, even between redraws.
    pub fn with_viewports(
        f: impl Fn(&Input, &super::Viewports, SessionId) -> Response<M> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Factory(f)))
    }
    /// Route an event using the receiving session's state and identity.
    pub fn dispatch_in(
        &self,
        input: &Input,
        viewports: &super::Viewports,
        session: SessionId,
    ) -> Response<M> {
        self.0.handle(input, viewports, session)
    }
    /// Evaluate on an accepted input only.
    #[must_use]
    pub fn dispatch(&self, input: &Input) -> Response<M> {
        self.dispatch_in(input, &super::Viewports::new(), SessionId::default())
    }
    pub(super) fn map<N>(self, f: Arc<dyn Fn(M) -> N + Send + Sync>) -> Binding<N>
    where
        M: 'static,
        N: 'static,
    {
        Binding::with_viewports(move |input, positions, id| {
            match self.dispatch_in(input, positions, id) {
                Response::Message(msg) => Response::Message(f(msg)),
                Response::Local(change, msg) => Response::Local(change, msg.map(|m| f(m))),
                Response::Scroll {
                    viewport,
                    position,
                    focus,
                } => Response::Scroll {
                    viewport,
                    position,
                    focus,
                },
                Response::ScrollCapture { viewport } => Response::ScrollCapture { viewport },
                Response::Ignored => Response::Ignored,
            }
        })
    }
}
