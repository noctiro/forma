use crate::{Hit, HitSource, PaintKind, PaintSpan, Primitive, Semantics, ShortcutRoute, TextLine};
use forma_model::{ActionId, Profile, Rect};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Declared constraints and measured geometry of one inspected layout box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoxInfo {
    /// Index of the actual parent in this layout snapshot.
    pub parent: Option<usize>,
    /// Persistent path of the resolved node.
    pub key: String,
    /// Rectangle assigned during layout.
    pub bounds: Rect,
    /// Clipping rectangle inherited by the box.
    pub clip: Rect,
    /// Resolved stacking order.
    pub layer: i32,
    /// Requested width and height before allocation.
    pub declared: [forma_model::Size; 2],
    /// Sizing limits and flex weights used for allocation.
    pub constraints: forma_model::Constraints,
    /// Strategy used to place children.
    pub layout: forma_model::Layout,
    /// Source of the effective theme.
    pub theme: forma_model::ThemeSource,
    /// Insets separating content from the box edges.
    pub padding: forma_model::Insets,
    /// Space requested outside the box.
    pub margin: forma_model::Insets,
}

/// Inspectable boxes and text lines from one layout pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutSnapshot {
    /// Logical dimensions and budget of the surface.
    pub profile: Profile,
    /// Measured nodes in layout traversal order.
    pub boxes: Vec<BoxInfo>,
    /// Text lines placed in the measured boxes.
    pub lines: Vec<TextLine>,
}

/// Timed drawing owned by an initially hidden tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooltipMotion {
    /// Qualified node that controls visibility.
    pub owner: String,
    /// Mounted clip and its initial layer.
    pub clip: Option<(Arc<forma_model::Animation>, forma_model::Layer)>,
}

/// Geometry, drawing commands and input routes produced by one layout pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection {
    /// Tooltip clocks, indexed only for timed nodes.
    pub tooltip_motion: std::collections::BTreeMap<String, TooltipMotion>,
    /// Allocated widths for responsive declarations only, keyed before substitution.
    pub responsive: std::collections::BTreeMap<String, i32>,
    /// Retained nodes in composition order.
    pub layers: Vec<SceneNode>,
    /// Composed geometry and visibility for each retained layer.
    pub layer_states: Vec<LayerState>,
    /// Parent node indices used for ancestry and input routing.
    pub parents: Vec<Option<usize>>,
    /// Modal scopes in stacking order.
    pub modals: Vec<Modal>,
    /// Measured boxes and text available for inspection.
    pub layout: LayoutSnapshot,
    /// Viewports with retained scroll state.
    pub scroll_regions: Vec<ScrollRegion>,
    /// Ownership and retention ranges for drawing commands.
    pub spans: Vec<PaintSpan>,
    /// Projected commands in paint order.
    pub display_list: Vec<Primitive>,
    /// Additional commands whose resources must be available before display.
    pub preload: Vec<Primitive>,
    /// Resolved targets for the current geometry and modality.
    pub targets: Vec<Hit>,
    /// Visible cursor-only regions in paint order.
    pub cursors: Vec<crate::CursorRegion>,
    /// Original input regions retained for reprojection.
    pub sources: Vec<HitSource>,
    /// Shortcut bindings in their control and page scopes.
    pub routes: Vec<ShortcutRoute>,
    /// Control labels, roles and state available to the host.
    pub semantics: Vec<Semantics>,
    /// Key of the active modal, if one is visible.
    pub modal: Option<String>,
}

/// One absolute-time movement of a retained viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollFlight {
    /// Last displayed position when the movement began.
    pub from: [i32; 2],
    /// Accumulated destination after nested consumption.
    pub to: [i32; 2],
    /// Monotonic host time.
    pub start: std::time::Duration,
    /// Last published sample.
    pub sampled: std::time::Duration,
}

/// The retained children that move inside a canvas or world viewport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollRegion {
    /// Horizontal offsets increase from the inline start edge.
    pub rtl: bool,
    /// Active document slot for linked tracks.
    pub bar_route: usize,
    /// User-selected motion for this viewport.
    pub behavior: forma_model::ScrollBehavior,
    /// Pending movement, present only while animating.
    pub flight: Option<Box<ScrollFlight>>,
    /// Nearest scrolling ancestor within the same modal scope.
    pub parent: Option<usize>,
    /// First input source painted at or above this viewport.
    pub foreground: usize,
    /// Whether this viewport accepts wheel input.
    pub enabled: bool,
    /// Ignore the viewport itself during picking while preserving child input.
    pub pass_through: bool,
    /// Shape in local coordinates.
    pub shape: forma_model::Shape,
    /// Child layer and distance from its natural top to the sticky threshold.
    pub sticky: Vec<(usize, i32)>,
    /// The application owns this offset.
    pub controlled: bool,
    /// One-shot position request, shared by every sample of the declaration.
    pub request: u64,
    /// Optional binding that handles document-level scrolling.
    pub action: Option<ActionId>,
    /// Full logical extent when only part of a document is materialized.
    pub document: Option<forma_model::ScrollExtent>,
    /// First visible row at the published offset.
    pub anchor: Option<forma_model::ScrollAnchor<String>>,
    /// Targets that were absent during resolution.
    pub missing: Vec<forma_model::ScrollTarget>,
    /// Track this viewport at the end of the document.
    pub follow: bool,
    /// Persistent path of the viewport.
    pub key: String,
    /// Layer that owns the viewport.
    pub layer: usize,
    /// Modal scope containing the viewport.
    pub modal: Option<usize>,
    /// Visible rectangle of the scroll region.
    pub clip: Rect,
    /// Retained child layers moved by a scroll.
    pub children: Vec<usize>,
    /// Horizontal and vertical offsets at layout time.
    pub initial: [i32; 2],
    /// Current offsets into the materialized content.
    pub offset: [i32; 2],
    /// Linked thumb layers and their available travel on each axis.
    pub thumbs: Vec<(usize, [u16; 2])>,
    /// Largest offset into the materialized content on each axis.
    pub maximum: [i32; 2],
}

impl ScrollRegion {
    /// Resolve the same document coordinates for retained and virtual viewports.
    pub fn extent(&self, offset: [i32; 2]) -> forma_model::ScrollExtent {
        self.document.unwrap_or_else(|| forma_model::ScrollExtent {
            offset: offset.map(|x| x.max(0) as u64),
            maximum: self.maximum.map(|x| x.max(0) as u64),
        })
    }

    /// Effective destination for subsequent input before the next paint.
    pub fn destination(&self) -> [i32; 2] {
        self.flight.as_ref().map_or(self.offset, |f| f.to)
    }

    /// Document coordinates for the next wheel input. A materialized window
    /// cannot move through the rest of its document without a binding.
    pub fn wheel_extent(&self) -> Option<forma_model::ScrollExtent> {
        (self.document.is_none() || self.action.is_some()).then(|| self.extent(self.destination()))
    }

    /// Return the portion of a requested movement this region can consume.
    pub fn consumed(&self, delta: [i32; 2]) -> [i32; 2] {
        self.wheel_extent()
            .map_or([0, 0], |extent| extent.consumed(delta))
    }

    /// Combine the effective document position and the pixels this viewport consumes.
    pub fn scroll_input(&self, delta: [i32; 2]) -> forma_model::ScrollInput {
        forma_model::ScrollInput {
            offset: self.extent(self.destination()).offset,
            delta: self.consumed(delta),
        }
    }

    /// Whether the requested movement changes either axis.
    pub fn can_scroll(&self, delta: [i32; 2]) -> bool {
        self.consumed(delta) != [0, 0]
    }

    /// Map a content offset to a thumb's position along its available travel.
    /// Layout and subsequent scroll updates use the same rounding on both axes.
    #[must_use]
    pub fn thumb_position(&self, offset: [i32; 2], travel: [u16; 2]) -> [i32; 2] {
        std::array::from_fn(|axis| {
            let extent = self.extent(offset);
            let maximum = extent.maximum[axis];
            let offset = extent.offset[axis].min(maximum);
            let position =
                (u128::from(offset) * u128::from(travel[axis]) / u128::from(maximum.max(1))) as i32;
            if axis == 0 && self.rtl {
                -position
            } else {
                position
            }
        })
    }
}

/// An input scope that restricts interaction while visible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Modal {
    /// Index of the modal root in the layout tree.
    pub node: usize,
    /// Retained layer controlling the modal's visibility.
    pub layer: Option<usize>,
    /// Stable identity of the modal root.
    pub key: String,
}

/// Computed pose, geometry and clipping of a retained layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerState {
    /// Translation from scrolling and linked indicators, independent of the local pose.
    pub scroll: [i32; 2],
    /// Current local transform, opacity and visibility.
    pub pose: forma_model::Layer,
    /// Transform into surface coordinates after composition.
    pub matrix: forma_model::Affine2,
    /// Axis-aligned bounds after transformation.
    pub bounds: Rect,
    /// Visible intersection with inherited clipping, if any.
    pub visible: Option<Rect>,
    /// Clip passed down from visible ancestors.
    pub inherited_clip: Option<Rect>,
    /// Inverse mapping and exact clips for picking.
    pub geometry: Geometry,
    /// Whether rendering requires a compositing step.
    pub composite: bool,
}

/// Layout data retained to recompose a layer without measuring the tree again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneNode {
    /// Declaration that owns this layer, including anonymous drawing scopes.
    pub key: crate::SmolStr,
    /// Painter scope. Present only on draw-only layers, never on input nodes.
    pub group: Option<forma_model::GroupEffect>,
    /// Owning layout node index.
    pub node: usize,
    /// Parent layer index, if this layer inherits a transform.
    pub parent: Option<usize>,
    /// Fixed clipping rectangle established by layout.
    pub fixed: Rect,
    /// Allocated layer rectangle before transforms.
    pub bounds: Rect,
    /// Original reference rectangle used for placement.
    pub origin: Rect,
    /// Inner rectangle after padding.
    pub content: Rect,
    /// Whether the layer clips its descendants.
    pub clip_children: bool,
    /// The layer or an ancestor can move independently of layout.
    pub can_move: bool,
    /// Initial local pose from the declaration.
    pub layer: forma_model::Layer,
    /// Optional style retained for editable drawing.
    pub style: Option<Arc<forma_model::Style>>,
    /// Whether the retained surface includes foreground content.
    pub has_content: bool,
    /// Resolved state paint for an editable surface.
    pub skin: Option<Arc<forma_model::Skin>>,
    /// Optional text label associated with the layer.
    pub label: Option<smol_str::SmolStr>,
    /// Reference layer, preferred side and gap for anchored placement.
    pub anchor: Option<(usize, forma_model::Side, i32)>,
}

/// Mapping from surface coordinates to a clipped local rectangle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Geometry {
    /// Transform from the surface back to untransformed coordinates.
    pub inverse: forma_model::Affine2,
    /// Original rectangle before composition.
    pub bounds: Rect,
    /// Ancestor inverse transforms paired with their clip rectangles.
    pub clips: Arc<[(forma_model::Affine2, Rect)]>,
}

impl Geometry {
    /// Map a visible surface point back to the original coordinate space.
    pub fn unproject(&self, point: [f64; 2]) -> Option<[f64; 2]> {
        for (inverse, clip) in self.clips.iter() {
            let [left, top] = inverse.map(point);
            if !clip.contains(left, top) {
                return None;
            }
        }
        let mapped = self.inverse.map(point);
        self.bounds.contains(mapped[0], mapped[1]).then_some(mapped)
    }

    /// Return coordinates relative to the original top-left corner for a visible point.
    pub fn local(&self, point: [f64; 2]) -> Option<[f64; 2]> {
        let [left, top] = self.unproject(point)?;
        Some([
            left - f64::from(self.bounds.left),
            top - f64::from(self.bounds.top),
        ])
    }
}

/// A borrowed prefix of commands that needs no retained layer state.
#[derive(Clone, Copy)]
pub struct StaticBatch<'a> {
    projection: &'a Projection,
    end: usize,
    preload_end: usize,
    span_end: usize,
}

impl StaticBatch<'_> {
    /// Return the profile of the source projection.
    pub fn profile(&self) -> Profile {
        self.projection.layout.profile
    }
    /// Borrow the static drawing commands in paint order.
    pub fn items(&self) -> &[Primitive] {
        &self.projection.display_list[..self.end]
    }
    /// Iterate additional resources needed by the static spans.
    pub fn preload(&self) -> impl Iterator<Item = &Primitive> {
        self.projection.preload[..self.preload_end].iter()
    }
    /// Number of consecutive static spans in this batch.
    pub fn span_count(&self) -> usize {
        self.span_end
    }
}

impl Projection {
    /// Borrow the projection as a single static batch.
    ///
    /// # Errors
    ///
    /// Rejects projections containing retained layers.
    pub fn static_batch(&self) -> Result<StaticBatch<'_>, forma_model::EngineError> {
        if !self.layers.is_empty() {
            return Err(forma_model::EngineError::Unavailable(
                "retained scene requires a menu render plan",
            ));
        }
        Ok(self.static_prefix())
    }
    /// Borrow all consecutive static spans before the first retained or editable span.
    pub fn static_prefix(&self) -> StaticBatch<'_> {
        let span_end = self
            .spans
            .iter()
            .position(|span| span.kind != PaintKind::Static)
            .unwrap_or(self.spans.len());
        let next = self.spans.get(span_end);
        StaticBatch {
            projection: self,
            end: next.map_or(self.display_list.len(), |span| span.items.start),
            preload_end: next.map_or(self.preload.len(), |span| span.preload.start),
            span_end,
        }
    }

    /// Frontmost region, including a passive region such as a tooltip.
    pub fn target_at(&self, x: f64, y: f64) -> Option<&Hit> {
        Hit::at(&self.targets, x, y)
    }

    /// Resolve only a primary activation.
    pub fn pick(&self, x: f64, y: f64) -> Option<ActionId> {
        self.pick_for(x, y, forma_model::MouseButton::Primary)
    }

    /// A missing binding blocks the click without falling through to another control.
    pub fn pick_for(&self, x: f64, y: f64, button: forma_model::MouseButton) -> Option<ActionId> {
        self.target_at(x, y)?.action_for(button)
    }
}
