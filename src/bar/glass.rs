use eframe::{egui, egui_glow, glow};
use glow::HasContext as _;
use std::sync::Arc;

// A single triangle covers the callback viewport without a seam across the lens.
const VERTEX: &str = r#"
out vec2 uv;
void main() {
    uv = vec2(gl_VertexID == 1 ? 2.0 : 0.0, gl_VertexID == 2 ? 2.0 : 0.0);
    gl_Position = vec4(uv * 2.0 - 1.0, 0.0, 1.0);
}
"#;

#[derive(Default)]
pub(super) struct GlassRim {
    state: Arc<egui::mutex::Mutex<State>>,
}

#[derive(Default)]
enum State {
    #[default]
    Pending,
    Ready(Pipeline),
    Unavailable,
}

impl GlassRim {
    pub(super) fn paint(
        &self,
        ui: &egui::Ui,
        frame: egui::Rect,
        pointer: Option<egui::Pos2>,
        bands: [[f32; 4]; 9],
        radius: f32,
        dust: Vec<[f32; 8]>,
    ) {
        let scale = ui.ctx().pixels_per_point();
        let margin_px = (20.0 * scale).round();
        let used_px = bands.iter().map(|band| band[3]).fold(0.0_f32, f32::max);
        let geometry_px = [scale, margin_px, used_px, radius * scale];
        let state = Arc::clone(&self.state);
        let callback = egui_glow::CallbackFn::new(move |info, painter| {
            let gl = painter.gl();
            let mut state = state.lock();
            if matches!(*state, State::Pending) {
                *state = match Pipeline::new(gl) {
                    Ok(pipeline) => State::Ready(pipeline),
                    Err(error) => {
                        eprintln!("Storage bar glass unavailable: {error}");
                        State::Unavailable
                    }
                };
            }
            if let State::Ready(pipeline) = &mut *state {
                if let Err(error) =
                    pipeline.draw(painter, info, geometry_px, pointer, &bands, &dust)
                {
                    eprintln!("Storage bar HDR rendering unavailable: {error}");
                    pipeline.destroy(gl);
                    *state = State::Unavailable;
                }
            }
        });
        ui.painter().add(egui::PaintCallback {
            rect: frame.expand(margin_px / scale),
            callback: Arc::new(callback),
        });
    }

    pub(super) fn destroy(&self, gl: &glow::Context) {
        let previous = std::mem::replace(&mut *self.state.lock(), State::Unavailable);
        if let State::Ready(pipeline) = previous {
            pipeline.destroy(gl);
        }
    }
}

struct Pipeline {
    glass: glow::Program,
    dust: glow::Program,
    bloom: glow::Program,
    vao: glow::VertexArray,
    framebuffer: glow::Framebuffer,
    backdrop: glow::Texture,
    scene: glow::Texture,
    highlights: glow::Texture,
    size: [i32; 2],
    geometry: Option<glow::UniformLocation>,
    pointer: Option<glow::UniformLocation>,
    bands: Option<glow::UniformLocation>,
    particles: Option<glow::UniformLocation>,
    viewport: Option<glow::UniformLocation>,
    extract: Option<glow::UniformLocation>,
    scale: Option<glow::UniformLocation>,
}

fn link_program(
    gl: &glow::Context,
    version: &str,
    vertex: &str,
    fragment: &str,
) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [
            (glow::VERTEX_SHADER, vertex),
            (glow::FRAGMENT_SHADER, fragment),
        ] {
            let shader = gl
                .create_shader(kind)
                .inspect_err(|_| gl.delete_program(program))?;
            gl.shader_source(shader, &format!("{version}{source}"));
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                let log = gl.get_shader_info_log(shader);
                gl.delete_shader(shader);
                gl.delete_program(program);
                return Err(log);
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_program(program);
            return Err(log);
        }
        Ok(program)
    }
}

impl Pipeline {
    fn new(gl: &glow::Context) -> Result<Self, String> {
        let version = egui_glow::ShaderVersion::get(gl);
        if !version.is_new_shader_interface() {
            return Err("GLSL 1.40 or ES 3.00 required".into());
        }
        let declaration = version.version_declaration();

        // Keep partial allocations until all three programs have linked.
        unsafe {
            let vao = gl.create_vertex_array()?;
            let framebuffer = gl
                .create_framebuffer()
                .inspect_err(|_| gl.delete_vertex_array(vao))?;
            let mut programs = Vec::with_capacity(3);
            let mut textures = Vec::with_capacity(3);
            let mut program = |vertex: &str, fragment: &str| -> Result<_, String> {
                let id = link_program(gl, declaration, vertex, fragment)?;
                programs.push(id);
                Ok(id)
            };
            let mut texture = |filter: u32| -> Result<_, String> {
                let id = gl.create_texture()?;
                textures.push(id);
                gl.bind_texture(glow::TEXTURE_2D, Some(id));
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MAG_FILTER,
                    glow::LINEAR as i32,
                );
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, filter as i32);
                for axis in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, axis, glow::CLAMP_TO_EDGE as i32);
                }
                Ok(id)
            };
            let result = (|| -> Result<Self, String> {
                let glass = program(VERTEX, include_str!("glass.frag"))?;
                let dust = program(include_str!("dust.vert"), include_str!("dust.frag"))?;
                let bloom = program(VERTEX, include_str!("bloom.frag"))?;
                gl.active_texture(glow::TEXTURE0);
                gl.use_program(Some(glass));
                gl.uniform_1_i32(gl.get_uniform_location(glass, "backdrop").as_ref(), 0);
                gl.use_program(Some(bloom));
                gl.uniform_1_i32(gl.get_uniform_location(bloom, "scene").as_ref(), 0);
                gl.uniform_1_i32(gl.get_uniform_location(bloom, "bloom").as_ref(), 1);
                gl.use_program(None);

                Ok(Self {
                    glass,
                    dust,
                    bloom,
                    vao,
                    framebuffer,
                    backdrop: texture(glow::LINEAR)?,
                    scene: texture(glow::LINEAR)?,
                    highlights: texture(glow::LINEAR_MIPMAP_LINEAR)?,
                    size: [0, 0],
                    geometry: gl.get_uniform_location(glass, "geometryPx"),
                    pointer: gl.get_uniform_location(glass, "pointerPx"),
                    bands: gl.get_uniform_location(glass, "bands[0]"),
                    particles: gl.get_uniform_location(dust, "particles[0]"),
                    viewport: gl.get_uniform_location(dust, "viewportPx"),
                    extract: gl.get_uniform_location(bloom, "extract"),
                    scale: gl.get_uniform_location(bloom, "scale"),
                })
            })();
            if result.is_err() {
                for id in programs {
                    gl.delete_program(id);
                }
                for id in textures {
                    gl.delete_texture(id);
                }
                gl.delete_framebuffer(framebuffer);
                gl.delete_vertex_array(vao);
            }
            result
        }
    }

    fn destroy(&self, gl: &glow::Context) {
        unsafe {
            for id in [self.backdrop, self.scene, self.highlights] {
                gl.delete_texture(id);
            }
            for id in [self.glass, self.dust, self.bloom] {
                gl.delete_program(id);
            }
            gl.delete_framebuffer(self.framebuffer);
            gl.delete_vertex_array(self.vao);
        }
    }

    fn attach(gl: &glow::Context, texture: glow::Texture) {
        unsafe {
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
        }
    }

    // Both render targets store linear light, including values above display white.
    fn resize(&self, gl: &glow::Context, width: i32, height: i32) -> Result<(), String> {
        for (id, w, h) in [
            (self.scene, width, height),
            (self.highlights, (width + 1) / 2, (height + 1) / 2),
        ] {
            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(id));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA16F as i32,
                    w,
                    h,
                    0,
                    glow::RGBA,
                    glow::HALF_FLOAT,
                    glow::PixelUnpackData::Slice(None),
                );
                Self::attach(gl, id);
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    return Err("incomplete floating-point framebuffer".into());
                }
            }
        }
        Ok(())
    }

    fn draw(
        &mut self,
        painter: &egui_glow::Painter,
        info: egui::PaintCallbackInfo,
        geometry_px: [f32; 4],
        pointer: Option<egui::Pos2>,
        bands: &[[f32; 4]; 9],
        dust: &[[f32; 8]],
    ) -> Result<(), String> {
        let gl = painter.gl();
        let viewport = info.viewport_in_pixels();
        let (width, height) = (viewport.width_px, viewport.height_px);
        if width <= 0 || height <= 0 {
            return Ok(());
        }
        let (x, y) = (viewport.left_px, viewport.from_bottom_px);
        let scale = info.pixels_per_point;
        let cursor = pointer
            .map(|pos| {
                let local_x = pos.x * scale - x as f32;
                let local_y = (viewport.top_px + height) as f32 - pos.y * scale;
                (local_x, local_y, 1.0)
            })
            .unwrap_or((0.0, 0.0, 0.0));

        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.backdrop));
            if self.size != [width, height] {
                gl.copy_tex_image_2d(glow::TEXTURE_2D, 0, glow::RGB, x, y, width, height, 0);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
                let result = self.resize(gl, width, height);
                gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo());
                result?;
                self.size = [width, height];
            } else {
                gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, x, y, width, height);
            }

            // egui's scissor uses window coordinates, not offscreen coordinates.
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            Self::attach(gl, self.scene);
            gl.viewport(0, 0, width, height);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.backdrop));
            gl.use_program(Some(self.glass));
            gl.uniform_4_f32_slice(self.geometry.as_ref(), &geometry_px);
            gl.uniform_4_f32_slice(self.bands.as_ref(), bands.as_flattened());
            gl.uniform_3_f32(self.pointer.as_ref(), cursor.0, cursor.1, cursor.2);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            // Sparks add energy to the same scene, even outside the lens.
            if !dust.is_empty() {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE);
                gl.use_program(Some(self.dust));
                gl.uniform_4_f32(
                    self.viewport.as_ref(),
                    width as f32,
                    height as f32,
                    scale,
                    geometry_px[1],
                );
                for batch in dust.chunks(64) {
                    gl.uniform_4_f32_slice(self.particles.as_ref(), batch.as_flattened());
                    gl.draw_arrays(glow::TRIANGLES, 0, batch.len() as i32 * 6);
                }
                gl.disable(glow::BLEND);
            }

            Self::attach(gl, self.highlights);
            gl.viewport(0, 0, (width + 1) / 2, (height + 1) / 2);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.scene));
            gl.use_program(Some(self.bloom));
            gl.uniform_1_i32(self.extract.as_ref(), 1);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            // Reuse the half-resolution mip chain for all three bloom radii.
            gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo());
            gl.viewport(x, y, width, height);
            gl.enable(glow::SCISSOR_TEST);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.highlights));
            gl.generate_mipmap(glow::TEXTURE_2D);
            gl.uniform_1_i32(self.extract.as_ref(), 0);
            gl.uniform_1_f32(self.scale.as_ref(), scale);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_vertex_array(None);
            gl.use_program(None);
            // egui_glow restores blending, program and vertex array after the callback.
        }
        Ok(())
    }
}
