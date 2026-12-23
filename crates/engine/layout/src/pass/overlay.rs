//! Resolve anchored views and scroll links after their targets have been laid out.

use super::{Context, Pass, Solver};
use forma_model::{Boundary, EngineError, Node, Position, Rect, Side, ZLayer};
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Anchor {
    side: Side,
    gap: u16,
    boundary: Boundary,
}

enum Placement {
    Anchor(Anchor),
    Linked {
        bounds: Rect,
        scroll_parent: Option<usize>,
    },
}

pub(super) struct Deferred<'tree> {
    target: &'tree str,
    placement: Placement,
    child: &'tree Node,
    clip: Rect,
    context: Context,
}

impl<'tree> Deferred<'tree> {
    pub(super) fn anchored(child: &'tree Node, clip: Rect, context: Context) -> Option<Self> {
        let Position::Anchor {
            target,
            side,
            gap,
            boundary,
        } = &child.style.position
        else {
            return None;
        };
        Some(Self {
            target,
            placement: Placement::Anchor(Anchor {
                side: match side {
                    Side::Start | Side::End => {
                        if (*side == Side::Start)
                            != child
                                .style
                                .direction
                                .is_some_and(forma_model::LayoutDirection::is_rtl)
                        {
                            Side::Left
                        } else {
                            Side::Right
                        }
                    }
                    physical => *physical,
                },
                gap: *gap,
                boundary: *boundary,
            }),
            child,
            clip,
            context,
        })
    }

    pub(super) fn linked(
        child: &'tree Node,
        clip: Rect,
        context: Context,
        target: &'tree str,
        bounds: Rect,
        scroll_parent: Option<usize>,
    ) -> Self {
        Self {
            target,
            placement: Placement::Linked {
                bounds,
                scroll_parent,
            },
            child,
            clip,
            context,
        }
    }
}

/// Return the retained tooltip layer key for a foreground control.
#[must_use]
pub fn tooltip_key(owner: &str) -> String {
    forma_model::NodeId::new("$forma")
        .child("tooltip")
        .child(owner)
        .to_string()
}

pub(super) fn tooltip(
    owner: &Node,
    content: &Node<()>,
    solver: &mut Solver<'_, '_>,
    canvas: Rect,
) -> Result<Node, EngineError> {
    // Encode the complete owner path as one segment, including embedded slashes.
    let scope = forma_model::NodeId::new("$forma")
        .child("tooltip-content")
        .child(&owner.key);
    let content = content
        .clone()
        .try_map_actions(|()| Err(EngineError::InvalidState("tooltip content must be passive")))?
        .scoped(scope.as_str())
        .position(Position::Flow)
        .margin(0);
    // The host owns only placement and visibility. Content keeps its own root
    // key, transforms and responsive alternatives, even across hover changes.
    let mut host = Node::stack(tooltip_key(&owner.key))
        .position(Position::Anchor {
            target: owner.key.clone(),
            side: Side::Top,
            gap: 4,
            boundary: Boundary::Canvas,
        })
        .with_style(|style| style.z_layer = Some(ZLayer::Tooltip))
        .overflow(forma_model::Overflow::Visible)
        .visible(false)
        .child(content);

    // Resolve percentages against the canvas once. The host then gives the
    // selected branch exactly that space instead of scaling it a second time.
    let content = &mut host.children[0];
    let bounds = solver.absolute(content, canvas, 0, 0)?;
    let size = popup_size(bounds, canvas)?;
    content.style.width = size[0].into();
    content.resolve_mut(bounds.width).style.height = size[1].into();
    Ok(host.size(size[0], size[1]))
}

fn popup_size(popup: Rect, clip: Rect) -> Result<[u16; 2], EngineError> {
    if popup.width > clip.width || popup.height > clip.height {
        return Err(EngineError::Unavailable("overlay needs a separate page"));
    }
    // Canvas bounds are validated at projection entry.
    Ok([popup.width as u16, popup.height as u16])
}

pub(super) fn place(mut popup: Rect, target: Rect, clip: Rect, side: Side, gap: i32) -> Rect {
    let above = target.top - gap - popup.height;
    let below = target.bottom() + gap;
    let left = target.left - gap - popup.width;
    let right = target.right() + gap;
    let last_top = clip.bottom() - popup.height;
    let last_left = clip.right() - popup.width;
    let (horizontal, vertical) = match side {
        Side::Top | Side::Bottom => {
            let preferred = if side == Side::Top { above } else { below };
            let flipped = if side == Side::Top { below } else { above };
            (target.left, choose(preferred, flipped, clip.top, last_top))
        }
        Side::Start | Side::End | Side::Left | Side::Right => {
            let preferred = if side == Side::Left { left } else { right };
            let flipped = if side == Side::Left { right } else { left };
            (choose(preferred, flipped, clip.left, last_left), target.top)
        }
    };
    popup.left = horizontal.clamp(clip.left, last_left);
    popup.top = vertical.clamp(clip.top, last_top);
    popup
}

fn choose(preferred: i32, flipped: i32, start: i32, end: i32) -> i32 {
    let range = start..=end;
    if !range.contains(&preferred) && range.contains(&flipped) {
        flipped
    } else {
        preferred
    }
}

impl<'tree> Pass<'_, 'tree, '_> {
    pub(super) fn place_deferred(&mut self) -> Result<(), EngineError> {
        if self.deferred.is_empty() {
            return Ok(());
        }
        let mut waiting: HashMap<&str, Vec<Deferred<'tree>>> = HashMap::new();
        while let Some(overlay) = self.deferred.pop_front() {
            let child = overlay.child;
            let target = overlay.target;
            let Some(&node) = self.keys.get(target) else {
                waiting.entry(target).or_default().push(overlay);
                continue;
            };
            let first = self.result.layout.boxes.len();
            match overlay.placement {
                Placement::Anchor(anchor) => self.place_anchor(&overlay, node, anchor)?,
                Placement::Linked {
                    bounds,
                    scroll_parent,
                } => {
                    if let Some(parent) = scroll_parent
                        && let Some(region) = self
                            .result
                            .scroll_regions
                            .iter_mut()
                            .find(|r| r.layer == parent)
                    {
                        region.children.push(self.result.layers.len());
                    }
                    self.visit(child, bounds, overlay.clip, overlay.context)?;
                }
            }
            if !waiting.is_empty() {
                if let Some(dependents) = waiting.remove(child.key.as_str()) {
                    self.deferred.extend(dependents);
                }
                for area in &self.result.layout.boxes[first..] {
                    if let Some(dependents) = waiting.remove(area.key.as_str()) {
                        self.deferred.extend(dependents);
                    }
                }
            }
        }
        if let Some(target) = waiting.keys().min() {
            return Err(EngineError::Layout(format!(
                "missing or cyclic layout reference: {target}"
            )));
        }
        Ok(())
    }

    fn place_anchor(
        &mut self,
        overlay: &Deferred<'tree>,
        node: Option<usize>,
        Anchor {
            side,
            gap,
            boundary,
        }: Anchor,
    ) -> Result<(), EngineError> {
        let child = overlay.child;
        let clip = match boundary {
            Boundary::Parent => overlay.clip,
            Boundary::Canvas => self.result.layout.profile.bounds(),
        };
        let anchor = node.and_then(|index| {
            self.result
                .layers
                .binary_search_by_key(&index, |layer| layer.node)
                .ok()
        });
        let target = node
            .and_then(|index| self.result.layout.boxes[index].clip.intersect(clip))
            .or_else(|| anchor.map(|index| self.result.layers[index].bounds));
        if let Some(target) = target {
            let popup = self.solver.absolute(child, clip, 0, 0)?;
            popup_size(popup, clip)?;
            let bounds = place(popup, target, clip, side, gap.into());
            let mut context = overlay.context;
            if let Some(anchor) = anchor {
                let first_layer = self.result.layers.len();
                context.retained = Some(anchor);
                self.visit(child, bounds, clip, context)?;
                if let Some(layer) = self.result.layers.get_mut(first_layer) {
                    layer.anchor = Some((anchor, side, gap.into()));
                    layer.parent = None;
                }
                for layer in &mut self.result.layers[first_layer..] {
                    layer.fixed = clip;
                }
            } else {
                self.visit(child, bounds, clip, context)?;
            }
        } else if self.keys.insert(&child.key, None).is_some() {
            return Err(EngineError::Layout(child.key.clone()));
        }
        Ok(())
    }
}

pub(super) fn collect_motion(
    owner: &str,
    root: &Node,
    scene: &mut forma_projection::Projection,
) -> Result<(), EngineError> {
    let width = scene.responsive.get(&root.key).copied().unwrap_or_default();
    let node = root.resolve(width);
    if root.layer.is_some_and(|l| !l.visible) || node.layer.is_some_and(|l| !l.visible) {
        return Ok(());
    }
    let clip = match node.transition.as_deref() {
        Some(spec) => match (&spec.enter, &spec.animation) {
            (Some(enter), Some(animation)) => {
                let clip =
                    forma_model::Animation::parallel([(**enter).clone(), (**animation).clone()]);
                clip.validate()?;
                Some(std::sync::Arc::new(clip))
            }
            (Some(clip), None) | (None, Some(clip)) => Some(std::sync::Arc::clone(clip)),
            (None, None) => None,
        },
        None => None,
    }
    .zip(node.layer);
    if clip.is_some() || node.image_sources().any(|s| s.animation().is_some()) {
        scene.tooltip_motion.insert(
            node.key.clone(),
            forma_projection::TooltipMotion {
                owner: owner.into(),
                clip,
            },
        );
    }
    for child in &node.children {
        collect_motion(owner, child, scene)?;
    }
    Ok(())
}
