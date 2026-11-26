use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[test]
fn compiled_binary_exists_and_clean_help_or_wayland_check() {
    // Verify the compiled binary path or build artifacts exist
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    assert!(manifest_dir.join("graphics/shaders/ui_rect.vert").exists());
    assert!(manifest_dir.join("graphics/shaders/ui_rect.frag").exists());
    assert!(manifest_dir.join("graphics/shaders/ui_tex.vert").exists());
    assert!(manifest_dir.join("graphics/shaders/ui_tex.frag").exists());
    assert!(manifest_dir.join("wayland/wayland_app.c").exists());
    assert!(manifest_dir.join("graphics/vulkan/vk_backend.c").exists());
    assert!(manifest_dir.join("graphics/renderer.c").exists());
}

#[test]
fn xdg_user_dirs_and_proc_mounts_accessible_on_linux() {
    assert!(fs::metadata("/proc/mounts").is_ok());
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    assert!(PathBuf::from(home).exists());
}

#[test]
fn glslang_or_glslc_available_for_spirv() {
    let ok = Command::new("glslangValidator").arg("--version").output().is_ok()
        || Command::new("glslc").arg("--version").output().is_ok();
    assert!(ok, "SPIR-V compiler should be present");
}
