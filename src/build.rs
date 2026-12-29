use std::env;
use std::path::PathBuf;

fn main() {
    let top = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("..");
    // SDL3 as scripts/build.sh made it, linked in. It opens the desktop's libraries itself, as it needs them
    let sdl = env::var("SDL3").map(PathBuf::from).unwrap_or_else(|_| top.join("build/sdl"));
    println!("cargo::rerun-if-env-changed=SDL3");
    println!("cargo::rustc-link-search=native={}", sdl.join("lib").display());
    println!("cargo::rustc-link-lib=static=SDL3");
    println!("cargo::rustc-link-lib=m");
    println!("cargo::rerun-if-env-changed=RUFFLE_POGUE_VERSION");
    println!("cargo::rustc-env=RUFFLE_POGUE_VERSION={}", env::var("RUFFLE_POGUE_VERSION").unwrap_or_else(|_| "0.0.0".into()));
    let overlay = top.join("upstream/pogue-overlay");
    let helper = overlay.join("sdl3/pogue_overlay_sdl3.c");
    let controllers = overlay.join("controllers/pogue_controllers.c");
    println!("cargo::rerun-if-changed={}", helper.display());
    println!("cargo::rerun-if-changed={}", controllers.display());
    cc::Build::new().file(helper).file(controllers).include(overlay.join("include")).include(overlay.join("controllers")).include(overlay.join("sdl3")).include(sdl.join("include")).opt_level(2).compile("pogue_overlay_sdl3");
}
