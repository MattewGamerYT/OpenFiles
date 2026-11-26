#include "openfiles_gfx.h"
#include "wayland_app.h"
#include "vk_backend.h"

#include <fontconfig/fontconfig.h>
#include <ft2build.h>
#include FT_FREETYPE_H
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct OpenFilesGfx {
    WaylandApp* wl;
    VkBackend* vk;
    char last_err[512];
};

OpenFilesGfx* of_gfx_create(
    const char* app_id,
    const char* title,
    uint32_t width,
    uint32_t height,
    const OpenFilesShaderBlobs* shaders
) {
    OpenFilesGfx* gfx = (OpenFilesGfx*)calloc(1, sizeof(OpenFilesGfx));
    if (!gfx) return NULL;

    gfx->wl = wl_app_create(app_id, title, width, height, gfx->last_err, sizeof(gfx->last_err));
    if (!gfx->wl) {
        fprintf(stderr, "OpenFiles Wayland init failed: %s\n", gfx->last_err);
        free(gfx);
        return NULL;
    }

    uint32_t w = 0, h = 0;
    float scale = 1.0f;
    wl_app_get_size(gfx->wl, &w, &h, &scale);

    uint32_t fb_w = (uint32_t)((float)w * scale);
    uint32_t fb_h = (uint32_t)((float)h * scale);

    gfx->vk = vk_backend_create(
        wl_app_display(gfx->wl),
        wl_app_surface(gfx->wl),
        fb_w,
        fb_h,
        shaders,
        gfx->last_err,
        sizeof(gfx->last_err)
    );
    if (!gfx->vk) {
        fprintf(stderr, "OpenFiles Vulkan init failed: %s\n", gfx->last_err);
        wl_app_destroy(gfx->wl);
        free(gfx);
        return NULL;
    }

    return gfx;
}

void of_gfx_destroy(OpenFilesGfx* gfx) {
    if (!gfx) return;
    if (gfx->vk) vk_backend_destroy(gfx->vk);
    if (gfx->wl) wl_app_destroy(gfx->wl);
    free(gfx);
}

int of_gfx_poll_events(
    OpenFilesGfx* gfx,
    OpenFilesEvent* out_events,
    int max_events,
    int timeout_ms
) {
    if (!gfx || !gfx->wl) return -1;
    int n = wl_app_poll_events(gfx->wl, out_events, max_events, timeout_ms);
    if (wl_app_take_resized(gfx->wl)) {
        uint32_t w = 0, h = 0;
        float scale = 1.0f;
        wl_app_get_size(gfx->wl, &w, &h, &scale);
        vk_backend_notify_resize(gfx->vk, (uint32_t)((float)w * scale), (uint32_t)((float)h * scale));
    }
    return n;
}

void of_gfx_get_size(OpenFilesGfx* gfx, uint32_t* out_w, uint32_t* out_h, float* out_scale) {
    if (!gfx || !gfx->wl) return;
    wl_app_get_size(gfx->wl, out_w, out_h, out_scale);
}

void of_gfx_set_title(OpenFilesGfx* gfx, const char* title) {
    if (gfx && gfx->wl) wl_app_set_title(gfx->wl, title);
}

void of_gfx_set_cursor(OpenFilesGfx* gfx, uint32_t cursor_shape) {
    if (gfx && gfx->wl) wl_app_set_cursor(gfx->wl, cursor_shape);
}

int of_gfx_has_server_decorations(OpenFilesGfx* gfx) {
    return (gfx && gfx->wl) ? wl_app_has_server_decorations(gfx->wl) : 0;
}

void of_gfx_begin_minimize(OpenFilesGfx* gfx) {
    if (gfx && gfx->wl) wl_app_minimize(gfx->wl);
}

void of_gfx_toggle_maximize(OpenFilesGfx* gfx) {
    if (gfx && gfx->wl) wl_app_toggle_maximize(gfx->wl);
}

void of_gfx_begin_interactive_move(OpenFilesGfx* gfx) {
    if (gfx && gfx->wl) wl_app_interactive_move(gfx->wl);
}

void of_gfx_close_window(OpenFilesGfx* gfx) {
    if (gfx && gfx->wl) wl_app_request_close(gfx->wl);
}

void of_gfx_set_clipboard(OpenFilesGfx* gfx, const char* mime_type, const char* data) {
    if (gfx && gfx->wl) wl_app_set_clipboard(gfx->wl, mime_type, data);
}

int of_gfx_get_clipboard(OpenFilesGfx* gfx, const char* mime_type, char* out_buf, int buf_cap) {
    if (!gfx || !gfx->wl) return 0;
    return wl_app_get_clipboard(gfx->wl, mime_type, out_buf, buf_cap);
}

int of_gfx_take_dropped_uris(OpenFilesGfx* gfx, char* out_buf, int buf_cap, float* out_x, float* out_y) {
    if (!gfx || !gfx->wl) return 0;
    return wl_app_take_dropped_uris(gfx->wl, out_buf, buf_cap, out_x, out_y);
}

uint32_t of_gfx_upload_texture(
    OpenFilesGfx* gfx,
    uint32_t slot,
    uint32_t width,
    uint32_t height,
    const uint8_t* pixels,
    int is_alpha_only
) {
    if (!gfx || !gfx->vk) return 0;
    return vk_backend_upload_texture(gfx->vk, slot, width, height, pixels, is_alpha_only);
}

void of_gfx_free_texture(OpenFilesGfx* gfx, uint32_t slot) {
    if (gfx && gfx->vk) vk_backend_free_texture(gfx->vk, slot);
}

int of_gfx_render_frame(
    OpenFilesGfx* gfx,
    float bg_r,
    float bg_g,
    float bg_b,
    const OpenFilesDrawCmd* cmds,
    uint32_t cmd_count
) {
    if (!gfx || !gfx->vk || !gfx->wl) return 0;
    uint32_t w = 0, h = 0;
    float scale = 1.0f;
    wl_app_get_size(gfx->wl, &w, &h, &scale);
    return vk_backend_render_frame(
        gfx->vk, bg_r, bg_g, bg_b, (float)w, (float)h, scale, cmds, cmd_count, gfx->last_err, sizeof(gfx->last_err)
    );
}

const char* of_gfx_get_gpu_name(OpenFilesGfx* gfx) {
    return (gfx && gfx->vk) ? vk_backend_gpu_name(gfx->vk) : "None";
}

int of_gfx_last_error(OpenFilesGfx* gfx, char* buf, int cap) {
    if (!gfx || !buf || cap <= 1) return 0;
    int n = snprintf(buf, (size_t)cap, "%s", gfx->last_err);
    return n > cap - 1 ? cap - 1 : n;
}

int of_font_resolve_path(const char* family_pattern, int monospace, char* out_path, int cap) {
    if (!out_path || cap <= 1) return 0;
    if (!FcInit()) return 0;

    const char* query = (family_pattern && family_pattern[0] != '\0')
        ? family_pattern
        : (monospace ? "monospace" : "sans-serif");

    FcPattern* pat = FcNameParse((const FcChar8*)query);
    if (!pat) return 0;

    FcConfigSubstitute(NULL, pat, FcMatchPattern);
    FcDefaultSubstitute(pat);

    FcResult res;
    FcPattern* match = FcFontMatch(NULL, pat, &res);
    int found = 0;
    if (match) {
        FcChar8* file = NULL;
        if (FcPatternGetString(match, FC_FILE, 0, &file) == FcResultMatch && file) {
            snprintf(out_path, (size_t)cap, "%s", (const char*)file);
            found = 1;
        }
        FcPatternDestroy(match);
    }
    FcPatternDestroy(pat);
    return found;
}

struct OpenFilesFontFace {
    FT_Library lib;
    FT_Face face;
    uint32_t pixel_height;
};

OpenFilesFontFace* of_ft_open_face(const char* font_path, uint32_t pixel_height) {
    if (!font_path) return NULL;
    OpenFilesFontFace* ff = (OpenFilesFontFace*)calloc(1, sizeof(OpenFilesFontFace));
    if (!ff) return NULL;
    if (FT_Init_FreeType(&ff->lib) != 0) {
        free(ff);
        return NULL;
    }
    if (FT_New_Face(ff->lib, font_path, 0, &ff->face) != 0) {
        FT_Done_FreeType(ff->lib);
        free(ff);
        return NULL;
    }
    ff->pixel_height = pixel_height > 0 ? pixel_height : 14;
    FT_Set_Pixel_Sizes(ff->face, 0, ff->pixel_height);
    return ff;
}

void of_ft_close_face(OpenFilesFontFace* face) {
    if (!face) return;
    if (face->face) FT_Done_Face(face->face);
    if (face->lib) FT_Done_FreeType(face->lib);
    free(face);
}

int of_ft_line_height(OpenFilesFontFace* face, float* out_ascent, float* out_descent, float* out_height) {
    if (!face || !face->face) return 0;
    FT_Size_Metrics m = face->face->size->metrics;
    if (out_ascent) *out_ascent = (float)m.ascender / 64.0f;
    if (out_descent) *out_descent = (float)(-m.descender) / 64.0f;
    if (out_height) *out_height = (float)m.height / 64.0f;
    return 1;
}

int of_ft_rasterize_glyph(
    OpenFilesFontFace* face,
    uint32_t codepoint,
    OpenFilesGlyphMetrics* out_metrics,
    uint8_t* out_buf,
    uint32_t buf_cap
) {
    if (!face || !face->face || !out_metrics) return 0;
    if (FT_Load_Char(face->face, (FT_ULong)codepoint, FT_LOAD_RENDER) != 0) {
        return 0;
    }
    FT_GlyphSlot g = face->face->glyph;
    out_metrics->width = g->bitmap.width;
    out_metrics->height = g->bitmap.rows;
    out_metrics->bearing_x = g->bitmap_left;
    out_metrics->bearing_y = g->bitmap_top;
    out_metrics->advance_x = (float)g->advance.x / 64.0f;

    uint32_t needed = g->bitmap.width * g->bitmap.rows;
    if (needed > 0 && out_buf && buf_cap >= needed) {
        for (uint32_t row = 0; row < g->bitmap.rows; row++) {
            const uint8_t* src = g->bitmap.buffer + (size_t)row * (size_t)abs(g->bitmap.pitch);
            memcpy(out_buf + (size_t)row * g->bitmap.width, src, g->bitmap.width);
        }
    }
    return 1;
}
