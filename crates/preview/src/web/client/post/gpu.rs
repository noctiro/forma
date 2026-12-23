//! GL resources are owned by the active stage. No reads back from the GPU.
use std::rc::Rc;
use wasm_bindgen::JsCast;
pub(super) use web_sys::WebGl2RenderingContext as Gl;
use web_sys::{
    HtmlCanvasElement, WebGlFramebuffer, WebGlProgram, WebGlSampler, WebGlTexture,
    WebGlUniformLocation as Location,
};

pub(super) struct Gpu {
    pub gl: Gl,
    samplers: [WebGlSampler; 2],
    pool: Vec<Rc<Target>>,
    max_size: u32,
    pub max_inputs: usize,
}

impl Gpu {
    pub fn new(canvas: &HtmlCanvasElement) -> Result<Self, String> {
        let options = web_sys::WebGlContextAttributes::new();
        options.set_alpha(false);
        options.set_antialias(false);
        options.set_depth(false);
        let gl: Gl = canvas
            .get_context_with_context_options("webgl2", &options)
            .ok()
            .flatten()
            .and_then(|v| v.dyn_into().ok())
            .ok_or("WebGL 2 unavailable. Showing the original backdrop.")?;
        let limit = |parameter| {
            gl.get_parameter(parameter)
                .ok()
                .and_then(|n| n.as_f64())
                .filter(|n| *n > 0.)
                .ok_or("cannot query GPU limits")
        };
        let max_size = limit(Gl::MAX_TEXTURE_SIZE)? as u32;
        let max_inputs = limit(Gl::MAX_TEXTURE_IMAGE_UNITS)? as usize;
        let sampler = |filter| {
            let s = gl
                .create_sampler()
                .ok_or("cannot allocate texture sampler")?;
            for axis in [Gl::TEXTURE_WRAP_S, Gl::TEXTURE_WRAP_T] {
                gl.sampler_parameteri(&s, axis, Gl::CLAMP_TO_EDGE as i32);
            }
            for mode in [Gl::TEXTURE_MIN_FILTER, Gl::TEXTURE_MAG_FILTER] {
                gl.sampler_parameteri(&s, mode, filter);
            }
            Ok::<_, String>(s)
        };
        let samplers = [sampler(Gl::NEAREST as i32)?, sampler(Gl::LINEAR as i32)?];
        gl.disable(Gl::DITHER);
        Ok(Self {
            gl,
            samplers,
            pool: Vec::new(),
            max_size,
            max_inputs,
        })
    }

    pub fn bind(&self, unit: u32, target: &Target, linear: bool) {
        self.gl.active_texture(Gl::TEXTURE0 + unit);
        self.gl.bind_texture(Gl::TEXTURE_2D, Some(&target.texture));
        self.gl
            .bind_sampler(unit, Some(&self.samplers[usize::from(linear)]));
    }

    pub fn check_size(&self, size: [u32; 2]) -> Result<(), String> {
        if size.iter().any(|&s| s == 0 || s > self.max_size) {
            return Err(format!(
                "invalid texture size {size:?}, GPU limit {}",
                self.max_size
            ));
        }
        Ok(())
    }

    pub fn target(&mut self, size: [u32; 2]) -> Result<Rc<Target>, String> {
        self.check_size(size)?;
        if let Some(t) = self
            .pool
            .iter()
            .find(|t| t.size == size && Rc::strong_count(t) == 1)
        {
            t.used.set(true);
            return Ok(Rc::clone(t));
        }
        let target = Rc::new(Target::new(&self.gl, size, None)?);
        self.pool.push(Rc::clone(&target));
        Ok(target)
    }

    pub fn begin_plan(&self) {
        for t in &self.pool {
            t.used.set(false);
        }
    }

    pub fn trim(&mut self) {
        self.pool
            .retain(|t| t.used.get() || Rc::strong_count(t) > 1);
    }

    pub fn output(&self, target: Option<&Target>, [w, h]: [u32; 2]) {
        self.gl
            .bind_framebuffer(Gl::FRAMEBUFFER, target.and_then(|t| t.framebuffer.as_ref()));
        self.gl.viewport(0, 0, w as i32, h as i32);
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        for sampler in &self.samplers {
            self.gl.delete_sampler(Some(sampler));
        }
    }
}

pub(super) struct Target {
    gl: Gl,
    pub size: [u32; 2],
    used: std::cell::Cell<bool>,
    texture: WebGlTexture,
    framebuffer: Option<WebGlFramebuffer>,
}

impl Target {
    pub fn new(gl: &Gl, size: [u32; 2], pixels: Option<&[u8]>) -> Result<Self, String> {
        let [w, h] = size;
        let texture = gl.create_texture().ok_or("cannot allocate post texture")?;
        let mut result = Self {
            gl: gl.clone(),
            texture,
            size,
            used: std::cell::Cell::new(true),
            framebuffer: None,
        };
        gl.bind_texture(Gl::TEXTURE_2D, Some(&result.texture));
        gl.tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_opt_u8_array(
            Gl::TEXTURE_2D,
            0,
            Gl::RGBA8 as i32,
            w as i32,
            h as i32,
            0,
            Gl::RGBA,
            Gl::UNSIGNED_BYTE,
            pixels,
        )
        .map_err(|_| format!("cannot allocate {w} × {h} texture"))?;
        if gl.get_error() != Gl::NO_ERROR {
            return Err(format!("cannot allocate {w} × {h} texture"));
        }
        if pixels.is_none() {
            result.framebuffer = Some(
                gl.create_framebuffer()
                    .ok_or("cannot allocate framebuffer")?,
            );
            gl.bind_framebuffer(Gl::FRAMEBUFFER, result.framebuffer.as_ref());
            gl.framebuffer_texture_2d(
                Gl::FRAMEBUFFER,
                Gl::COLOR_ATTACHMENT0,
                Gl::TEXTURE_2D,
                Some(&result.texture),
                0,
            );
            if gl.check_framebuffer_status(Gl::FRAMEBUFFER) != Gl::FRAMEBUFFER_COMPLETE {
                return Err(format!("incomplete {w} × {h} framebuffer"));
            }
        }
        Ok(result)
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        self.gl.delete_framebuffer(self.framebuffer.as_ref());
        self.gl.delete_texture(Some(&self.texture));
    }
}

pub(in crate::web::client) struct Program {
    gl: Gl,
    handle: WebGlProgram,
    time: Option<Location>,
    size: Option<Location>,
    inputs: Vec<Option<Location>>,
}

impl Program {
    pub fn compile<'a>(
        gl: &Gl,
        vertex: &str,
        fragment: &str,
        names: impl Iterator<Item = &'a str>,
    ) -> Result<Self, String> {
        let handle = gl.create_program().ok_or("cannot create shader program")?;
        let mut program = Self {
            gl: gl.clone(),
            handle,
            time: None,
            size: None,
            inputs: Vec::new(),
        };
        for (kind, source) in [(Gl::VERTEX_SHADER, vertex), (Gl::FRAGMENT_SHADER, fragment)] {
            let shader = gl.create_shader(kind).ok_or("cannot create shader")?;
            gl.shader_source(&shader, source);
            gl.compile_shader(&shader);
            if gl
                .get_shader_parameter(&shader, Gl::COMPILE_STATUS)
                .as_bool()
                != Some(true)
            {
                let log = gl.get_shader_info_log(&shader);
                gl.delete_shader(Some(&shader));
                return Err(log.unwrap_or_else(|| "shader compilation failed".into()));
            }
            gl.attach_shader(&program.handle, &shader);
            gl.delete_shader(Some(&shader));
        }
        gl.link_program(&program.handle);
        if gl
            .get_program_parameter(&program.handle, Gl::LINK_STATUS)
            .as_bool()
            != Some(true)
        {
            return Err(gl
                .get_program_info_log(&program.handle)
                .unwrap_or_else(|| "shader link failed".into()));
        }
        gl.use_program(Some(&program.handle));
        program.time = program.uniform("Time");
        program.size = program.uniform("OutSize");
        for (i, name) in names.enumerate() {
            gl.uniform1i(
                program.uniform(&format!("{name}Sampler")).as_ref(),
                i as i32,
            );
            program.inputs.push(program.uniform(&format!("{name}Size")));
        }
        Ok(program)
    }

    pub fn uniform(&self, name: &str) -> Option<Location> {
        self.gl.get_uniform_location(&self.handle, name)
    }

    pub fn begin(&self, [w, h]: [u32; 2], time: f32) {
        self.gl.use_program(Some(&self.handle));
        self.gl.uniform1f(self.time.as_ref(), time);
        self.gl.uniform2f(self.size.as_ref(), w as f32, h as f32);
    }

    pub fn input(&self, i: usize, [w, h]: [u32; 2]) {
        self.gl
            .uniform2f(self.inputs[i].as_ref(), w as f32, h as f32);
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.gl.delete_program(Some(&self.handle));
    }
}
