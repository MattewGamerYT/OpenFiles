use crate::gfx_ffi::{DrawCmd, FontFace, GfxBackend, TexCmd};
use crate::themes::Color;
use std::collections::HashMap;

const ATLAS_SIZE: u32 = 1024;

#[derive(Clone, Copy, Debug)]
struct CachedGlyph {
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    w: f32,
    h: f32,
    bearing_x: f32,
    bearing_y: f32,
    advance_x: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextStyle {
    UiSmall,   // 12px sans
    UiBody,    // 13.5px -> 14px sans
    UiTitle,   // 16px sans
    MonoSmall, // 12px mono
}

struct FaceEntry {
    face: FontFace,
    ascent: f32,
}

pub struct TextRenderer {
    faces: HashMap<TextStyle, FaceEntry>,
    glyphs: HashMap<(TextStyle, char), CachedGlyph>,
    atlas_pixels: Vec<u8>,
    scratch_glyph: Vec<u8>,
    scratch_text: String,
    atlas_slot: u32,
    cursor_x: u32,
    cursor_y: u32,
    row_h: u32,
    dirty: bool,
    scale: f32,
}

impl TextRenderer {
    pub fn new(scale: f32) -> Self {
        let s = scale.max(1.0);
        let sans_path = FontFace::resolve_system_font("Inter,Noto Sans,Cantarell,DejaVu Sans,sans-serif", false)
            .unwrap_or_else(|| "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf".to_string());
        let mono_path = FontFace::resolve_system_font("JetBrains Mono,Fira Code,Noto Sans Mono,DejaVu Sans Mono,monospace", true)
            .unwrap_or_else(|| "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf".to_string());

        let mut faces = HashMap::new();
        for (style, path, px) in [
            (TextStyle::UiSmall, &sans_path, (12.0 * s).round() as u32),
            (TextStyle::UiBody, &sans_path, (13.0 * s).round() as u32),
            (TextStyle::UiTitle, &sans_path, (15.5 * s).round() as u32),
            (TextStyle::MonoSmall, &mono_path, (12.0 * s).round() as u32),
        ] {
            if let Some(face) = FontFace::open(path, px) {
                let (asc, _desc, _lh) = face.line_metrics();
                faces.insert(
                    style,
                    FaceEntry {
                        face,
                        ascent: asc / s,
                    },
                );
            }
        }

        Self {
            faces,
            glyphs: HashMap::with_capacity(256),
            atlas_pixels: vec![0u8; (ATLAS_SIZE * ATLAS_SIZE) as usize],
            scratch_glyph: vec![0u8; 256 * 256],
            scratch_text: String::with_capacity(128),
            atlas_slot: 0,
            cursor_x: 1,
            cursor_y: 1,
            row_h: 0,
            dirty: true,
            scale: s,
        }
    }

    pub fn set_scale(&mut self, scale: f32, gfx: &GfxBackend) {
        let s = scale.max(1.0);
        if (s - self.scale).abs() < 0.05 {
            return;
        }
        if self.atlas_slot > 0 {
            gfx.free_texture(self.atlas_slot);
        }
        *self = Self::new(s);
    }

    fn ensure_glyph(&mut self, style: TextStyle, ch: char) -> Option<CachedGlyph> {
        if let Some(&g) = self.glyphs.get(&(style, ch)) {
            return Some(g);
        }
        let metrics = {
            let entry = self.faces.get(&style)?;
            entry.face.rasterize_glyph(ch, &mut self.scratch_glyph)?
        };

        let gw = metrics.width;
        let gh = metrics.height;
        let s = self.scale;

        let glyph = if gw == 0 || gh == 0 {
            CachedGlyph {
                u0: 0.0,
                v0: 0.0,
                u1: 0.0,
                v1: 0.0,
                w: 0.0,
                h: 0.0,
                bearing_x: metrics.bearing_x as f32 / s,
                bearing_y: metrics.bearing_y as f32 / s,
                advance_x: metrics.advance_x / s,
            }
        } else {
            if self.cursor_x + gw + 2 >= ATLAS_SIZE {
                self.cursor_x = 1;
                self.cursor_y += self.row_h + 2;
                self.row_h = 0;
            }
            if self.cursor_y + gh + 2 >= ATLAS_SIZE {
                // Reset atlas if completely full
                self.atlas_pixels.fill(0);
                self.glyphs.clear();
                self.cursor_x = 1;
                self.cursor_y = 1;
                self.row_h = 0;
            }

            let ax = self.cursor_x;
            let ay = self.cursor_y;
            for r in 0..gh {
                let src_off = (r * gw) as usize;
                let dst_off = ((ay + r) * ATLAS_SIZE + ax) as usize;
                self.atlas_pixels[dst_off..dst_off + gw as usize]
                    .copy_from_slice(&self.scratch_glyph[src_off..src_off + gw as usize]);
            }

            self.cursor_x += gw + 2;
            self.row_h = self.row_h.max(gh);
            self.dirty = true;

            let inv = 1.0 / ATLAS_SIZE as f32;
            CachedGlyph {
                u0: ax as f32 * inv,
                v0: ay as f32 * inv,
                u1: (ax + gw) as f32 * inv,
                v1: (ay + gh) as f32 * inv,
                w: gw as f32 / s,
                h: gh as f32 / s,
                bearing_x: metrics.bearing_x as f32 / s,
                bearing_y: metrics.bearing_y as f32 / s,
                advance_x: metrics.advance_x / s,
            }
        };

        self.glyphs.insert((style, ch), glyph);
        Some(glyph)
    }

    pub fn measure(&mut self, style: TextStyle, text: &str) -> f32 {
        let mut x = 0.0f32;
        for ch in text.chars() {
            if let Some(g) = self.ensure_glyph(style, ch) {
                x += g.advance_x;
            }
        }
        x
    }

    pub fn upload_if_dirty(&mut self, gfx: &GfxBackend) {
        if self.dirty {
            let slot = gfx.upload_texture(self.atlas_slot, ATLAS_SIZE, ATLAS_SIZE, &self.atlas_pixels, true);
            if slot > 0 {
                self.atlas_slot = slot;
                self.dirty = false;
            }
        }
    }

    pub fn draw_text(
        &mut self,
        cmds: &mut Vec<DrawCmd>,
        style: TextStyle,
        text: &str,
        x: f32,
        y: f32,
        color: Color,
        clip: [f32; 4],
    ) {
        let ascent = self.faces.get(&style).map(|f| f.ascent).unwrap_or(12.0);
        let baseline_y = y + ascent;
        let mut pen_x = x;
        let slot = self.atlas_slot.max(1);

        for ch in text.chars() {
            if let Some(g) = self.ensure_glyph(style, ch) {
                if g.w > 0.0 && g.h > 0.0 {
                    cmds.push(DrawCmd::tex(TexCmd {
                        x: (pen_x + g.bearing_x).round(),
                        y: (baseline_y - g.bearing_y).round(),
                        w: g.w,
                        h: g.h,
                        u0: g.u0,
                        v0: g.v0,
                        u1: g.u1,
                        v1: g.v1,
                        r: color.0,
                        g: color.1,
                        b: color.2,
                        a: color.3,
                        mode: 0, // R8 alpha glyph
                        tex_slot: slot,
                        corner_radius: 0.0,
                        _pad: 0.0,
                        clip_x: clip[0],
                        clip_y: clip[1],
                        clip_w: clip[2],
                        clip_h: clip[3],
                    }));
                }
                pen_x += g.advance_x;
            }
        }
    }

    /// Draws `text` truncated with `...` if wider than `max_width`, without heap allocations.
    /// Returns the actual rendered pixel width.
    pub fn draw_text_truncated(
        &mut self,
        cmds: &mut Vec<DrawCmd>,
        style: TextStyle,
        text: &str,
        x: f32,
        y: f32,
        max_width: f32,
        color: Color,
        clip: [f32; 4],
    ) -> f32 {
        let full_w = self.measure(style, text);
        if full_w <= max_width {
            self.draw_text(cmds, style, text, x, y, color, clip);
            return full_w;
        }
        let ell_w = self.measure(style, "...");
        let budget = (max_width - ell_w).max(0.0);
        self.scratch_text.clear();
        let mut w = 0.0f32;
        for ch in text.chars() {
            let cw = self.ensure_glyph(style, ch).map(|g| g.advance_x).unwrap_or(0.0);
            if w + cw > budget {
                break;
            }
            self.scratch_text.push(ch);
            w += cw;
        }
        self.scratch_text.push_str("...");
        let final_w = w + ell_w;
        let ascent = self.faces.get(&style).map(|f| f.ascent).unwrap_or(12.0);
        let baseline_y = y + ascent;
        let mut pen_x = x;
        let slot = self.atlas_slot.max(1);
        let mut tmp = std::mem::take(&mut self.scratch_text);
        for ch in tmp.chars() {
            if let Some(g) = self.ensure_glyph(style, ch) {
                if g.w > 0.0 && g.h > 0.0 {
                    cmds.push(DrawCmd::tex(TexCmd {
                        x: (pen_x + g.bearing_x).round(),
                        y: (baseline_y - g.bearing_y).round(),
                        w: g.w,
                        h: g.h,
                        u0: g.u0,
                        v0: g.v0,
                        u1: g.u1,
                        v1: g.v1,
                        r: color.0,
                        g: color.1,
                        b: color.2,
                        a: color.3,
                        mode: 0,
                        tex_slot: slot,
                        corner_radius: 0.0,
                        _pad: 0.0,
                        clip_x: clip[0],
                        clip_y: clip[1],
                        clip_w: clip[2],
                        clip_h: clip[3],
                    }));
                }
                pen_x += g.advance_x;
            }
        }
        tmp.clear();
        self.scratch_text = tmp;
        final_w
    }

    pub fn measure_truncated(&mut self, style: TextStyle, text: &str, max_width: f32) -> f32 {
        let full_w = self.measure(style, text);
        if full_w <= max_width {
            return full_w;
        }
        let ell_w = self.measure(style, "...");
        let budget = (max_width - ell_w).max(0.0);
        let mut w = 0.0f32;
        for ch in text.chars() {
            let cw = self.ensure_glyph(style, ch).map(|g| g.advance_x).unwrap_or(0.0);
            if w + cw > budget {
                break;
            }
            w += cw;
        }
        w + ell_w
    }
}
