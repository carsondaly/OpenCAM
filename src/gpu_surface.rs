use std::sync::{Arc, Mutex};

use eframe::{egui, egui_glow, glow};
use glow::HasContext;

pub struct GpuSurface(Mutex<Resources>);

struct Resources {
    program: glow::Program,
    view: glow::UniformLocation,
    vao: glow::VertexArray,
    buffers: std::collections::HashMap<u64, glow::Buffer>,
}

impl GpuSurface {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let prefix = if gl.version().is_embedded {
                "#version 300 es\nprecision highp float;\n"
            } else {
                "#version 330 core\n"
            };
            let vertex = compile(
                gl,
                glow::VERTEX_SHADER,
                prefix,
                "
                layout(location = 0) in vec3 position;
                layout(location = 1) in vec3 normal;
                uniform mat4 view;
                out vec3 shade_normal;
                void main() {
                    gl_Position = view * vec4(position, 1.0);
                    shade_normal = mat3(view) * normal;
                }",
            )?;
            let fragment = match compile(
                gl,
                glow::FRAGMENT_SHADER,
                prefix,
                "
                in vec3 shade_normal;
                uniform mat4 view;
                out vec4 color;
                void main() {
                    vec3 scale = vec3(length(vec3(view[0].x,view[1].x,view[2].x)),
                        length(vec3(view[0].y,view[1].y,view[2].y)),
                        length(vec3(view[0].z,view[1].z,view[2].z)));
                    vec3 n = shade_normal / scale;
                    float diffuse = max(dot(normalize(n), vec3(0.22, 0.42, -0.88)), 0.0);
                    color = vec4(vec3(0.61, 0.74, 0.84) * (0.55 + 0.45 * diffuse), 1.0);
                }",
            ) {
                Ok(shader) => shader,
                Err(error) => {
                    gl.delete_shader(vertex);
                    return Err(error);
                }
            };
            let program = gl.create_program();
            if let Ok(program) = program {
                gl.attach_shader(program, vertex);
                gl.attach_shader(program, fragment);
                gl.link_program(program);
            }
            gl.delete_shader(vertex);
            gl.delete_shader(fragment);
            let program = program?;
            let Some(view) = gl
                .get_uniform_location(program, "view")
                .filter(|_| gl.get_program_link_status(program))
            else {
                let error = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(error);
            };
            let vao = gl
                .create_vertex_array()
                .inspect_err(|_| gl.delete_program(program))?;
            Ok(Self(Mutex::new(Resources {
                program,
                view,
                vao,
                buffers: Default::default(),
            })))
        }
    }

    pub fn draw(
        self: &Arc<Self>,
        painter: &egui::Painter,
        rect: egui::Rect,
        draws: Vec<([f32; 16], u64, Arc<Vec<f32>>)>,
    ) {
        let gpu = Arc::clone(self);
        painter.add(egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_, painter| {
                let gl = painter.gl();
                let mut resources = gpu.0.lock().unwrap();
                unsafe {
                    gl.use_program(Some(resources.program));
                    gl.bind_vertex_array(Some(resources.vao));
                    resources.buffers.retain(|id, buffer| {
                        let keep = draws.iter().any(|(_, draw_id, _)| draw_id == id);
                        if !keep {
                            gl.delete_buffer(*buffer);
                        }
                        keep
                    });
                    gl.depth_mask(true);
                    gl.clear_depth_f32(1.0);
                    gl.clear(glow::DEPTH_BUFFER_BIT);
                    gl.enable(glow::DEPTH_TEST);
                    gl.depth_func(glow::LESS);
                    gl.disable(glow::CULL_FACE);
                    for (view, model_id, vertices) in &draws {
                        if let std::collections::hash_map::Entry::Vacant(entry) =
                            resources.buffers.entry(*model_id)
                        {
                            let Ok(buffer) = gl.create_buffer() else {
                                continue;
                            };
                            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
                            let bytes = std::slice::from_raw_parts(
                                vertices.as_ptr().cast::<u8>(),
                                vertices.len() * std::mem::size_of::<f32>(),
                            );
                            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);
                            entry.insert(buffer);
                        }
                        gl.bind_buffer(glow::ARRAY_BUFFER, Some(resources.buffers[model_id]));
                        gl.enable_vertex_attrib_array(0);
                        gl.enable_vertex_attrib_array(1);
                        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, 24, 0);
                        gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, 24, 12);
                        gl.uniform_matrix_4_f32_slice(Some(&resources.view), false, view);
                        gl.draw_arrays(glow::TRIANGLES, 0, (vertices.len() / 6) as i32);
                    }
                    gl.disable(glow::DEPTH_TEST);
                    gl.bind_vertex_array(None);
                }
            })),
        });
    }

    pub fn destroy(&self, gl: &glow::Context) {
        let resources = self.0.lock().unwrap();
        unsafe {
            for &buffer in resources.buffers.values() {
                gl.delete_buffer(buffer);
            }
            gl.delete_vertex_array(resources.vao);
            gl.delete_program(resources.program);
        }
    }
}

unsafe fn compile(
    gl: &glow::Context,
    kind: u32,
    prefix: &str,
    source: &str,
) -> Result<glow::Shader, String> {
    let shader = gl.create_shader(kind)?;
    gl.shader_source(shader, &format!("{prefix}{source}"));
    gl.compile_shader(shader);
    if gl.get_shader_compile_status(shader) {
        return Ok(shader);
    }
    let error = gl.get_shader_info_log(shader);
    gl.delete_shader(shader);
    Err(error)
}
