use std::sync::{Arc, Mutex};

use eframe::egui_glow::{self, glow};
use glow::HasContext as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum YuvColorSpace {
    #[default]
    Bt601Limited,
    Bt709Limited,
}

impl YuvColorSpace {
    /// Column-major 3x3 GLSL matrix for converting limited-range `(Y - 16/255, U - 128/255, V - 128/255)`
    /// to sRGB `[0..1]`.
    pub const fn gl_matrix_col_major(self) -> [f32; 9] {
        match self {
            Self::Bt601Limited => [
                1.164_383_6,
                1.164_383_6,
                1.164_383_6, // col 0 (Y)
                0.0,
                -0.391_762_3,
                2.017_232_1, // col 1 (U)
                1.596_026_8,
                -0.812_967_6,
                0.0, // col 2 (V)
            ],
            Self::Bt709Limited => [
                1.164_383_6,
                1.164_383_6,
                1.164_383_6, // col 0 (Y)
                0.0,
                -0.213_248_6,
                2.112_401_8, // col 1 (U)
                1.792_741_1,
                -0.532_909_3,
                0.0, // col 2 (V)
            ],
        }
    }
}

#[derive(Debug, Clone)]
pub struct YuvFrame {
    pub width: u32,
    pub height: u32,
    pub y_stride: usize,
    pub uv_stride: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub color_space: YuvColorSpace,
}

#[derive(Clone)]
pub enum VideoFrameData {
    Yuv(Arc<YuvFrame>),
    Rgba(Arc<egui::ColorImage>),
}

impl VideoFrameData {
    pub fn dimensions(&self) -> [u32; 2] {
        match self {
            Self::Yuv(y) => [y.width, y.height],
            Self::Rgba(img) => [img.width() as u32, img.height() as u32],
        }
    }
}

/// Copies a strided single-channel plane (`stride >= width`) into a tightly packed `width * height` buffer.
pub fn repack_plane_tight(
    src: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    dst: &mut Vec<u8>,
) {
    let needed = width.saturating_mul(height);
    dst.resize(needed, 0);
    if width == 0 || height == 0 || src.is_empty() {
        return;
    }
    let effective_stride = stride.max(width);
    if effective_stride == width && src.len() >= needed {
        dst.copy_from_slice(&src[..needed]);
        return;
    }
    for row in 0..height {
        let src_start = row.saturating_mul(effective_stride);
        let dst_start = row.saturating_mul(width);
        if src_start >= src.len() {
            dst[dst_start..dst_start + width].fill(0);
            continue;
        }
        let avail = (src.len() - src_start).min(width);
        dst[dst_start..dst_start + avail].copy_from_slice(&src[src_start..src_start + avail]);
        if avail < width {
            dst[dst_start + avail..dst_start + width].fill(0);
        }
    }
}

/// CPU fallback converting `YuvFrame` into an unmultiplied `egui::ColorImage`.
pub fn yuv_to_color_image(yuv: &YuvFrame) -> egui::ColorImage {
    let w = yuv.width as usize;
    let h = yuv.height as usize;
    if w == 0 || h == 0 {
        return egui::ColorImage::default();
    }
    let mat = yuv.color_space.gl_matrix_col_major();
    let y_stride = yuv.y_stride.max(w);
    let uv_stride = yuv.uv_stride.max(w / 2);
    let mut pixels = vec![egui::Color32::BLACK; w * h];

    for row in 0..h {
        let y_row_off = row * y_stride;
        let uv_row_off = (row / 2) * uv_stride;
        for col in 0..w {
            let y_idx = y_row_off + col;
            let uv_idx = uv_row_off + (col / 2);
            let y_val = yuv.y.get(y_idx).copied().unwrap_or(16) as f32 / 255.0 - 16.0 / 255.0;
            let u_val = yuv.u.get(uv_idx).copied().unwrap_or(128) as f32 / 255.0 - 128.0 / 255.0;
            let v_val = yuv.v.get(uv_idx).copied().unwrap_or(128) as f32 / 255.0 - 128.0 / 255.0;

            let r = (mat[0] * y_val + mat[3] * u_val + mat[6] * v_val).clamp(0.0, 1.0);
            let g = (mat[1] * y_val + mat[4] * u_val + mat[7] * v_val).clamp(0.0, 1.0);
            let b = (mat[2] * y_val + mat[5] * u_val + mat[8] * v_val).clamp(0.0, 1.0);

            pixels[row * w + col] = egui::Color32::from_rgb(
                (r * 255.0).round() as u8,
                (g * 255.0).round() as u8,
                (b * 255.0).round() as u8,
            );
        }
    }

    egui::ColorImage {
        size: [w, h],
        pixels,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveRenderMode {
    None,
    GlYuvShader,
    CpuTextureFallback,
}

struct GlYuvResources {
    gl: Arc<glow::Context>,
    program: glow::Program,
    vao: Option<glow::VertexArray>,
    vbo: glow::Buffer,
    tex_y: glow::Texture,
    tex_u: glow::Texture,
    tex_v: glow::Texture,
    u_tex_y: Option<glow::UniformLocation>,
    u_tex_u: Option<glow::UniformLocation>,
    u_tex_v: Option<glow::UniformLocation>,
    u_color_matrix: Option<glow::UniformLocation>,
    tex_w: u32,
    tex_h: u32,
    use_r8_format: bool,
    supports_unpack_row_length: bool,
    pending_frame: Option<(u64, Arc<YuvFrame>)>,
    uploaded_seq: u64,
    color_space_override: Option<YuvColorSpace>,
    repack_scratch: Vec<u8>,
    destroyed: bool,
}

// Safety: OpenGL resources are only accessed on the main eframe GUI thread during PaintCallback or on_exit.
unsafe impl Send for GlYuvResources {}
unsafe impl Sync for GlYuvResources {}

impl GlYuvResources {
    fn new(gl: Arc<glow::Context>) -> Result<Self, String> {
        let shader_ver = egui_glow::ShaderVersion::get(&gl);
        let version_decl = shader_ver.version_declaration();
        let new_iface = shader_ver.is_new_shader_interface();
        let ver = gl.version();
        let supports_unpack_row_length = !ver.is_embedded || ver.major >= 3;
        let use_r8_format = new_iface;

        let vert_src = if new_iface {
            format!(
                "{version_decl}
in vec2 a_pos;
in vec2 a_uv;
out vec2 v_uv;
void main() {{
    v_uv = a_uv;
    gl_Position = vec4(a_pos, 0.0, 1.0);
}}"
            )
        } else {
            format!(
                "{version_decl}
attribute vec2 a_pos;
attribute vec2 a_uv;
varying vec2 v_uv;
void main() {{
    v_uv = a_uv;
    gl_Position = vec4(a_pos, 0.0, 1.0);
}}"
            )
        };

        let frag_src = if new_iface {
            format!(
                "{version_decl}
#ifdef GL_ES
precision mediump float;
#endif
in vec2 v_uv;
uniform sampler2D u_tex_y;
uniform sampler2D u_tex_u;
uniform sampler2D u_tex_v;
uniform mat3 u_color_matrix;
out vec4 f_color;
void main() {{
    float y = texture(u_tex_y, v_uv).r - (16.0 / 255.0);
    float u = texture(u_tex_u, v_uv).r - (128.0 / 255.0);
    float v = texture(u_tex_v, v_uv).r - (128.0 / 255.0);
    vec3 rgb = clamp(u_color_matrix * vec3(y, u, v), 0.0, 1.0);
    f_color = vec4(rgb, 1.0);
}}"
            )
        } else {
            format!(
                "{version_decl}
#ifdef GL_ES
precision mediump float;
#endif
varying vec2 v_uv;
uniform sampler2D u_tex_y;
uniform sampler2D u_tex_u;
uniform sampler2D u_tex_v;
uniform mat3 u_color_matrix;
void main() {{
    float y = texture2D(u_tex_y, v_uv).r - (16.0 / 255.0);
    float u = texture2D(u_tex_u, v_uv).r - (128.0 / 255.0);
    float v = texture2D(u_tex_v, v_uv).r - (128.0 / 255.0);
    vec3 rgb = clamp(u_color_matrix * vec3(y, u, v), 0.0, 1.0);
    gl_FragColor = vec4(rgb, 1.0);
}}"
            )
        };

        unsafe {
            let program = compile_and_link(&gl, &vert_src, &frag_src)?;
            let u_tex_y = gl.get_uniform_location(program, "u_tex_y");
            let u_tex_u = gl.get_uniform_location(program, "u_tex_u");
            let u_tex_v = gl.get_uniform_location(program, "u_tex_v");
            let u_color_matrix = gl.get_uniform_location(program, "u_color_matrix");

            let quad: [f32; 16] = [
                // x, y, u, v
                -1.0, 1.0, 0.0, 0.0, // top-left
                -1.0, -1.0, 0.0, 1.0, // bottom-left
                1.0, 1.0, 1.0, 0.0, // top-right
                1.0, -1.0, 1.0, 1.0, // bottom-right
            ];
            let vbo = gl.create_buffer()?;
            let vao = if new_iface {
                Some(gl.create_vertex_array()?)
            } else {
                None
            };

            if let Some(vao) = vao {
                gl.bind_vertex_array(Some(vao));
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let quad_bytes: &[u8] = std::slice::from_raw_parts(
                quad.as_ptr().cast::<u8>(),
                std::mem::size_of_val(&quad),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, quad_bytes, glow::STATIC_DRAW);

            let stride = (4 * std::mem::size_of::<f32>()) as i32;
            if let Some(loc) = gl.get_attrib_location(program, "a_pos") {
                gl.enable_vertex_attrib_array(loc);
                gl.vertex_attrib_pointer_f32(loc, 2, glow::FLOAT, false, stride, 0);
            }
            if let Some(loc) = gl.get_attrib_location(program, "a_uv") {
                gl.enable_vertex_attrib_array(loc);
                gl.vertex_attrib_pointer_f32(
                    loc,
                    2,
                    glow::FLOAT,
                    false,
                    stride,
                    (2 * std::mem::size_of::<f32>()) as i32,
                );
            }

            if vao.is_some() {
                gl.bind_vertex_array(None);
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            let tex_y = create_plane_texture(&gl)?;
            let tex_u = create_plane_texture(&gl)?;
            let tex_v = create_plane_texture(&gl)?;

            Ok(Self {
                gl,
                program,
                vao,
                vbo,
                tex_y,
                tex_u,
                tex_v,
                u_tex_y,
                u_tex_u,
                u_tex_v,
                u_color_matrix,
                tex_w: 0,
                tex_h: 0,
                use_r8_format,
                supports_unpack_row_length,
                pending_frame: None,
                uploaded_seq: 0,
                color_space_override: None,
                repack_scratch: Vec::new(),
                destroyed: false,
            })
        }
    }

    fn upload_and_draw(&mut self) {
        if self.destroyed {
            return;
        }
        let mut active_cs = YuvColorSpace::Bt601Limited;
        if let Some((seq, frame)) = self.pending_frame.take() {
            active_cs = self.color_space_override.unwrap_or(frame.color_space);
            if seq != self.uploaded_seq && frame.width > 0 && frame.height > 0 {
                self.upload_yuv_planes(&frame);
                self.uploaded_seq = seq;
            }
        } else if let Some(cs) = self.color_space_override {
            active_cs = cs;
        }

        if self.tex_w == 0 || self.tex_h == 0 {
            return;
        }

        unsafe {
            self.gl.disable(glow::BLEND);
            self.gl.use_program(Some(self.program));

            if let Some(loc) = &self.u_color_matrix {
                let mat = active_cs.gl_matrix_col_major();
                self.gl.uniform_matrix_3_f32_slice(Some(loc), false, &mat);
            }

            self.gl.active_texture(glow::TEXTURE0);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.tex_y));
            if let Some(loc) = &self.u_tex_y {
                self.gl.uniform_1_i32(Some(loc), 0);
            }

            self.gl.active_texture(glow::TEXTURE1);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.tex_u));
            if let Some(loc) = &self.u_tex_u {
                self.gl.uniform_1_i32(Some(loc), 1);
            }

            self.gl.active_texture(glow::TEXTURE2);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.tex_v));
            if let Some(loc) = &self.u_tex_v {
                self.gl.uniform_1_i32(Some(loc), 2);
            }

            if let Some(vao) = self.vao {
                self.gl.bind_vertex_array(Some(vao));
            } else {
                self.gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
                let stride = (4 * std::mem::size_of::<f32>()) as i32;
                if let Some(loc) = self.gl.get_attrib_location(self.program, "a_pos") {
                    self.gl.enable_vertex_attrib_array(loc);
                    self.gl
                        .vertex_attrib_pointer_f32(loc, 2, glow::FLOAT, false, stride, 0);
                }
                if let Some(loc) = self.gl.get_attrib_location(self.program, "a_uv") {
                    self.gl.enable_vertex_attrib_array(loc);
                    self.gl.vertex_attrib_pointer_f32(
                        loc,
                        2,
                        glow::FLOAT,
                        false,
                        stride,
                        (2 * std::mem::size_of::<f32>()) as i32,
                    );
                }
            }

            self.gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);

            if self.vao.is_some() {
                self.gl.bind_vertex_array(None);
            }
            self.gl.bind_buffer(glow::ARRAY_BUFFER, None);
            self.gl.active_texture(glow::TEXTURE0);
            self.gl.bind_texture(glow::TEXTURE_2D, None);
            self.gl.use_program(None);
        }
    }

    fn upload_yuv_planes(&mut self, frame: &YuvFrame) {
        let w = frame.width;
        let h = frame.height;
        let uv_w = (w / 2).max(1);
        let uv_h = (h / 2).max(1);
        let resize = self.tex_w != w || self.tex_h != h;

        upload_single_plane(
            &self.gl,
            self.tex_y,
            w as usize,
            h as usize,
            frame.y_stride,
            &frame.y,
            resize,
            self.use_r8_format,
            self.supports_unpack_row_length,
            &mut self.repack_scratch,
        );
        upload_single_plane(
            &self.gl,
            self.tex_u,
            uv_w as usize,
            uv_h as usize,
            frame.uv_stride,
            &frame.u,
            resize,
            self.use_r8_format,
            self.supports_unpack_row_length,
            &mut self.repack_scratch,
        );
        upload_single_plane(
            &self.gl,
            self.tex_v,
            uv_w as usize,
            uv_h as usize,
            frame.uv_stride,
            &frame.v,
            resize,
            self.use_r8_format,
            self.supports_unpack_row_length,
            &mut self.repack_scratch,
        );

        self.tex_w = w;
        self.tex_h = h;
    }

    fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;
        unsafe {
            self.gl.delete_texture(self.tex_y);
            self.gl.delete_texture(self.tex_u);
            self.gl.delete_texture(self.tex_v);
            self.gl.delete_buffer(self.vbo);
            if let Some(vao) = self.vao.take() {
                self.gl.delete_vertex_array(vao);
            }
            self.gl.delete_program(self.program);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn upload_single_plane(
    gl: &glow::Context,
    tex: glow::Texture,
    width: usize,
    height: usize,
    stride: usize,
    data: &[u8],
    resize: bool,
    use_r8_format: bool,
    supports_unpack_row_length: bool,
    repack_scratch: &mut Vec<u8>,
) {
    let eff_stride = stride.max(width);
    let can_use_row_length = supports_unpack_row_length
        && eff_stride != width
        && data.len() >= eff_stride.saturating_mul(height);

    let slice_to_upload: &[u8] = if eff_stride == width && data.len() >= width * height {
        &data[..width * height]
    } else if can_use_row_length {
        data
    } else {
        repack_plane_tight(data, width, height, eff_stride, repack_scratch);
        repack_scratch.as_slice()
    };

    let (internal_fmt, src_fmt) = if use_r8_format {
        (glow::R8 as i32, glow::RED)
    } else {
        (glow::LUMINANCE as i32, glow::LUMINANCE)
    };

    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        if supports_unpack_row_length {
            gl.pixel_store_i32(
                glow::UNPACK_ROW_LENGTH,
                if can_use_row_length {
                    eff_stride as i32
                } else {
                    0
                },
            );
        }

        if resize {
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                internal_fmt,
                width as i32,
                height as i32,
                0,
                src_fmt,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(slice_to_upload)),
            );
        } else {
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                0,
                0,
                width as i32,
                height as i32,
                src_fmt,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(slice_to_upload)),
            );
        }

        if supports_unpack_row_length && can_use_row_length {
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
        }
    }
}

unsafe fn create_plane_texture(gl: &glow::Context) -> Result<glow::Texture, String> {
    let tex = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_S,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_T,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.bind_texture(glow::TEXTURE_2D, None);
    Ok(tex)
}

unsafe fn compile_and_link(
    gl: &glow::Context,
    vert_src: &str,
    frag_src: &str,
) -> Result<glow::Program, String> {
    let vert = gl.create_shader(glow::VERTEX_SHADER)?;
    gl.shader_source(vert, vert_src);
    gl.compile_shader(vert);
    if !gl.get_shader_compile_status(vert) {
        let log = gl.get_shader_info_log(vert);
        gl.delete_shader(vert);
        return Err(format!("vertex shader compile error: {log}"));
    }

    let frag = gl.create_shader(glow::FRAGMENT_SHADER)?;
    gl.shader_source(frag, frag_src);
    gl.compile_shader(frag);
    if !gl.get_shader_compile_status(frag) {
        let log = gl.get_shader_info_log(frag);
        gl.delete_shader(vert);
        gl.delete_shader(frag);
        return Err(format!("fragment shader compile error: {log}"));
    }

    let prog = gl.create_program()?;
    gl.attach_shader(prog, vert);
    gl.attach_shader(prog, frag);
    gl.link_program(prog);
    gl.detach_shader(prog, vert);
    gl.detach_shader(prog, frag);
    gl.delete_shader(vert);
    gl.delete_shader(frag);

    if !gl.get_program_link_status(prog) {
        let log = gl.get_program_info_log(prog);
        gl.delete_program(prog);
        return Err(format!("shader program link error: {log}"));
    }
    Ok(prog)
}

/// Manages GPU YUV420p shader rendering (via `eframe::egui_glow`) and `TextureHandle::set`
/// fallback for RGBA (`0x01`/`0x04`) or headless/non-GL environments.
pub struct GlVideoRenderer {
    gl: Option<Arc<glow::Context>>,
    gl_resources: Option<Arc<Mutex<GlYuvResources>>>,
    gl_init_failed: bool,
    cpu_texture: Option<egui::TextureHandle>,
    last_seq: u64,
    video_size: Option<[u32; 2]>,
    latest_yuv: Option<Arc<YuvFrame>>,
    latest_rgba: Option<Arc<egui::ColorImage>>,
    color_space: YuvColorSpace,
    active_mode: ActiveRenderMode,
}

impl GlVideoRenderer {
    pub fn new(gl: Option<Arc<glow::Context>>) -> Self {
        Self {
            gl,
            gl_resources: None,
            gl_init_failed: false,
            cpu_texture: None,
            last_seq: 0,
            video_size: None,
            latest_yuv: None,
            latest_rgba: None,
            color_space: YuvColorSpace::Bt601Limited,
            active_mode: ActiveRenderMode::None,
        }
    }

    pub fn set_color_space(&mut self, cs: YuvColorSpace) {
        self.color_space = cs;
        if let Some(res) = &self.gl_resources {
            if let Ok(mut g) = res.lock() {
                g.color_space_override = Some(cs);
            }
        }
    }

    pub fn color_space(&self) -> YuvColorSpace {
        self.color_space
    }

    pub fn video_size(&self) -> Option<[u32; 2]> {
        self.video_size
    }

    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    pub fn active_mode(&self) -> ActiveRenderMode {
        self.active_mode
    }

    pub fn has_frame(&self) -> bool {
        self.video_size.is_some()
    }

    pub fn reset(&mut self) {
        self.last_seq = 0;
        self.video_size = None;
        self.latest_yuv = None;
        self.latest_rgba = None;
        self.active_mode = ActiveRenderMode::None;
    }

    pub fn update_frame(&mut self, ctx: &egui::Context, seq: u64, data: &VideoFrameData) {
        if seq == self.last_seq && self.video_size.is_some() {
            return;
        }
        self.last_seq = seq;
        let dims = data.dimensions();
        if dims[0] == 0 || dims[1] == 0 {
            return;
        }
        self.video_size = Some(dims);

        match data {
            VideoFrameData::Yuv(yuv) => {
                self.latest_rgba = None;
                self.latest_yuv = Some(Arc::clone(yuv));
                if self.ensure_gl_resources() {
                    if let Some(res) = &self.gl_resources {
                        if let Ok(mut g) = res.lock() {
                            g.pending_frame = Some((seq, Arc::clone(yuv)));
                            g.color_space_override = Some(self.color_space);
                        }
                    }
                    self.active_mode = ActiveRenderMode::GlYuvShader;
                } else {
                    let img = yuv_to_color_image(yuv);
                    self.upload_cpu_texture(ctx, img);
                    self.active_mode = ActiveRenderMode::CpuTextureFallback;
                }
            }
            VideoFrameData::Rgba(img) => {
                self.latest_yuv = None;
                self.latest_rgba = Some(Arc::clone(img));
                self.upload_cpu_texture(ctx, img.as_ref().clone());
                self.active_mode = ActiveRenderMode::CpuTextureFallback;
            }
        }
    }

    fn ensure_gl_resources(&mut self) -> bool {
        if self.gl_resources.is_some() {
            return true;
        }
        if self.gl_init_failed {
            return false;
        }
        let Some(gl) = &self.gl else {
            return false;
        };
        match GlYuvResources::new(Arc::clone(gl)) {
            Ok(res) => {
                self.gl_resources = Some(Arc::new(Mutex::new(res)));
                true
            }
            Err(e) => {
                tracing::warn!("GL YUV shader init failed ({e}); using CPU texture fallback");
                self.gl_init_failed = true;
                false
            }
        }
    }

    fn upload_cpu_texture(&mut self, ctx: &egui::Context, img: egui::ColorImage) {
        if let Some(tex) = &mut self.cpu_texture {
            tex.set(img, egui::TextureOptions::LINEAR);
        } else {
            self.cpu_texture =
                Some(ctx.load_texture("remote-desktop-frame", img, egui::TextureOptions::LINEAR));
        }
    }

    /// Paints the current video frame into `img_rect`. Returns `true` if a frame was drawn.
    pub fn paint(&mut self, ui: &mut egui::Ui, img_rect: egui::Rect) -> bool {
        match self.active_mode {
            ActiveRenderMode::GlYuvShader => {
                let Some(res) = self.gl_resources.as_ref().map(Arc::clone) else {
                    return false;
                };
                let cb = egui_glow::CallbackFn::new(move |_info, _painter| {
                    if let Ok(mut guard) = res.lock() {
                        guard.upload_and_draw();
                    }
                });
                ui.painter().add(egui::PaintCallback {
                    rect: img_rect,
                    callback: Arc::new(cb),
                });
                true
            }
            ActiveRenderMode::CpuTextureFallback => {
                let Some(tex) = &self.cpu_texture else {
                    return false;
                };
                ui.painter().image(
                    tex.id(),
                    img_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
                true
            }
            ActiveRenderMode::None => false,
        }
    }

    pub fn destroy(&mut self) {
        if let Some(res) = self.gl_resources.take() {
            if let Ok(mut g) = res.lock() {
                g.destroy();
            }
        }
    }
}

impl Drop for GlVideoRenderer {
    fn drop(&mut self) {
        self.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repack_plane_tight_handles_packed_and_strided_buffers() {
        // 1. Tightly packed: stride == width
        let src_tight = vec![1u8, 2, 3, 4, 5, 6];
        let mut dst = Vec::new();
        repack_plane_tight(&src_tight, 3, 2, 3, &mut dst);
        assert_eq!(dst, vec![1, 2, 3, 4, 5, 6]);

        // 2. Padded stride (stride=6, width=4, height=3)
        let src_padded = vec![
            10, 11, 12, 13, 99, 99, // row 0
            20, 21, 22, 23, 99, 99, // row 1
            30, 31, 32, 33, 99, 99, // row 2
        ];
        repack_plane_tight(&src_padded, 4, 3, 6, &mut dst);
        assert_eq!(dst, vec![10, 11, 12, 13, 20, 21, 22, 23, 30, 31, 32, 33]);
    }

    #[test]
    fn yuv_to_color_image_converts_bt601_and_bt709_correctly() {
        // Pure white in limited-range YUV: Y=235, U=128, V=128
        let yuv_white = YuvFrame {
            width: 2,
            height: 2,
            y_stride: 4, // strided!
            uv_stride: 2,
            y: vec![235, 235, 0, 0, 235, 235, 0, 0],
            u: vec![128, 0],
            v: vec![128, 0],
            color_space: YuvColorSpace::Bt601Limited,
        };
        let img = yuv_to_color_image(&yuv_white);
        assert_eq!(img.size, [2, 2]);
        for px in &img.pixels {
            assert!(px.r() >= 253 && px.g() >= 253 && px.b() >= 253);
        }

        let mut yuv_709 = yuv_white;
        yuv_709.color_space = YuvColorSpace::Bt709Limited;
        let img_709 = yuv_to_color_image(&yuv_709);
        assert_eq!(img_709.size, [2, 2]);
        assert!(img_709.pixels[0].r() >= 253);
    }

    #[test]
    fn gl_video_renderer_state_transitions_without_gl_context() {
        let ctx = egui::Context::default();
        let mut renderer = GlVideoRenderer::new(None);
        assert!(!renderer.has_frame());
        assert_eq!(renderer.active_mode(), ActiveRenderMode::None);

        let yuv = Arc::new(YuvFrame {
            width: 4,
            height: 4,
            y_stride: 4,
            uv_stride: 2,
            y: vec![128; 16],
            u: vec![128; 4],
            v: vec![128; 4],
            color_space: YuvColorSpace::Bt601Limited,
        });
        renderer.update_frame(&ctx, 1, &VideoFrameData::Yuv(yuv));
        assert!(renderer.has_frame());
        assert_eq!(renderer.video_size(), Some([4, 4]));
        assert_eq!(renderer.last_seq(), 1);
        assert_eq!(renderer.active_mode(), ActiveRenderMode::CpuTextureFallback);

        let rgba = Arc::new(egui::ColorImage::new([8, 6], egui::Color32::RED));
        renderer.update_frame(&ctx, 2, &VideoFrameData::Rgba(rgba));
        assert_eq!(renderer.video_size(), Some([8, 6]));
        assert_eq!(renderer.last_seq(), 2);

        renderer.set_color_space(YuvColorSpace::Bt709Limited);
        assert_eq!(renderer.color_space(), YuvColorSpace::Bt709Limited);

        renderer.reset();
        assert!(!renderer.has_frame());
        assert_eq!(renderer.last_seq(), 0);
        assert_eq!(renderer.active_mode(), ActiveRenderMode::None);
    }
}
