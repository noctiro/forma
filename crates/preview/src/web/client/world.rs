//! A depth-tested stage shared by the live and offline workbench.
use super::{Request, Ui, post::gpu::Program};
use crate::protocol::RayGesture;
use forma_assets::models::{Alpha, Mesh, ModelCatalog, StaticModel};
use glam::{Mat4, Quat, Vec3, camera::rh::proj::opengl};
use leptos::prelude::*;
use std::collections::HashMap;
use wasm_bindgen::JsCast;
use web_sys::{HtmlCanvasElement, WebGl2RenderingContext as Gl, WebGlBuffer, WebGlTexture};
const VERT: &str = r#"#version 300 es
layout(location=0) in vec3 position;
layout(location=1) in vec3 normal;
layout(location=2) in vec2 uv;
layout(location=3) in mat4 instanceModel;
uniform bool instanced;
uniform mat4 camera,model;
uniform vec4 rect;
out vec2 coord;
out float light;
void main(){
 mat4 placement=instanced?instanceModel:model;
 gl_Position=camera*placement*vec4(position,1);
 coord=rect.xy+uv*rect.zw;
 light=.55+.45*max(0.,dot(normalize(mat3(placement)*normal),normalize(vec3(.4,.85,.6))));
}"#;
const FRAG: &str = r#"#version 300 es
precision highp float;
in vec2 coord;
in float light;
uniform vec4 tint, page;
uniform sampler2D surface;
uniform int mode;
uniform float cutoff;
out vec4 color;
void main(){
 vec4 c=tint;
 vec2 at=coord;
 if(mode==2){
   at=(coord-page.xy)/page.zw;
   if(any(lessThan(at,vec2(0.)))||any(greaterThanEqual(at,vec2(1.)))) discard;
 }
 if(mode!=0)c*=texture(surface,at);
 if(cutoff>=0. && c.a<cutoff)discard;
 if(cutoff>-1.5)c.a=1.;
 if(mode!=2)c.rgb*=light;
 color=c;
}"#;
struct Part {
    gl: Gl,
    buffer: WebGlBuffer,
    count: i32,
    texture: Option<WebGlTexture>,
    color: [f32; 4],
    alpha: Alpha,
    double_sided: bool,
}
impl Drop for Part {
    fn drop(&mut self) {
        self.gl.delete_buffer(Some(&self.buffer));
        self.gl.delete_texture(self.texture.as_ref());
    }
}
struct Instances {
    gl: Gl,
    buffer: WebGlBuffer,
    uploaded: Vec<f32>,
}
impl Drop for Instances {
    fn drop(&mut self) {
        self.gl.delete_buffer(Some(&self.buffer));
    }
}
impl Instances {
    fn bind(&mut self, matrices: &[f32]) -> Result<i32, String> {
        let gl = &self.gl;
        let count = i32::try_from(matrices.len() / 16).map_err(|_| "Instance limit exceeded")?;
        gl.bind_buffer(Gl::ARRAY_BUFFER, Some(&self.buffer));
        if self.uploaded.len() != matrices.len() {
            gl.buffer_data_with_array_buffer_view(
                Gl::ARRAY_BUFFER,
                &js_sys::Float32Array::from(matrices),
                Gl::DYNAMIC_DRAW,
            );
            if self.uploaded.capacity() / 4 > matrices.len() {
                self.uploaded = matrices.to_vec();
            } else {
                self.uploaded.clear();
                self.uploaded.extend_from_slice(matrices);
            }
        } else if let Some(first) = self.uploaded.iter().zip(matrices).position(|(a, b)| a != b) {
            let last = self
                .uploaded
                .iter()
                .zip(matrices)
                .rposition(|(a, b)| a != b)
                .unwrap_or(first);
            let offset = i32::try_from(first * 4).map_err(|_| "Instance buffer too large")?;
            let values = &matrices[first..=last];
            gl.buffer_sub_data_with_i32_and_array_buffer_view(
                Gl::ARRAY_BUFFER,
                offset,
                &js_sys::Float32Array::from(values),
            );
            self.uploaded[first..=last].copy_from_slice(values);
        }
        for col in 0..4 {
            gl.enable_vertex_attrib_array(3 + col);
            gl.vertex_attrib_pointer_with_i32(3 + col, 4, Gl::FLOAT, false, 64, (col * 16) as i32);
            gl.vertex_attrib_divisor(3 + col, 1);
        }
        Ok(count)
    }
}
struct MeshSet {
    matrices: Vec<f32>,
    instances: Option<Instances>,
    used: bool,
    parts: Vec<Part>,
}
struct Stage {
    gl: Gl,
    shader: Program,
    atlas: WebGlTexture,
    pages: Vec<(WebGlTexture, [f32; 4], Option<HtmlCanvasElement>)>,
    parts: HashMap<String, MeshSet>,
}
fn texture(gl: &Gl) -> Result<WebGlTexture, String> {
    let tex = gl
        .create_texture()
        .ok_or("World texture allocation failed")?;
    gl.bind_texture(Gl::TEXTURE_2D, Some(&tex));
    for param in [Gl::TEXTURE_MIN_FILTER, Gl::TEXTURE_MAG_FILTER] {
        gl.tex_parameteri(Gl::TEXTURE_2D, param, Gl::NEAREST as i32)
    }
    Ok(tex)
}
impl Stage {
    fn new(canvas: &HtmlCanvasElement) -> Result<Self, String> {
        let gl: Gl = canvas
            .get_context("webgl2")
            .ok()
            .flatten()
            .and_then(|c| c.dyn_into().ok())
            .ok_or("WebGL2 unavailable")?;
        let shader = Program::compile(&gl, VERT, FRAG, std::iter::empty())?;
        let atlas = texture(&gl)?;
        // WebGL validates every active sampler even for a solid-color material.
        // A model-only stage never receives a panel upload.
        gl.tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_opt_u8_array(
            Gl::TEXTURE_2D,
            0,
            Gl::RGBA as i32,
            1,
            1,
            0,
            Gl::RGBA,
            Gl::UNSIGNED_BYTE,
            None,
        )
        .map_err(|_| {
            gl.delete_texture(Some(&atlas));
            "Cannot initialize world sampler"
        })?;
        gl.enable(Gl::DEPTH_TEST);
        gl.blend_func(Gl::SRC_ALPHA, Gl::ONE_MINUS_SRC_ALPHA);
        gl.clear_color(0.075, 0.1, 0.145, 1.);
        Ok(Self {
            gl,
            shader,
            atlas,
            pages: Vec::new(),
            parts: HashMap::new(),
        })
    }
    fn upload(&self, model: &StaticModel) -> Result<Vec<Part>, String> {
        let gl = &self.gl;
        model.validate()?;
        model
            .meshes
            .iter()
            .map(|m| {
                let buffer = gl.create_buffer().ok_or("World buffer allocation failed")?;
                let mut part = Part {
                    gl: gl.clone(),
                    buffer,
                    count: m.indices.len() as i32,
                    texture: None,
                    color: m.color,
                    alpha: m.alpha,
                    double_sided: m.double_sided,
                };
                gl.bind_buffer(Gl::ARRAY_BUFFER, Some(&part.buffer));
                let vertices: Vec<_> = m
                    .indices
                    .iter()
                    .flat_map(|&i| m.vertices[i as usize])
                    .collect();
                gl.buffer_data_with_array_buffer_view(
                    Gl::ARRAY_BUFFER,
                    &js_sys::Float32Array::from(vertices.as_slice()),
                    Gl::STATIC_DRAW,
                );
                if let Some(idx) = m.texture {
                    let img = &model.textures[idx];
                    part.texture = Some(texture(gl)?);
                    gl.tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_opt_u8_array(
                        Gl::TEXTURE_2D,
                        0,
                        Gl::RGBA as i32,
                        img.size[0] as i32,
                        img.size[1] as i32,
                        0,
                        Gl::RGBA,
                        Gl::UNSIGNED_BYTE,
                        Some(&img.pixels),
                    )
                    .map_err(|_| "Cannot upload model texture")?;
                }
                if gl.get_error() != Gl::NO_ERROR {
                    return Err("Cannot upload world model".into());
                }
                Ok(part)
            })
            .collect()
    }
    fn draw(
        &mut self,
        scene: &crate::WorldScene,
        models: &ModelCatalog,
        camera: Camera,
        state: &super::data::Snapshot,
        peer: bool,
    ) -> Result<String, String> {
        let gl = &self.gl;
        gl.clear(Gl::COLOR_BUFFER_BIT | Gl::DEPTH_BUFFER_BIT);
        let shader = &self.shader;
        shader.begin([960, 540], 0.);
        {
            let tiles = super::backend::tiles(peer, state)?;
            let n = tiles.len();
            for (i, tile) in tiles.iter().enumerate() {
                if self.pages.len() == i {
                    self.pages.push((texture(gl)?, [0.; 4], None));
                }
                let (tex, rect, previous) = &mut self.pages[i];
                let [width, height] = scene.size.map(|n| n as f32);
                let r = tile.area;
                *rect = [
                    r.left as f32 / width,
                    r.top as f32 / height,
                    r.width as f32 / width,
                    r.height as f32 / height,
                ];
                if previous.as_ref() == Some(&tile.image) {
                    continue;
                }
                *previous = None;
                gl.bind_texture(Gl::TEXTURE_2D, Some(tex));
                gl.tex_image_2d_with_u32_and_u32_and_html_canvas_element(
                    Gl::TEXTURE_2D,
                    0,
                    Gl::RGBA as i32,
                    Gl::RGBA,
                    Gl::UNSIGNED_BYTE,
                    &tile.image,
                )
                .map_err(|_| "Cannot upload world panel tile")?;
                if gl.get_error() != Gl::NO_ERROR {
                    return Err("World texture upload failed".into());
                }
                *previous = Some(tile.image.clone());
            }
            for (tex, _, _) in self.pages.drain(n..) {
                gl.delete_texture(Some(&tex));
            }
        }
        let (eye, matrix, rotation) = camera.view();
        gl.uniform_matrix4fv_with_f32_array(
            shader.uniform("camera").as_ref(),
            false,
            &matrix.to_cols_array(),
        );
        let mut missing = std::collections::BTreeSet::new();
        let mut opaque = Vec::new();
        let mut blended = Vec::new();
        for mesh in self.parts.values_mut() {
            mesh.matrices.clear();
        }
        for object in &scene.objects {
            let key = if object.panel.is_some() {
                ""
            } else if models.contains_key(&object.name) {
                &object.name
            } else {
                missing.insert(object.name.as_str());
                "\0"
            };
            if let Some(mesh) = self.parts.get_mut(key) {
                mesh.used = true;
            } else {
                let parts = if let Some(model) = models.get(key) {
                    self.upload(model)?
                } else {
                    let mut m = Mesh::cuboid([0.; 3], [1.; 3], [[0., 0., 1., 1.]; 6]);
                    if key.is_empty() {
                        m.indices.truncate(6);
                        for v in &mut m.vertices {
                            v[2] = 0.;
                        }
                        m.alpha = Alpha::Mask(0.01);
                    } else {
                        m.color = [1., 0.43, 0.16, 1.]
                    }
                    self.upload(&StaticModel {
                        meshes: vec![m],
                        textures: vec![],
                    })?
                };
                self.parts.insert(
                    key.to_owned(),
                    MeshSet {
                        used: true,
                        parts,
                        matrices: Vec::new(),
                        instances: None,
                    },
                );
            }
            // Keep the held source out of the central drop ray.
            let pos = if object.captured {
                scene.drop_preview.map_or_else(
                    || eye + rotation * Vec3::new(0.55, -0.3, -1.),
                    |(p, _)| glam::DVec3::from_array(p).as_vec3(),
                ) + glam::DVec3::from_array(object.position).as_vec3()
            } else {
                glam::DVec3::from_array(object.position).as_vec3()
            };
            let rot = if object.facing != forma_runtime::world::Facing::Fixed {
                let Ok(pose) = forma_runtime::world::Transform3::new(
                    pos.as_dvec3().to_array(),
                    [0.; 3],
                    1.,
                    [0.; 3],
                )
                .and_then(|pose| object.facing.orient(pose, eye.as_dvec3().to_array())) else {
                    continue;
                };
                glam::DQuat::from_array(pose.quaternion()).as_quat()
            } else {
                glam::DQuat::from_array(object.rotation).as_quat()
            };
            let mut size = glam::DVec3::from_array(object.size).as_vec3();
            if object.panel.is_some() {
                size.z = 1.;
            }
            let matrix = Mat4::from_scale_rotation_translation(size, rot, pos);
            let mesh = self.parts.get_mut(key).ok_or("Missing world mesh")?;
            let blend = mesh.parts.iter().any(|p| matches!(p.alpha, Alpha::Blend));
            let batch = !blend
                && !object.captured
                && object.panel.is_none()
                && object.facing == forma_runtime::world::Facing::Fixed;
            let entry = (eye.distance_squared(pos), key, object, matrix, batch);
            if blend {
                blended.push(entry);
            }
            if batch {
                mesh.matrices.extend_from_slice(&matrix.to_cols_array());
                if mesh.matrices.len() > 16 {
                    continue;
                }
            }
            if !blend || mesh.parts.iter().any(|p| !matches!(p.alpha, Alpha::Blend)) {
                opaque.push(entry);
            }
        }
        self.parts.retain(|_, mesh| {
            // A large batch may shrink to a single object for the rest of the session.
            if mesh.matrices.len() <= 16 {
                mesh.instances = None;
            }
            if mesh.matrices.capacity() / 4 > mesh.matrices.len().max(16) {
                mesh.matrices.shrink_to_fit();
            }
            std::mem::take(&mut mesh.used)
        });
        blended.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (transparent, objects) in [(false, opaque), (true, blended)] {
            gl.depth_mask(!transparent);
            if transparent {
                gl.enable(Gl::BLEND)
            } else {
                gl.disable(Gl::BLEND)
            }
            for (_, key, object, matrix, batch) in objects {
                let mesh = self.parts.get_mut(key).ok_or("Missing world mesh")?;
                let count = if batch && mesh.matrices.len() > 16 {
                    if mesh.instances.is_none() {
                        mesh.instances = Some(Instances {
                            gl: gl.clone(),
                            buffer: gl
                                .create_buffer()
                                .ok_or("Instance buffer allocation failed")?,
                            uploaded: Vec::new(),
                        });
                    }
                    mesh.instances
                        .as_mut()
                        .ok_or("Missing instance buffer")?
                        .bind(&mesh.matrices)?
                } else {
                    1
                };
                gl.uniform1i(shader.uniform("instanced").as_ref(), i32::from(count > 1));
                gl.uniform_matrix4fv_with_f32_array(
                    shader.uniform("model").as_ref(),
                    false,
                    &matrix.to_cols_array(),
                );
                let rect = object.panel.map_or([0., 0., 1., 1.], |[x, y, w, h]| {
                    let [a, b] = scene.size.map(|n| n as f32);
                    [x as f32 / a, y as f32 / b, w as f32 / a, h as f32 / b]
                });
                gl.uniform4fv_with_f32_array(shader.uniform("rect").as_ref(), &rect);
                for part in &mesh.parts {
                    if matches!(part.alpha, Alpha::Blend) != transparent {
                        continue;
                    }
                    if part.double_sided {
                        gl.disable(Gl::CULL_FACE)
                    } else {
                        gl.enable(Gl::CULL_FACE)
                    }
                    gl.bind_buffer(Gl::ARRAY_BUFFER, Some(&part.buffer));
                    for (i, n, offset) in [(0, 3, 0), (1, 3, 12), (2, 2, 24)] {
                        gl.enable_vertex_attrib_array(i);
                        gl.vertex_attrib_pointer_with_i32(i, n, Gl::FLOAT, false, 32, offset);
                    }
                    gl.bind_texture(
                        Gl::TEXTURE_2D,
                        Some(part.texture.as_ref().unwrap_or(&self.atlas)),
                    );
                    gl.uniform1i(
                        shader.uniform("mode").as_ref(),
                        if object.panel.is_some() {
                            2
                        } else {
                            i32::from(part.texture.is_some())
                        },
                    );
                    let tint = match scene.drop_preview.filter(|_| object.captured) {
                        Some((_, true)) => [0.45, 1., 0.55, 1.],
                        Some((_, false)) => [1., 0.45, 0.45, 1.],
                        None => part.color,
                    };
                    gl.uniform4fv_with_f32_array(shader.uniform("tint").as_ref(), &tint);
                    gl.uniform1f(
                        shader.uniform("cutoff").as_ref(),
                        match part.alpha {
                            Alpha::Opaque => -1.,
                            Alpha::Mask(t) => t,
                            Alpha::Blend => -2.,
                        },
                    );
                    if object.panel.is_some() {
                        for (tex, page, _) in &self.pages {
                            if (0..2).any(|i| {
                                page[i] + page[i + 2] <= rect[i] || rect[i] + rect[i + 2] <= page[i]
                            }) {
                                continue;
                            }
                            gl.uniform4fv_with_f32_array(shader.uniform("page").as_ref(), page);
                            gl.bind_texture(Gl::TEXTURE_2D, Some(tex));
                            gl.draw_arrays(Gl::TRIANGLES, 0, part.count);
                        }
                    } else if count > 1 {
                        gl.draw_arrays_instanced(Gl::TRIANGLES, 0, part.count, count);
                    } else {
                        gl.draw_arrays(Gl::TRIANGLES, 0, part.count);
                    }
                }
                if count > 1 {
                    for i in 3..7 {
                        gl.disable_vertex_attrib_array(i);
                        gl.vertex_attrib_divisor(i, 0);
                    }
                }
            }
        }
        gl.depth_mask(true);
        Ok(if missing.is_empty() {
            String::new()
        } else {
            format!(
                "Missing models · {}",
                missing.into_iter().collect::<Vec<_>>().join(", ")
            )
        })
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        for (tex, _, _) in &self.pages {
            self.gl.delete_texture(Some(tex));
        }
        self.gl.delete_texture(Some(&self.atlas));
    }
}
#[derive(Clone, Copy)]
pub(super) struct Camera {
    center: Vec3,
    basis: Quat,
    yaw: f32,
    pitch: f32,
    distance: f32,
    first: bool,
}
impl Camera {
    fn view(self) -> (Vec3, Mat4, Quat) {
        let rot = self.basis * Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch);
        let eye = self.center
            + if self.first {
                self.basis * Vec3::Z * self.distance
            } else {
                rot * Vec3::Z * self.distance
            };
        let matrix = opengl::perspective(0.8, 16. / 9., 0.01, 1024.)
            * Mat4::from_rotation_translation(rot, eye).inverse();
        (eye, matrix, rot)
    }
}
#[component]
pub(super) fn WorldCanvas(ui: Ui, #[prop(optional)] peer: bool) -> impl IntoView {
    let canvas = NodeRef::<leptos::html::Canvas>::new();
    let initial = Camera {
        center: Vec3::ZERO,
        basis: Quat::IDENTITY,
        yaw: 0.,
        pitch: 0.,
        distance: 4.,
        first: false,
    };
    let camera = RwSignal::new(initial);
    let mut window = None;
    let status = RwSignal::new(String::new());
    let mut stage = None;
    Effect::new(move |_| {
        let snapshot = ui.snapshot.get();
        let Some(state) = (if peer {
            snapshot.peer.as_deref()
        } else {
            Some(&*snapshot)
        }) else {
            stage = None;
            window = None;
            return;
        };
        let Some(scene) = state.world.as_ref() else {
            stage = None;
            return;
        };
        let Some(element) = canvas.get() else { return };
        if !ui.delivery.get().ready() {
            return;
        }
        let current = (state.connection, state.mount);
        if window != Some(current) {
            stage = None;
            window = Some(current);
            let mut fit = initial;
            if let [panel] = scene.objects.as_slice()
                && panel.panel.is_some()
            {
                let [width, height, _] = panel.size;
                fit.center = glam::DVec3::from_array(panel.position).as_vec3();
                fit.basis = glam::DQuat::from_array(panel.rotation).as_quat();
                let extent = height.max(width * 9. / 16.);
                fit.distance = (extent as f32 / (1.6 * 0.4_f32.tan())).clamp(0.15, 256.);
            }
            camera.set(ui.cameras.with_value(|cache| {
                cache
                    .get(&(state.player, state.entry))
                    .filter(|(connection, _)| *connection == state.connection)
                    .map_or(fit, |(_, pose)| *pose)
            }));
        }
        let pose = camera.get();
        if !peer {
            ui.cameras
                .write_value()
                .insert((state.player, state.entry), (state.connection, pose));
        }
        let result = (|| {
            if stage.is_none() {
                stage = Some(Stage::new(&element)?)
            }
            let renderer = stage.as_mut().ok_or("Missing world renderer")?;
            ui.info
                .with_value(|i| renderer.draw(scene, &i.models, pose, state, peer))
        })();
        status.set(result.unwrap_or_else(|e: String| e));
    });
    let send_ray = move |px: i32, py: i32, gesture| {
        let Some(canvas) = canvas.get_untracked() else {
            return;
        };
        let r = canvas.get_bounding_client_rect();
        // Closing the world can trigger pointerleave after the element has
        // already lost its layout box. It no longer owns input.
        if peer
            || r.width() <= 0.
            || r.height() <= 0.
            || !ui.snapshot.with_untracked(|s| s.world.is_some())
        {
            return;
        }
        let x = 2. * (f64::from(px) - r.left()) / r.width() - 1.;
        let y = 1. - 2. * (f64::from(py) - r.top()) / r.height();
        let (eye, matrix, _) = camera.get_untracked().view();
        let direction = matrix
            .inverse()
            .project_point3(Vec3::new(x as f32, y as f32, 0.))
            - eye;
        ui.input(Request::WorldRay {
            gesture,
            generation: ui.snapshot.with_untracked(|s| s.generation),
            origin: eye.as_dvec3().to_array(),
            direction: direction.as_dvec3().to_array(),
        });
    };
    let drag = RwSignal::new(None::<[i32; 2]>);
    view! {
      <div hidden=move ||ui.snapshot.with(|s| if peer {s.peer.as_ref().is_none_or(|p|p.world.is_none())} else {s.world.is_none()})||ui.delivery.get().isolated()>
       <canvas node_ref=canvas width="960" height="540" style="width:100%;display:block;touch-action:none;cursor:crosshair"
       on:contextmenu=move |e|e.prevent_default()
       on:wheel=move |e|{
           e.prevent_default();
           if !e.ctrl_key() && ui.snapshot.with_untracked(|s| s.frame.as_ref().is_some_and(|f| !f.scroll_regions.is_empty())) {
               send_ray(e.client_x(),e.client_y(),RayGesture::Scroll(super::canvas::wheel_delta(&e)));
           }else{
               camera.update(|c|c.distance=(c.distance*(e.delta_y() as f32*0.001).exp()).clamp(0.15,256.));
           }
       }
       on:pointerdown=move |e|{drag.set(Some([e.client_x(),e.client_y()]));}
       on:pointermove=move |e|{
           if e.buttons()==0 && !peer {
               send_ray(e.client_x(),e.client_y(),RayGesture::Hover);
           }else if e.buttons()!=0&&drag.get_untracked().is_some(){
               camera.update(|c|{c.yaw-=e.movement_x() as f32*0.007;c.pitch=(c.pitch-e.movement_y() as f32*0.007).clamp(-1.53,1.53);});
           }
       }
       on:pointerleave=move |e|{if !peer {send_ray(e.client_x(),e.client_y(),RayGesture::Leave);}}
       on:pointercancel=move |_|drag.set(None)
       on:pointerup=move |e|{
           let Some([x,y])=drag.get_untracked() else{return};
           drag.set(None);
           if x.abs_diff(e.client_x())+y.abs_diff(e.client_y())>4{return}
           let gesture=match e.button(){
               0 if e.ctrl_key()=>RayGesture::Inspect,
               0 if e.shift_key()=>RayGesture::ShiftPress,
               0=>RayGesture::Press,
               2=>RayGesture::Secondary{shift:e.shift_key()},
               _=>return,
           };
           send_ray(e.client_x(),e.client_y(),gesture);
       }></canvas>
       <button hidden=peer on:click=move |_|camera.update(|c|c.first = !c.first)>{move ||if camera.get().first{"First person"}else{"Orbit"}}</button>
       <span>{move ||status.get()}</span>
      </div>
    }
}
