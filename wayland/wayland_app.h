#ifndef OPENFILES_WAYLAND_APP_H
#define OPENFILES_WAYLAND_APP_H

#include "openfiles_gfx.h"
#include <wayland-client.h>

typedef struct WaylandApp WaylandApp;

WaylandApp* wl_app_create(
    const char* app_id,
    const char* title,
    uint32_t width,
    uint32_t height,
    char* err_buf,
    int err_cap
);

void wl_app_destroy(WaylandApp* app);

struct wl_display* wl_app_display(WaylandApp* app);
struct wl_surface* wl_app_surface(WaylandApp* app);

int wl_app_poll_events(
    WaylandApp* app,
    OpenFilesEvent* out_events,
    int max_events,
    int timeout_ms
);

void wl_app_get_size(WaylandApp* app, uint32_t* out_w, uint32_t* out_h, float* out_scale);
int wl_app_take_resized(WaylandApp* app);
void wl_app_set_title(WaylandApp* app, const char* title);
void wl_app_set_cursor(WaylandApp* app, uint32_t cursor_shape);
int wl_app_has_server_decorations(WaylandApp* app);
void wl_app_minimize(WaylandApp* app);
void wl_app_toggle_maximize(WaylandApp* app);
void wl_app_interactive_move(WaylandApp* app);
void wl_app_request_close(WaylandApp* app);

void wl_app_set_clipboard(WaylandApp* app, const char* mime_type, const char* data);
int wl_app_get_clipboard(WaylandApp* app, const char* mime_type, char* out_buf, int buf_cap);
int wl_app_take_dropped_uris(WaylandApp* app, char* out_buf, int buf_cap, float* out_x, float* out_y);

#endif // OPENFILES_WAYLAND_APP_H
