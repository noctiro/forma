//! Compose an arbitrary switch body with activation or captured dragging.
use crate::{ToggleRole, toggleable};
use forma_model::{Binding, Context, DragPhase, Input, Response, View};

pub use crate::controls::switch_content as indicator;

/// Current value and the application's proposal callback.
pub struct Switch<'a, M> {
    /// Content supplied by the application.
    pub label: View<'a, M>,
    /// Controlled value.
    pub checked: bool,
    /// Propose a new value after accepting a gesture.
    pub change: Box<dyn Fn(bool) -> M + Send + Sync>,
}

impl<'a, M> Switch<'a, M> {
    /// Construct a value for a standalone implementation.
    pub fn new(
        label: impl Into<View<'a, M>>,
        checked: bool,
        change: impl Fn(bool) -> M + Send + Sync + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            checked,
            change: Box::new(change),
        }
    }
}

/// Activation and keyboard confirmation with an arbitrary body.
pub fn click<'a, M: 'static>(
    control: Switch<'a, M>,
    body: impl FnOnce(View<'a, M>) -> View<'a, M>,
) -> View<'a, M> {
    toggleable(
        ToggleRole::Switch,
        body(control.label),
        control.checked,
        control.change,
    )
}

/// Tunable minimum horizontal travel in logical pixels.
#[derive(Clone, Copy, Debug)]
pub struct DragThreshold(pub u32);
impl Default for DragThreshold {
    fn default() -> Self {
        Self(4)
    }
}

struct Slide {
    origin: bool,
    dx: i32,
}

/// Signed physical displacement while tracking a horizontal gesture.
pub fn drag_offset(ctx: &Context<'_>) -> Option<i32> {
    if !ctx.has_drafts() {
        return None;
    }
    ctx.local::<Slide>()
        .1
        .filter(|s| s.origin == ctx.control.checked)
        .map(|s| s.dx)
}

/// Add live horizontal tracking. The model only receives completed changes.
/// A host without capture support keeps primary activation.
pub fn drag<'a, M: 'static>(
    control: Switch<'a, M>,
    body: impl FnOnce(View<'a, M>) -> View<'a, M>,
) -> View<'a, M> {
    click(control, body).try_modify_with(|ctx, mut node| {
        if !ctx.capabilities.drag || !ctx.control.interactive() || node.drag_action.is_some() {
            return Ok(node);
        }
        let Some(activate) = node.action.clone() else {
            return Ok(node);
        };
        let (draft, _) = ctx.local::<Slide>();
        let threshold = ctx.style::<DragThreshold>().0.max(1);
        let rtl = node
            .style
            .direction
            .unwrap_or_else(|| ctx.i18n.direction())
            .is_rtl();
        let checked = ctx.control.checked;
        node = node.on_drag(Binding::new(move |input| {
            let Input::Drag(event) = input else {
                return Response::Ignored;
            };
            let [x, y] = event.position;
            let [sx, sy] = event.start;
            let horizontal = x.abs_diff(sx) > y.abs_diff(sy);
            match event.phase {
                DragPhase::Start => Response::Ignored,
                DragPhase::Move if horizontal => draft.set(Slide {
                    origin: checked,
                    dx: x.saturating_sub(sx),
                }),
                DragPhase::End
                    if horizontal
                        && x.abs_diff(sx) >= threshold
                        && ((x > sx) != rtl) != checked =>
                {
                    match activate.dispatch(&Input::Confirm) {
                        Response::Message(msg) => draft.commit(msg),
                        _ => draft.clear(),
                    }
                }
                DragPhase::Move | DragPhase::Cancel | DragPhase::End => draft.clear(),
            }
        }));
        Ok(node)
    })
}
