//! Emscripten/Skia host. Pixel processing runs in a separate worker WASM module.
#![cfg_attr(target_os = "emscripten", no_main)]

ferroui_markup_xaml::include_compiled_xaml!();

#[cfg(target_os = "emscripten")]
mod browser;

#[cfg(target_os = "emscripten")]
mod workflow_engine;

#[cfg(not(target_os = "emscripten"))]
fn main() {
    println!("Build Pdf Studio for the browser with scripts/build-web.sh");
}
