//! Interaction entities only identify a live route. The server ray selects the hit.
use super::*;
use crate::{Connection, Key, lock, schedule::Inbox};
use forma_runtime::world::{Shape, Transform3};
use std::sync::Mutex;

#[derive(Default, Clone)]
pub(crate) struct Routes(Arc<Mutex<HashMap<i32, Route>>>);
struct Route {
    user: Connection,
    key: Key,
    inbox: Weak<Inbox>,
}
pub(crate) struct Proxy {
    hit: Arc<InteractionEntity>,
    tracked: Tracked,
    routes: Routes,
}
impl Drop for Proxy {
    fn drop(&mut self) {
        lock(&self.routes.0).remove(&self.id());
    }
}
impl Proxy {
    pub(crate) fn configure(&self, pose: Transform3, shape: Shape) -> Result<(), Error> {
        let (bottom, width, height) = bounds(pose, shape)?;
        let moved = self.hit.entity.pos.load() != bottom;
        if moved {
            self.hit.entity.set_pos(bottom);
        }
        self.hit.set_width(width);
        self.hit.set_height(height);
        self.tracked.flush(moved);
        Ok(())
    }

    pub(crate) fn id(&self) -> i32 {
        self.tracked.0.entity_id
    }
}
impl Routes {
    pub(crate) fn route(&self, user: Connection, id: i32) -> Option<(Key, Arc<Inbox>)> {
        let routes = lock(&self.0);
        let route = routes.get(&id)?;
        if route.user != user {
            return None;
        }
        Some((route.key, route.inbox.upgrade()?))
    }
    pub(crate) fn pair(
        &self,
        player: &Arc<Player>,
        ids: &EntityIds,
        inbox: &Arc<Inbox>,
        key: Key,
        pose: Transform3,
        shape: Shape,
    ) -> Result<Proxy, Error> {
        let user = Connection::of(player)?;
        let (bottom, width, height) = bounds(pose, shape)?;
        let hit = InteractionEntity::new(entity(
            ids,
            &player.world(),
            bottom,
            &EntityType::INTERACTION,
        )?);
        hit.set_width(width);
        hit.set_height(height);
        let mut tracked = Tracked::new(Arc::<InteractionEntity>::clone(&hit));
        lock(&self.0).insert(
            tracked.0.entity_id,
            Route {
                user,
                key,
                inbox: Arc::downgrade(inbox),
            },
        );
        tracked.pair(player, true);
        Ok(Proxy {
            hit,
            tracked,
            routes: self.clone(),
        })
    }
}
fn bounds(pose: Transform3, shape: Shape) -> Result<(Point, f32, f32), Error> {
    let size = match shape {
        Shape::Box(s) => s,
        Shape::Sphere(r) => [r * 2.; 3],
        Shape::Panel([w, h], _) => [w, h, 0.01],
    };
    let invalid = Error::InvalidInput("invalid object interaction bounds");
    if size.iter().any(|n| !n.is_finite() || *n <= 0.) {
        return Err(invalid);
    }
    let [x, y, z] = pose.position();
    let mut extent = [0.; 3];
    for (axis, d) in size.into_iter().enumerate() {
        let mut v = [0.; 3];
        v[axis] = d;
        let a = pose
            .transform_point(v)
            .map_err(|_| Error::InvalidInput("invalid object transform"))?;
        for ((e, value), origin) in extent.iter_mut().zip(a).zip(pose.position()) {
            *e += (value - origin).abs();
        }
    }
    let [w, h, depth] = extent;
    if extent.iter().any(|d| !d.is_finite() || *d > 512.)
        || pose.position().iter().any(|p| p.abs() > 30_000_000.)
    {
        return Err(invalid);
    }
    let height = h.max(0.05);
    Ok((
        Point::new(x, y - height * 0.5, z),
        w.max(depth).max(0.05) as f32,
        height as f32,
    ))
}

#[test]
fn rotated_box_includes_the_vertical_component_of_both_axes() {
    let pose = Transform3::new([4., 2., 3.], [0., 0., 90.], 2., [0.; 3]).unwrap();
    let (p, w, h) = bounds(pose, Shape::Box([3., 1., 0.5])).unwrap();
    assert_eq!((w, h), (2., 6.));
    assert!((p.y + 1.).abs() < 1e-8);
    assert!(bounds(pose, Shape::Sphere(-1.)).is_err());
}
