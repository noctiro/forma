use crate::Geometry;
use forma_model::{ActionId, Control, MouseButton, Rect, Role, Shape, Shortcut, SoundCue};
use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

/// A frame-local picking identity. A tooltip can have a target without a binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TargetId(pub usize);

/// Projected input bounds. Layout constraints and styling stay in the
/// [layout snapshot](crate::LayoutSnapshot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitBox {
    /// Short keys are inline. Longer paths share their backing storage.
    pub key: SmolStr,
    /// Unclipped rectangle of the target.
    pub bounds: Rect,
    /// Rectangle limiting the target's visible area.
    pub clip: Rect,
}

/// Visible rectangles in a target. The common single rectangle stays inline.
pub type HitRegions = smallvec::SmallVec<[Rect; 1]>;

/// Measured horizontal range in the target's untransformed local coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeAxis {
    /// Exact value used to lay out the thumb. Its pixel position can lose precision.
    pub range: forma_model::RangeValue,
    /// Whether increasing values travel toward the left.
    pub rtl: bool,
    /// Physical left endpoint, including the thumb's half-width where present.
    pub origin: i32,
    /// Distance between the two reachable endpoints. Zero means no travel.
    pub travel: i32,
    /// Measured thumb for preserving the grab point on initial contact.
    pub thumb: Option<Rect>,
}

impl RangeAxis {
    /// Limits and direction that must remain stable throughout a gesture.
    pub fn domain(&self) -> (u32, u32, bool) {
        (self.range.min, self.range.max, self.rtl)
    }
}

/// A projected target for picking, keyboard navigation or hover feedback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Effective hover hint, or no free cursor when explicitly hidden.
    pub cursor: Option<forma_model::CursorIcon>,
    /// Effective hint for a drag captured by this target.
    pub drag_cursor: Option<forma_model::CursorIcon>,
    /// Local allocation before transforms or clipping.
    pub size: [i32; 2],
    /// Inverse transform and local bounds for non-translating or clipped layers.
    pub geometry: Option<Geometry>,
    /// Keyboard participation and initial focus preferences.
    pub focus: forma_model::Focus,
    /// Enclosing focus group used for directional navigation.
    pub group: Option<usize>,
    /// Slider geometry, shared with the retained input source.
    pub range_axis: Option<std::sync::Arc<RangeAxis>>,
    /// Binding for captured drag phases.
    pub drag_action: Option<ActionId>,
    /// Target identity and rectangular extent.
    pub area: HitBox,
    /// Local outline used to refine pointer coverage.
    pub shape: Shape,
    /// Target identity for picking and focus. Use [`Self::action_for`] for dispatch.
    pub id: TargetId,
    /// Binding for primary activation or confirmation.
    pub primary_action: Option<ActionId>,
    /// Binding for alternate activation.
    pub secondary_action: Option<ActionId>,
    /// Optional cue for an accepted activation.
    pub sound: Option<SoundCue>,
    /// The tooltip is a retained layer addressed by the owner key.
    pub has_tooltip: bool,
    /// Visible target fragments after clipping and occlusion.
    pub regions: HitRegions,
}

impl Hit {
    /// Horizontal distance from the thumb center when capture starts on it.
    pub fn grab_offset(&self, local: [i32; 2]) -> Option<i32> {
        self.range_axis
            .as_ref()
            .and_then(|axis| axis.thumb)
            .filter(|thumb| thumb.contains(f64::from(local[0]), f64::from(local[1])))
            .map(|thumb| local[0] - thumb.left - thumb.width / 2)
    }

    /// Convert a primary pointer event to the active range, leaving ordinary
    /// controls in their untransformed local coordinate system.
    pub fn input_coordinates(&self, mut local: [i32; 2], offset: i32) -> ([i32; 2], [i32; 2]) {
        let mut size = self.size;
        if let Some(axis) = &self.range_axis {
            size[0] = axis.travel + 1;
            local[0] = local[0].saturating_sub(axis.origin).saturating_sub(offset);
        }
        (local, size)
    }

    /// Map a point on the surface to a local pixel. The origin of a press must
    /// pass hit testing first. A captured drag may end outside the visible clip.
    pub fn local_pixel(&self, point: [f64; 2]) -> [i32; 2] {
        let ([x, y], bounds) = self
            .geometry
            .as_ref()
            .map_or((point, self.area.bounds), |geometry| {
                (geometry.inverse.map(point), geometry.bounds)
            });
        [
            (x - f64::from(bounds.left)).floor() as i32,
            (y - f64::from(bounds.top)).floor() as i32,
        ]
    }

    /// Compare only information used to route input. Appearance, diagnostics
    /// and hover content can change while a pointer remains captured.
    pub fn same_input(&self, other: &Self) -> bool {
        self.id == other.id
            && self.area.key == other.area.key
            && self.area.bounds == other.area.bounds
            && self.area.clip == other.area.clip
            && self.size == other.size
            && self.geometry == other.geometry
            // A fresh press can grab a different exact value at the same pixel.
            // A live drag independently checks only its captured domain.
            && self.range_axis == other.range_axis
            && self.regions == other.regions
            && self.focus.enabled == other.focus.enabled
            && self.focus.initial == other.focus.initial
            && self.focus.group == other.focus.group
            && self.group == other.group
            && self.primary_action == other.primary_action
            && self.secondary_action == other.secondary_action
            && self.drag_action == other.drag_action
    }

    /// Return only the binding for the requested button, including on secondary-only targets.
    #[must_use]
    pub fn action_for(&self, button: MouseButton) -> Option<ActionId> {
        match button {
            MouseButton::Primary => self.primary_action,
            MouseButton::Secondary => self.secondary_action,
        }
    }

    /// Whether this visible region accepts a click or drag. Tooltip-only regions return false.
    #[must_use]
    pub fn is_actionable(&self) -> bool {
        self.primary_action.is_some()
            || self.secondary_action.is_some()
            || self.drag_action.is_some()
    }

    /// Whether this control participates in keyboard navigation.
    #[must_use]
    pub fn focusable(&self) -> bool {
        self.focus.enabled && self.is_actionable()
    }

    /// The frontmost visible target at a point in canvas coordinates.
    pub fn at(targets: &[Self], horizontal: f64, vertical: f64) -> Option<&Self> {
        targets
            .iter()
            .rev()
            .find(|hit| hit.contains(horizontal, vertical))
    }
    /// Return the bounding rectangle of the visible target fragments.
    pub fn visible_bounds(&self) -> Rect {
        self.regions
            .iter()
            .copied()
            .reduce(Rect::union)
            .unwrap_or_default()
    }
    /// Test a canvas point against the resolved target coverage.
    pub fn contains(&self, horizontal: f64, vertical: f64) -> bool {
        self.area.clip.contains(horizontal, vertical)
            && self
                .regions
                .iter()
                .any(|rect| rect.contains(horizontal, vertical))
    }
}

/// Accessible identity, role and state for one projected node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Semantics {
    /// Persistent path from the resolved declaration.
    pub key: SmolStr,
    /// Human-readable control name.
    pub label: SmolStr,
    /// Optional explanation of the control.
    pub description: Option<SmolStr>,
    /// Numeric state of a range control.
    pub range: Option<forma_model::RangeValue>,
    /// Purpose of the control.
    pub role: Role,
    /// Model-derived selection and availability.
    pub state: Control,
    /// Corresponding frame-local hit target, if any.
    pub target: Option<TargetId>,
}

/// Where a shortcut participates in key routing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutScope {
    /// Fallback within the active page or modal.
    Page,
    /// Binding associated with one target.
    Control(TargetId),
}

/// Shortcut bindings together with their modal and layer context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutRoute {
    /// Enclosing modal node, if any.
    pub modal: Option<usize>,
    /// Layer controlling visibility of the binding.
    pub layer: Option<usize>,
    /// Control or page that owns the shortcut.
    pub scope: ShortcutScope,
    /// Slots in [`Shortcut::ALL`] order. Empty slots allow fallback.
    pub actions: [Option<ActionId>; Shortcut::ALL.len()],
}

/// A visible hint with no actionable target or tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorRegion {
    /// Shape to display. A hidden hint still suppresses prediction.
    pub icon: Option<forma_model::CursorIcon>,
    /// Visible pixels after clipping, transforms and occlusion.
    pub regions: HitRegions,
}

/// Product of one picking and visual hint projection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedHits {
    /// Action and tooltip owners.
    pub targets: Vec<Hit>,
    /// Additional visible hints in paint order.
    pub cursors: Vec<CursorRegion>,
}

/// Input declaration retained so layer changes can be projected again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HitSource {
    /// Only input blockers occupy a target slot. Visual hints never affect IDs.
    pub id: Option<TargetId>,
    /// Hover appearance.
    pub cursor: forma_model::Cursor,
    /// Drag capture appearance.
    pub drag_cursor: forma_model::Cursor,
    /// Keyboard participation and initial focus policy.
    pub focus: forma_model::Focus,
    /// Enclosing group for directional focus movement.
    pub group: Option<usize>,
    /// Slider geometry, shared with the retained input source.
    pub range_axis: Option<std::sync::Arc<RangeAxis>>,
    /// Binding for captured drag phases.
    pub drag_action: Option<ActionId>,
    /// Enclosing modal node, if any.
    pub modal: Option<usize>,
    /// Index of the source layout node.
    pub node: usize,
    /// Retained layer supplying transforms and clipping.
    pub layer: Option<usize>,
    /// Inverse transform and clips for local hit tests.
    pub geometry: Option<Geometry>,
    /// Source key, bounds and clip.
    pub area: HitBox,
    /// Local hit-test outline.
    pub shape: Shape,
    /// Primary activation binding.
    pub action: Option<ActionId>,
    /// Secondary activation binding.
    pub secondary_action: Option<ActionId>,
    /// Cue associated with successful activation.
    pub sound: Option<SoundCue>,
    /// The tooltip is a retained layer addressed by the owner key.
    pub has_tooltip: bool,
    /// Index into the projection's semantic records.
    pub semantic: usize,
}

impl HitSource {
    /// Whether this source can dispatch a click or drag if it becomes visible.
    #[must_use]
    pub fn is_actionable(&self) -> bool {
        self.action.is_some() || self.secondary_action.is_some() || self.drag_action.is_some()
    }
}
