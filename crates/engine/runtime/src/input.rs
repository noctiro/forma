//! Translate validated renderer hits into the same logical events on every host.
use forma_model::{Direction, Input, Modifiers, MouseButton, Shortcut};
use forma_render::{CanvasFrame, PointerHit};

/// Primary range controls use their measured track, including a grabbed thumb.
/// All other pointer events retain the original untransformed allocation.
pub fn press<A>(hit: &PointerHit<'_, A>, button: MouseButton, modifiers: Modifiers) -> Input {
    let mut thumb_value = None;
    let (local, size) = match button {
        MouseButton::Primary => {
            let grab = hit.target.grab_offset(hit.local);
            thumb_value = grab.and_then(|_| hit.target.range_axis.as_ref().map(|a| a.range.value));
            hit.target
                .input_coordinates(hit.local, grab.unwrap_or_default())
        }
        MouseButton::Secondary => (hit.local, hit.target.size),
    };
    Input::Press {
        thumb_value,
        size,
        local,
        button,
        modifiers,
    }
}

/// A gesture follows a stable control key and keeps the original local press
/// point even if the control moves or the frame is reordered.
pub struct DragCapture {
    design: forma_model::DesignIndex,
    original: usize,
    key: String,
    local: [i32; 2],
    range: Option<(u32, u32, bool)>,
    thumb: Option<ThumbGrab>,
}

struct ThumbGrab {
    value: u32,
    origin: i32,
    width: i32,
}

impl DragCapture {
    /// Only the frontmost enabled control may start a gesture.
    pub fn begin<A>(frame: &CanvasFrame<A>, id: usize, start: [i32; 2]) -> Option<Self> {
        let point = start.map(|x| f64::from(x) + 0.5);
        let hit = frame.target_at(point[0], point[1])?;
        if hit.id.0 != id {
            return None;
        }
        frame.drag_action(id)?;
        let local = hit.local_pixel(point);
        let grab = hit.grab_offset(local);
        let (local, size) = hit.input_coordinates(local, grab.unwrap_or_default());
        Some(Self {
            design: frame.design,
            original: id,
            key: hit.area.key.to_string(),
            local,
            range: hit.range_axis.as_ref().map(|a| a.domain()),
            thumb: grab
                .zip(hit.range_axis.as_ref())
                .map(|(offset, axis)| ThumbGrab {
                    value: axis.range.value,
                    origin: axis.origin + offset,
                    width: size[0],
                }),
        })
    }

    fn target<A>(&self, frame: &CanvasFrame<A>) -> Option<usize> {
        if frame.design != self.design {
            return None;
        }
        let hit = frame
            .target(self.original)
            .filter(|hit| hit.area.key.as_str() == self.key)
            .or_else(|| {
                frame
                    .targets()
                    .iter()
                    .find(|hit| hit.area.key.as_str() == self.key)
            })?;
        hit.drag_action?;
        let range = hit.range_axis.as_ref().map(|a| a.domain());
        (self.range == range).then_some(hit.id.0)
    }

    /// Resolve the current drag appearance by stable key after reordering.
    pub fn cursor<A>(&self, frame: &CanvasFrame<A>) -> Option<forma_model::CursorIcon> {
        frame.target(self.target(frame)?)?.drag_cursor
    }

    /// Whether the binding still exists in the active input scope.
    pub fn active<A>(&self, frame: &CanvasFrame<A>) -> bool {
        self.target(frame).is_some()
    }

    /// Dispatch against the current binding. The pointer may leave the control.
    pub fn event<'a, A>(
        &self,
        frame: &'a CanvasFrame<A>,
        end: [i32; 2],
        phase: forma_model::DragPhase,
    ) -> Option<(&'a A, Input)> {
        let id = self.target(frame)?;
        let hit = frame.target(id)?;
        let position = hit.local_pixel(end.map(|x| f64::from(x) + 0.5));
        // A grabbed thumb uses the original scale for the entire gesture.
        let (position, size) = match &self.thumb {
            Some(grab) => (
                [position[0].saturating_sub(grab.origin), position[1]],
                [grab.width, hit.size[1]],
            ),
            None => hit.input_coordinates(position, 0),
        };
        Some((
            frame.drag_action(id)?,
            Input::Drag(forma_model::DragEvent {
                thumb_value: self.thumb.as_ref().map(|grab| grab.value),
                phase,
                start: self.local,
                position,
                size,
            }),
        ))
    }
}

/// Resolve keyboard scrolling for a bound document. Only arrows request focus
/// traversal. Home and End can reach beyond the signed pixel delta range.
pub fn key_scroll<A>(
    frame: &CanvasFrame<A>,
    focus: Option<usize>,
    key: Shortcut,
    point: [i32; 2],
    delta: [i32; 2],
) -> Option<(&A, Input)> {
    let (action, region) = frame.scroll_binding(point, delta)?;
    let scroll = region.scroll_input(delta);
    let event = match key {
        Shortcut::Home | Shortcut::End => {
            let axis = usize::from(delta[1] != 0);
            let mut target = scroll.offset;
            target[axis] = if key == Shortcut::Home {
                0
            } else {
                region.extent(region.offset).maximum[axis]
            };
            Input::ScrollTo {
                source: forma_model::ScrollSource::Scroll,
                current: scroll.offset,
                target,
            }
        }
        Shortcut::PageUp | Shortcut::PageDown => Input::Scroll(scroll),
        _ => match focus.and_then(|id| frame.target(id)) {
            Some(hit) => Input::Reveal {
                from: hit.area.key.to_string(),
                scroll,
            },
            None => Input::Scroll(scroll),
        },
    };
    Some((action, event))
}

/// Exactly one outcome is chosen for a physical key.
pub enum KeyRoute<'a, A> {
    /// Dispatch the matched shortcut or activation binding.
    Activate(&'a A),
    /// Scroll the viewport under the routing point.
    Scroll {
        /// Logical canvas coordinates used to locate the scroll region.
        point: [i32; 2],
        /// Requested horizontal and vertical movement in logical pixels.
        delta: [i32; 2],
    },
    /// Move logical focus to the target at this frame-local index.
    Focus(usize),
}

// Dispatch ranks focus candidates. A host listing available keys only needs to
// know whether any candidate exists. Both use the same binding and scroll rules.
enum Intent<'a, A> {
    Activate(&'a A),
    Scroll { point: [i32; 2], delta: [i32; 2] },
    Move(Direction),
}

fn intent<A>(
    frame: &CanvasFrame<A>,
    focus: Option<usize>,
    key: Shortcut,
    pointer: Option<[i32; 2]>,
) -> Option<Intent<'_, A>> {
    if let Some(id) = focus
        && !frame.target(id)?.focusable()
    {
        return None;
    }
    if let Some(binding) = frame.resolve_shortcut(focus, key) {
        return Some(Intent::Activate(binding));
    }
    let point = pointer
        .or_else(|| {
            let rect = frame.bounds(focus?)?;
            Some([rect.left + rect.width / 2, rect.top + rect.height / 2])
        })
        .or_else(|| {
            let (rect, _) = frame.scroll_regions().next()?;
            Some([rect.left + rect.width / 2, rect.top + rect.height / 2])
        });
    let (direction, delta) = match key {
        Shortcut::Escape => return None,
        Shortcut::Home | Shortcut::End | Shortcut::PageUp | Shortcut::PageDown => {
            let point = point?;
            let sign = if matches!(key, Shortcut::Home | Shortcut::PageUp) {
                -1
            } else {
                1
            };
            let region = frame.scroll_region_at(point)?;
            let axis = usize::from(region.extent(region.offset).maximum[1] > 0);
            let size = if matches!(key, Shortcut::Home | Shortcut::End) {
                i32::MAX
            } else {
                [region.clip.width, region.clip.height][axis]
            };
            let mut delta = [0; 2];
            delta[axis] = size * sign;
            return frame
                .can_scroll(point, delta)
                .then_some(Intent::Scroll { point, delta });
        }
        Shortcut::Left => (Direction::Left, [-24, 0]),
        Shortcut::Right => (Direction::Right, [24, 0]),
        Shortcut::Up => (Direction::Up, [0, -24]),
        Shortcut::Down => (Direction::Down, [0, 24]),
        Shortcut::ShiftLeft | Shortcut::ShiftRight | Shortcut::ShiftUp | Shortcut::ShiftDown => {
            return None;
        }
    };
    if let Some(point) = point
        && frame.can_scroll(point, delta)
    {
        return Some(Intent::Scroll { point, delta });
    }
    Some(Intent::Move(direction))
}

/// Route a key to a binding, a scrollable viewport or the nearest focus target.
pub fn key<A>(
    frame: &CanvasFrame<A>,
    focus: Option<usize>,
    key: Shortcut,
    pointer: Option<[i32; 2]>,
) -> Option<KeyRoute<'_, A>> {
    match intent(frame, focus, key, pointer)? {
        Intent::Activate(action) => Some(KeyRoute::Activate(action)),
        Intent::Scroll { point, delta } => Some(KeyRoute::Scroll { point, delta }),
        Intent::Move(direction) => frame
            .neighbor(focus, direction)
            .filter(|&id| Some(id) != focus)
            .map(KeyRoute::Focus),
    }
}

/// What a keyboard-only host should advertise for a focused control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyHint {
    /// Runs a bound action.
    Activate,
    /// Scrolls a viewport or moves focus.
    Navigate,
}

/// Prepare keyboard hints for all controls in one frame.
///
/// Call the returned function with a target index and shortcut. A missing
/// hint means the host can leave that key to its default handler.
pub fn key_hints<A>(frame: &CanvasFrame<A>) -> impl Fn(usize, Shortcut) -> Option<KeyHint> + '_ {
    // The nearest target in a direction exists iff a focusable control starts
    // beyond that edge. Only the four extreme edges matter for this test.
    let (mut left, mut right, mut top, mut bottom) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
    for hit in frame.targets().iter().filter(|hit| hit.focusable()) {
        let area = hit.visible_bounds();
        left = left.min(area.right());
        right = right.max(area.left);
        top = top.min(area.bottom());
        bottom = bottom.max(area.top);
    }
    move |id, key| match intent(frame, Some(id), key, None)? {
        Intent::Activate(_) => Some(KeyHint::Activate),
        Intent::Scroll { .. } => Some(KeyHint::Navigate),
        Intent::Move(direction) => {
            let area = frame.target(id)?.visible_bounds();
            let available = match direction {
                Direction::Left => left <= area.left,
                Direction::Right => right >= area.right(),
                Direction::Up => top <= area.top,
                Direction::Down => bottom >= area.bottom(),
            };
            available.then_some(KeyHint::Navigate)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forma_model::{HitBehavior, Node, ScrollAxis, Style};
    use forma_render::{Atlas, Engine};

    #[test]
    fn capture_preserves_the_local_origin_and_uses_the_new_binding() {
        let frame = |left, action| {
            let tree = Node::stack("root")
                .child(Node::new("handle").at(left, 0).size(20, 20).on_drag(action));
            CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), tree).unwrap()
        };
        let first = frame(10, 1);
        let capture = DragCapture::begin(&first, 0, [15, 7]).unwrap();
        let next = frame(100, 2);
        let (action, input) = capture
            .event(&next, [125, 10], forma_model::DragPhase::Move)
            .unwrap();
        assert_eq!(*action, 2);
        assert!(matches!(
            input,
            Input::Drag(forma_model::DragEvent {
                start: [5, 7],
                position: [25, 10],
                ..
            })
        ));
    }

    #[test]
    fn end_reaches_the_absolute_extent_of_a_large_lazy_document() {
        let mut tree = Node::column("list")
            .scrollable(ScrollAxis::Vertical)
            .child(Node::new("row").height(30));
        let maximum = [0, u64::from(u32::MAX) + 500];
        tree.scroll_mut().extent = Some(forma_model::ScrollExtent {
            offset: [0; 2],
            maximum,
        });
        tree.scroll_mut().action = Some(42);
        let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), tree).unwrap();
        let Some(KeyRoute::Scroll { point, delta }) = key(&frame, None, Shortcut::End, None) else {
            panic!("expected an End request")
        };
        let (_, event) = key_scroll(&frame, None, Shortcut::End, point, delta).unwrap();
        assert!(matches!(event, Input::ScrollTo { target, .. } if target == maximum));
    }

    #[test]
    fn keyboard_hints_match_dispatch_with_stacking_clipping_and_scrolling() {
        let view = Node::stack("page")
            .on_page_shortcut(Shortcut::ShiftDown, 99)
            .child(
                Node::new("top")
                    .styled(Style {
                        layer: 2,
                        ..Style::default()
                    })
                    .size(20, 20)
                    .on_click(10),
            )
            .child(
                Node::new("block")
                    .at(80, 0)
                    .size(8, 8)
                    .hit(HitBehavior::Block),
            )
            .child(
                Node::new("right")
                    .at(20, 0)
                    .size(20, 20)
                    .on_click(20)
                    .on_shortcut(Shortcut::ShiftLeft, 19),
            )
            .child(
                Node::column("scroll")
                    .at(0, 40)
                    .size(60, 28)
                    .scrollable(ScrollAxis::Vertical)
                    .child(Node::new("first").size(60, 26).on_click(30))
                    .child(Node::new("second").size(60, 26).on_click(40)),
            );
        let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
        let hints = key_hints(&frame);
        assert_eq!(frame.action(0), Some(&10));
        assert_eq!(frame.action(1), None);
        assert_eq!(frame.action(2), Some(&20));
        assert_eq!(hints(1, Shortcut::ShiftDown), None);
        assert_eq!(hints(2, Shortcut::ShiftLeft), Some(KeyHint::Activate));
        assert_eq!(hints(0, Shortcut::Right), Some(KeyHint::Navigate));
        assert_eq!(hints(0, Shortcut::Up), None);
        assert!(matches!(
            key(&frame, Some(3), Shortcut::Down, None),
            Some(KeyRoute::Scroll { .. })
        ));
        for hit in frame.targets() {
            for shortcut in Shortcut::ALL {
                let id = hit.id.0;
                let actual = key(&frame, Some(id), shortcut, None).map(|route| match route {
                    KeyRoute::Activate(_) => KeyHint::Activate,
                    KeyRoute::Scroll { .. } | KeyRoute::Focus(_) => KeyHint::Navigate,
                });
                assert_eq!(hints(id, shortcut), actual, "{id} {shortcut:?}");
            }
        }
    }
}
