//! A snapshot shares unchanged branches and leaf blocks with its predecessor.
use super::{Ray, SpatialId};
use std::{collections::HashMap, sync::Arc};

type Point = [f64; 3];
#[derive(Clone, Copy)]
struct Bounds {
    low: Point,
    high: Point,
}

impl Bounds {
    fn union(self, other: Self) -> Self {
        Self {
            low: std::array::from_fn(|a| self.low[a].min(other.low[a])),
            high: std::array::from_fn(|a| self.high[a].max(other.high[a])),
        }
    }
    fn sphere((center, radius): (Point, f64)) -> Self {
        Self {
            low: center.map(|x| (x - radius).next_down()),
            high: center.map(|x| (x + radius).next_up()),
        }
    }
    // Only exclude a branch if all its spheres are on the same side
    // of both viewing boundaries. Partial intersections need exact tests.
    fn relation(self, eye: Point, distance: f64) -> i8 {
        let mut near = 0.;
        let mut far = 0.;
        for (axis, x) in eye.into_iter().enumerate() {
            let a = self.low[axis] - x;
            let b = self.high[axis] - x;
            near += a.max(-b).max(0.).powi(2);
            far += a.abs().max(b.abs()).powi(2);
        }
        if near > distance * distance {
            -1
        } else {
            i8::from(far < distance * distance)
        }
    }
    fn intersects(&self, ray: Ray, mut far: f64) -> bool {
        let mut near: f64 = 0.;
        for i in 0..3 {
            let origin = ray.origin()[i];
            let d = ray.direction()[i];
            if d == 0. {
                if origin < self.low[i] || origin > self.high[i] {
                    return false;
                }
                continue;
            }
            let a = (self.low[i] - origin) / d;
            let b = (self.high[i] - origin) / d;
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if near > far {
                return false;
            }
        }
        true
    }
}

#[derive(Clone)]
struct Branch<T, K> {
    bounds: Bounds,
    data: Data<T, K>,
}
#[derive(Clone)]
enum Data<T, K> {
    Leaf(Box<[(K, T)]>),
    Fork {
        split: usize,
        children: [Arc<Branch<T, K>>; 2],
    },
}
impl<T: Clone, K: Copy> Branch<T, K> {
    fn build(
        items: &mut [(K, T)],
        start: usize,
        record: &mut impl FnMut(K, usize),
        sphere: fn(&T) -> (Point, f64),
    ) -> Self {
        let bounds = Self::bounds(items, sphere);
        let data = if items.len() <= 8 {
            for (i, (id, _)) in items.iter().enumerate() {
                record(*id, start + i);
            }
            Data::Leaf(items.into())
        } else {
            let span = |a: usize| bounds.high[a] - bounds.low[a];
            let axis = (0..3)
                .max_by(|&a, &b| span(a).total_cmp(&span(b)))
                .unwrap_or(0);
            let mid = items.len() / 2;
            items.select_nth_unstable_by(mid, |a, b| {
                sphere(&a.1).0[axis].total_cmp(&sphere(&b.1).0[axis])
            });
            let (l, r) = items.split_at_mut(mid);
            let split = start + mid;
            Data::Fork {
                split,
                children: [
                    Arc::new(Self::build(l, start, record, sphere)),
                    Arc::new(Self::build(r, split, record, sphere)),
                ],
            }
        };
        Self { bounds, data }
    }
    fn bounds(items: &[(K, T)], sphere: fn(&T) -> (Point, f64)) -> Bounds {
        let mut bounds = Bounds {
            low: [f64::INFINITY; 3],
            high: [f64::NEG_INFINITY; 3],
        };
        for (_, v) in items {
            bounds = bounds.union(Bounds::sphere(sphere(v)));
        }
        bounds
    }
    fn update(
        &mut self,
        start: usize,
        dirty: &[usize],
        sphere: fn(&T) -> (Point, f64),
        edit: &mut impl FnMut(K, &mut T),
    ) {
        self.bounds = match &mut self.data {
            Data::Leaf(items) => {
                for &i in dirty {
                    let (id, value) = &mut items[i - start];
                    edit(*id, value);
                }
                Self::bounds(items, sphere)
            }
            Data::Fork { split, children } => {
                let i = dirty.partition_point(|&j| j < *split);
                if i > 0 {
                    Arc::make_mut(&mut children[0]).update(start, &dirty[..i], sphere, edit);
                }
                if i < dirty.len() {
                    Arc::make_mut(&mut children[1]).update(*split, &dirty[i..], sphere, edit);
                }
                children[0].bounds.union(children[1].bounds)
            }
        }
    }
    fn visit(
        &self,
        limit: &mut f64,
        accept: &impl Fn(Bounds, f64) -> bool,
        visit: &mut impl FnMut(K, &T, &mut f64),
    ) {
        if !accept(self.bounds, *limit) {
            return;
        }
        match &self.data {
            Data::Leaf(items) => {
                for (id, v) in items {
                    visit(*id, v, limit);
                }
            }
            Data::Fork { children, .. } => {
                for branch in children {
                    branch.visit(limit, accept, visit);
                }
            }
        }
    }
}

/// A bounding volume hierarchy over unique handles from one spatial instance.
/// Coordinates and conservative radii must be finite, with nonnegative radii.
#[derive(Clone)]
pub struct SpatialIndex<T> {
    locations: Arc<HashMap<SpatialId, usize>>,
    root: Option<Arc<Branch<T, SpatialId>>>,
    sphere: fn(&T) -> (Point, f64),
}
impl<T: Clone> SpatialIndex<T> {
    /// Partition entries by the longest axis. Small collections use one leaf.
    pub fn new(mut items: Vec<(SpatialId, T)>, sphere: fn(&T) -> (Point, f64)) -> Self {
        let mut locations = HashMap::with_capacity(items.len());
        let root = (!items.is_empty()).then(|| {
            Arc::new(Branch::build(
                &mut items,
                0,
                &mut |id, i| {
                    locations.insert(id, i);
                },
                sphere,
            ))
        });
        Self {
            locations: Arc::new(locations),
            root,
            sphere,
        }
    }
    /// Edit live entries once and refit their common ancestors once.
    pub fn update(&mut self, ids: &[SpatialId], mut edit: impl FnMut(SpatialId, &mut T)) {
        let Some(root) = &mut self.root else { return };
        if let [id] = ids {
            if let Some(&slot) = self.locations.get(id) {
                Arc::make_mut(root).update(0, &[slot], self.sphere, &mut edit);
            }
            return;
        }
        let mut dirty: Vec<_> = ids
            .iter()
            .filter_map(|id| self.locations.get(id).copied())
            .collect();
        if dirty.is_empty() {
            return;
        }
        // Use linear counting for broad updates, without touching static
        // branches when most supplied IDs are absent from this index.
        if dirty.len() > 64 && dirty.len() >= self.locations.len().div_ceil(2) {
            let mut marked = vec![false; self.locations.len()];
            for i in dirty.drain(..) {
                marked[i] = true;
            }
            dirty.extend(
                marked
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, set)| set.then_some(i)),
            );
        } else {
            dirty.sort_unstable();
            dirty.dedup();
        }
        Arc::make_mut(root).update(0, &dirty, self.sphere, &mut edit);
    }
    /// Visit candidates along a ray. Decrease the distance limit after an exact hit.
    pub fn ray(&self, ray: Ray, mut visit: impl FnMut(SpatialId, &T, &mut f64)) {
        if let Some(root) = &self.root {
            let mut limit = f64::INFINITY;
            root.visit(&mut limit, &|b, far| b.intersects(ray, far), &mut visit);
        }
    }
    /// Visit candidates which could have crossed the viewing sphere during eye motion.
    pub fn boundary(
        &self,
        old: Point,
        new: Point,
        distance: f64,
        mut visit: impl FnMut(SpatialId, &T),
    ) {
        if let Some(root) = &self.root {
            let mut limit = distance;
            root.visit(
                &mut limit,
                &|b, d| {
                    let a = b.relation(old, d);
                    a == 0 || a != b.relation(new, d)
                },
                &mut |id, v, _| visit(id, v),
            );
        }
    }
}

type Sphere = (Point, f64);

/// Read-only interest bounds. Static queries need neither handles nor a reverse map.
#[derive(Default)]
pub struct SphereSet(Option<Branch<Sphere, ()>>);

impl SphereSet {
    /// Partition the supplied conservative spheres once for repeated proximity tests.
    pub fn new(spheres: Vec<Sphere>) -> Self {
        let mut items: Vec<_> = spheres.into_iter().map(|s| ((), s)).collect();
        Self((!items.is_empty()).then(|| Branch::build(&mut items, 0, &mut |_, _| {}, |s| *s)))
    }
    /// Whether any sphere overlaps the query sphere.
    pub fn near(&self, eye: Point, distance: f64) -> bool {
        self.0.as_ref().is_some_and(|root| root.near(eye, distance))
    }
}
impl Branch<Sphere, ()> {
    fn near(&self, eye: Point, distance: f64) -> bool {
        if self.bounds.relation(eye, distance) < 0 {
            return false;
        }
        match &self.data {
            Data::Leaf(items) => items.iter().any(|(_, (center, r))| {
                let [x, y, z] = std::array::from_fn(|i| center[i] - eye[i]);
                x.hypot(y).hypot(z) <= distance + r
            }),
            Data::Fork { children, .. } => children.iter().any(|child| child.near(eye, distance)),
        }
    }
}

#[test]
fn static_interest_pruning_preserves_boundary_contacts() {
    let spheres = SphereSet::new(
        (0..512)
            .map(|i| ([f64::from(i) * 10., 0., 0.], 2.))
            .collect(),
    );
    for i in 0..512 {
        let x = f64::from(i) * 10.;
        assert!(spheres.near([x + 3., 0., 0.], 1.));
        assert!(!spheres.near([x + 3.01, 0., 0.], 1.));
    }
}
