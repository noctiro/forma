//! Immutable picking data for hosts that separate display from input.
use super::*;

#[derive(Clone)]
pub(super) struct Volume {
    block_motion: bool,
    blocked: bool,
    drop_only: bool,
    drop_type: Option<std::any::TypeId>,
    pose: Transform3,
    shape: Shape,
    panel: Option<(f64, [u32; 2])>,
    facing: Facing,
    custom: Option<Arc<dyn Fn(Ray) -> Option<LocalHit> + Send + Sync>>,
}
impl Volume {
    pub(super) fn cast(&self, ray: Ray) -> Option<Hit> {
        let pose = self.facing.orient(self.pose, ray.origin()).ok()?;
        let mut hit = if let Some(geometry) = &self.custom {
            ray.cast_custom(pose, self.shape.size(), geometry.as_ref())?
        } else {
            ray.cast(pose, self.shape)?
        };
        if let Some((w, res)) = self.panel {
            let h = w * f64::from(res[1]) / f64::from(res[0]);
            hit.pixel = ray
                .cast(pose, Shape::Panel([w, h], res))
                .and_then(|p| p.pixel);
        }
        Some(hit)
    }
}
/// Read-only hit volumes for one published observer. This contains no message
/// bindings. The owning host replaces it when the pose or input ticket changes.
#[derive(Clone)]
pub struct WorldPicker {
    index: forma_spatial::SpatialIndex<(usize, Volume)>,
    held: std::ops::Range<usize>,
    payload: Option<std::any::TypeId>,
}

impl WorldPicker {
    /// Return the same closest eligible object as the owning presentation.
    pub fn pick(&self, ray: Ray) -> Option<(SpatialId, Hit)> {
        self.lookup(ray).map(|(_, id, hit)| (id, hit))
    }
    pub(super) fn lookup(&self, ray: Ray) -> Option<(usize, SpatialId, Hit)> {
        let mut best = None;
        let mut blocked = false;
        self.index.ray(ray, |id, (order, volume), limit| {
            if self.held.contains(order)
                || (volume.drop_only
                    && (self.held.is_empty()
                        || (volume.drop_type.is_some() && volume.drop_type != self.payload)))
            {
                return;
            }
            if let Some(hit) = volume.cast(ray)
                && (hit.distance < *limit
                    || (hit.distance == *limit && best.is_none_or(|(prior, _, _)| *order < prior)))
            {
                blocked = volume.blocked;
                *limit = hit.distance;
                best = Some((*order, id, hit));
            }
        });
        best.filter(|_| !blocked)
    }
}

impl<M> WorldInstance<M> {
    pub(super) fn refit_indices(&mut self, dirty: &[SpatialId]) {
        if !dirty.is_empty() {
            self.sample_revision = self.sample_revision.wrapping_add(1);
        }
        if let Some(index) = self.visibility.get_mut() {
            index.update(dirty, |id, sphere| {
                if let Some(i) = self.spatial.index_of(id)
                    && let Some(pose) = self.spatial.pose(id)
                {
                    *sphere = self.tree.nodes[i].1.bounding_sphere(pose);
                }
            });
        }
        for cache in &mut self.indices {
            if let Some(picker) = cache.get_mut() {
                picker.index.update(dirty, |id, (_, v)| {
                    if let Some(pose) = self.spatial.pose(id) {
                        v.pose = pose;
                        v.blocked = v.block_motion && self.spatial.moving(id);
                    }
                });
            }
        }
    }
    /// Export an immutable snapshot of hit rules and the current held range.
    pub fn picker(&self) -> WorldPicker {
        self.index(false)
    }
    pub(super) fn index(&self, inspect: bool) -> WorldPicker {
        let mut picker = self.indices[usize::from(inspect)]
            .get_or_init(|| {
                let items = self
                    .nodes()
                    .enumerate()
                    .filter_map(|(i, (id, p, n))| {
                        Some((id, (i, self.pick_shape(id, p, n, inspect)?)))
                    })
                    .collect();
                WorldPicker {
                    index: forma_spatial::SpatialIndex::new(items, |(_, v)| {
                        let [x, y, z] = v.shape.size();
                        (
                            v.pose.position(),
                            x.hypot(y).hypot(z) * v.pose.scale() * 0.5,
                        )
                    }),
                    held: 0..0,
                    payload: None,
                }
            })
            .clone();
        picker.held = self.held_range();
        picker.payload = self
            .capture
            .as_ref()
            .and_then(|(_, v)| v.as_ref())
            .map(|v| (v.0.as_ref() as &dyn std::any::Any).type_id());
        picker
    }
    pub(super) fn pick_shape(
        &self,
        id: SpatialId,
        pose: Transform3,
        n: &Node<M>,
        inspect: bool,
    ) -> Option<Volume> {
        if !inspect {
            match n.props.behavior {
                HitBehavior::PassThrough => return None,
                HitBehavior::Auto
                    if !n.accepts_press()
                        && !n.accepts_secondary()
                        && !n.accepts_drop()
                        && n.panel_size.is_none() =>
                {
                    return None;
                }
                _ => {}
            }
        }
        let block_motion = !inspect && n.props.motion_hit == MotionHit::Block;
        Some(Volume {
            block_motion,
            blocked: block_motion && self.spatial.moving(id),
            drop_only: !inspect
                && n.props.behavior == HitBehavior::Auto
                && !n.accepts_press()
                && !n.accepts_secondary()
                && n.panel_size.is_none(),
            drop_type: n.props.drop_type,
            pose,
            shape: n.props.shape?,
            panel: n.panel_size,
            facing: match &n.visual {
                Some(Visual::Panel(_, mode)) => *mode,
                _ => Facing::Fixed,
            },
            custom: n.props.geometry.clone(),
        })
    }
}
