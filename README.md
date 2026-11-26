# OpenFiles

**OpenFiles** is a minimalist, native Linux file manager written in **Rust 2024** and **C17**, powered by a custom **Vulkan** UI renderer and native **Wayland** integration (`xdg-shell`, `xdg-decoration`, `wl_seat` + `xkbcommon`, `wl_data_device` clipboard & drag-and-drop).

Adapted for **CachyOS (Arch Linux x86_64) Native Wayland**.

## Architecture

- **Rust 2024 (`src/`)**: Application state, async directory loading, navigation history, XDG user-dirs & `/proc/mounts` discovery, conflict-safe file operations, FreeDesktop Trash (`~/.local/share/Trash`), non-blocking search worker, SQLite thumbnail index + disk cache, TOML configuration (`~/.config/openfiles/config.toml`), FreeType2/Fontconfig text atlas, and Vulkan draw-list layout.
- **C17 (`wayland/`, `graphics/`)**:
  - `wayland/wayland_app.c`: Native `wayland-client`, `xdg_wm_base`, `zxdg_decoration_manager_v1` (SSD with CSD fallback), `xkbcommon` keyboard + key repeat, `wl_cursor_theme`, `wl_data_device` clipboard & DnD.
  - `graphics/vulkan/vk_backend.c`: `VK_KHR_wayland_surface`, swapchain management, instanced SDF rounded-rect/shadow pipeline + textured glyph/thumbnail pipeline compiled to SPIR-V (`graphics/shaders/*.vert|frag`), and dynamic GPU texture slot pool.
  - `graphics/renderer.c`: Clean opaque FFI bridge (`graphics/openfiles_gfx.h`) plus Fontconfig/FreeType2 glyph rasterizer.

## Official Application Icon

OpenFiles integrates your supplied official icon without replacing or generating one. Place your existing icon at one of:
- `assets/icons/openfiles.svg` (or `assets/icons/openfiles.png`)
- Or set `OPENFILES_ICON_PATH=/path/to/your/openfiles.svg`
- Or install system-wide to `/usr/share/icons/hicolor/scalable/apps/openfiles.svg`

## CachyOS (Arch Linux x86_64) Dependencies

```bash
sudo pacman -S --needed \
  rustup base-devel pkgconf \
  vulkan-icd-loader vulkan-headers shaderc glslang \
  wayland wayland-protocols libxkbcommon \
  freetype2 fontconfig sqlite poppler
```

> Note: `wayland/protocols/` bundles fallback copies of `xdg-shell.xml` and `xdg-decoration-unstable-v1.xml`, and `graphics/vulkan/fallback_include/` bundles fallback Khronos Vulkan C headers (`vulkan/vulkan.h`), so `build.rs` automatically falls back if `wayland-protocols` or `vulkan-headers` are not installed on the host.

Ensure Rust 2024 toolchain is active:

```bash
rustup default stable
```

## Build, Test, and Run

```bash
# Run unit & integration tests
cargo test

# Build optimized native x86_64 binary
RUSTFLAGS="-C target-cpu=native" cargo build --release

# Run on native Wayland
./target/release/openfiles
```

Optional system installation:

```bash
sudo install -Dm755 target/release/openfiles /usr/local/bin/openfiles
sudo install -Dm644 assets/openfiles.desktop /usr/local/share/applications/openfiles.desktop
# Install your existing OpenFiles icon:
# sudo install -Dm644 assets/icons/openfiles.svg /usr/share/icons/hicolor/scalable/apps/openfiles.svg
```
