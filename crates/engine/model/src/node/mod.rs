//! Keyed declarations and tree composition. Builders stay on the same public `Node<A>`.

mod appearance;
mod interaction;
mod layout;

pub use layout::{ScrollThumb, ScrollTrack, ThumbAxis};

use crate::{
    ActionId, Control, Draw, Layer, Layout, Paint, Position, RichText, Role, Shape, Shortcut,
    SoundCue, Style,
};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Pixel offsets for a full document when layout contains only a local window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScrollExtent {
    /// Current horizontal and vertical offsets into the full document.
    pub offset: [u64; 2],
    /// Maximum scroll distance on each axis.
    pub maximum: [u64; 2],
}

impl ScrollExtent {
    /// Restrict a signed input delta to pixels still available in this document.
    pub fn consumed(self, delta: [i32; 2]) -> [i32; 2] {
        std::array::from_fn(|axis| {
            let start = self.offset[axis].min(self.maximum[axis]);
            let end = start
                .saturating_add_signed(delta[axis].into())
                .min(self.maximum[axis]);
            (i128::from(end) - i128::from(start)) as i32
        })
    }
}

/// Optional scrolling metadata. A plain node does not allocate it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollBinding<A> {
    /// Retained viewport motion.
    pub behavior: Option<crate::ScrollBehavior>,
    /// Document handler or controlled scroll request.
    pub action: Option<A>,
    /// Logical bounds of a virtualized document.
    pub extent: Option<ScrollExtent>,
    /// Linked viewport and the track axis.
    pub bar: Option<ScrollTrack>,
    /// Declaration-local document slot for a linked scrollbar.
    pub bar_route: usize,
    /// Actual first row in the materialized window.
    pub anchor: Option<crate::ScrollAnchor<String>>,
    /// Commands for layout-sized containers.
    pub commands: Vec<crate::ScrollOp>,
    /// Unresolved destinations.
    pub missing: Vec<crate::ScrollTarget>,
    /// Track document growth when scrolled to the end.
    pub follow: bool,
    /// Link to a viewport for a scrollbar indicator.
    pub thumb: Option<ScrollThumb>,
    /// True when the application owns the position.
    pub controlled: bool,
    /// One-shot programmatic movement. Zero means no request.
    pub request: u64,
}
impl<A> Default for ScrollBinding<A> {
    fn default() -> Self {
        Self {
            action: None,
            behavior: None,
            extent: None,
            bar: None,
            bar_route: 0,
            anchor: None,
            commands: Vec::new(),
            missing: Vec::new(),
            follow: false,
            thumb: None,
            controlled: false,
            request: 0,
        }
    }
}

/// A keyed UI declaration whose actions have type `A`.
///
/// Compose children with the same action type, or adapt a component with
/// [`Self::map_actions`]. Keys must be unique in the resolved tree.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node<A = ActionId> {
    /// Identity used for layout, input and retained rendering.
    pub key: String,
    /// Semantic purpose reported to hosts and inspectors.
    pub role: Role,
    /// Origin of the effective theme, for layout diagnostics.
    pub theme_source: crate::ThemeSource,
    #[doc(hidden)]
    pub locals: Option<Arc<crate::LocalDeclaration>>,
    #[doc(hidden)]
    pub design: crate::DesignIndex,
    /// Optional state paint for this part.
    pub skin: Option<Arc<crate::Skin>>,
    /// Selection, availability and other control state.
    pub state: Control,
    /// Layout, typography and box decoration.
    pub style: Style,
    /// Main content drawn inside the node.
    pub paint: Option<Paint>,
    /// Additional drawing commands in local coordinates.
    pub draws: Vec<Draw>,
    /// Drawing commands painted over the children.
    pub foregrounds: Vec<Draw>,
    /// Whether this node intercepts pointer input.
    pub hit: crate::HitBehavior,
    /// Hover appearance, independent of input routing.
    pub cursor: crate::Cursor,
    /// Appearance during captured drags.
    pub drag_cursor: crate::Cursor,
    /// Accessible name of the control.
    pub label: Option<String>,
    /// Additional explanation for the control.
    pub description: Option<String>,
    /// Numeric range and value independent of the accessible name.
    pub range: Option<crate::RangeValue>,
    /// Optional range pointer geometry. By default the entire content width is active.
    pub range_track: Option<Box<crate::RangeTrack>>,
    /// Keyboard navigation and initial focus policy.
    pub focus: crate::Focus,
    /// Action dispatched when a drag finishes.
    pub drag_action: Option<A>,
    /// Document and scrollbar configuration, allocated only when needed.
    pub scroll: Option<Box<ScrollBinding<A>>>,
    /// Action for primary activation or keyboard confirmation.
    pub action: Option<A>,
    /// Action for secondary activation.
    pub secondary_action: Option<A>,
    /// Per-key bindings inherited by focused controls in this subtree.
    pub shortcuts: BTreeMap<Shortcut, A>,
    /// Fallback bindings in the active page or modal.
    pub page_shortcuts: BTreeMap<Shortcut, A>,
    /// Terminal animation event binding, independent of pointer activation.
    pub animation_action: Option<A>,
    /// Optional visual transform and opacity.
    pub layer: Option<Layer>,
    /// Interpolation settings for retained changes.
    pub transition: Option<Arc<crate::MotionSpec>>,
    /// Explicit input outline. When absent, hit testing follows the current painted corners.
    pub hit_shape: Option<Shape>,
    /// Passive content displayed while hovering.
    pub tooltip: Option<Box<Node<()>>>,
    /// Sound played on accepted activation.
    pub sound: Option<SoundCue>,
    /// Child nodes in declaration order.
    pub children: Vec<Self>,
    /// Alternative subtrees paired with their minimum available widths.
    pub variants: Vec<(u16, Self)>,
}

impl<A> Node<A> {
    /// Configure a scrollable document or a linked indicator.
    pub fn scroll_mut(&mut self) -> &mut ScrollBinding<A> {
        self.scroll.get_or_insert_default()
    }

    /// Create an empty view with the default column layout.
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            role: Role::Generic,
            theme_source: crate::ThemeSource::Drawing,
            locals: None,
            design: Default::default(),
            skin: None,
            state: Control::default(),
            style: Style::default(),
            paint: None,
            draws: Vec::new(),
            foregrounds: Vec::new(),
            hit: crate::HitBehavior::Auto,
            cursor: crate::Cursor::Auto,
            drag_cursor: crate::Cursor::Auto,
            label: None,
            description: None,
            range: None,
            range_track: None,
            focus: crate::Focus::default(),
            animation_action: None,
            drag_action: None,
            scroll: None,
            action: None,
            secondary_action: None,
            shortcuts: BTreeMap::new(),
            layer: None,
            transition: None,
            page_shortcuts: BTreeMap::new(),
            hit_shape: None,
            tooltip: None,
            sound: None,
            children: Vec::new(),
            variants: Vec::new(),
        }
    }

    /// Arrange children horizontally in source order.
    pub fn row(key: impl Into<String>) -> Self {
        Self::new(key).layout(Layout::Row)
    }

    /// Arrange children vertically in source order.
    pub fn column(key: impl Into<String>) -> Self {
        Self::new(key).layout(Layout::Column)
    }

    /// Layer children in a shared area.
    pub fn stack(key: impl Into<String>) -> Self {
        Self::new(key).layout(Layout::Stack)
    }

    /// Create a label from plain or rich text.
    pub fn text(key: impl Into<String>, text: impl Into<RichText>) -> Self {
        Self::new(key)
            .role(Role::Label)
            .paint(Paint::Text(text.into()))
    }

    /// Create a fixed-size leaf from a packaged layer.
    pub fn static_layer(key: impl Into<String>, layer: crate::StaticLayerRef) -> Self {
        Self::new(key)
            .size(layer.width, layer.height)
            .paint(Paint::StaticLayer(layer))
    }

    /// Draw artwork with its selected fit. Tiled and nine-slice sources default to fill.
    pub fn image(key: impl Into<String>, image: impl Into<crate::ImageSpec>) -> Self {
        Self::new(key).role(Role::Image).paint(image.into().paint())
    }

    /// Append one child with the same action type.
    pub fn child(mut self, child: Self) -> Self {
        // A first push otherwise reserves several large Nodes for a one-child wrapper.
        if self.children.capacity() == 0 {
            self.children.reserve_exact(1);
        }
        self.children.push(child);
        self
    }

    /// Append a collection of views in iteration order.
    pub fn children(mut self, children: impl IntoIterator<Item = Self>) -> Self {
        self.children.extend(children);
        self
    }

    /// Choose a replacement once the parent allocates at least this width.
    ///
    /// The largest matching threshold wins, with later declarations breaking ties.
    /// Nested variants use the same allocated width. Set width and placement on the
    /// outer declaration, then supply content, height and bindings in each variant.
    pub fn at_width(mut self, width: u16, mut variant: Self) -> Self {
        // A breakpoint replaces the contents of this slot, never its identity.
        if variant.key != self.key {
            let previous = variant.key.clone();
            variant.rewrite_keys(&|key| {
                if key == &previous {
                    key.clone_from(&self.key);
                }
            });
        }
        if self.variants.capacity() == 0 {
            self.variants.reserve_exact(1);
        }
        self.variants.push((width, variant));
        self
    }

    /// Index of the immediate width alternative selected for this available width.
    pub fn variant_index(&self, width: i32) -> Option<usize> {
        self.variants
            .iter()
            .enumerate()
            .filter(|(_, (minimum, _))| i32::from(*minimum) <= width)
            .max_by_key(|(_, (minimum, _))| minimum)
            .map(|(index, _)| index)
    }

    /// Prefix the keys of this subtree, including all responsive variants.
    ///
    /// Named grid areas, anchor targets and scroll links refer to keys in the same
    /// scope. Apply references to external siblings after scoping the component.
    /// Tooltip content gets its own scope from the resolved owner at layout time.
    ///
    /// # Examples
    ///
    /// ```
    /// use forma_model::Node;
    ///
    /// let item = || Node::text("open", "Open").on_click(1);
    /// let page = Node::row("page").children([
    ///     item().scoped("left").map_actions(|n| ("left", n)),
    ///     item().scoped("right").map_actions(|n| ("right", n)),
    /// ]);
    /// assert_eq!(page.children[0].key, "left/open");
    /// assert_eq!(page.children[1].action, Some(("right", 1)));
    /// ```
    pub fn scoped(mut self, scope: &str) -> Self {
        let prefix = format!("{scope}/");
        self.rewrite_keys(&|key| key.insert_str(0, &prefix));
        self
    }

    /// Qualify keys and local references together. Each tooltip owns its own namespace.
    pub(crate) fn rewrite_keys(&mut self, rewrite: &impl Fn(&mut String)) {
        rewrite(&mut self.key);
        if let Some(skin) = &mut self.skin {
            rewrite(&mut Arc::make_mut(skin).owner);
        }
        if let Layout::Template { areas, .. } = &mut self.style.layout {
            *areas = std::mem::take(areas)
                .into_iter()
                .map(|(mut key, area)| {
                    rewrite(&mut key);
                    (key, area)
                })
                .collect();
        }
        if let Position::Anchor { target, .. } | Position::Cover { target } =
            &mut self.style.position
        {
            rewrite(target);
        }
        if let Some(crate::RangeTrack::Thumb { key, .. }) = self.range_track.as_deref_mut() {
            rewrite(key);
        }
        if let Some(track) = self.scroll.as_mut().and_then(|s| s.bar.as_mut()) {
            let mut path = track.viewport.to_string();
            rewrite(&mut path);
            track.viewport = crate::NodeId::from_path(path);
        }
        if let Some(thumb) = self.scroll.as_mut().and_then(|s| s.thumb.as_mut()) {
            rewrite(&mut thumb.viewport);
        }
        for child in &mut self.children {
            child.rewrite_keys(rewrite);
        }
        for (_, variant) in &mut self.variants {
            variant.rewrite_keys(rewrite);
        }
    }

    /// Follow matching breakpoints until the final declaration for this width.
    #[inline]
    pub fn resolve(&self, width: i32) -> &Self {
        let mut view = self;
        while let Some(index) = view.variant_index(width) {
            view = &view.variants[index].1;
        }
        view
    }

    /// Mutably borrow the same declaration as [`Self::resolve`].
    #[inline]
    pub fn resolve_mut(&mut self, width: i32) -> &mut Self {
        let mut view = self;
        while let Some(index) = view.variant_index(width) {
            view = &mut view.variants[index].1;
        }
        view
    }
}
