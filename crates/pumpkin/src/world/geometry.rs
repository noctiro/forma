use super::{Options, Point};
use crate::Error;
use forma_model::{Profile, Rect};
use forma_render::WorldPanelFrame;
use pumpkin::entity::player::Player;
use pumpkin_world::clip::{ClipBlock, ClipContext, ClipFluid};

use forma_runtime::world::Facing;

#[derive(Clone, Copy)]
pub(super) struct Plane {
    pub origin: Point,
    pub rotation: [f32; 4],
    right: Point,
    up: Point,
    normal: Point,
    pub size: [f64; 2],
    pub unit: f64,
}
pub(super) struct Proxy {
    pub bottom: Point,
    pub width: f32,
    pub height: f32,
}
impl Plane {
    pub fn new(options: &Options, profile: Profile) -> Result<Self, Error> {
        let p = options.position;
        let unit = options.width / f64::from(profile.width);
        let h = f64::from(profile.height) * unit;
        if ![p.x, p.y, p.z]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 30_000_000.0)
            || !options.yaw.is_finite()
            || !options.pitch.is_finite()
            || ![options.width, h, options.distance]
                .into_iter()
                .chain(options.reach)
                .all(|v| v.is_finite() && v > 0.0 && v <= 512.0)
        {
            return Err(Error::InvalidInput(
                "invalid world panel dimensions or pose",
            ));
        }
        if options.interactive && options.facing != Facing::Fixed {
            return Err(Error::InvalidInput("direct picking requires a fixed panel"));
        }
        // Use the display transform rather than byte-quantized entity angles.
        let yaw = if options.facing == Facing::Fixed {
            f64::from(options.yaw).to_radians()
        } else {
            0.
        };
        let pitch = if options.facing == Facing::Camera {
            0.
        } else {
            f64::from(options.pitch).to_radians()
        };
        let pose = forma_runtime::world::Transform3::new(
            [0.; 3],
            [yaw.to_degrees(), pitch.to_degrees(), options.roll.into()],
            1.,
            [0.; 3],
        )
        .map_err(|_| Error::InvalidInput("invalid panel rotation"))?;
        let axis = |v| {
            let [x, y, z] = pose
                .transform_point(v)
                .map_err(|_| Error::InvalidInput("invalid panel orientation"))?;
            Ok::<_, Error>(Point::new(x, y, z))
        };
        Ok(Self {
            origin: p,
            rotation: pose.quaternion().map(|f| f as f32),
            unit,
            size: [options.width, h],
            right: axis([1., 0., 0.])?,
            up: axis([0., 1., 0.])?,
            normal: axis([0., 0., 1.])?,
        })
    }
    pub fn radius(&self) -> f64 {
        self.size[0].hypot(self.size[1]) * 0.5
    }
    pub fn distance(&self, eye: Point) -> f64 {
        let d = eye.sub(&self.origin);
        let x = (d.dot(&self.right).abs() - self.size[0] * 0.5).max(0.);
        let y = (d.dot(&self.up).abs() - self.size[1] * 0.5).max(0.);
        x.hypot(y).hypot(d.dot(&self.normal))
    }
    pub fn in_front(&self, eye: Point) -> bool {
        eye.sub(&self.origin).dot(&self.normal) > 0.0
    }
    pub fn hit<T>(
        &self,
        player: &Player,
        reach: f64,
        pick: impl FnOnce(f64, f64) -> Option<T>,
    ) -> Option<(f64, T)> {
        let eye = player.eye_position();
        let ray = player.living_entity.entity.rotation().to_f64();
        let approach = ray.dot(&self.normal);
        if approach >= -1e-6 {
            return None;
        }
        let t = self.origin.sub(&eye).dot(&self.normal) / approach;
        if !(0.0..=reach).contains(&t) {
            return None;
        }
        let point = eye.add(&(ray * t));
        let d = point.sub(&self.origin);
        let pixel = [
            (d.dot(&self.right) + self.size[0] * 0.5) / self.unit,
            (self.size[1] * 0.5 - d.dot(&self.up)) / self.unit,
        ];
        // Only trace blocks when the ray actually crosses an enabled control.
        let hit = pick(pixel[0], pixel[1])?;
        if !player
            .world()
            .clip(&ClipContext::new(
                eye,
                point,
                ClipBlock::Visual,
                ClipFluid::None,
            ))
            .is_miss
        {
            return None;
        }
        Some((t, hit))
    }
    pub fn subplane(mut self, bounds: Rect, profile: Profile) -> Self {
        let dx = (f64::from(bounds.left) + f64::from(bounds.width) * 0.5) * self.unit
            - self.size[0] * 0.5;
        let dy = self.size[1] * 0.5
            - (f64::from(bounds.top) + f64::from(bounds.height) * 0.5) * self.unit;
        self.origin = self.origin + self.right * dx + self.up * dy;
        self.size = [
            f64::from(profile.width) * self.unit,
            f64::from(profile.height) * self.unit,
        ];
        self
    }
    /// Offset a single native row, compensating TextDisplay centering and
    /// the one-pixel ascent above the client's text origin.
    pub fn image_translation(
        self,
        b: Rect,
        width: i32,
        angle: u8,
        depth: usize,
    ) -> pumpkin_util::math::vector3::Vector3<f32> {
        let sx = f64::from(b.width) / 8.;
        let sy = f64::from(b.height) / 8.;
        let (s, c) = (f64::from(angle) * std::f64::consts::TAU / 64.).sin_cos();
        let x = (5. - f64::from(width) / 2.) * sx;
        let y = -6. * sy;
        let dx = (f64::from(b.left) + 4. * sx - c * x + s * y) * self.unit - self.size[0] / 2.;
        let dy = self.size[1] / 2. - (f64::from(b.top) + 4. * sy - s * x - c * y) * self.unit;
        (self.right * dx + self.up * dy + self.normal * (depth as f64 / 1024.)).to_f32_lossy()
    }
    pub fn translation(
        &self,
        rows: usize,
        depth: usize,
    ) -> pumpkin_util::math::vector3::Vector3<f32> {
        // TextDisplay centers each line and starts at (1 - width/2, 1 - 10*rows).
        let dy = self.size[1] * 0.5 - (rows * 10 - 1) as f64 * self.unit;
        // Offset in the panel's normal direction, including pitched and
        // billboard panels. Leave the base and the picking plane at the anchor.
        const DEPTH_STEP: f64 = 1.0 / 1024.0;
        let dz = depth as f64 * DEPTH_STEP;
        (self.right * (-self.unit) + self.up * dy + self.normal * dz).to_f32_lossy()
    }
    // A single interaction box covers a normal button. Only subdivide wide
    // surfaces to limit the depth of Java's square interaction footprint.
    pub fn proxies(&self, frame: &WorldPanelFrame<usize>) -> Vec<Proxy> {
        let Some(bounds) = frame.interaction_bounds() else {
            return Vec::new();
        };
        let w = f64::from(bounds.width) * self.unit;
        let h = f64::from(bounds.height) * self.unit;
        let columns = (w / 2.).ceil().clamp(1., 8.) as usize;
        let rows = (h * self.up.x.hypot(self.up.z) / 2.).ceil().clamp(1., 4.) as usize;
        let width = w / columns as f64;
        let height = h / rows as f64;
        let mut out = Vec::with_capacity(columns * rows);
        for col in 0..columns {
            for row in 0..rows {
                let dx = f64::from(bounds.left) * self.unit + (col as f64 + 0.5) * width
                    - self.size[0] * 0.5;
                let dy = self.size[1] * 0.5
                    - f64::from(bounds.top) * self.unit
                    - (row as f64 + 0.5) * height;
                let center = self.origin.add(&(self.right * dx)).add(&(self.up * dy));
                let thickness = (width * self.right.y.abs() + height * self.up.y.abs()).max(0.05);
                let side = (width * self.right.x.abs() + height * self.up.x.abs())
                    .max(width * self.right.z.abs() + height * self.up.z.abs())
                    .max(0.05);
                out.push(Proxy {
                    bottom: center.sub_raw(0., thickness * 0.5, 0.),
                    width: side as f32,
                    height: thickness as f32,
                });
            }
        }
        out
    }
}
