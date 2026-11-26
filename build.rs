use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=graphics/openfiles_gfx.h");
    println!("cargo:rerun-if-changed=graphics/renderer.c");
    println!("cargo:rerun-if-changed=graphics/vulkan/vk_backend.h");
    println!("cargo:rerun-if-changed=graphics/vulkan/vk_backend.c");
    println!("cargo:rerun-if-changed=wayland/wayland_app.h");
    println!("cargo:rerun-if-changed=wayland/wayland_app.c");
    println!("cargo:rerun-if-changed=graphics/shaders/ui_rect.vert");
    println!("cargo:rerun-if-changed=graphics/shaders/ui_rect.frag");
    println!("cargo:rerun-if-changed=graphics/shaders/ui_tex.vert");
    println!("cargo:rerun-if-changed=graphics/shaders/ui_tex.frag");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));

    // Probe native Linux system libraries via pkg-config
    let vulkan = pkg_config::Config::new().probe("vulkan").expect("vulkan dev package required");
    let wayland_client = pkg_config::Config::new().probe("wayland-client").expect("wayland-client dev package required");
    let wayland_cursor = pkg_config::Config::new().probe("wayland-cursor").expect("wayland-cursor dev package required");
    let xkbcommon = pkg_config::Config::new().probe("xkbcommon").expect("xkbcommon dev package required");
    let _sqlite3 = pkg_config::Config::new().probe("sqlite3").expect("sqlite3 dev package required");
    let freetype = pkg_config::Config::new().probe("freetype2").expect("freetype2 dev package required");
    let fontconfig = pkg_config::Config::new().probe("fontconfig").expect("fontconfig dev package required");

    println!("cargo:rerun-if-changed=wayland/protocols/xdg-shell.xml");
    println!("cargo:rerun-if-changed=wayland/protocols/xdg-decoration-unstable-v1.xml");
    println!("cargo:rerun-if-changed=graphics/vulkan/fallback_include/vulkan/vulkan.h");

    // Locate Wayland protocol XMLs:
    // 1) pkg-config `wayland-protocols` pkgdatadir
    // 2) standard system directories (/usr/share/wayland-protocols, /usr/local/share/wayland-protocols)
    // 3) bundled fallback XMLs in wayland/protocols/
    let xdg_shell_xml = resolve_protocol_xml(
        "stable/xdg-shell/xdg-shell.xml",
        "wayland/protocols/xdg-shell.xml",
    );
    let xdg_deco_xml = resolve_protocol_xml(
        "unstable/xdg-decoration/xdg-decoration-unstable-v1.xml",
        "wayland/protocols/xdg-decoration-unstable-v1.xml",
    );

    // Generate Wayland protocol headers and C glue via wayland-scanner
    let xdg_shell_h = out_dir.join("xdg-shell-client-protocol.h");
    let xdg_shell_c = out_dir.join("xdg-shell-client-protocol.c");
    let xdg_deco_h = out_dir.join("xdg-decoration-unstable-v1-client-protocol.h");
    let xdg_deco_c = out_dir.join("xdg-decoration-unstable-v1-client-protocol.c");

    run_wayland_scanner("client-header", &xdg_shell_xml, &xdg_shell_h);
    run_wayland_scanner("private-code", &xdg_shell_xml, &xdg_shell_c);
    run_wayland_scanner("client-header", &xdg_deco_xml, &xdg_deco_h);
    run_wayland_scanner("private-code", &xdg_deco_xml, &xdg_deco_c);

    // Compile GLSL 450 shaders -> SPIR-V
    let shaders = [
        ("graphics/shaders/ui_rect.vert", "ui_rect.vert.spv"),
        ("graphics/shaders/ui_rect.frag", "ui_rect.frag.spv"),
        ("graphics/shaders/ui_tex.vert", "ui_tex.vert.spv"),
        ("graphics/shaders/ui_tex.frag", "ui_tex.frag.spv"),
    ];
    for (src, dst_name) in shaders {
        let dst = out_dir.join(dst_name);
        compile_shader(Path::new(src), &dst);
    }

    // Compile C17 graphics + Wayland + FreeType/Fontconfig helpers
    let mut build = cc::Build::new();
    build
        .std("c17")
        .warnings(true)
        .include("graphics")
        .include("graphics/vulkan")
        .include("wayland")
        .include(&out_dir)
        .define("_GNU_SOURCE", None)
        .file("wayland/wayland_app.c")
        .file("graphics/vulkan/vk_backend.c")
        .file("graphics/renderer.c")
        .file(&xdg_shell_c)
        .file(&xdg_deco_c);

    if let Some(fallback_vk) = resolve_vulkan_fallback_include(&vulkan.include_paths) {
        build.include(fallback_vk);
    }

    for inc in vulkan
        .include_paths
        .iter()
        .chain(wayland_client.include_paths.iter())
        .chain(wayland_cursor.include_paths.iter())
        .chain(xkbcommon.include_paths.iter())
        .chain(freetype.include_paths.iter())
        .chain(fontconfig.include_paths.iter())
    {
        build.include(inc);
    }

    build.compile("openfiles_gfx");
}

fn resolve_vulkan_fallback_include(pkg_includes: &[PathBuf]) -> Option<PathBuf> {
    println!("cargo:rerun-if-env-changed=OPENFILES_USE_BUNDLED_VULKAN_HEADERS");
    let force_bundled = env::var("OPENFILES_USE_BUNDLED_VULKAN_HEADERS")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    if !force_bundled {
        let has_system_headers = pkg_includes
            .iter()
            .map(PathBuf::as_path)
            .chain([Path::new("/usr/include"), Path::new("/usr/local/include")])
            .any(|dir| dir.join("vulkan/vulkan.h").exists());

        if has_system_headers {
            return None;
        }
    }

    let fallback = PathBuf::from("graphics/vulkan/fallback_include");
    assert!(
        fallback.join("vulkan/vulkan.h").exists(),
        "Missing system vulkan/vulkan.h (install vulkan-headers) and fallback '{}'",
        fallback.display()
    );
    Some(fallback)
}

fn resolve_protocol_xml(system_rel: &str, bundled_rel: &str) -> PathBuf {
    println!("cargo:rerun-if-env-changed=OPENFILES_USE_BUNDLED_PROTOCOLS");
    let force_bundled = env::var("OPENFILES_USE_BUNDLED_PROTOCOLS")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    if !force_bundled {
        if let Ok(pkgdatadir) = pkg_config::get_variable("wayland-protocols", "pkgdatadir") {
            let candidate = Path::new(&pkgdatadir).join(system_rel);
            if candidate.exists() {
                return candidate;
            }
        }

        for base in [
            "/usr/share/wayland-protocols",
            "/usr/local/share/wayland-protocols",
        ] {
            let candidate = Path::new(base).join(system_rel);
            if candidate.exists() {
                return candidate;
            }
        }
    }

    let bundled = PathBuf::from(bundled_rel);
    assert!(
        bundled.exists(),
        "Could not find Wayland protocol XML '{}' in system wayland-protocols or bundled '{}'",
        system_rel,
        bundled.display()
    );
    bundled
}

fn run_wayland_scanner(mode: &str, xml: &Path, out: &Path) {
    let status = Command::new("wayland-scanner")
        .arg(mode)
        .arg(xml)
        .arg(out)
        .status()
        .expect("Failed to invoke wayland-scanner (install wayland-scanner / wayland)");
    assert!(status.success(), "wayland-scanner failed on {}", xml.display());
}

fn compile_shader(src: &Path, dst: &Path) {
    // Prefer glslangValidator (-V), fallback to glslc
    if let Ok(status) = Command::new("glslangValidator")
        .arg("-V")
        .arg(src)
        .arg("-o")
        .arg(dst)
        .status()
    {
        assert!(status.success(), "glslangValidator failed on {}", src.display());
        return;
    }

    let status = Command::new("glslc")
        .arg(src)
        .arg("-o")
        .arg(dst)
        .status()
        .expect("Neither glslangValidator nor glslc found in PATH (install glslang / shaderc)");
    assert!(status.success(), "glslc failed on {}", src.display());
}
