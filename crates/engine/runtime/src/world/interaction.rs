use super::*;

/// The anchor for a held assembly, slightly in front of the current target.
pub fn preview_position(ray: Ray, hit_distance: Option<f64>) -> [f64; 3] {
    let distance = hit_distance.map_or(1.5, |d| (d - 0.15).max(0.2));
    std::array::from_fn(|i| ray.origin()[i] + distance * ray.direction()[i])
}

/// Authorized input result. The application decides whether a drop is legal.
#[derive(Debug, PartialEq)]
pub enum Activation<M> {
    /// Ordinary primary action.
    Press(M),
    /// Begin a local preview for the given source.
    Pickup(SpatialId),
    /// Submit a placement and clear the preview.
    Drop(SpatialId, SpatialId, M),
}
impl<M> WorldInstance<M> {
    /// Release capture on secondary input, foreground takeover or world change.
    pub fn cancel_capture(&mut self) {
        self.released = None;
        self.capture = None;
    }
    /// Source excluded from ray tests while positioning a local preview.
    pub fn captured(&self) -> Option<SpatialId> {
        self.capture.as_ref().map(|(id, _)| *id)
    }

    /// Check target compatibility without executing the application's handler.
    pub fn accepts_drop(&self, node: &Node<M>) -> bool {
        self.capture.as_ref().is_some_and(|(_, payload)| {
            node.accepts_drop()
                && node.props.drop_type.is_none_or(|ty| {
                    payload
                        .as_ref()
                        .is_some_and(|v| v.0.as_ref().type_id() == ty)
                })
        })
    }

    pub(super) fn held_range(&self) -> std::ops::Range<usize> {
        self.captured()
            .and_then(|id| self.subtree_range(id))
            .unwrap_or_default()
    }

    fn preview_transform(&self, start: usize) -> Option<Transform3> {
        let root = self.spatial.pose(self.captured()?)?;
        let extent = self
            .tree
            .nodes
            .get(start)?
            .1
            .size()
            .into_iter()
            .fold(0.01, f64::max);
        let scale = 0.2 / extent / root.scale();
        Transform3::new(root.position().map(|v| -v * scale), [0.; 3], scale, [0.; 3]).ok()
    }

    /// Read one projected pose, relative to the aim point during capture.
    pub fn display_node(&self, id: SpatialId) -> Option<(SpatialId, Transform3, &Node<M>, bool)> {
        let (pose, node) = self.node(id)?;
        let range = self.held_range();
        if !range.is_empty()
            && range.contains(&self.spatial.index_of(id)?)
            && let Some(relative) = self
                .preview_transform(range.start)
                .and_then(|t| t.compose(pose).ok())
        {
            return Some((id, relative, node, true));
        }
        Some((id, pose, node, false))
    }
    /// IDs of the current held assembly, including its root.
    pub fn held_nodes(&self) -> &[SpatialId] {
        &self.spatial.ids()[self.held_range()]
    }
    /// Display poses for a held assembly are relative to the aim point.
    /// Apply one scale to the entire subtree, including offsets between children.
    pub fn display_nodes(&self) -> impl Iterator<Item = (SpatialId, Transform3, &Node<M>, bool)> {
        let range = self.held_range();
        let preview = self.preview_transform(range.start);
        self.nodes().enumerate().map(move |(i, (id, pose, node))| {
            if range.contains(&i)
                && let Some(relative) = preview.and_then(|t| t.compose(pose).ok())
            {
                return (id, relative, node, true);
            }
            (id, pose, node, false)
        })
    }

    /// Resolve a secondary action on the published target. Captures take precedence.
    pub fn secondary(&self, viewer: Viewer, version: WorldInput, ray: Ray) -> Option<M> {
        if self.capture.is_some() {
            return None;
        }
        let (target, hit, node) = self.pick(viewer, version, ray)?;
        Some(node.secondary.as_ref()?(WorldEvent {
            viewer,
            target,
            target_node: self.logical_id(target),
            source_node: None,
            hit,
            source: None,
        }))
    }

    /// Pick up or place with the same ray and occlusion rules as hovering.
    /// Invalid targets leave the capture in place and suppress ordinary presses.
    pub fn activate(
        &mut self,
        viewer: Viewer,
        version: WorldInput,
        ray: Ray,
    ) -> Option<Activation<M>> {
        let (id, hit, node) = self.pick(viewer, version, ray)?;
        let event = WorldEvent {
            viewer,
            target: id,
            target_node: self.logical_id(id),
            source_node: self.captured().and_then(|source| self.logical_id(source)),
            source: self.captured(),
            hit,
        };
        if let Some((source, value)) = &self.capture {
            let source = *source;
            let message = node.drop_action.as_ref()?(
                event,
                value.as_ref().map(|v| v.0.as_ref() as &dyn std::any::Any),
            )?;
            let range = self.held_range();
            let released = self.preview_transform(range.start).and_then(|relative| {
                let anchor = preview_position(ray, Some(hit.distance));
                let translation = Transform3::new(anchor, [0.; 3], 1., [0.; 3]).ok()?;
                Some((range, translation.compose(relative).ok()?))
            });
            self.cancel_capture();
            self.released = released;
            Some(Activation::Drop(source, id, message))
        } else if node.props.pickable {
            self.capture = Some((id, node.props.payload.clone()));
            self.released = None;
            Some(Activation::Pickup(id))
        } else {
            node.press.as_ref().map(|f| Activation::Press(f(event)))
        }
    }
}
#[test]
fn captured_object_does_not_intercept_drop() {
    use crate::{ConnectionId, PlayerId};
    let viewer = Viewer {
        player: PlayerId(1),
        connection: ConnectionId(2),
    };
    let mut world = WorldInstance::new(viewer);
    let mut trees = group([
        item("a").position([0., 0., 2.]).pickable(),
        block("b").on_drop(3),
    ])
    .resolve(&Theme::dark(), &[viewer])
    .unwrap();
    let version = world
        .publish(trees.remove(&viewer).unwrap(), Duration::ZERO)
        .unwrap();
    let ray = Ray::new([0., 0., 5.], [0., 0., -1.]).unwrap();
    let source = world.spatial.ids()[1];
    let target = world.spatial.ids()[2];
    assert_eq!(
        world.activate(viewer, version, ray),
        Some(Activation::Pickup(source))
    );
    assert_eq!(world.activate(viewer, WorldInput(version.0 - 1), ray), None);
    assert_eq!(
        world.activate(viewer, version, ray),
        Some(Activation::Drop(source, target, 3))
    );
    assert_eq!(world.captured(), None);
}
