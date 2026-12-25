//! OpenGL ES 3 without a window, for Shockwave games: their player draws with WebGL, which is made of it. The same graphics
//! card is used as for Flash games.

use glow::HasContext;
use khronos_egl as egl;
use std::ffi::c_void;
use std::rc::Rc;

type Egl = egl::DynamicInstance<egl::EGL1_5>;

const PLATFORM_DEVICE: egl::Enum = 0x313F;

struct Device {
    egl: Egl,
    display: egl::Display,
    config: egl::Config,
    about: String,
}

struct Context {
    device: Rc<Device>,
    context: egl::Context,
    gl: glow::Context,
}

impl web_sys::Context for Context {
    fn make_current(&self) {
        if let Err(error) = self.device.egl.make_current(self.device.display, None, None, Some(self.context)) {
            tracing::error!("OpenGL ES: {error}");
        }
    }
    fn gl(&self) -> &glow::Context {
        &self.gl
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        let _ = self.device.egl.destroy_context(self.device.display, self.context);
    }
}

fn context(device: Rc<Device>) -> Option<Context> {
    device.egl.bind_api(egl::OPENGL_ES_API).ok()?;
    // Robust: what a shape points at beyond its own data is never other memory
    let robust = [egl::CONTEXT_MAJOR_VERSION, 3, egl::CONTEXT_MINOR_VERSION, 0, egl::CONTEXT_OPENGL_ROBUST_ACCESS, 1, egl::NONE];
    let context = device.egl.create_context(device.display, device.config, None, &robust).ok()?;
    device.egl.make_current(device.display, None, None, Some(context)).ok()?;
    let gl = unsafe { glow::Context::from_loader_function(|name| device.egl.get_proc_address(name).map_or(std::ptr::null(), |f| f as *const c_void)) };
    Some(Context { device, context, gl })
}

fn device(display: *mut c_void) -> Option<Device> {
    let egl = unsafe { Egl::load_required() }.ok()?;
    let display = unsafe { egl.get_platform_display(PLATFORM_DEVICE, display, &[egl::ATTRIB_NONE]) }.ok()?;
    egl.initialize(display).ok()?;
    let wanted = [egl::SURFACE_TYPE, egl::PBUFFER_BIT, egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT, egl::NONE];
    let config = egl.choose_first_config(display, &wanted).ok()??;
    Some(Device { egl, display, config, about: String::new() })
}

fn devices() -> Vec<*mut c_void> {
    type Query = extern "system" fn(i32, *mut *mut c_void, *mut i32) -> u32;
    let Ok(egl) = (unsafe { Egl::load_required() }) else { return vec![] };
    let Some(query) = egl.get_proc_address("eglQueryDevicesEXT") else { return vec![] };
    let query: Query = unsafe { std::mem::transmute(query) };
    let (mut all, mut count) = ([std::ptr::null_mut(); 16], 0);
    if query(all.len() as i32, all.as_mut_ptr(), &mut count) == 0 {
        return vec![];
    }
    all[..count.clamp(0, 16) as usize].to_vec()
}

/// The card with this name for a maker, or else any that isn't the processor itself, or else that
fn find(maker: &str) -> Option<Rc<Device>> {
    let mut found: Vec<Rc<Device>> = vec![];
    let is = |device: &Rc<Device>, name: &str| device.about.to_lowercase().contains(name);
    let slow = |device: &Rc<Device>| is(device, "llvmpipe") || is(device, "softpipe") || is(device, "swrast");
    for each in devices() {
        let Some(device) = device(each).map(Rc::new) else { continue };
        let Some(context) = context(device.clone()) else { continue };
        let about = unsafe { format!("{}, {}, {}", context.gl.get_parameter_string(glow::VENDOR), context.gl.get_parameter_string(glow::RENDERER), context.gl.get_parameter_string(glow::VERSION)) };
        let _ = device.egl.make_current(device.display, None, None, None);
        drop(context);
        if let Ok(mut device) = Rc::try_unwrap(device) {
            device.about = about;
            found.push(Rc::new(device));
            // The others are left asleep
            if found.last().is_some_and(|d| is(d, maker) && !slow(d)) {
                break;
            }
        }
    }
    let best = found.iter().find(|d| is(d, maker) && !slow(d)).or_else(|| found.iter().find(|d| !slow(d))).or_else(|| found.first())?;
    tracing::info!("OpenGL ES: {}", best.about);
    Some(best.clone())
}

/// Sets how the Shockwave player gets its context. False if there is none to be had: then it draws without the card.
pub fn offer(vendor: u32) -> bool {
    let maker = match vendor {
        0x10DE => "nvidia",
        0x8086 => "intel",
        0x1002 => "amd",
        0x5143 => "qualcomm",
        0x13B5 => "arm",
        _ => "",
    };
    let Some(device) = find(maker) else { return false };
    web_sys::set_context_maker(Box::new(move || Some(Box::new(context(device.clone())?) as Box<dyn web_sys::Context>)));
    true
}
