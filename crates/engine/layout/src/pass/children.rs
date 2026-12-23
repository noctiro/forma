//! Resolve child positions once for painting, scrolling, and hit testing.

use super::{Context, Deferred, Pass};
use crate::arrange::{self, LIMIT};
use forma_model::{EngineError, Node, Overflow, Position, Rect, ScrollAxis, ScrollThumb};
use forma_projection::ScrollRegion;

pub(super) struct ChildLayout {
    positions: Vec<Rect>,
    content_top: i32,
    pub(super) scroll: Option<ScrollRegion>,
}

impl<'tree> Pass<'_, 'tree, '_> {
    fn child_positions(&mut self, view: &Node, content: Rect) -> Result<Vec<Rect>, EngineError> {
        let children = arrange::flow_children(view);
        let flow = self.solver.arrange(view, content, &children)?;
        let mut positions = if children.len() == view.children.len() {
            flow
        } else {
            let mut flow = flow.into_iter();
            view.children
                .iter()
                .map(|child| match child.style.position {
                    Position::Fixed(x, y) | Position::Absolute(x, y) => {
                        self.solver.absolute(child, content, x, y)
                    }
                    // Anchors are resolved after their targets have been visited.
                    Position::Anchor { .. } | Position::Cover { .. } => Ok(Rect::default()),
                    Position::Flow | Position::Relative(..) | Position::StickyTop(_) => flow
                        .next()
                        .ok_or_else(|| EngineError::Layout(child.key.clone())),
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        // A relative offset moves the painted box without moving its siblings.
        // Include that same box when measuring the scrollable extent.
        for (child, bounds) in view.children.iter().zip(&mut positions) {
            if let Position::Relative(x, y) = child.style.position {
                bounds.left += i32::from(x);
                bounds.top += i32::from(y);
            }
        }
        // A cover shares the final layout box, never the target's input or
        // transform. Only direct flow siblings can supply that box.
        if children.len() != view.children.len() {
            for (index, child) in view.children.iter().enumerate() {
                if let Position::Cover { target } = &child.style.position {
                    let source = view
                        .children
                        .iter()
                        .position(|sibling| {
                            sibling.key == *target
                                && matches!(
                                    sibling.style.position,
                                    Position::Flow | Position::Relative(..)
                                )
                        })
                        .ok_or_else(|| {
                            EngineError::Layout(format!(
                                "{}: expected a flow sibling for cover {target}",
                                child.key
                            ))
                        })?;
                    positions[index] = positions[source];
                }
            }
        }
        Ok(positions)
    }

    // Measure only the requested branch. A nested viewport owns its own
    // descendants, so an outer request can target its box but cannot enter it.
    fn target_bounds(
        &mut self,
        view: &Node,
        positions: &[Rect],
        key: &str,
    ) -> Result<Option<Rect>, EngineError> {
        for (child, &bounds) in view.children.iter().zip(positions) {
            if matches!(
                child.style.position,
                Position::Fixed(..) | Position::Anchor { .. } | Position::Cover { .. }
            ) {
                continue;
            }
            if child.key == key {
                return Ok(Some(bounds));
            }
            if !key
                .strip_prefix(&child.key)
                .is_some_and(|rest| rest.starts_with('/'))
            {
                continue;
            }
            let child = child.resolve(bounds.width);
            if matches!(child.style.overflow, Overflow::Scroll(_)) {
                return Ok(None);
            }
            let positions = self.child_positions(child, child.style.content_rect(bounds))?;
            return self.target_bounds(child, &positions, key);
        }
        Ok(None)
    }

    pub(super) fn layout_children(
        &mut self,
        view: &Node,
        content: Rect,
        clip: Rect,
        layer: Option<usize>,
        context: Context,
    ) -> Result<ChildLayout, EngineError> {
        let mut layout = ChildLayout {
            positions: self.child_positions(view, content)?,
            content_top: content.top,
            scroll: None,
        };
        let (Overflow::Scroll(axis), Some(layer)) = (view.style.overflow, layer) else {
            return Ok(layout);
        };
        let rtl = view
            .style
            .direction
            .is_some_and(forma_model::LayoutDirection::is_rtl);
        let mut maximum = [0, 0];
        for (child, bounds) in view.children.iter().zip(&layout.positions) {
            if matches!(
                child.style.position,
                Position::Anchor { .. } | Position::Cover { .. } | Position::Fixed(..)
            ) {
                continue;
            }
            if matches!(axis, ScrollAxis::Horizontal | ScrollAxis::Both) {
                maximum[0] = maximum[0].max(if rtl {
                    content.left - bounds.left
                } else {
                    bounds.right() - content.right()
                });
            }
            if matches!(axis, ScrollAxis::Vertical | ScrollAxis::Both) {
                maximum[1] = maximum[1].max(bounds.bottom() - content.bottom());
            }
        }
        let initial = view
            .style
            .scroll
            .map(|position| position.clamp(-LIMIT, LIMIT));
        // A virtual viewport projects only the visible rows. Its offset is relative
        // to that window. Scrolling must rebuild the window via its binding.
        if view.scroll.as_ref().is_some_and(|s| s.extent.is_some()) {
            maximum = initial.map(|x| x.max(0));
        }
        let mut offset: [i32; 2] =
            std::array::from_fn(|axis| initial[axis].clamp(0, maximum[axis]));
        let mut missing = Vec::new();
        if let Some(s) = &view.scroll {
            use forma_model::{ScrollOp, ScrollTarget};
            missing.clone_from(&s.missing);
            for op in &s.commands {
                offset = match op {
                    ScrollOp::By(delta) => std::array::from_fn(|i| {
                        offset[i].saturating_add(delta[i]).clamp(0, maximum[i])
                    }),
                    ScrollOp::To(target) => match target {
                        ScrollTarget::Start => [0; 2],
                        ScrollTarget::End => maximum,
                        ScrollTarget::Pixels(px) => {
                            std::array::from_fn(|i| px[i].min(maximum[i] as u64) as i32)
                        }
                        ScrollTarget::Node(key, align) => {
                            let Some(b) =
                                self.target_bounds(view, &layout.positions, key.as_str())?
                            else {
                                missing.push(target.clone());
                                continue;
                            };
                            let start = [
                                if rtl {
                                    content.right() - b.right()
                                } else {
                                    b.left - content.left
                                },
                                b.top - content.top,
                            ];
                            let sizes = [b.width, b.height];
                            let viewport = [content.width, content.height];
                            std::array::from_fn(|i| {
                                align
                                    .offset(
                                        start[i].max(0) as u64,
                                        (start[i] + sizes[i]).max(0) as u64,
                                        offset[i] as u64,
                                        viewport[i].max(0) as u64,
                                    )
                                    .min(maximum[i] as u64) as i32
                            })
                        }
                        ScrollTarget::Row(..) => {
                            missing.push(target.clone());
                            continue;
                        }
                    },
                }
            }
        }
        layout.scroll = Some(ScrollRegion {
            rtl,
            bar_route: view.scroll.as_ref().map_or(0, |s| s.bar_route),
            behavior: view
                .scroll
                .as_ref()
                .and_then(|s| s.behavior)
                .unwrap_or_default(),
            flight: None,
            key: view.key.clone(),
            action: view.scroll.as_ref().and_then(|s| s.action),
            missing,
            anchor: view.scroll.as_ref().and_then(|s| s.anchor.clone()),
            follow: view.scroll.as_ref().is_some_and(|s| s.follow),
            document: view.scroll.as_ref().and_then(|s| s.extent),
            controlled: view.scroll.as_ref().is_some_and(|s| s.controlled),
            request: view.scroll.as_ref().map_or(0, |s| s.request),
            pass_through: view.hit == forma_model::HitBehavior::PassThrough,
            enabled: context.availability == forma_model::Availability::Ready
                && view.hit != forma_model::HitBehavior::PassThrough,
            shape: view.resolved_hit_shape(),
            parent: None,
            foreground: 0,
            sticky: Vec::new(),
            layer,
            modal: context.scope,
            clip,
            children: Vec::new(),
            thumbs: Vec::new(),
            initial,
            offset,
            maximum,
        });
        Ok(layout)
    }

    pub(super) fn visit_children(
        &mut self,
        view: &'tree Node,
        layout: ChildLayout,
        inner_clip: Rect,
        context: Context,
        offset: [i32; 2],
    ) -> Result<(), EngineError> {
        let mut scrolling = layout.scroll;
        for (child, mut position) in view.children.iter().zip(layout.positions) {
            let child_context = context.child();
            let placement = &child.style.position;
            if let Some(anchor) = Deferred::anchored(child, inner_clip, child_context) {
                self.deferred.push_back(anchor);
                continue;
            }
            if !matches!(placement, Position::Fixed(..)) {
                position.left -= offset[0];
                position.top -= offset[1];
            }
            if let Position::StickyTop(inset) = placement {
                let threshold = layout.content_top + i32::from(*inset);
                if let Some(region) = &mut scrolling {
                    region.sticky.push((
                        self.result.layers.len(),
                        position.top + offset[1] - threshold,
                    ));
                }
                position.top = position.top.max(threshold);
            }
            let scroll_parent = scrolling
                .as_mut()
                .filter(|_| !matches!(placement, Position::Fixed(..) | Position::StickyTop(_)));
            // A linked indicator may precede its viewport, or sit inside it.
            // Resolve the dependency with the same queue used for anchored content.
            let resolved = child.resolve(position.width);
            if let Some(thumb) = resolved.scroll.as_ref().and_then(|s| s.thumb.as_ref())
                && self.viewport_index(&thumb.viewport).is_none()
            {
                self.deferred.push_back(Deferred::linked(
                    child,
                    inner_clip,
                    child_context,
                    &thumb.viewport,
                    position,
                    scroll_parent.map(|region| region.layer),
                ));
                continue;
            }
            if let Some(region) = scroll_parent {
                region.children.push(self.result.layers.len());
            }
            self.visit(child, position, inner_clip, child_context)?;
        }
        // A viewport that fits is still the frontmost scroll path. It can
        // bubble to an ancestor, and it publishes zero after content shrinks.
        if let Some(mut region) = scrolling {
            if context.draw_only {
                region.pass_through = true;
                region.enabled = false;
                region.action = None;
            }
            let index = self.result.scroll_regions.len();
            if index >= 8 {
                self.viewports.insert(&view.key, index);
            }
            self.result.scroll_regions.push(region);
        }
        Ok(())
    }

    fn viewport_index(&self, key: &str) -> Option<usize> {
        self.viewports.get(key).copied().or_else(|| {
            self.result
                .scroll_regions
                .iter()
                .take(8)
                .position(|r| r.key == key)
        })
    }

    pub(super) fn link_thumb(&mut self, bounds: &mut Rect, layer: usize, thumb: &ScrollThumb) {
        let Some(index) = self.viewport_index(&thumb.viewport) else {
            return;
        };
        let region = &mut self.result.scroll_regions[index];
        let extent = region.extent(region.offset);
        let visible = [region.clip.width, region.clip.height];
        let mut travel = [0; 2];
        for (axis, length) in [&mut bounds.width, &mut bounds.height]
            .into_iter()
            .enumerate()
        {
            let allocated = (*length).clamp(0, i32::from(u16::MAX)) as u16;
            let (size, movement) = thumb.axes[axis].geometry(
                allocated,
                visible[axis].max(1) as u64,
                extent.maximum[axis],
            );
            *length = i32::from(size);
            travel[axis] = movement;
        }
        let [x, y] = region.thumb_position(region.offset, travel);
        bounds.left += x;
        bounds.top += y;
        region.thumbs.push((layer, travel));
    }
}
