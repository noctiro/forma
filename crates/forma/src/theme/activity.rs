//! Small cyclic masks, generated at pack time. No per-frame geometry work.
use crate::prelude::*;
use forma_assets::{Atlas, Mask, PixelRegistration};
use forma_model::{DENSITY, Label};
use std::f32::consts::TAU;

#[derive(Clone, Copy)]
pub(super) struct Activity {
    name: &'static str,
    size: u16,
    frames: u16,
    fps: u16,
    color: Color,
    sample: fn(f32, f32, u16) -> f32,
}

pub(super) const MATERIAL: Activity = Activity {
    name: "forma:material/loading",
    size: 32,
    frames: 56,
    fps: 20,
    color: Color::Accent,
    sample: morph,
};
pub(super) const GLASS: Activity = Activity {
    name: "forma:liquid_glass/loading",
    size: 20,
    frames: 8,
    fps: 10,
    color: Color::Muted,
    sample: spokes,
};

impl Activity {
    fn asset(self) -> SpriteRef {
        SpriteRef::new(self.name, self.size, self.size * self.frames)
    }

    pub(super) fn register(self, atlas: &mut Atlas) -> Result<(), EngineError> {
        let width = self.size * DENSITY;
        let height = width * self.frames;
        if atlas
            .sprite(self.name)
            .is_ok_and(|m| m.width == width && m.height == height)
        {
            return Ok(());
        }
        let center = f32::from(width) * 0.5;
        let coord = |p: u16| (f32::from(p) + 0.5 - center) / center;
        let mut alpha = Vec::with_capacity(usize::from(width) * usize::from(height));
        for row in 0..height {
            let y = coord(row % width);
            for x in 0..width {
                let opacity = (self.sample)(coord(x), y, row / width);
                alpha.push((opacity.clamp(0., 1.) * 255.) as u8);
            }
        }
        let mask = Mask {
            width,
            height,
            alpha,
        };
        atlas.register_mask(&self.asset(), PixelRegistration::new(mask).dense())?;
        Ok(())
    }

    pub(super) fn view<'a, M: 'static>(self, label: impl Into<Label<'a>> + 'a) -> View<'a, M> {
        let indicator = View::compose(move |ctx| {
            let sheet = PixelSheet::new(self.asset(), 1, self.frames);
            let frame = if ctx.theme.motion.reduced {
                sheet.frame(0)?
            } else {
                sheet.play(self.fps)?
            };
            let image = ImageSpec::new(frame).tint(ctx.theme.color(self.color));
            Ok(ctx.node().size(self.size, self.size).paint(image.paint()))
        });
        row([indicator, text(label)])
            .align(Align::Center)
            .style_with(|t, s| s.gap = Gap::all(t.metrics.gap))
            .role(Role::Progress)
            .loading(true)
    }
}

// Interpolate seven radial silhouettes, with one full turn per cycle.
fn morph(x: f32, y: f32, frame: u16) -> f32 {
    let shapes = [
        (7., 0.12),
        (4., 0.09),
        (10., 0.08),
        (3., 0.12),
        (6., 0.16),
        (2., 0.13),
        (5., 0.11),
    ];
    let i = usize::from(frame / 8);
    let t = f32::from(frame % 8) / 8.;
    let angle = y.atan2(x) - TAU * f32::from(frame) / f32::from(MATERIAL.frames);
    let radius = |(n, depth): (f32, f32)| 0.79 + depth * (angle * n).cos();
    let a = radius(shapes[i]);
    let b = radius(shapes[(i + 1) % shapes.len()]);
    let r = a + (b - a) * t * t * (3. - 2. * t);
    0.5 + (r - x.hypot(y)) * 32.
}

// Nearest of eight round-ended spokes, with a fading tail.
fn spokes(x: f32, y: f32, frame: u16) -> f32 {
    let step = TAU / 8.;
    let index = (y.atan2(x) / step).round();
    let (sin, cos) = (index * step).sin_cos();
    let reach = (x * cos + y * sin).clamp(0.48, 0.87);
    let distance = (x - cos * reach).hypot(y - sin * reach);
    let age = (f32::from(frame) - index).rem_euclid(8.);
    (0.5 + (0.11 - distance) * 30.).clamp(0., 1.) * (1. - age * 0.11)
}
