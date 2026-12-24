//! High-density control artwork, generated once when building the atlas.
use super::{FRAMES, HANDLE, KNOB, LENS, TAB_HEIGHT, tab, tab_focus};
use forma_assets::{Atlas, Image, Mask, PixelRegistration};
use forma_model::{DENSITY, EngineError, ImageRef, SpriteRef};

/// Register the control sheets once per atlas, including shared resource packs.
///
/// Both installable designs register this hook automatically.
///
/// # Errors
/// Returns the atlas error for malformed resources, conflicting names or sealed writes.
pub fn register(atlas: &mut Atlas) -> Result<(), EngineError> {
    for asset in [tab(), tab_focus()] {
        if !atlas
            .sprite(&asset.name)
            .is_ok_and(|m| m.width == asset.width * DENSITY && m.height == asset.height * DENSITY)
        {
            atlas.register_mask(&asset, PixelRegistration::new(tab_mask(&asset)).dense())?;
        }
    }
    for asset in [HANDLE, KNOB, LENS] {
        if !atlas.image(&asset.name).is_ok_and(|(density, image)| {
            density == DENSITY
                && image.width == asset.width * DENSITY
                && image.height == asset.height * DENSITY
        }) {
            let image = Image::from_rgba(
                asset.width * DENSITY,
                asset.height * DENSITY,
                capsule(&asset),
            )?;
            atlas.register_image(&asset, PixelRegistration::new(image).dense())?;
        }
    }
    for (asset, gray, opacity) in [(super::PANE, 22., 168.), (super::FLOATING, 46., 249.)] {
        let size = asset.width * DENSITY;
        if !atlas.image(&asset.name).is_ok_and(|(density, image)| {
            density == DENSITY && image.width == size && image.height == size
        }) {
            let image = Image::from_rgba(size, size, pane_tint(&asset, gray, opacity))?;
            atlas.register_image(&asset, PixelRegistration::new(image).dense())?;
        }
    }
    crate::theme::activity::GLASS.register(atlas)
}

fn capsule(asset: &ImageRef) -> Vec<u8> {
    let width = asset.width * DENSITY;
    let sheet_height = asset.height * DENSITY;
    let mut pixels = Vec::with_capacity(usize::from(width) * usize::from(sheet_height) * 4);
    let w = f32::from(width) / 2.;
    let frames = if asset == &KNOB { FRAMES } else { 1 };
    let height = sheet_height / frames;
    let h = f32::from(height) / 2.;
    for row in 0..sheet_height {
        let t = f32::from(row / height) / f32::from((frames - 1).max(1));
        let y = f32::from(row % height) + 0.5 - h;
        let (inset, glass) = if asset == &KNOB {
            (26. - 19. * t, t)
        } else if asset == &HANDLE {
            (8., 0.)
        } else {
            (0., 1.)
        };
        let radius = h - inset;
        for x in 0..width {
            let x = f32::from(x) + 0.5 - w;
            let dx = x - x.clamp(h - w, w - h);
            let r = dx.hypot(y);
            let depth = radius - r;
            let coverage = (0.5 + depth / 1.5).clamp(0., 1.);
            // Blend both sides of the inner bevel continuously. A hard color
            // boundary here flickers when the radius moves by a fraction of a pixel.
            let light = ((0.55 * dx + 0.835 * y) / r.max(1.)).powi(4);
            let rim = (-depth.max(0.) / 3.6).exp();
            let highlight = 24.
                + (100. + 210. * light) * rim
                + 42. * (y / radius).powi(4)
                + 32. * light * (-depth.abs() / 15.).exp();
            let bevel = (1. - ((depth - 7.5) / 4.).powi(2)).max(0.).powi(2);
            let white = (1. - glass) * 255.;
            let reflection = glass * (1. - bevel) * highlight.min(255.);
            let shade = glass * bevel * 55. * (1. - light);
            let fill = (white + reflection + shade) * coverage;
            let shadow = ((radius + 2. - dx.hypot(y - 3.)) / 6.).clamp(0., 1.) * 64.;
            let opacity = fill + shadow * (1. - coverage);
            for (bright, dark) in [(240., 17.), (250., 34.), (255., 68.)] {
                let channel = white * 255. + bright * reflection + dark * shade;
                pixels.push((channel * coverage / opacity.max(1.)) as u8);
            }
            pixels.push(opacity as u8);
        }
    }
    pixels
}

fn tab_mask(asset: &SpriteRef) -> Mask {
    let width = asset.width * DENSITY;
    let height = asset.height * DENSITY;
    let cell = TAB_HEIGHT * DENSITY;
    let focus = height == cell;
    let half_height = f32::from(cell) / 2.;
    let half = f32::from(width) / 2.;
    let mut alpha = Vec::with_capacity(usize::from(width) * usize::from(height));
    for row in 0..height {
        let t = f32::from(row / cell) / f32::from(FRAMES - 1);
        let y = f32::from(row % cell) + 0.5 - half_height;
        let radius = half_height - (1. - t) * f32::from(DENSITY);
        for x in 0..width {
            let x = f32::from(x) + 0.5 - half;
            let dx = x - x.clamp(half_height - half, half - half_height);
            let r = dx.hypot(y);
            let depth = radius - r;
            // Focus moves to the destination immediately. Fade it out before
            // the edge so only the travelling lens has a visible contour.
            let opacity = if focus {
                36. * {
                    let t = (depth / radius).clamp(0., 1.);
                    t * t * (3. - 2. * t)
                }
            } else {
                let coverage = (0.5 + depth / 1.5).clamp(0., 1.);
                let rim = (-depth.max(0.) / 3.6).exp();
                let light = ((0.55 * dx + 0.835 * y) / r.max(1.)).powi(4);
                let sheen = (1. - y / radius) * 4.;
                let reflection = (12. + 57. * light + t * (63. + 88. * light)) * rim;
                (41. + sheen + reflection - t * 27.) * coverage
            };
            alpha.push(opacity as u8);
        }
    }
    Mask {
        width,
        height,
        alpha,
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// Bake just the translucent nine-slice surface and its narrow reflection.
fn pane_tint(asset: &ImageRef, gray_base: f32, opacity: f32) -> Vec<u8> {
    let size = asset.width * DENSITY;
    let radius = f32::from(asset.width / 2);
    let offset = |i: u16| {
        let p = (f32::from(i) + 0.5) / f32::from(DENSITY) - radius;
        p - p.clamp(0., 1.)
    };
    let mut pixels = Vec::with_capacity(usize::from(size).pow(2) * 4);
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (offset(x), offset(y));
            let r = dx.hypot(dy);
            let depth = radius - r;
            let light = ((0.55 * dx + 0.835 * dy) / r.max(1.)).powi(4);
            let rim = smooth(1. - depth / 2.3);
            let gray =
                (gray_base + (236. - gray_base) * (rim * (0.45 + 0.55 * light)).min(1.)) as u8;
            let coverage = (0.5 + depth * f32::from(DENSITY) / 1.5).clamp(0., 1.);
            let alpha = ((opacity + (255. - opacity) * rim) * coverage) as u8;
            pixels.extend([gray, gray, gray, alpha]);
        }
    }
    pixels
}
