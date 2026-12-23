//! Bind typed declarations and translate hit points back to local coordinates.

use forma_model::{ActionId, Bindings, MouseButton};
use forma_projection::{Hit, Projection};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ActionBindings<Action>(Vec<Option<Action>>);

impl<Action> ActionBindings<Action> {
    // Keep original indices, including gaps left by disabled or inactive branches.
    pub(super) fn for_projection(actions: Bindings<Action>, projection: &Projection) -> Self {
        let actions = actions.into_vec();
        let mut active = vec![false; actions.len()];
        let buttons = projection
            .sources
            .iter()
            .flat_map(|source| [source.action, source.secondary_action, source.drag_action])
            .flatten();
        let shortcuts = projection
            .routes
            .iter()
            .flat_map(|route| route.actions)
            .flatten();
        let scroll = projection
            .scroll_regions
            .iter()
            .filter_map(|region| region.action);
        for id in buttons.chain(shortcuts).chain(scroll) {
            if let Some(enabled) = active.get_mut(id.0) {
                *enabled = true;
            }
        }
        Self(
            actions
                .into_iter()
                .zip(active)
                .map(|(action, enabled)| enabled.then_some(action))
                .collect(),
        )
    }

    pub(super) fn rebind(&self, actions: Bindings<Action>) -> Self {
        let actions = actions.into_vec();
        debug_assert_eq!(actions.len(), self.0.len());
        Self(
            actions
                .into_iter()
                .zip(&self.0)
                .map(|(action, old)| old.as_ref().map(|_| action))
                .collect(),
        )
    }

    /// Look up an action retained by the compiled surface.
    pub(super) fn get(&self, id: ActionId) -> Option<&Action> {
        self.0.get(id.0)?.as_ref()
    }
}

/// Map declaration IDs to positions without reordering paint or binding data.
/// Identity order needs no allocation. Sparse IDs never allocate by the largest ID.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Slots {
    Ordered,
    Dense(Vec<usize>),
    Sparse(Vec<(usize, usize)>),
}

impl Slots {
    pub(super) fn new<T>(items: &[T], id: impl Fn(&T) -> usize) -> Self {
        if items.iter().enumerate().all(|(i, item)| id(item) == i) {
            return Self::Ordered;
        }
        let max = items.iter().map(&id).max().unwrap_or_default();
        // A direct table wins while it fits in the space needed for (ID, position) pairs.
        if max < items.len().saturating_mul(2) {
            let mut slots = vec![usize::MAX; max + 1];
            for (position, item) in items.iter().enumerate().rev() {
                slots[id(item)] = position;
            }
            Self::Dense(slots)
        } else {
            let mut pairs: Vec<_> = items
                .iter()
                .enumerate()
                .map(|(i, item)| (id(item), i))
                .collect();
            pairs.sort_unstable();
            Self::Sparse(pairs)
        }
    }

    // Repeated IDs (shortcut scopes) start at their first declaration.
    pub(super) fn position(&self, id: usize) -> Option<usize> {
        match self {
            Self::Ordered => Some(id),
            Self::Dense(slots) => slots.get(id).copied().filter(|&pos| pos != usize::MAX),
            Self::Sparse(pairs) => {
                let i = pairs.partition_point(|&(key, _)| key < id);
                let &(key, pos) = pairs.get(i)?;
                (key == id).then_some(pos)
            }
        }
    }
}

/// Paint order determines picking. IDs are assigned before stacking and clipping.
#[derive(Debug)]
pub(super) struct Targets {
    pub(super) hits: Vec<Hit>,
    pub(super) cursors: Vec<forma_projection::CursorRegion>,
    slots: Slots,
}

impl Targets {
    pub(super) fn shared(resolved: forma_projection::ResolvedHits) -> Arc<Self> {
        let forma_projection::ResolvedHits {
            targets: hits,
            cursors,
        } = resolved;
        let slots = Slots::new(&hits, |hit| hit.id.0);
        Arc::new(Self {
            hits,
            slots,
            cursors,
        })
    }

    pub(super) fn by_id(&self, id: usize) -> Option<&Hit> {
        self.hits.get(self.slots.position(id)?)
    }
}

/// The frontmost visual feedback at a real surface position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerTarget<'a> {
    /// An input binding or tooltip.
    Control(&'a Hit),
    /// An unbound visual hint or blocker.
    Hint(&'a forma_projection::CursorRegion),
    /// No target or hint covers this point.
    Background,
}

impl<'a> PointerTarget<'a> {
    /// The actual input target, if any.
    pub fn target(self) -> Option<&'a Hit> {
        match self {
            Self::Control(hit) => Some(hit),
            _ => None,
        }
    }

    /// The hover icon, with a default arrow over empty space.
    pub fn icon(self) -> Option<forma_model::CursorIcon> {
        match self {
            Self::Control(hit) => hit.cursor,
            Self::Hint(region) => region.icon,
            Self::Background => Some(forma_model::CursorIcon::Arrow),
        }
    }

    /// Inert background hints never create a world selection.
    pub fn world_marker(self, palette: forma_model::CursorPalette) -> Option<crate::WorldMarker> {
        let icon = self.icon();
        if self.target().is_none() && matches!(icon, None | Some(forma_model::CursorIcon::Arrow)) {
            return None;
        }
        Some(crate::WorldMarker {
            bounds: self.bounds()?,
            icon,
            palette,
        })
    }

    /// Visible bounds for a world marker.
    pub fn bounds(self) -> Option<forma_model::Rect> {
        match self {
            Self::Control(hit) => Some(hit.visible_bounds()),
            Self::Hint(region) => region
                .regions
                .iter()
                .copied()
                .reduce(forma_model::Rect::union),
            Self::Background => None,
        }
    }
}

impl Targets {
    pub(super) fn pointer_at(&self, x: f64, y: f64) -> PointerTarget<'_> {
        if let Some(hit) = Hit::at(&self.hits, x, y) {
            return PointerTarget::Control(hit);
        }
        self.cursors
            .iter()
            .rev()
            .find(|region| region.regions.iter().any(|r| r.contains(x, y)))
            .map_or(PointerTarget::Background, PointerTarget::Hint)
    }
}

/// One pointer activation resolved against a single frame.
///
/// The target identifies the control. Its primary and secondary actions may
/// have different binding indices. The action is borrowed from this frame.
/// See [`crate::CanvasFrame::pick_for`] and [`crate::WorldPanelFrame::pick_for`].
///
/// # Examples
///
/// ```
/// use forma_render::{Atlas, Engine, CanvasFrame};
/// use forma_model::{EngineError, MouseButton, Node};
///
/// # fn main() -> Result<(), EngineError> {
/// let page = Node::stack("page").child(
///     Node::new("swatch").at(12, 8).size(24, 24)
///         .on_click("select").on_secondary("edit"),
/// );
/// let frame = CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), page)?;
/// let hit = frame.pick_for(15.5, 10.5, MouseButton::Secondary);
/// assert_eq!(hit.map(|h| (*h.action, h.local)), Some(("edit", [3, 2])));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct PointerHit<'a, A> {
    /// Frontmost visible control under the pointer.
    pub target: &'a Hit,
    /// Application message for the requested mouse button.
    pub action: &'a A,
    /// Pixel in the control's coordinate system, after inverse transforms.
    pub local: [i32; 2],
}

pub(super) fn pick_for<'a, A>(
    targets: &'a [Hit],
    point: [f64; 2],
    button: MouseButton,
    lookup: impl FnOnce(ActionId) -> Option<&'a A>,
) -> Option<PointerHit<'a, A>> {
    let target = Hit::at(targets, point[0], point[1])?;
    let action = lookup(target.action_for(button)?)?;
    Some(PointerHit {
        target,
        action,
        local: target.local_pixel(point),
    })
}

pub(super) fn local(hit: &Hit, left: i32, top: i32) -> Option<[i32; 2]> {
    let point = [f64::from(left) + 0.5, f64::from(top) + 0.5];
    hit.contains(point[0], point[1])
        .then(|| hit.local_pixel(point))
}

#[cfg(test)]
mod tests {
    use super::Slots;

    #[test]
    fn slots_find_the_first_occurrence_without_expanding_sparse_ids() {
        for ids in [
            &[][..],
            &[0, 1, 2],
            &[2, 0, 2, 3],
            &[usize::MAX, 99, usize::MAX, 49],
        ] {
            let slots = Slots::new(ids, |&id| id);
            for id in [0, 1, 2, 3, 4, 49, 99, usize::MAX] {
                let found = slots.position(id).filter(|&i| i < ids.len());
                assert_eq!(found, ids.iter().position(|&key| key == id));
            }
        }
    }
}
