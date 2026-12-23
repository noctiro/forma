//! Static geometry for browser presentations. Positions are measured in blocks.
use serde::{Deserialize, Serialize};
#[cfg(all(feature = "pack", not(target_arch = "wasm32")))]
mod glb;

/// Public preview models indexed by their resource identifier.
pub type ModelCatalog = std::collections::BTreeMap<String, std::sync::Arc<StaticModel>>;

/// A decoded material texture with tightly packed sRGB pixels.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Texture {
    /// Width and height in pixels.
    pub size: [u32; 2],
    /// Four bytes per pixel in RGBA order.
    pub pixels: Vec<u8>,
}
/// Base-color alpha interpretation.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Alpha {
    /// Ignore alpha.
    Opaque,
    /// Discard fragments below the supplied threshold.
    Mask(f32),
    /// Composite using straight alpha.
    Blend,
}
/// One triangle draw call, with counterclockwise front faces.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mesh {
    /// Position, normal and UV0, packed for upload.
    pub vertices: Vec<[f32; 8]>,
    /// Triangle indices.
    pub indices: Vec<u32>,
    /// Linear base color.
    pub color: [f32; 4],
    /// Index in the model texture table.
    pub texture: Option<usize>,
    /// Front and back faces are visible.
    pub double_sided: bool,
    /// Transparency policy.
    pub alpha: Alpha,
}
/// Model data shared by live and offline preview resources.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StaticModel {
    /// Draw calls in source order.
    pub meshes: Vec<Mesh>,
    /// Decoded images shared by the meshes.
    pub textures: Vec<Texture>,
}
impl StaticModel {
    /// Check all data before upload or export.
    /// # Errors
    /// Rejects invalid attributes, material references, image sizes and topology.
    pub fn validate(&self) -> Result<(), String> {
        if self.meshes.is_empty() {
            return Err("empty model".into());
        }
        for t in &self.textures {
            let [w, h] = t.size;
            if w == 0 || h == 0 || w > 4096 || h > 4096 || t.pixels.len() != (w * h * 4) as usize {
                return Err("invalid texture dimensions".into());
            }
        }
        for (i, m) in self.meshes.iter().enumerate() {
            if m.indices.is_empty()
                || !m.indices.len().is_multiple_of(3)
                || m.indices.iter().any(|&i| i as usize >= m.vertices.len())
                || m.texture.is_some_and(|t| t >= self.textures.len())
                || !m.color.iter().all(|v| (0.0..=1.0).contains(v))
                || matches!(m.alpha,Alpha::Mask(v) if !v.is_finite()||v<0.)
                || m.vertices
                    .iter()
                    .any(|v| !v.iter().all(|x| x.is_finite()) || v[3..6] == [0.; 3])
            {
                return Err(format!("invalid mesh {i}"));
            }
        }
        Ok(())
    }
}

impl Mesh {
    /// Create a box with per-face [left, top, right, bottom] UV rectangles.
    /// Face order is +Z, -Z, +X, -X, +Y, -Y.
    pub fn cuboid(center: [f32; 3], size: [f32; 3], uv: [[f32; 4]; 6]) -> Self {
        let mut vertices = Vec::with_capacity(24);
        let mut indices = Vec::with_capacity(36);
        for ((axis, sign), [l, t, r, b]) in
            [(2, 1.), (2, -1.), (0, 1.), (0, -1.), (1, 1.), (1, -1.)]
                .into_iter()
                .zip(uv)
        {
            let start = vertices.len() as u32;
            let h = (axis + 1) % 3;
            let v = (axis + 2) % 3;
            for (u, w, s, t) in [
                (-0.5, -0.5, l, b),
                (0.5, -0.5, r, b),
                (0.5, 0.5, r, t),
                (-0.5, 0.5, l, t),
            ] {
                let mut p = center;
                p[axis] += size[axis] * sign * 0.5;
                p[h] += size[h] * u * sign;
                p[v] += size[v] * w;
                let mut n = [0.; 3];
                n[axis] = sign;
                vertices.push([p[0], p[1], p[2], n[0], n[1], n[2], s, t]);
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| i + start));
        }
        Self {
            vertices,
            indices,
            color: [1.; 4],
            texture: None,
            double_sided: false,
            alpha: Alpha::Opaque,
        }
    }
}
