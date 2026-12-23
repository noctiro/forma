//! Geometry-only visibility queries for clients awaiting resources.
use super::*;

#[derive(Default)]
/// Conservative scene-local bounds, containing no bindings or panel drawings.
pub struct WorldBounds {
    spheres: forma_spatial::SphereSet,
    uncertain: bool,
}

fn length([x, y, z]: [f64; 3]) -> f64 {
    x.hypot(y).hypot(z)
}

impl WorldBounds {
    /// Whether any part of this declaration may enter the viewing radius.
    pub fn near(&self, eye: [f64; 3], distance: f64) -> bool {
        self.uncertain || self.spheres.near(eye, distance)
    }
}

impl<M: 'static> WorldView<'_, M> {
    /// Evaluate only the authorized branch and geometry. Never compose panel contents.
    pub fn bounds_for(self, viewer: Viewer) -> WorldBounds {
        let mut spheres = Vec::new();
        let uncertain = self
            .collect_bounds(viewer, Transform3::IDENTITY, 0, &mut spheres)
            .is_none();
        WorldBounds {
            spheres: if uncertain {
                Default::default()
            } else {
                forma_spatial::SphereSet::new(spheres)
            },
            uncertain,
        }
    }

    fn collect_bounds(
        self,
        viewer: Viewer,
        parent: Transform3,
        depth: usize,
        bounds: &mut Vec<Sphere>,
    ) -> Option<()> {
        let p = self.props;
        if !p.visible {
            return Some(());
        }
        if depth > 256
            || self.custom_layout.is_some()
            || p.entrance.is_some()
            || p.shared_element.is_some()
            || p.transition.duration_ms > 0
            || p.layout_transition.duration_ms > 0
        {
            return None;
        }
        let pose = parent
            .compose(Transform3::new(p.position, p.rotation, p.scale, p.pivot).ok()?)
            .ok()?;
        let first = bounds.len();
        let mut children: Vec<_> = self
            .children
            .into_iter()
            .filter(|c| c.props.visible)
            .collect();
        let size = match self.body {
            Body::Empty => None,
            Body::Memo(_, build) => {
                children.insert(0, build());
                None
            }
            Body::Branch(make) => {
                for (members, _, child) in make(&[viewer]) {
                    if members.contains(&viewer) {
                        children.push(child);
                    }
                }
                None
            }
            Body::Panel(_, o) => {
                let mut dims = o.resolution;
                if let Some((axis, _, max)) = o.fit {
                    dims[usize::from(axis == forma_model::ScrollAxis::Vertical)] = max.into();
                }
                let unit = o.width / f64::from(o.resolution[0]);
                Some([unit * f64::from(dims[0]), unit * f64::from(dims[1]), 0.])
            }
            Body::Item(_) | Body::Block(_) => Some(p.size),
        };
        for size in size.into_iter().chain(p.shape.map(Shape::size)) {
            bounds.push((pose.position(), length(size) * 0.5 * pose.scale()));
        }
        let count = children.len();
        for (i, child) in children.into_iter().enumerate() {
            child.collect_bounds(
                viewer,
                pose.compose(p.layout.place(i, count).ok()?).ok()?,
                depth + 1,
                bounds,
            )?;
        }
        if let Some(animation) = p.animation {
            let (travel, scale) = animation.envelope()?;
            for (center, radius) in &mut bounds[first..] {
                let offset = length(std::array::from_fn(|i| center[i] - pose.position()[i]));
                *radius = pose.scale() * travel + (offset + *radius) * scale;
                *center = pose.position();
            }
        }
        Some(())
    }
}

type Sphere = ([f64; 3], f64);
pub(super) type VisibilityIndex = forma_spatial::SpatialIndex<Sphere>;

impl<M> Node<M> {
    /// Conservative sphere enclosing both the visual and interaction shape.
    pub fn bounding_sphere(&self, pose: Transform3) -> Sphere {
        let diameter =
            length(self.size()).max(self.shape().map_or(0., |shape| length(shape.size())));
        (pose.position(), diameter * 0.5 * pose.scale())
    }
}
impl<M> WorldInstance<M> {
    /// Report nodes crossing a stationary scene's viewing boundary. Combine
    /// these with sampled poses when the observer and objects move together.
    pub fn visibility_changes(
        &self,
        old: [f64; 3],
        eye: [f64; 3],
        distance: f64,
        mut visit: impl FnMut(SpatialId),
    ) {
        if old == eye {
            return;
        }
        let index = self.visibility.get_or_init(|| {
            let items = self
                .nodes()
                .filter(|(_, _, n)| {
                    n.visual.is_some() || n.has_shared_element() || n.shape().is_some()
                })
                .map(|(id, p, n)| (id, n.bounding_sphere(p)))
                .collect();
            VisibilityIndex::new(items, |s| *s)
        });
        index.boundary(old, eye, distance, |id, &(center, radius)| {
            let near = |p: [f64; 3]| {
                length(std::array::from_fn(|i| center[i] - p[i])) - distance - radius <= 0.
            };
            if near(old) != near(eye) {
                visit(id);
            }
        });
    }
}
