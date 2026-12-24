//! A browser's objects, as far as they are used, without a browser (see wasm-bindgen beside this). There is no network: what
//! would fetch, connect or open something answers that it can't. A page's storage is a list the program keeps, its canvas is
//! drawn on here (canvas.rs, gl.rs) and its sound is mixed here (sound.rs).

mod canvas;
mod gl;
mod net;
mod page;
mod sound;

pub use canvas::*;
pub use gl::*;
pub use net::*;
pub use page::*;
pub use sound::*;
