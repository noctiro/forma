use super::*;
use glam::{Mat3, Mat4, Vec3};
use gltf::{
    Gltf,
    accessor::{DataType, Dimensions},
    mesh::{Mode, Semantic},
};
use std::io::Cursor;
const LIMIT: usize = 128 * 1024 * 1024;

fn reserve(left: &mut usize, bytes: usize) -> Result<(), String> {
    *left = left
        .checked_sub(bytes)
        .ok_or("GLB exceeds 128 MiB decoded limit")?;
    Ok(())
}

impl StaticModel {
    /// Bake the default scene of a self-contained binary glTF 2.0 file.
    /// # Errors
    /// Rejects external files, animation, skins, morphs, unsupported attributes
    /// and malformed or oversized data. No URL or filesystem lookup occurs.
    pub fn from_glb(data: &[u8]) -> Result<Self, String> {
        if data.len() > LIMIT
            || !data.starts_with(b"glTF")
            || data.get(8..12) != Some(&(data.len() as u32).to_le_bytes()[..])
        {
            return Err("expected a GLB of at most 128 MiB".into());
        }
        let file = Gltf::from_slice(data).map_err(|e| e.to_string())?;
        let bin = file.blob.as_deref().ok_or("missing GLB buffer")?;
        if file.buffers().len() != 1
            || file
                .buffers()
                .any(|b| !matches!(b.source(), gltf::buffer::Source::Bin) || b.length() > bin.len())
            || file.animations().len() != 0
            || file.skins().len() != 0
            || file.extensions_required().next().is_some()
            || file
                .meshes()
                .any(|m| m.primitives().any(|p| p.morph_targets().next().is_some()))
        {
            return Err("expected uncompressed static geometry with one embedded buffer".into());
        }
        for v in file.views() {
            if v.offset()
                .checked_add(v.length())
                .is_none_or(|end| end > bin.len())
            {
                return Err("out-of-range GLB buffer view".into());
            }
        }
        for a in file.accessors() {
            let v = a.view().ok_or("missing accessor view")?;
            let stride = v.stride().unwrap_or_else(|| a.size());
            if a.sparse().is_some()
                || a.count() == 0
                || stride < a.size()
                || a.offset().checked_add(a.size()).is_none_or(|start| {
                    start > v.length() || a.count() - 1 > (v.length() - start) / stride
                })
            {
                return Err(format!("invalid or sparse accessor {}", a.index()));
            }
        }
        let mut model = Self::default();
        let mut left = LIMIT;
        for image in file.images() {
            let gltf::image::Source::View { view, mime_type } = image.source() else {
                return Err("external texture".into());
            };
            let format = match mime_type {
                "image/png" => image::ImageFormat::Png,
                "image/jpeg" => image::ImageFormat::Jpeg,
                _ => return Err("expected PNG or JPEG".into()),
            };
            let bytes = &bin[view.offset()..][..view.length()];
            let reader = || image::ImageReader::with_format(Cursor::new(bytes), format);
            let (w, h) = reader().into_dimensions().map_err(|e| e.to_string())?;
            if w == 0 || h == 0 || w > 4096 || h > 4096 {
                return Err("invalid GLB texture dimensions".into());
            }
            reserve(&mut left, (w * h * 4) as usize)?;
            let mut decoder = reader();
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(LIMIT as u64);
            decoder.limits(limits);
            let pixels = decoder
                .decode()
                .map_err(|e| e.to_string())?
                .into_rgba8()
                .into_raw();
            model.textures.push(Texture {
                size: [w, h],
                pixels,
            });
        }
        let scene = file
            .default_scene()
            .or_else(|| file.scenes().next())
            .ok_or("missing GLB scene")?;
        let mut seen = vec![false; file.nodes().len()];
        let mut stack: Vec<_> = scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect();
        while let Some((node, parent)) = stack.pop() {
            if std::mem::replace(&mut seen[node.index()], true) {
                return Err("repeated node or cyclic scene".into());
            }
            let transform = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
            if !transform.is_finite() {
                return Err("invalid node transform".into());
            }
            let inverse = transform.try_inverse().ok_or("invalid node transform")?;
            stack.extend(node.children().map(|child| (child, transform)));
            if let Some(mesh) = node.mesh() {
                let mesh_transform = MeshTransform {
                    position: transform,
                    normal: Mat3::from_mat4(inverse).transpose(),
                    mirrored: transform.determinant() < 0.,
                };
                for primitive in mesh.primitives() {
                    let part = bake(&primitive, &mesh_transform, bin, &mut left).map_err(|e| {
                        format!("mesh {} primitive {}: {e}", mesh.index(), primitive.index())
                    })?;
                    model.meshes.push(part);
                }
            }
        }
        model.validate()?;
        Ok(model)
    }
}

struct MeshTransform {
    position: Mat4,
    normal: Mat3,
    mirrored: bool,
}

fn bake(
    p: &gltf::Primitive<'_>,
    transform: &MeshTransform,
    bin: &[u8],
    left: &mut usize,
) -> Result<Mesh, String> {
    if p.mode() != Mode::Triangles {
        return Err("expected triangles".into());
    }
    let count = p
        .get(&Semantic::Positions)
        .ok_or("missing positions")?
        .count();
    for (kind, a) in p.attributes() {
        if a.count() != count
            || !match kind {
                Semantic::Positions | Semantic::Normals => {
                    a.data_type() == DataType::F32 && a.dimensions() == Dimensions::Vec3
                }
                Semantic::TexCoords(0) => {
                    matches!(a.data_type(), DataType::U8 | DataType::U16 | DataType::F32)
                        && a.dimensions() == Dimensions::Vec2
                }
                _ => true,
            }
        {
            return Err("unsupported vertex attribute format".into());
        }
    }
    if p.indices().is_some_and(|a| {
        a.dimensions() != Dimensions::Scalar
            || !matches!(a.data_type(), DataType::U8 | DataType::U16 | DataType::U32)
    }) {
        return Err("invalid index accessor".into());
    }
    let length = p.indices().map_or(count, |a| a.count());
    reserve(left, count.saturating_mul(32))?;
    reserve(left, length.saturating_mul(4))?;
    let reader = p.reader(|_| Some(bin));
    let mut vertices: Vec<_> = reader
        .read_positions()
        .ok_or("invalid positions")?
        .map(|v| {
            let [x, y, z] = transform
                .position
                .transform_point3(Vec3::from(v))
                .to_array();
            [x, y, z, 0., 0., 0., 0., 0.]
        })
        .collect();
    let mut indices: Vec<u32> = if p.indices().is_some() {
        reader
            .read_indices()
            .ok_or("invalid indices")?
            .into_u32()
            .collect()
    } else {
        (0..count as u32).collect()
    };
    if vertices.len() != count
        || indices.len() != length
        || !length.is_multiple_of(3)
        || indices.iter().any(|&i| i as usize >= count)
    {
        return Err("invalid triangle list".into());
    }
    let normals = reader.read_normals();
    for tri in indices.as_chunks_mut::<3>().0 {
        if transform.mirrored {
            tri.swap(1, 2)
        }
        if normals.is_none() {
            let point = |i: u32| Vec3::from_slice(&vertices[i as usize]);
            let a = point(tri[0]);
            let normal = (point(tri[1]) - a).cross(point(tri[2]) - a);
            for &i in tri.iter() {
                let n = &mut vertices[i as usize][3..6];
                n.copy_from_slice(&(Vec3::from_slice(n) + normal).to_array());
            }
        }
    }
    if let Some(normals) = normals {
        for (v, n) in vertices.iter_mut().zip(normals) {
            v[3..6].copy_from_slice(&(transform.normal * Vec3::from(n)).to_array());
        }
    }
    for v in &mut vertices {
        let n = Vec3::from_slice(&v[3..])
            .try_normalize()
            .ok_or("invalid vertex normal")?;
        v[3..6].copy_from_slice(&n.to_array());
    }
    let mat = p.material();
    let pbr = mat.pbr_metallic_roughness();
    let texture = if let Some(info) = pbr.base_color_texture() {
        if info.tex_coord() != 0 {
            return Err("only UV0 supported".into());
        }
        for (v, uv) in vertices
            .iter_mut()
            .zip(reader.read_tex_coords(0).ok_or("missing UV0")?.into_f32())
        {
            v[6..].copy_from_slice(&uv)
        }
        Some(info.texture().source().index())
    } else {
        None
    };
    let alpha = match mat.alpha_mode() {
        gltf::material::AlphaMode::Opaque => Alpha::Opaque,
        gltf::material::AlphaMode::Blend => Alpha::Blend,
        gltf::material::AlphaMode::Mask => Alpha::Mask(mat.alpha_cutoff().unwrap_or(0.5)),
    };
    Ok(Mesh {
        vertices,
        indices,
        texture,
        color: pbr.base_color_factor(),
        double_sided: mat.double_sided(),
        alpha,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(index: u8, scale: [f32; 3], normal: Option<[f32; 3]>) -> Vec<u8> {
        let mut bin: Vec<_> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        bin.extend([0, 1, index, 0]);
        bin.extend([0; 24]);
        let mut bytes = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let png = bytes.into_inner();
        bin.extend(&png);
        let mut root = serde_json::json!({
          "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
          "nodes":[{"translation":[2,0,0],"children":[1]},{"scale":scale,"mesh":0}],
          "meshes":[{"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":2},"indices":1,"material":0}]}],
          "materials":[{"alphaMode":"MASK","doubleSided":true,"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}],
          "textures":[{"source":0}],"images":[{"bufferView":3,"mimeType":"image/png"}],
          "buffers":[{"byteLength":bin.len()}],
          "bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":3},{"buffer":0,"byteOffset":40,"byteLength":24},{"buffer":0,"byteOffset":64,"byteLength":png.len()}],
          "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
          {"bufferView":1,"componentType":5121,"count":3,"type":"SCALAR"},
          {"bufferView":2,"componentType":5126,"count":3,"type":"VEC2"}]
        });
        if let Some(normal) = normal {
            // Rotate X to Y, Y to Z and Z to X after scaling. A diagonal
            // transform alone cannot distinguish inverse from inverse transpose.
            root["nodes"][1]["rotation"] = serde_json::json!([0.5, 0.5, 0.5, 0.5]);
            bin.resize(bin.len().next_multiple_of(4), 0);
            let offset = bin.len();
            for _ in 0..3 {
                bin.extend(normal.into_iter().flat_map(f32::to_le_bytes));
            }
            root["buffers"][0]["byteLength"] = bin.len().into();
            root["bufferViews"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                    "buffer":0,"byteOffset":offset,"byteLength":36
                }));
            root["accessors"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                    "bufferView":4,"componentType":5126,"count":3,"type":"VEC3"
                }));
            root["meshes"][0]["primitives"][0]["attributes"]["NORMAL"] = 3.into();
        }
        let mut json = serde_json::to_vec(&root).unwrap();
        json.resize(json.len().next_multiple_of(4), b' ');
        bin.resize(bin.len().next_multiple_of(4), 0);
        let mut bytes = b"glTF".to_vec();
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(((28 + json.len() + bin.len()) as u32).to_le_bytes());
        for (name, data) in [(b"JSON", json), (b"BIN\0", bin)] {
            bytes.extend((data.len() as u32).to_le_bytes());
            bytes.extend(name);
            bytes.extend(data);
        }
        bytes
    }

    #[test]
    fn baked_mirror_preserves_winding_and_texture() {
        let model = StaticModel::from_glb(&fixture(2, [-2., 1., 1.], None)).unwrap();
        let mesh = &model.meshes[0];
        assert_eq!(mesh.indices, [0, 2, 1]);
        assert_eq!(mesh.vertices[0], [2., 0., 0., 0., 0., 1., 0., 0.]);
        assert_eq!(mesh.vertices[1][0], 0.);
        assert_eq!(model.textures[mesh.texture.unwrap()].pixels, [1, 2, 3, 255]);
        assert!(mesh.double_sided && matches!(mesh.alpha, Alpha::Mask(0.5)));
    }

    #[test]
    fn supplied_normals_use_inverse_transpose_and_ignore_translation() {
        let bytes = fixture(2, [-2., 1., 1.], Some([0.6, 0.8, 0.]));
        let model = StaticModel::from_glb(&bytes).unwrap();
        let expected = Vec3::new(0., -0.3, 0.8).normalize();
        for vertex in &model.meshes[0].vertices {
            assert!(Vec3::from_slice(&vertex[3..]).abs_diff_eq(expected, 1e-6));
        }
    }

    #[test]
    fn singular_node_is_rejected_even_without_supplied_normals() {
        let bytes = fixture(2, [1., 0., 1.], None);
        assert_eq!(
            StaticModel::from_glb(&bytes).unwrap_err(),
            "invalid node transform"
        );
    }

    #[test]
    fn bad_index_and_truncated_files_fail() {
        let bytes = fixture(3, [-2., 1., 1.], None);
        for end in 0..=bytes.len() {
            assert!(StaticModel::from_glb(&bytes[..end]).is_err());
        }
        assert!(StaticModel::from_glb(b"glTF\x02\0\0\0\0\0\0\0").is_err());
    }
}
