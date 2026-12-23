use super::*;

/// A world-space half-line with unit direction.
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    origin: DVec3,
    direction: DVec3,
}
/// Centered local picking volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Full dimensions along local axes.
    Box([f64; 3]),
    /// Radius in local units.
    Sphere(f64),
    /// XY rectangle with physical size and logical resolution.
    Panel([f64; 2], [u32; 2]),
}
/// Intersection in world and node coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    /// Distance along the normalized ray.
    pub distance: f64,
    /// Parent scene coordinates.
    pub world_position: [f64; 3],
    /// Node coordinates.
    pub local_position: [f64; 3],
    /// World surface normal.
    pub normal: [f64; 3],
    /// Top-left origin for panels.
    pub pixel: Option<[f64; 2]>,
}
impl Ray {
    /// # Errors
    /// Rejects non-finite origins and degenerate directions.
    pub fn new(origin: [f64; 3], direction: [f64; 3]) -> Result<Self, Invalid> {
        let origin = DVec3::from(origin);
        let direction = DVec3::from(direction).try_normalize().ok_or(Invalid)?;
        origin
            .is_finite()
            .then_some(Self { origin, direction })
            .ok_or(Invalid)
    }
    /// The viewpoint used for orienting camera-facing panels.
    pub fn origin(self) -> [f64; 3] {
        self.origin.into()
    }
    /// Unit direction in the ray's coordinate system.
    pub fn direction(self) -> [f64; 3] {
        self.direction.into()
    }
    /// Intersect a bounded, local-space shape and validate its result.
    pub fn cast_custom(
        self,
        pose: Transform3,
        size: [f64; 3],
        intersect: &dyn Fn(Ray) -> Option<LocalHit>,
    ) -> Option<Hit> {
        self.cast(pose, Shape::Box(size))?;
        let inv = pose.rotation.conjugate();
        let local = Ray {
            origin: inv * (self.origin - pose.offset) / pose.scale,
            direction: inv * self.direction,
        };
        let hit = intersect(local)?;
        let point = local.origin + local.direction * hit.distance;
        let normal = DVec3::from(hit.normal).try_normalize()?;
        let distance = hit.distance * pose.scale;
        let world = self.origin + self.direction * distance;
        if !world.is_finite()
            || distance < 0.
            || point
                .abs()
                .cmpgt(DVec3::from(size) * 0.5 + DVec3::splat(1e-9))
                .any()
        {
            return None;
        }
        Some(Hit {
            distance,
            world_position: world.into(),
            local_position: point.into(),
            normal: (pose.rotation * normal).into(),
            pixel: None,
        })
    }
    /// Nearest forward intersection, including exit faces for interior origins.
    pub fn cast(self, pose: Transform3, shape: Shape) -> Option<Hit> {
        let r = pose.rotation.conjugate();
        let o = r * (self.origin - pose.offset) / pose.scale;
        let d = r * self.direction;
        let valid = |v: f64| v > 0. && v.is_finite();
        let (t, normal, pixel) = match shape {
            Shape::Sphere(radius) if valid(radius) => {
                let b = o.dot(d);
                let delta = (radius * radius - o.cross(d).length_squared()).sqrt();
                let t = if -b >= delta { -b - delta } else { -b + delta };
                (t, (o + t * d).try_normalize()?, None)
            }
            Shape::Panel([w, h], [x, y]) if valid(w) && valid(h) && x > 0 && y > 0 && d.z < 0. => {
                let t = -o.z / d.z;
                let p = o + d * t;
                let (u, v) = (p.x / w + 0.5, 0.5 - p.y / h);
                if !(0. ..1.).contains(&u) || !(0. ..1.).contains(&v) {
                    return None;
                }
                (
                    t,
                    -d.z.signum() * DVec3::Z,
                    Some([u * f64::from(x), v * f64::from(y)]),
                )
            }
            Shape::Box(size) if size.into_iter().all(valid) => {
                let mut near = (f64::NEG_INFINITY, DVec3::ZERO);
                let mut far = (f64::INFINITY, DVec3::ZERO);
                for (i, axis) in [DVec3::X, DVec3::Y, DVec3::Z].into_iter().enumerate() {
                    let half = size[i] * 0.5;
                    if d[i] == 0. {
                        if o[i].abs() > half {
                            return None;
                        }
                        continue;
                    }
                    let sign = d[i].signum();
                    let a = (-sign * half - o[i]) / d[i];
                    let b = (sign * half - o[i]) / d[i];
                    if a > near.0 {
                        near = (a, -sign * axis)
                    }
                    if b < far.0 {
                        far = (b, sign * axis)
                    }
                }
                if near.0 > far.0 {
                    return None;
                }
                let (t, n) = if near.0 >= 0. { near } else { far };
                (t, n, None)
            }
            _ => return None,
        };
        let distance = t * pose.scale;
        let world = self.origin + self.direction * distance;
        let local = o + d * t;
        (distance >= 0. && distance.is_finite() && world.is_finite() && local.is_finite()).then(
            || Hit {
                distance,
                world_position: world.into(),
                local_position: local.into(),
                normal: (pose.rotation * normal).into(),
                pixel,
            },
        )
    }
}

/// Result of a custom geometry query, expressed in node coordinates.
#[derive(Clone, Copy, Debug)]
pub struct LocalHit {
    /// Distance along the unit local ray.
    pub distance: f64,
    /// Outward normal, normalized by the engine.
    pub normal: [f64; 3],
}
impl Shape {
    /// Full dimensions of the local bounding box.
    pub fn size(self) -> [f64; 3] {
        match self {
            Self::Box(size) => size,
            Self::Sphere(radius) => [radius * 2.; 3],
            Self::Panel([x, y], _) => [x, y, 0.01],
        }
    }
}
