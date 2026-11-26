use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::ptr;

#[allow(dead_code)]
pub const OF_EVENT_NONE: u32 = 0;
pub const OF_EVENT_RESIZE: u32 = 1;
pub const OF_EVENT_CLOSE: u32 = 2;
pub const OF_EVENT_POINTER_MOTION: u32 = 3;
pub const OF_EVENT_POINTER_BUTTON: u32 = 4;
pub const OF_EVENT_POINTER_AXIS: u32 = 5;
pub const OF_EVENT_KEY: u32 = 6;
#[allow(dead_code)]
pub const OF_EVENT_FOCUS: u32 = 7;
pub const OF_EVENT_DND_DROP: u32 = 8;

pub const OF_MOD_SHIFT: u32 = 1 << 0;
pub const OF_MOD_CTRL: u32 = 1 << 1;
pub const OF_MOD_ALT: u32 = 1 << 2;
#[allow(dead_code)]
pub const OF_MOD_SUPER: u32 = 1 << 3;

pub const OF_BTN_LEFT: u32 = 1;
pub const OF_BTN_RIGHT: u32 = 2;
pub const OF_BTN_MIDDLE: u32 = 3;
pub const OF_BTN_BACK: u32 = 4;
pub const OF_BTN_FWD: u32 = 5;

pub const OF_CURSOR_DEFAULT: u32 = 0;
pub const OF_CURSOR_POINTER: u32 = 1;
pub const OF_CURSOR_TEXT: u32 = 2;
#[allow(dead_code)]
pub const OF_CURSOR_EW_RESIZE: u32 = 3;

pub const OF_DRAW_RECT: u32 = 0;
pub const OF_DRAW_TEX: u32 = 1;

static RECT_VERT_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ui_rect.vert.spv"));
static RECT_FRAG_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ui_rect.frag.spv"));
static TEX_VERT_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ui_tex.vert.spv"));
static TEX_FRAG_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ui_tex.frag.spv"));

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RawEvent {
    pub kind: u32,
    pub modifiers: u32,
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub button_or_key: u32,
    pub keysym: u32,
    pub pressed: u32,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub utf8_len: u32,
    pub utf8: [u8; 32],
}

impl RawEvent {
    pub fn utf8_str(&self) -> &str {
        let len = (self.utf8_len as usize).min(self.utf8.len());
        std::str::from_utf8(&self.utf8[..len]).unwrap_or("")
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RectCmd {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
    pub border_r: f32,
    pub border_g: f32,
    pub border_b: f32,
    pub border_a: f32,
    pub corner_radius: f32,
    pub border_width: f32,
    pub shadow_softness: f32,
    pub _pad: f32,
    pub clip_x: f32,
    pub clip_y: f32,
    pub clip_w: f32,
    pub clip_h: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TexCmd {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
    pub mode: u32,
    pub tex_slot: u32,
    pub corner_radius: f32,
    pub _pad: f32,
    pub clip_x: f32,
    pub clip_y: f32,
    pub clip_w: f32,
    pub clip_h: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union DrawPayload {
    pub rect: RectCmd,
    pub tex: TexCmd,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawCmd {
    pub kind: u32,
    pub _pad: [u32; 3],
    pub data: DrawPayload,
}

impl DrawCmd {
    pub fn rect(rect: RectCmd) -> Self {
        Self {
            kind: OF_DRAW_RECT,
            _pad: [0; 3],
            data: DrawPayload { rect },
        }
    }

    pub fn tex(tex: TexCmd) -> Self {
        Self {
            kind: OF_DRAW_TEX,
            _pad: [0; 3],
            data: DrawPayload { tex },
        }
    }
}

#[repr(C)]
struct ShaderBlobs {
    rect_vert: *const u8,
    rect_vert_len: u32,
    rect_frag: *const u8,
    rect_frag_len: u32,
    tex_vert: *const u8,
    tex_vert_len: u32,
    tex_frag: *const u8,
    tex_frag_len: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GlyphMetrics {
    pub width: u32,
    pub height: u32,
    pub bearing_x: i32,
    pub bearing_y: i32,
    pub advance_x: f32,
}

enum OpenFilesGfxOpaque {}
enum OpenFilesFontFaceOpaque {}

unsafe extern "C" {
    fn of_gfx_create(
        app_id: *const c_char,
        title: *const c_char,
        width: u32,
        height: u32,
        shaders: *const ShaderBlobs,
    ) -> *mut OpenFilesGfxOpaque;
    fn of_gfx_destroy(gfx: *mut OpenFilesGfxOpaque);
    fn of_gfx_poll_events(
        gfx: *mut OpenFilesGfxOpaque,
        out_events: *mut RawEvent,
        max_events: c_int,
        timeout_ms: c_int,
    ) -> c_int;
    fn of_gfx_get_size(
        gfx: *mut OpenFilesGfxOpaque,
        out_w: *mut u32,
        out_h: *mut u32,
        out_scale: *mut f32,
    );
    fn of_gfx_set_title(gfx: *mut OpenFilesGfxOpaque, title: *const c_char);
    fn of_gfx_set_cursor(gfx: *mut OpenFilesGfxOpaque, cursor_shape: u32);
    fn of_gfx_has_server_decorations(gfx: *mut OpenFilesGfxOpaque) -> c_int;
    fn of_gfx_begin_minimize(gfx: *mut OpenFilesGfxOpaque);
    fn of_gfx_toggle_maximize(gfx: *mut OpenFilesGfxOpaque);
    fn of_gfx_begin_interactive_move(gfx: *mut OpenFilesGfxOpaque);
    fn of_gfx_close_window(gfx: *mut OpenFilesGfxOpaque);
    fn of_gfx_set_clipboard(gfx: *mut OpenFilesGfxOpaque, mime_type: *const c_char, data: *const c_char);
    fn of_gfx_get_clipboard(
        gfx: *mut OpenFilesGfxOpaque,
        mime_type: *const c_char,
        out_buf: *mut c_char,
        buf_cap: c_int,
    ) -> c_int;
    fn of_gfx_take_dropped_uris(
        gfx: *mut OpenFilesGfxOpaque,
        out_buf: *mut c_char,
        buf_cap: c_int,
        out_x: *mut f32,
        out_y: *mut f32,
    ) -> c_int;
    fn of_gfx_upload_texture(
        gfx: *mut OpenFilesGfxOpaque,
        slot: u32,
        width: u32,
        height: u32,
        pixels: *const u8,
        is_alpha_only: c_int,
    ) -> u32;
    fn of_gfx_free_texture(gfx: *mut OpenFilesGfxOpaque, slot: u32);
    fn of_gfx_render_frame(
        gfx: *mut OpenFilesGfxOpaque,
        bg_r: f32,
        bg_g: f32,
        bg_b: f32,
        cmds: *const DrawCmd,
        cmd_count: u32,
    ) -> c_int;
    fn of_gfx_get_gpu_name(gfx: *mut OpenFilesGfxOpaque) -> *const c_char;
    fn of_gfx_last_error(gfx: *mut OpenFilesGfxOpaque, buf: *mut c_char, cap: c_int) -> c_int;

    fn of_font_resolve_path(
        family_pattern: *const c_char,
        monospace: c_int,
        out_path: *mut c_char,
        cap: c_int,
    ) -> c_int;
    fn of_ft_open_face(font_path: *const c_char, pixel_height: u32) -> *mut OpenFilesFontFaceOpaque;
    fn of_ft_close_face(face: *mut OpenFilesFontFaceOpaque);
    fn of_ft_line_height(
        face: *mut OpenFilesFontFaceOpaque,
        out_ascent: *mut f32,
        out_descent: *mut f32,
        out_height: *mut f32,
    ) -> c_int;
    fn of_ft_rasterize_glyph(
        face: *mut OpenFilesFontFaceOpaque,
        codepoint: u32,
        out_metrics: *mut GlyphMetrics,
        out_buf: *mut u8,
        buf_cap: u32,
    ) -> c_int;
}

pub struct GfxBackend {
    ptr: *mut OpenFilesGfxOpaque,
}

impl GfxBackend {
    pub fn new(app_id: &str, title: &str, width: u32, height: u32) -> Result<Self, String> {
        let c_app_id = CString::new(app_id).map_err(|_| "Invalid app_id".to_string())?;
        let c_title = CString::new(title).map_err(|_| "Invalid title".to_string())?;
        let blobs = ShaderBlobs {
            rect_vert: RECT_VERT_SPV.as_ptr(),
            rect_vert_len: RECT_VERT_SPV.len() as u32,
            rect_frag: RECT_FRAG_SPV.as_ptr(),
            rect_frag_len: RECT_FRAG_SPV.len() as u32,
            tex_vert: TEX_VERT_SPV.as_ptr(),
            tex_vert_len: TEX_VERT_SPV.len() as u32,
            tex_frag: TEX_FRAG_SPV.as_ptr(),
            tex_frag_len: TEX_FRAG_SPV.len() as u32,
        };
        let ptr = unsafe { of_gfx_create(c_app_id.as_ptr(), c_title.as_ptr(), width, height, &blobs) };
        if ptr.is_null() {
            return Err("Failed to initialize Wayland + Vulkan backend (check WAYLAND_DISPLAY and Vulkan ICD)".to_string());
        }
        Ok(Self { ptr })
    }

    pub fn poll_events(&mut self, buf: &mut [RawEvent], timeout_ms: i32) -> i32 {
        unsafe { of_gfx_poll_events(self.ptr, buf.as_mut_ptr(), buf.len() as c_int, timeout_ms) }
    }

    pub fn size(&self) -> (u32, u32, f32) {
        let mut w = 0;
        let mut h = 0;
        let mut s = 1.0;
        unsafe { of_gfx_get_size(self.ptr, &mut w, &mut h, &mut s) };
        (w, h, s)
    }

    pub fn set_title(&self, title: &str) {
        if let Ok(c) = CString::new(title) {
            unsafe { of_gfx_set_title(self.ptr, c.as_ptr()) };
        }
    }

    pub fn set_cursor(&self, shape: u32) {
        unsafe { of_gfx_set_cursor(self.ptr, shape) };
    }

    pub fn has_server_decorations(&self) -> bool {
        unsafe { of_gfx_has_server_decorations(self.ptr) != 0 }
    }

    pub fn minimize(&self) {
        unsafe { of_gfx_begin_minimize(self.ptr) };
    }

    pub fn toggle_maximize(&self) {
        unsafe { of_gfx_toggle_maximize(self.ptr) };
    }

    pub fn begin_move(&self) {
        unsafe { of_gfx_begin_interactive_move(self.ptr) };
    }

    pub fn close(&self) {
        unsafe { of_gfx_close_window(self.ptr) };
    }

    pub fn set_clipboard(&self, mime: &str, data: &str) {
        if let (Ok(cm), Ok(cd)) = (CString::new(mime), CString::new(data)) {
            unsafe { of_gfx_set_clipboard(self.ptr, cm.as_ptr(), cd.as_ptr()) };
        }
    }

    pub fn get_clipboard(&self, mime: &str) -> Option<String> {
        let cm = CString::new(mime).ok()?;
        let mut buf = vec![0u8; 256 * 1024];
        let n = unsafe {
            of_gfx_get_clipboard(
                self.ptr,
                cm.as_ptr(),
                buf.as_mut_ptr() as *mut c_char,
                buf.len() as c_int,
            )
        };
        if n <= 0 {
            return None;
        }
        buf.truncate(n as usize);
        String::from_utf8(buf).ok()
    }

    pub fn take_dropped_uris(&self) -> Option<(Vec<String>, f32, f32)> {
        let mut buf = vec![0u8; 64 * 1024];
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        let n = unsafe {
            of_gfx_take_dropped_uris(
                self.ptr,
                buf.as_mut_ptr() as *mut c_char,
                buf.len() as c_int,
                &mut x,
                &mut y,
            )
        };
        if n <= 0 {
            return None;
        }
        buf.truncate(n as usize);
        let text = String::from_utf8_lossy(&buf);
        let uris: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(ToString::to_string)
            .collect();
        if uris.is_empty() {
            None
        } else {
            Some((uris, x, y))
        }
    }

    pub fn upload_texture(&self, slot: u32, width: u32, height: u32, pixels: &[u8], is_alpha_only: bool) -> u32 {
        unsafe {
            of_gfx_upload_texture(
                self.ptr,
                slot,
                width,
                height,
                pixels.as_ptr(),
                if is_alpha_only { 1 } else { 0 },
            )
        }
    }

    pub fn free_texture(&self, slot: u32) {
        if slot > 0 {
            unsafe { of_gfx_free_texture(self.ptr, slot) };
        }
    }

    pub fn render_frame(&self, bg: [f32; 3], cmds: &[DrawCmd]) -> Result<(), String> {
        let ptr = if cmds.is_empty() { ptr::null() } else { cmds.as_ptr() };
        let ok = unsafe { of_gfx_render_frame(self.ptr, bg[0], bg[1], bg[2], ptr, cmds.len() as u32) };
        if ok == 0 {
            let mut buf = vec![0u8; 512];
            let n = unsafe { of_gfx_last_error(self.ptr, buf.as_mut_ptr() as *mut c_char, buf.len() as c_int) };
            let msg = if n > 0 {
                String::from_utf8_lossy(&buf[..n as usize]).to_string()
            } else {
                "Vulkan render_frame failed".to_string()
            };
            return Err(msg);
        }
        Ok(())
    }

    pub fn gpu_name(&self) -> String {
        unsafe {
            let p = of_gfx_get_gpu_name(self.ptr);
            if p.is_null() {
                "Unknown GPU".to_string()
            } else {
                CStr::from_ptr(p).to_string_lossy().to_string()
            }
        }
    }
}

impl Drop for GfxBackend {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { of_gfx_destroy(self.ptr) };
            self.ptr = ptr::null_mut();
        }
    }
}

pub struct FontFace {
    ptr: *mut OpenFilesFontFaceOpaque,
}

impl FontFace {
    pub fn resolve_system_font(family: &str, monospace: bool) -> Option<String> {
        let c_fam = CString::new(family).ok()?;
        let mut buf = vec![0u8; 1024];
        let ok = unsafe {
            of_font_resolve_path(
                c_fam.as_ptr(),
                if monospace { 1 } else { 0 },
                buf.as_mut_ptr() as *mut c_char,
                buf.len() as c_int,
            )
        };
        if ok == 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..end]).to_string())
    }

    pub fn open(path: &str, pixel_height: u32) -> Option<Self> {
        let cp = CString::new(path).ok()?;
        let ptr = unsafe { of_ft_open_face(cp.as_ptr(), pixel_height) };
        if ptr.is_null() { None } else { Some(Self { ptr }) }
    }

    pub fn line_metrics(&self) -> (f32, f32, f32) {
        let (mut a, mut d, mut h) = (12.0, 4.0, 18.0);
        unsafe { of_ft_line_height(self.ptr, &mut a, &mut d, &mut h) };
        (a, d, h)
    }

    pub fn rasterize_glyph(&self, ch: char, out_buf: &mut [u8]) -> Option<GlyphMetrics> {
        let mut metrics = GlyphMetrics::default();
        let ok = unsafe {
            of_ft_rasterize_glyph(
                self.ptr,
                ch as u32,
                &mut metrics,
                out_buf.as_mut_ptr(),
                out_buf.len() as u32,
            )
        };
        if ok == 0 { None } else { Some(metrics) }
    }
}

impl Drop for FontFace {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { of_ft_close_face(self.ptr) };
            self.ptr = ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_spirv_blobs_non_empty_and_magic_valid() {
        for blob in [RECT_VERT_SPV, RECT_FRAG_SPV, TEX_VERT_SPV, TEX_FRAG_SPV] {
            assert!(blob.len() >= 16);
            // SPIR-V magic 0x07230203 in little-endian
            assert_eq!(&blob[0..4], &[0x03, 0x02, 0x23, 0x07]);
        }
    }

    #[test]
    fn ffi_command_structs_match_c_abi_sizes() {
        assert_eq!(std::mem::size_of::<RectCmd>(), 80);
        assert_eq!(std::mem::size_of::<TexCmd>(), 80);
        assert_eq!(std::mem::size_of::<DrawCmd>(), 96);
    }
}
