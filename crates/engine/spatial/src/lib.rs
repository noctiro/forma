//! Spatial geometry and retained transforms.
use forma_motion::Motion;
use glam::{DQuat, DVec3};
use std::time::Duration;
mod animation;
pub use animation::*;
mod index;
mod picking;
mod tree;
pub use index::{SpatialIndex, SphereSet};
pub use picking::*;
pub use tree::*;

/// Geometry cannot be represented by a finite, invertible similarity.
#[derive(Debug, Copy, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid spatial geometry or hierarchy")]
pub struct Invalid;

/// A rotation and positive uniform scale followed by translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform3 {
    offset: DVec3,
    rotation: DQuat,
    scale: f64,
}

impl Transform3 {
    /// Unchanged coordinate frame.
    pub const IDENTITY: Self = Self {
        offset: DVec3::ZERO,
        rotation: DQuat::IDENTITY,
        scale: 1.,
    };
    /// Minecraft yaw, pitch and roll in degrees, applied around a local pivot.
    /// # Errors
    /// Rejects invalid or non-invertible geometry.
    pub fn new(
        position: [f64; 3],
        [yaw, pitch, roll]: [f64; 3],
        scale: f64,
        pivot: [f64; 3],
    ) -> Result<Self, Invalid> {
        let rotation = DQuat::from_euler(
            glam::EulerRot::YXZ,
            -yaw.to_radians(),
            pitch.to_radians(),
            roll.to_radians(),
        );
        let pivot = DVec3::from(pivot);
        Self::checked(
            DVec3::from(position) + pivot - rotation * (pivot * scale),
            rotation,
            scale,
        )
    }
    fn checked(offset: DVec3, rotation: DQuat, scale: f64) -> Result<Self, Invalid> {
        let rotation = rotation.normalize();
        if scale > 0.
            && scale.is_finite()
            && scale.recip().is_finite()
            && rotation.is_finite()
            && offset.is_finite()
            && (rotation.conjugate() * offset / scale).is_finite()
        {
            Ok(Self {
                offset,
                rotation,
                scale,
            })
        } else {
            Err(Invalid)
        }
    }
    /// Orient local +Z towards the eye with a stable vertical axis.
    /// # Errors
    /// Fails for a coincident or non-finite viewpoint.
    pub fn facing(self, eye: [f64; 3]) -> Result<Self, Invalid> {
        let normal = (DVec3::from(eye) - self.offset)
            .try_normalize()
            .ok_or(Invalid)?;
        let yaw = normal.x.atan2(normal.z);
        let pitch = -normal.y.atan2(normal.x.hypot(normal.z));
        Self::checked(
            self.offset,
            DQuat::from_rotation_y(yaw) * DQuat::from_rotation_x(pitch),
            self.scale,
        )
    }
    /// Minecraft yaw, pitch and roll in degrees for display backends.
    pub fn angles(self) -> [f64; 3] {
        let (y, x, z) = self.rotation.to_euler(glam::EulerRot::YXZ);
        [-y.to_degrees(), x.to_degrees(), z.to_degrees()]
    }
    /// Local origin in parent coordinates.
    pub fn position(self) -> [f64; 3] {
        self.offset.into()
    }
    /// Unit quaternion in xyzw order.
    pub fn quaternion(self) -> [f64; 4] {
        self.rotation.to_array()
    }
    /// Uniform scale factor.
    pub fn scale(self) -> f64 {
        self.scale
    }
    fn point(self, p: DVec3) -> DVec3 {
        self.offset + self.rotation * (p * self.scale)
    }
    /// Transform a point to the parent coordinate frame.
    /// # Errors
    /// Rejects overflow or non-finite input.
    pub fn transform_point(self, p: [f64; 3]) -> Result<[f64; 3], Invalid> {
        let p = self.point(p.into());
        p.is_finite().then(|| p.into()).ok_or(Invalid)
    }
    /// Compose parent × child.
    /// # Errors
    /// Rejects overflow and singular results.
    pub fn compose(self, child: Self) -> Result<Self, Invalid> {
        Self::checked(
            self.point(child.offset),
            self.rotation * child.rotation,
            self.scale * child.scale,
        )
    }
    /// Parent to local frame.
    /// # Errors
    /// Rejects unrepresentable inverse transforms.
    pub fn inverse(self) -> Result<Self, Invalid> {
        let r = self.rotation.conjugate();
        Self::checked(r * (-self.offset) / self.scale, r, self.scale.recip())
    }
    /// Interpolate translation, shortest rotation and logarithmic scale.
    /// # Errors
    /// Rejects unrepresentable extrapolation.
    pub fn interpolate(self, to: Self, t: f64) -> Result<Self, Invalid> {
        if t == 0. {
            return Ok(self);
        }
        if t == 1. {
            return Ok(to);
        }
        Self::checked(
            self.offset.lerp(to.offset, t),
            self.rotation.slerp(to.rotation, t),
            (self.scale.ln() * (1. - t) + to.scale.ln() * t).exp(),
        )
    }
}

/// Placement of direct children in local coordinates.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpatialLayout {
    columns: usize,
    spacing: f64,
    arc: Option<f64>,
    closed: bool,
    inward: bool,
}
/// Superimpose children at the local origin.
pub fn stack() -> SpatialLayout {
    SpatialLayout::default()
}
/// Horizontal row with unit spacing.
pub fn linear() -> SpatialLayout {
    SpatialLayout {
        spacing: 1.,
        columns: usize::MAX,
        ..stack()
    }
}
/// Square grid, two columns by default.
pub fn grid() -> SpatialLayout {
    linear().columns(2)
}
/// Open horizontal arc.
pub fn arc() -> SpatialLayout {
    linear().angle(90.)
}
/// Equally spaced circle without duplicating the endpoints.
pub fn radial() -> SpatialLayout {
    SpatialLayout {
        closed: true,
        ..arc().angle(360.)
    }
}
impl SpatialLayout {
    /// Number of cells per row.
    pub fn columns(mut self, n: usize) -> Self {
        self.columns = n;
        self
    }
    /// Distance between cell centers.
    pub fn spacing(mut self, d: f64) -> Self {
        self.spacing = d;
        self
    }
    /// Distance to the arc center.
    pub fn radius(self, r: f64) -> Self {
        self.spacing(r)
    }
    /// Angular span in degrees.
    pub fn angle(mut self, a: f64) -> Self {
        self.arc = Some(a);
        self
    }
    /// Rotate positive Z toward the center.
    pub fn orient_to_center(mut self) -> Self {
        self.inward = true;
        self
    }
    /// Compute the frame for a child before applying its own transform.
    /// # Errors
    /// Rejects invalid indices and geometry.
    pub fn place(self, i: usize, n: usize) -> Result<Transform3, Invalid> {
        if i >= n || self.spacing < 0. {
            return Err(Invalid);
        }
        let d = self.spacing;
        let (p, yaw) = if let Some(span) = self.arc {
            let a = if n == 1 {
                0.
            } else {
                span * (i as f64 / (if self.closed { n } else { n - 1 }) as f64 - 0.5)
            };
            let (s, c) = a.to_radians().sin_cos();
            ([d * s, 0., d * c], if self.inward { 180. - a } else { 0. })
        } else {
            let cols = self.columns.max(1);
            ([(i % cols) as f64 * d, -((i / cols) as f64) * d, 0.], 0.)
        };
        Transform3::new(p, [yaw, 0., 0.], 1., [0.; 3])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn translation(x: f64) -> Transform3 {
        Transform3::new([x, 0., 0.], [0.; 3], 1., [0.; 3]).unwrap()
    }
    #[test]
    fn pivot_inverse_and_minecraft_angles() {
        let pivot = [1., 2., 3.];
        let t = Transform3::new([0.; 3], [90., 0., 0.], 2., pivot).unwrap();
        assert!((t.point(pivot.into()) - DVec3::from(pivot)).length() < 1e-12);
        let p = t.point(DVec3::from(pivot) + DVec3::Z);
        assert!((p - DVec3::new(-1., 2., 3.)).length() < 1e-12);
        assert!((t.inverse().unwrap().point(p) - DVec3::new(1., 2., 4.)).length() < 1e-12);
        for s in [-1., 0., f64::INFINITY, f64::NAN] {
            assert!(Transform3::new([0.; 3], [0.; 3], s, [0.; 3]).is_err());
        }
        assert!(
            translation(f64::MAX)
                .compose(translation(f64::MAX))
                .is_err()
        );
    }
    #[test]
    fn interpolation_avoids_overflow_between_opposite_translations() {
        let midpoint = translation(f64::MAX)
            .interpolate(translation(-f64::MAX), 0.5)
            .unwrap();
        assert_eq!(midpoint.position(), [0.; 3]);
    }
    #[test]
    fn display_angles_preserve_orientation_near_vertical_pitch() {
        for pitch in [-90., -89.9, 89.9, 90.] {
            let pose = Transform3::new([0.; 3], [37., pitch, -28.], 1., [0.; 3]).unwrap();
            // The display adapter stores degrees as f32. Compare axes since
            // different yaw and roll pairs can describe the same orientation.
            let angles = pose.angles().map(|angle| f64::from(angle as f32));
            let restored = Transform3::new([0.; 3], angles, 1., [0.; 3]).unwrap();
            for axis in [DVec3::X, DVec3::Y, DVec3::Z] {
                assert!(pose.point(axis).abs_diff_eq(restored.point(axis), 1e-6));
            }
        }
    }
    #[test]
    fn ray_distances_and_pixels() {
        let ray = Ray::new([1., 0., 4.], [0., 0., -2.]).unwrap();
        let t = Transform3::new([1., 0., 0.], [0.; 3], 2., [0.; 3]).unwrap();
        for shape in [Shape::Box([2.; 3]), Shape::Sphere(1.)] {
            let hit = ray.cast(t, shape).unwrap();
            assert_eq!(hit.distance, 2.);
            assert_eq!(hit.normal, [0., 0., 1.]);
        }
        assert_eq!(
            ray.cast(t, Shape::Panel([2., 1.], [200, 100]))
                .unwrap()
                .pixel,
            Some([100., 50.])
        );
        assert!(Ray::new([0.; 3], [0.; 3]).is_err());
    }
    #[test]
    fn continuous_reparent_retarget_and_generation() {
        let mut tree = SpatialInstance::default();
        let ms = Duration::from_millis;
        let a = Placement {
            pivot: [0.; 3],
            parent: None,
            key: Some("a"),
            identity: None,
            layout: Transform3::IDENTITY,
            layout_transition: Motion::immediate(),
            local: translation(2.),
            transition: Motion::immediate(),
            animation: None,
        };
        let b = Placement {
            key: Some("b"),
            local: translation(10.),
            ..a
        };
        let mut c = Placement {
            parent: Some(0),
            identity: Some("c"),
            local: translation(1.),
            transition: Motion::ease_out_ms(100).easing(forma_motion::Easing::Linear),
            ..a
        };
        tree.reconcile(&[a, b, c], ms(0)).unwrap();
        let id = tree.ids()[2];
        c.parent = Some(1);
        tree.reconcile(&[a, b, c], ms(0)).unwrap();
        assert_eq!(tree.pose(id), Some(translation(3.)));
        c.local = translation(3.);
        tree.reconcile(&[a, b, c], ms(50)).unwrap();
        assert_eq!(tree.pose(id), Some(translation(7.)));
        assert_eq!(tree.sample(ms(150)).unwrap(), [id]);
        assert_eq!(tree.pose(id), Some(translation(13.)));
        assert!(tree.sample(ms(151)).unwrap().is_empty());
        assert!(tree.reconcile(&[a, a], ms(160)).is_err());
        assert_eq!(tree.pose(id), Some(translation(13.)));
        tree.reconcile(&[a, b], ms(170)).unwrap();
        tree.reconcile(&[a, b, c], ms(180)).unwrap();
        assert_eq!(tree.pose(id), None);
        assert_ne!(tree.ids()[2], id);
    }
}
