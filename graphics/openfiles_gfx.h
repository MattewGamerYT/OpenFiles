#ifndef OPENFILES_GFX_H
#define OPENFILES_GFX_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct OpenFilesGfx OpenFilesGfx;

enum {
    OF_EVENT_NONE = 0,
    OF_EVENT_RESIZE = 1,
    OF_EVENT_CLOSE = 2,
    OF_EVENT_POINTER_MOTION = 3,
    OF_EVENT_POINTER_BUTTON = 4,
    OF_EVENT_POINTER_AXIS = 5,
    OF_EVENT_KEY = 6,
    OF_EVENT_FOCUS = 7,
    OF_EVENT_DND_DROP = 8
};

enum {
    OF_MOD_SHIFT = 1 << 0,
    OF_MOD_CTRL  = 1 << 1,
    OF_MOD_ALT   = 1 << 2,
    OF_MOD_SUPER = 1 << 3
};

enum {
    OF_BTN_LEFT   = 1,
    OF_BTN_RIGHT  = 2,
    OF_BTN_MIDDLE = 3,
    OF_BTN_BACK   = 4,
    OF_BTN_FWD    = 5
};

enum {
    OF_CURSOR_DEFAULT = 0,
    OF_CURSOR_POINTER = 1,
    OF_CURSOR_TEXT    = 2,
    OF_CURSOR_EW_RESIZE = 3
};

enum {
    OF_DRAW_RECT = 0,
    OF_DRAW_TEX  = 1
};

typedef struct OpenFilesEvent {
    uint32_t kind;
    uint32_t modifiers;
    float x;
    float y;
    float dx;
    float dy;
    uint32_t button_or_key;
    uint32_t keysym;
    uint32_t pressed;
    uint32_t width;
    uint32_t height;
    float scale;
    uint32_t utf8_len;
    uint8_t utf8[32];
} OpenFilesEvent;

typedef struct OpenFilesRectCmd {
    float x, y, w, h;
    float r, g, b, a;
    float border_r, border_g, border_b, border_a;
    float corner_radius;
    float border_width;
    float shadow_softness;
    float _pad;
    float clip_x, clip_y, clip_w, clip_h;
} OpenFilesRectCmd;

typedef struct OpenFilesTexCmd {
    float x, y, w, h;
    float u0, v0, u1, v1;
    float r, g, b, a;
    uint32_t mode; // 0 = R8 alpha glyph, 1 = RGBA8 texture
    uint32_t tex_slot;
    float corner_radius;
    float _pad;
    float clip_x, clip_y, clip_w, clip_h;
} OpenFilesTexCmd;

typedef struct OpenFilesDrawCmd {
    uint32_t kind; // OF_DRAW_RECT or OF_DRAW_TEX
    uint32_t _pad[3];
    union {
        OpenFilesRectCmd rect;
        OpenFilesTexCmd tex;
    } data;
} OpenFilesDrawCmd;

typedef struct OpenFilesShaderBlobs {
    const uint8_t* rect_vert;
    uint32_t rect_vert_len;
    const uint8_t* rect_frag;
    uint32_t rect_frag_len;
    const uint8_t* tex_vert;
    uint32_t tex_vert_len;
    const uint8_t* tex_frag;
    uint32_t tex_frag_len;
} OpenFilesShaderBlobs;

OpenFilesGfx* of_gfx_create(
    const char* app_id,
    const char* title,
    uint32_t width,
    uint32_t height,
    const OpenFilesShaderBlobs* shaders
);

void of_gfx_destroy(OpenFilesGfx* gfx);

int of_gfx_poll_events(
    OpenFilesGfx* gfx,
    OpenFilesEvent* out_events,
    int max_events,
    int timeout_ms
);

void of_gfx_get_size(
    OpenFilesGfx* gfx,
    uint32_t* out_w,
    uint32_t* out_h,
    float* out_scale
);

void of_gfx_set_title(OpenFilesGfx* gfx, const char* title);
void of_gfx_set_cursor(OpenFilesGfx* gfx, uint32_t cursor_shape);
int of_gfx_has_server_decorations(OpenFilesGfx* gfx);
void of_gfx_begin_minimize(OpenFilesGfx* gfx);
void of_gfx_toggle_maximize(OpenFilesGfx* gfx);
void of_gfx_begin_interactive_move(OpenFilesGfx* gfx);
void of_gfx_close_window(OpenFilesGfx* gfx);

void of_gfx_set_clipboard(OpenFilesGfx* gfx, const char* mime_type, const char* data);
int of_gfx_get_clipboard(OpenFilesGfx* gfx, const char* mime_type, char* out_buf, int buf_cap);
int of_gfx_take_dropped_uris(OpenFilesGfx* gfx, char* out_buf, int buf_cap, float* out_x, float* out_y);

// Texture management: slot 0 = create new slot (returned >0), or pass existing slot to update in-place.
uint32_t of_gfx_upload_texture(
    OpenFilesGfx* gfx,
    uint32_t slot,
    uint32_t width,
    uint32_t height,
    const uint8_t* pixels,
    int is_alpha_only
);

void of_gfx_free_texture(OpenFilesGfx* gfx, uint32_t slot);

int of_gfx_render_frame(
    OpenFilesGfx* gfx,
    float bg_r,
    float bg_g,
    float bg_b,
    const OpenFilesDrawCmd* cmds,
    uint32_t cmd_count
);

const char* of_gfx_get_gpu_name(OpenFilesGfx* gfx);
int of_gfx_last_error(OpenFilesGfx* gfx, char* buf, int cap);

// Fontconfig + FreeType helpers for native Linux font resolution and glyph rasterization
typedef struct OpenFilesFontFace OpenFilesFontFace;

typedef struct OpenFilesGlyphMetrics {
    uint32_t width;
    uint32_t height;
    int32_t bearing_x;
    int32_t bearing_y;
    float advance_x;
} OpenFilesGlyphMetrics;

int of_font_resolve_path(const char* family_pattern, int monospace, char* out_path, int cap);
OpenFilesFontFace* of_ft_open_face(const char* font_path, uint32_t pixel_height);
void of_ft_close_face(OpenFilesFontFace* face);
int of_ft_line_height(OpenFilesFontFace* face, float* out_ascent, float* out_descent, float* out_height);
int of_ft_rasterize_glyph(
    OpenFilesFontFace* face,
    uint32_t codepoint,
    OpenFilesGlyphMetrics* out_metrics,
    uint8_t* out_buf,
    uint32_t buf_cap
);

#ifdef __cplusplus
}
#endif

#endif // OPENFILES_GFX_H
