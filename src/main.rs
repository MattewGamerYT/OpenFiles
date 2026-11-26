mod app;
mod configuration;
mod filesystem;
mod gfx_ffi;
mod navigation;
mod previews;
mod search;
mod themes;
mod thumbnails;

use std::path::PathBuf;

fn main() {
    let start_dir = std::env::args().nth(1).map(PathBuf::from);
    match app::OpenFilesApp::new(start_dir) {
        Ok(mut app) => app.run(),
        Err(err) => {
            eprintln!("OpenFiles failed to start: {err}");
            eprintln!("Make sure you are running under a native Wayland session (WAYLAND_DISPLAY set) with Vulkan drivers installed.");
            std::process::exit(1);
        }
    }
}
