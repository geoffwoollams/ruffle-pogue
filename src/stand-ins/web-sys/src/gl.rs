//! WebGL 2 over OpenGL ES 3, which it is made of. What a page is promised beyond that is kept here: nothing is read past the
//! end of what it gave, a new picture is empty, and what is drawn "to the canvas" goes into a picture that can be read back.

use crate::canvas::Sides;
use glow::HasContext;
use js_sys::Object;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, class};

class!(WebGl2RenderingContext: Object, "Object");
class!(WebGlTexture: Object, "Object");
class!(WebGlBuffer: Object, "Object");
class!(WebGlFramebuffer: Object, "Object");
class!(WebGlRenderbuffer: Object, "Object");
class!(WebGlProgram: Object, "Object");
class!(WebGlShader: Object, "Object");
class!(WebGlUniformLocation: Object, "Object");
class!(WebGlVertexArrayObject: Object, "Object");
class!(WebGlContextAttributes: Object, "Object");

impl WebGlContextAttributes {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::make(())
    }
    pub fn alpha(&mut self, _: bool) -> &mut Self {
        self
    }
    pub fn depth(&mut self, _: bool) -> &mut Self {
        self
    }
    pub fn antialias(&mut self, _: bool) -> &mut Self {
        self
    }
    pub fn preserve_drawing_buffer(&mut self, _: bool) -> &mut Self {
        self
    }
}

/// A context of OpenGL ES 3 that the program made
pub trait Context {
    fn make_current(&self);
    fn gl(&self) -> &glow::Context;
}
type Maker = Box<dyn Fn() -> Option<Box<dyn Context>>>;

thread_local! {
    static MAKER: RefCell<Option<Maker>> = const { RefCell::new(None) };
    static CURRENT: Cell<u64> = const { Cell::new(0) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

/// For the program: how a context is made
pub fn set_context_maker(maker: Maker) {
    MAKER.with(|m| *m.borrow_mut() = Some(maker));
}

struct Inner {
    id: u64,
    context: Box<dyn Context>,
    sides: Rc<Sides>,
    canvas: JsValue,
    /// What stands for the canvas
    back: Cell<Option<(glow::Framebuffer, glow::Texture, glow::Renderbuffer)>>,
    back_sides: Cell<(u32, u32)>,
    most: i32,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // (its context goes, and another has to be made the current one)
        CURRENT.set(0);
    }
}

impl WebGl2RenderingContext {
    pub(crate) fn on(sides: &Rc<Sides>, canvas: Object) -> Option<Self> {
        let context = MAKER.with(|m| m.borrow().as_ref().and_then(|make| make()))?;
        context.make_current();
        let gl = context.gl();
        let most = unsafe {
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).min(gl.get_parameter_i32(glow::MAX_RENDERBUFFER_SIZE)).min(8192)
        };
        let id = NEXT.replace(NEXT.get() + 1);
        CURRENT.set(id);
        let all = Self::make(Inner { id, context, sides: sides.clone(), canvas: canvas.into(), back: Cell::new(None), back_sides: Cell::new((0, 0)), most });
        all.bind_framebuffer(glow::FRAMEBUFFER, None);
        // without a window there is no size that it could begin with
        let (width, height) = all.sides();
        unsafe {
            all.gl().viewport(0, 0, width as i32, height as i32);
            all.gl().scissor(0, 0, width as i32, height as i32);
        }
        Some(all)
    }

    fn inner(&self) -> &Inner {
        self.native().expect("made as one")
    }

    fn gl(&self) -> &glow::Context {
        let inner = self.inner();
        if CURRENT.get() != inner.id {
            inner.context.make_current();
            CURRENT.set(inner.id);
        }
        inner.context.gl()
    }

    fn sides(&self) -> (u32, u32) {
        let inner = self.inner();
        let most = inner.most as u32;
        (inner.sides.width.get().clamp(1, most), inner.sides.height.get().clamp(1, most))
    }

    /// The picture that stands for the canvas, as large as that is now
    fn back(&self) -> Option<glow::Framebuffer> {
        let (gl, inner, sides) = (self.gl(), self.inner(), self.sides());
        if let Some((frame, ..)) = inner.back.get()
            && inner.back_sides.get() == sides
        {
            return Some(frame);
        }
        unsafe {
            if let Some((frame, texture, depth)) = inner.back.take() {
                gl.delete_framebuffer(frame);
                gl.delete_texture(texture);
                gl.delete_renderbuffer(depth);
            }
            let (frame, texture, depth) = (gl.create_framebuffer().ok()?, gl.create_texture().ok()?, gl.create_renderbuffer().ok()?);
            let (width, height) = (sides.0 as i32, sides.1 as i32);
            let old = std::num::NonZeroU32::new(gl.get_parameter_i32(glow::TEXTURE_BINDING_2D) as u32).map(glow::NativeTexture);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, width, height, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
            for name in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, glow::NEAREST as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, old);
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH24_STENCIL8, width, height);
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::DEPTH_STENCIL_ATTACHMENT, glow::RENDERBUFFER, Some(depth));
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
            inner.back.set(Some((frame, texture, depth)));
            inner.back_sides.set(sides);
            Some(frame)
        }
    }

    /// For the program: what is on the canvas, from the bottom up
    pub fn read_canvas(&self) -> Option<(u32, u32, Vec<u8>)> {
        let frame = self.back()?;
        let (width, height) = self.sides();
        let mut pixels = vec![0; width as usize * height as usize * 4];
        let gl = self.gl();
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame));
            gl.read_pixels(0, 0, width as i32, height as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut pixels)));
        }
        Some((width, height, pixels))
    }

    pub fn canvas(&self) -> Option<Object> {
        Some(self.inner().canvas.clone().unchecked_into())
    }
    pub fn drawing_buffer_width(&self) -> i32 {
        self.sides().0 as i32
    }
    pub fn drawing_buffer_height(&self) -> i32 {
        self.sides().1 as i32
    }

    pub fn get_extension(&self, name: &str) -> Result<Option<Object>, JsValue> {
        let gl = self.gl();
        let there = gl.supported_extensions().iter().any(|e| e.strip_prefix("GL_") == Some(name));
        Ok(there.then(Object::new))
    }

    // ---- shaders

    pub fn create_shader(&self, kind: u32) -> Option<WebGlShader> {
        unsafe { self.gl().create_shader(kind) }.ok().map(WebGlShader::make)
    }
    pub fn shader_source(&self, shader: &WebGlShader, text: &str) {
        if let Some(shader) = shader.native() {
            unsafe { self.gl().shader_source(*shader, text) }
        }
    }
    pub fn compile_shader(&self, shader: &WebGlShader) {
        if let Some(shader) = shader.native() {
            unsafe { self.gl().compile_shader(*shader) }
        }
    }
    pub fn get_shader_parameter(&self, shader: &WebGlShader, _: u32) -> JsValue {
        shader.native().map(|s| unsafe { self.gl().get_shader_compile_status(*s) }).into()
    }
    pub fn get_shader_info_log(&self, shader: &WebGlShader) -> Option<String> {
        shader.native().map(|s| unsafe { self.gl().get_shader_info_log(*s) })
    }
    pub fn delete_shader(&self, shader: Option<&WebGlShader>) {
        if let Some(shader) = shader.and_then(|s| s.native()) {
            unsafe { self.gl().delete_shader(*shader) }
        }
    }
    pub fn create_program(&self) -> Option<WebGlProgram> {
        unsafe { self.gl().create_program() }.ok().map(WebGlProgram::make)
    }
    pub fn attach_shader(&self, program: &WebGlProgram, shader: &WebGlShader) {
        if let (Some(program), Some(shader)) = (program.native(), shader.native()) {
            unsafe { self.gl().attach_shader(*program, *shader) }
        }
    }
    pub fn link_program(&self, program: &WebGlProgram) {
        if let Some(program) = program.native() {
            unsafe { self.gl().link_program(*program) }
        }
    }
    pub fn get_program_parameter(&self, program: &WebGlProgram, _: u32) -> JsValue {
        program.native().map(|p| unsafe { self.gl().get_program_link_status(*p) }).into()
    }
    pub fn get_program_info_log(&self, program: &WebGlProgram) -> Option<String> {
        program.native().map(|p| unsafe { self.gl().get_program_info_log(*p) })
    }
    pub fn use_program(&self, program: Option<&WebGlProgram>) {
        unsafe { self.gl().use_program(program.and_then(|p| p.native().copied())) }
    }
    pub fn delete_program(&self, program: Option<&WebGlProgram>) {
        if let Some(program) = program.and_then(|p| p.native()) {
            unsafe { self.gl().delete_program(*program) }
        }
    }
    pub fn get_uniform_location(&self, program: &WebGlProgram, name: &str) -> Option<WebGlUniformLocation> {
        unsafe { self.gl().get_uniform_location(*program.native()?, name) }.map(WebGlUniformLocation::make)
    }
    pub fn get_attrib_location(&self, program: &WebGlProgram, name: &str) -> i32 {
        program.native().and_then(|p| unsafe { self.gl().get_attrib_location(*p, name) }).map_or(-1, |at| at as i32)
    }

    // ---- what the shaders are given

    pub fn uniform1i(&self, at: Option<&WebGlUniformLocation>, a: i32) {
        unsafe { self.gl().uniform_1_i32(place(at), a) }
    }
    pub fn uniform1f(&self, at: Option<&WebGlUniformLocation>, a: f32) {
        unsafe { self.gl().uniform_1_f32(place(at), a) }
    }
    pub fn uniform2f(&self, at: Option<&WebGlUniformLocation>, a: f32, b: f32) {
        unsafe { self.gl().uniform_2_f32(place(at), a, b) }
    }
    pub fn uniform3f(&self, at: Option<&WebGlUniformLocation>, a: f32, b: f32, c: f32) {
        unsafe { self.gl().uniform_3_f32(place(at), a, b, c) }
    }
    pub fn uniform4f(&self, at: Option<&WebGlUniformLocation>, a: f32, b: f32, c: f32, d: f32) {
        unsafe { self.gl().uniform_4_f32(place(at), a, b, c, d) }
    }
    pub fn uniform1iv_with_i32_array(&self, at: Option<&WebGlUniformLocation>, all: &[i32]) {
        unsafe { self.gl().uniform_1_i32_slice(place(at), all) }
    }
    pub fn uniform1fv_with_f32_array(&self, at: Option<&WebGlUniformLocation>, all: &[f32]) {
        unsafe { self.gl().uniform_1_f32_slice(place(at), all) }
    }
    pub fn uniform3fv_with_f32_array(&self, at: Option<&WebGlUniformLocation>, all: &[f32]) {
        unsafe { self.gl().uniform_3_f32_slice(place(at), all) }
    }
    pub fn uniform4fv_with_f32_array(&self, at: Option<&WebGlUniformLocation>, all: &[f32]) {
        unsafe { self.gl().uniform_4_f32_slice(place(at), all) }
    }
    pub fn uniform_matrix4fv_with_f32_array(&self, at: Option<&WebGlUniformLocation>, turned: bool, all: &[f32]) {
        unsafe { self.gl().uniform_matrix_4_f32_slice(place(at), turned, all) }
    }

    // ---- shapes

    pub fn create_buffer(&self) -> Option<WebGlBuffer> {
        unsafe { self.gl().create_buffer() }.ok().map(WebGlBuffer::make)
    }
    pub fn bind_buffer(&self, target: u32, buffer: Option<&WebGlBuffer>) {
        unsafe { self.gl().bind_buffer(target, buffer.and_then(|b| b.native().copied())) }
    }
    pub fn buffer_data_with_array_buffer_view(&self, target: u32, data: &Object, usage: u32) {
        if let Some(data) = js_sys::bytes(data) {
            unsafe { self.gl().buffer_data_u8_slice(target, &data, usage) }
        }
    }
    pub fn delete_buffer(&self, buffer: Option<&WebGlBuffer>) {
        if let Some(buffer) = buffer.and_then(|b| b.native()) {
            unsafe { self.gl().delete_buffer(*buffer) }
        }
    }
    pub fn create_vertex_array(&self) -> Option<WebGlVertexArrayObject> {
        unsafe { self.gl().create_vertex_array() }.ok().map(WebGlVertexArrayObject::make)
    }
    pub fn bind_vertex_array(&self, all: Option<&WebGlVertexArrayObject>) {
        unsafe { self.gl().bind_vertex_array(all.and_then(|a| a.native().copied())) }
    }
    pub fn delete_vertex_array(&self, all: Option<&WebGlVertexArrayObject>) {
        if let Some(all) = all.and_then(|a| a.native()) {
            unsafe { self.gl().delete_vertex_array(*all) }
        }
    }
    pub fn enable_vertex_attrib_array(&self, at: u32) {
        unsafe { self.gl().enable_vertex_attrib_array(at) }
    }
    pub fn disable_vertex_attrib_array(&self, at: u32) {
        unsafe { self.gl().disable_vertex_attrib_array(at) }
    }
    pub fn vertex_attrib_pointer_with_i32(&self, at: u32, size: i32, kind: u32, normalized: bool, stride: i32, offset: i32) {
        unsafe { self.gl().vertex_attrib_pointer_f32(at, size, kind, normalized, stride, offset) }
    }
    pub fn vertex_attrib4f(&self, at: u32, a: f32, b: f32, c: f32, d: f32) {
        unsafe { self.gl().vertex_attrib_4_f32(at, a, b, c, d) }
    }
    pub fn draw_arrays(&self, mode: u32, first: i32, count: i32) {
        if first >= 0 && count > 0 {
            unsafe { self.gl().draw_arrays(mode, first, count) }
        }
    }
    pub fn draw_elements_with_i32(&self, mode: u32, count: i32, kind: u32, offset: i32) {
        let size = match kind {
            glow::UNSIGNED_BYTE => 1,
            glow::UNSIGNED_SHORT => 2,
            _ => 4,
        };
        let gl = self.gl();
        // (no more than was given. What they point at is seen to by the context, which is a robust one)
        unsafe {
            let there = gl.get_buffer_parameter_i32(glow::ELEMENT_ARRAY_BUFFER, glow::BUFFER_SIZE) as i64;
            if count > 0 && offset >= 0 && offset as i64 + count as i64 * size <= there {
                gl.draw_elements(mode, count, kind, offset)
            }
        }
    }

    // ---- pictures

    pub fn create_texture(&self) -> Option<WebGlTexture> {
        unsafe { self.gl().create_texture() }.ok().map(WebGlTexture::make)
    }
    pub fn bind_texture(&self, target: u32, texture: Option<&WebGlTexture>) {
        unsafe { self.gl().bind_texture(target, texture.and_then(|t| t.native().copied())) }
    }
    pub fn active_texture(&self, unit: u32) {
        unsafe { self.gl().active_texture(unit) }
    }
    pub fn delete_texture(&self, texture: Option<&WebGlTexture>) {
        if let Some(texture) = texture.and_then(|t| t.native()) {
            unsafe { self.gl().delete_texture(*texture) }
        }
    }
    pub fn tex_parameteri(&self, target: u32, name: u32, value: i32) {
        unsafe { self.gl().tex_parameter_i32(target, name, value) }
    }
    pub fn tex_parameterf(&self, target: u32, name: u32, value: f32) {
        unsafe { self.gl().tex_parameter_f32(target, name, value) }
    }
    /// (what is given isn't changed: colours are never multiplied by their alpha on the way)
    pub fn pixel_storei(&self, _: u32, _: i32) {}
    pub fn generate_mipmap(&self, target: u32) {
        unsafe { self.gl().generate_mipmap(target) }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_opt_u8_array(
        &self, target: u32, level: i32, inside: i32, width: i32, height: i32, border: i32, format: u32, kind: u32, data: Option<&[u8]>,
    ) -> Result<(), JsValue> {
        let most = self.inner().most;
        if format != glow::RGBA || kind != glow::UNSIGNED_BYTE || !(0..=most).contains(&width) || !(0..=most).contains(&height) {
            return Err("no such picture can be".into());
        }
        let size = width as usize * height as usize * 4;
        let empty;
        let data = match data {
            Some(data) if data.len() >= size => data,
            Some(_) => return Err("the picture is smaller than it says".into()),
            None => {
                empty = vec![0; size];
                &empty
            }
        };
        unsafe { self.gl().tex_image_2d(target, level, inside, width, height, border, format, kind, glow::PixelUnpackData::Slice(Some(data))) }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub fn copy_tex_image_2d(&self, target: u32, level: i32, inside: u32, x: i32, y: i32, width: i32, height: i32, border: i32) {
        unsafe { self.gl().copy_tex_image_2d(target, level, inside, x, y, width, height, border) }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn copy_tex_sub_image_2d(&self, target: u32, level: i32, to_x: i32, to_y: i32, x: i32, y: i32, width: i32, height: i32) {
        unsafe { self.gl().copy_tex_sub_image_2d(target, level, to_x, to_y, x, y, width, height) }
    }

    // ---- where it is drawn

    pub fn create_framebuffer(&self) -> Option<WebGlFramebuffer> {
        unsafe { self.gl().create_framebuffer() }.ok().map(WebGlFramebuffer::make)
    }
    pub fn bind_framebuffer(&self, target: u32, frame: Option<&WebGlFramebuffer>) {
        let frame = match frame {
            Some(frame) => frame.native().copied(),
            None => self.back(),
        };
        unsafe { self.gl().bind_framebuffer(target, frame) }
    }
    pub fn delete_framebuffer(&self, frame: Option<&WebGlFramebuffer>) {
        if let Some(frame) = frame.and_then(|f| f.native()) {
            unsafe { self.gl().delete_framebuffer(*frame) }
            self.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
    }
    pub fn framebuffer_texture_2d(&self, target: u32, part: u32, kind: u32, texture: Option<&WebGlTexture>, level: i32) {
        unsafe { self.gl().framebuffer_texture_2d(target, part, kind, texture.and_then(|t| t.native().copied()), level) }
    }
    pub fn create_renderbuffer(&self) -> Option<WebGlRenderbuffer> {
        unsafe { self.gl().create_renderbuffer() }.ok().map(WebGlRenderbuffer::make)
    }
    pub fn bind_renderbuffer(&self, target: u32, buffer: Option<&WebGlRenderbuffer>) {
        unsafe { self.gl().bind_renderbuffer(target, buffer.and_then(|b| b.native().copied())) }
    }
    pub fn delete_renderbuffer(&self, buffer: Option<&WebGlRenderbuffer>) {
        if let Some(buffer) = buffer.and_then(|b| b.native()) {
            unsafe { self.gl().delete_renderbuffer(*buffer) }
        }
    }
    pub fn renderbuffer_storage(&self, target: u32, inside: u32, width: i32, height: i32) {
        unsafe { self.gl().renderbuffer_storage(target, inside, width, height) }
    }
    pub fn framebuffer_renderbuffer(&self, target: u32, part: u32, kind: u32, buffer: Option<&WebGlRenderbuffer>) {
        unsafe { self.gl().framebuffer_renderbuffer(target, part, kind, buffer.and_then(|b| b.native().copied())) }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn blit_framebuffer(&self, x0: i32, y0: i32, x1: i32, y1: i32, to_x0: i32, to_y0: i32, to_x1: i32, to_y1: i32, mask: u32, filter: u32) {
        unsafe { self.gl().blit_framebuffer(x0, y0, x1, y1, to_x0, to_y0, to_x1, to_y1, mask, filter) }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn read_pixels_with_opt_u8_array(&self, x: i32, y: i32, width: i32, height: i32, format: u32, kind: u32, to: Option<&mut [u8]>) -> Result<(), JsValue> {
        let Some(to) = to.filter(|_| width >= 0 && height >= 0) else { return Err("nowhere to read to".into()) };
        if format != glow::RGBA || kind != glow::UNSIGNED_BYTE || to.len() < width as usize * height as usize * 4 {
            return Err("not enough room to read to".into());
        }
        unsafe { self.gl().read_pixels(x, y, width, height, format, kind, glow::PixelPackData::Slice(Some(to))) }
        Ok(())
    }

    // ---- how it is drawn

    pub fn enable(&self, what: u32) {
        unsafe { self.gl().enable(what) }
    }
    pub fn disable(&self, what: u32) {
        unsafe { self.gl().disable(what) }
    }
    pub fn viewport(&self, x: i32, y: i32, width: i32, height: i32) {
        unsafe { self.gl().viewport(x, y, width, height) }
    }
    pub fn scissor(&self, x: i32, y: i32, width: i32, height: i32) {
        unsafe { self.gl().scissor(x, y, width, height) }
    }
    pub fn clear(&self, what: u32) {
        unsafe { self.gl().clear(what) }
    }
    pub fn clear_color(&self, r: f32, g: f32, b: f32, a: f32) {
        unsafe { self.gl().clear_color(r, g, b, a) }
    }
    pub fn clear_depth(&self, depth: f32) {
        unsafe { self.gl().clear_depth_f32(depth) }
    }
    pub fn color_mask(&self, r: bool, g: bool, b: bool, a: bool) {
        unsafe { self.gl().color_mask(r, g, b, a) }
    }
    pub fn depth_mask(&self, on: bool) {
        unsafe { self.gl().depth_mask(on) }
    }
    pub fn depth_func(&self, how: u32) {
        unsafe { self.gl().depth_func(how) }
    }
    pub fn cull_face(&self, which: u32) {
        unsafe { self.gl().cull_face(which) }
    }
    pub fn front_face(&self, which: u32) {
        unsafe { self.gl().front_face(which) }
    }
    pub fn polygon_offset(&self, factor: f32, units: f32) {
        unsafe { self.gl().polygon_offset(factor, units) }
    }
    pub fn line_width(&self, width: f32) {
        unsafe { self.gl().line_width(width) }
    }
    pub fn blend_func(&self, from: u32, to: u32) {
        unsafe { self.gl().blend_func(from, to) }
    }
    pub fn blend_func_separate(&self, from: u32, to: u32, from_alpha: u32, to_alpha: u32) {
        unsafe { self.gl().blend_func_separate(from, to, from_alpha, to_alpha) }
    }
    pub fn blend_equation(&self, how: u32) {
        unsafe { self.gl().blend_equation(how) }
    }
    pub fn blend_equation_separate(&self, how: u32, how_alpha: u32) {
        unsafe { self.gl().blend_equation_separate(how, how_alpha) }
    }
    pub fn blend_color(&self, r: f32, g: f32, b: f32, a: f32) {
        unsafe { self.gl().blend_color(r, g, b, a) }
    }
    pub fn flush(&self) {
        unsafe { self.gl().flush() }
    }
    pub fn finish(&self) {
        unsafe { self.gl().finish() }
    }
    pub fn get_error(&self) -> u32 {
        unsafe { self.gl().get_error() }
    }
}

fn place(at: Option<&WebGlUniformLocation>) -> Option<&glow::UniformLocation> {
    at.and_then(|at| at.native())
}

macro_rules! numbers {
    ($($name:ident)*) => {
        impl WebGl2RenderingContext {
            $(pub const $name: u32 = glow::$name;)*
            pub const UNPACK_PREMULTIPLY_ALPHA_WEBGL: u32 = 0x9241;
        }
    };
}
numbers! {
    ALWAYS ARRAY_BUFFER BACK BLEND CCW CLAMP_TO_EDGE COLOR_ATTACHMENT0 COLOR_BUFFER_BIT COMPILE_STATUS CULL_FACE CW DEPTH_ATTACHMENT DEPTH_BUFFER_BIT
    DEPTH_COMPONENT16 DEPTH_TEST DRAW_FRAMEBUFFER DST_COLOR DYNAMIC_DRAW ELEMENT_ARRAY_BUFFER FLOAT FRAGMENT_SHADER FRAMEBUFFER FRONT FUNC_ADD
    FUNC_REVERSE_SUBTRACT LEQUAL LESS LINEAR LINEAR_MIPMAP_LINEAR LINES LINK_STATUS MAX MIN NEAREST ONE ONE_MINUS_SRC_ALPHA POINTS POLYGON_OFFSET_FILL
    READ_FRAMEBUFFER RENDERBUFFER REPEAT RGBA RGBA8 SCISSOR_TEST SRC_ALPHA STATIC_DRAW STENCIL_TEST TEXTURE0 TEXTURE1 TEXTURE2 TEXTURE3 TEXTURE_2D
    TEXTURE_CUBE_MAP TEXTURE_CUBE_MAP_NEGATIVE_X TEXTURE_CUBE_MAP_NEGATIVE_Y TEXTURE_CUBE_MAP_NEGATIVE_Z TEXTURE_CUBE_MAP_POSITIVE_X
    TEXTURE_CUBE_MAP_POSITIVE_Y TEXTURE_CUBE_MAP_POSITIVE_Z TEXTURE_MAG_FILTER TEXTURE_MIN_FILTER TEXTURE_WRAP_S TEXTURE_WRAP_T TRIANGLES TRIANGLE_STRIP
    UNSIGNED_BYTE UNSIGNED_INT UNSIGNED_SHORT VERTEX_SHADER ZERO
}
