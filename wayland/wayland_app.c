#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif

#include "wayland_app.h"
#include "xdg-shell-client-protocol.h"
#include "xdg-decoration-unstable-v1-client-protocol.h"

#include <wayland-cursor.h>
#include <xkbcommon/xkbcommon.h>

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

#define MAX_EVENT_QUEUE 256
#define MAX_CLIPBOARD_BYTES (256 * 1024)

struct WaylandApp {
    struct wl_display* display;
    struct wl_registry* registry;
    struct wl_compositor* compositor;
    struct wl_shm* shm;
    struct wl_surface* surface;
    struct xdg_wm_base* wm_base;
    struct xdg_surface* xdg_surface;
    struct xdg_toplevel* xdg_toplevel;
    struct zxdg_decoration_manager_v1* deco_manager;
    struct zxdg_toplevel_decoration_v1* toplevel_deco;

    struct wl_seat* seat;
    struct wl_pointer* pointer;
    struct wl_keyboard* keyboard;
    struct wl_data_device_manager* data_dev_mgr;
    struct wl_data_device* data_device;

    // Cursor support
    struct wl_cursor_theme* cursor_theme;
    struct wl_surface* cursor_surface;
    struct wl_cursor* cursor_default;
    struct wl_cursor* cursor_pointer;
    struct wl_cursor* cursor_text;
    struct wl_cursor* cursor_ew_resize;
    uint32_t current_cursor;
    uint32_t last_pointer_enter_serial;
    uint32_t last_input_serial;

    // Keyboard / xkbcommon
    struct xkb_context* xkb_ctx;
    struct xkb_keymap* xkb_keymap;
    struct xkb_state* xkb_state;
    uint32_t modifiers;

    // Key repeat state
    int32_t repeat_rate;
    int32_t repeat_delay_ms;
    uint32_t repeat_key;
    uint64_t next_repeat_ms;
    int repeat_active;

    // Clipboard & Drag-and-Drop
    struct wl_data_source* clipboard_source;
    char* clipboard_mime;
    char* clipboard_data;
    struct wl_data_offer* selection_offer;
    int pending_offer_has_uri_list;
    int pending_offer_has_text;
    int selection_has_uri_list;
    int selection_has_text;

    struct wl_data_offer* dnd_offer;
    int dnd_has_uri_list;
    float dnd_x;
    float dnd_y;
    char* dropped_uris;
    float dropped_x;
    float dropped_y;

    // Window state
    uint32_t width;
    uint32_t height;
    float scale;
    int configured;
    int maximized;
    int server_decorations;
    int resized;
    int should_close;

    // Pointer tracking
    float pointer_x;
    float pointer_y;

    // Event ring buffer
    OpenFilesEvent events[MAX_EVENT_QUEUE];
    int event_head;
    int event_tail;
};

static uint64_t monotonic_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000ULL + (uint64_t)(ts.tv_nsec / 1000000ULL);
}

static void push_event(WaylandApp* app, const OpenFilesEvent* ev) {
    int next = (app->event_tail + 1) % MAX_EVENT_QUEUE;
    if (next == app->event_head) {
        // Drop oldest if queue overflows
        app->event_head = (app->event_head + 1) % MAX_EVENT_QUEUE;
    }
    app->events[app->event_tail] = *ev;
    app->event_tail = next;
}

static int pop_event(WaylandApp* app, OpenFilesEvent* out) {
    if (app->event_head == app->event_tail) {
        return 0;
    }
    *out = app->events[app->event_head];
    app->event_head = (app->event_head + 1) % MAX_EVENT_QUEUE;
    return 1;
}

static void update_modifiers(WaylandApp* app) {
    if (!app->xkb_state) return;
    uint32_t mods = 0;
    if (xkb_state_mod_name_is_active(app->xkb_state, XKB_MOD_NAME_SHIFT, XKB_STATE_MODS_EFFECTIVE) > 0)
        mods |= OF_MOD_SHIFT;
    if (xkb_state_mod_name_is_active(app->xkb_state, XKB_MOD_NAME_CTRL, XKB_STATE_MODS_EFFECTIVE) > 0)
        mods |= OF_MOD_CTRL;
    if (xkb_state_mod_name_is_active(app->xkb_state, XKB_MOD_NAME_ALT, XKB_STATE_MODS_EFFECTIVE) > 0)
        mods |= OF_MOD_ALT;
    if (xkb_state_mod_name_is_active(app->xkb_state, XKB_MOD_NAME_LOGO, XKB_STATE_MODS_EFFECTIVE) > 0)
        mods |= OF_MOD_SUPER;
    app->modifiers = mods;
}

static void emit_key_event(WaylandApp* app, uint32_t keycode_xkb, uint32_t pressed) {
    if (!app->xkb_state) return;
    OpenFilesEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.kind = OF_EVENT_KEY;
    ev.modifiers = app->modifiers;
    ev.button_or_key = keycode_xkb;
    ev.pressed = pressed;
    ev.keysym = (uint32_t)xkb_state_key_get_one_sym(app->xkb_state, keycode_xkb);

    if (pressed) {
        int len = xkb_state_key_get_utf8(app->xkb_state, keycode_xkb, (char*)ev.utf8, sizeof(ev.utf8) - 1);
        if (len > 0) {
            ev.utf8_len = (uint32_t)len;
        }
    }
    push_event(app, &ev);
}

// --- xdg_wm_base ---
static void xdg_wm_base_ping(void* data, struct xdg_wm_base* wm_base, uint32_t serial) {
    (void)data;
    xdg_wm_base_pong(wm_base, serial);
}

static const struct xdg_wm_base_listener wm_base_listener = {
    .ping = xdg_wm_base_ping,
};

// --- xdg_surface ---
static void xdg_surface_configure(void* data, struct xdg_surface* xdg_surface, uint32_t serial) {
    WaylandApp* app = (WaylandApp*)data;
    xdg_surface_ack_configure(xdg_surface, serial);
    app->configured = 1;
}

static const struct xdg_surface_listener xdg_surface_listener = {
    .configure = xdg_surface_configure,
};

// --- xdg_toplevel ---
static void xdg_toplevel_configure(
    void* data,
    struct xdg_toplevel* toplevel,
    int32_t width,
    int32_t height,
    struct wl_array* states
) {
    (void)toplevel;
    WaylandApp* app = (WaylandApp*)data;

    int is_max = 0;
    uint32_t* st;
    wl_array_for_each(st, states) {
        if (*st == XDG_TOPLEVEL_STATE_MAXIMIZED) {
            is_max = 1;
        }
    }
    app->maximized = is_max;

    uint32_t new_w = width > 0 ? (uint32_t)width : app->width;
    uint32_t new_h = height > 0 ? (uint32_t)height : app->height;
    if (new_w != app->width || new_h != app->height) {
        app->width = new_w;
        app->height = new_h;
        app->resized = 1;

        OpenFilesEvent ev;
        memset(&ev, 0, sizeof(ev));
        ev.kind = OF_EVENT_RESIZE;
        ev.width = new_w;
        ev.height = new_h;
        ev.scale = app->scale;
        push_event(app, &ev);
    }
}

static void xdg_toplevel_close(void* data, struct xdg_toplevel* toplevel) {
    (void)toplevel;
    WaylandApp* app = (WaylandApp*)data;
    app->should_close = 1;
    OpenFilesEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.kind = OF_EVENT_CLOSE;
    push_event(app, &ev);
}

static void xdg_toplevel_configure_bounds(void* data, struct xdg_toplevel* toplevel, int32_t w, int32_t h) {
    (void)data; (void)toplevel; (void)w; (void)h;
}

static void xdg_toplevel_wm_capabilities(void* data, struct xdg_toplevel* toplevel, struct wl_array* caps) {
    (void)data; (void)toplevel; (void)caps;
}

static const struct xdg_toplevel_listener xdg_toplevel_listener = {
    .configure = xdg_toplevel_configure,
    .close = xdg_toplevel_close,
    .configure_bounds = xdg_toplevel_configure_bounds,
    .wm_capabilities = xdg_toplevel_wm_capabilities,
};

// --- zxdg_toplevel_decoration_v1 ---
static void deco_configure(void* data, struct zxdg_toplevel_decoration_v1* deco, uint32_t mode) {
    (void)deco;
    WaylandApp* app = (WaylandApp*)data;
    app->server_decorations = (mode == ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE) ? 1 : 0;
}

static const struct zxdg_toplevel_decoration_v1_listener deco_listener = {
    .configure = deco_configure,
};

// --- wl_output ---
static void output_geometry(void* d, struct wl_output* o, int32_t x, int32_t y, int32_t pw, int32_t ph, int32_t sp, const char* mk, const char* md, int32_t tr) {
    (void)d; (void)o; (void)x; (void)y; (void)pw; (void)ph; (void)sp; (void)mk; (void)md; (void)tr;
}
static void output_mode(void* d, struct wl_output* o, uint32_t fl, int32_t w, int32_t h, int32_t r) {
    (void)d; (void)o; (void)fl; (void)w; (void)h; (void)r;
}
static void output_done(void* d, struct wl_output* o) { (void)d; (void)o; }
static void output_scale(void* data, struct wl_output* o, int32_t factor) {
    (void)o;
    WaylandApp* app = (WaylandApp*)data;
    if (factor >= 1 && (float)factor != app->scale) {
        app->scale = (float)factor;
        if (app->surface) {
            wl_surface_set_buffer_scale(app->surface, factor);
        }
        app->resized = 1;
        OpenFilesEvent ev;
        memset(&ev, 0, sizeof(ev));
        ev.kind = OF_EVENT_RESIZE;
        ev.width = app->width;
        ev.height = app->height;
        ev.scale = app->scale;
        push_event(app, &ev);
    }
}
static void output_name(void* d, struct wl_output* o, const char* n) { (void)d; (void)o; (void)n; }
static void output_description(void* d, struct wl_output* o, const char* desc) { (void)d; (void)o; (void)desc; }

static const struct wl_output_listener output_listener = {
    .geometry = output_geometry,
    .mode = output_mode,
    .done = output_done,
    .scale = output_scale,
    .name = output_name,
    .description = output_description,
};

// --- wl_pointer ---
static void apply_cursor(WaylandApp* app) {
    if (!app->pointer || !app->cursor_surface) return;
    struct wl_cursor* cur = app->cursor_default;
    if (app->current_cursor == OF_CURSOR_POINTER && app->cursor_pointer) cur = app->cursor_pointer;
    else if (app->current_cursor == OF_CURSOR_TEXT && app->cursor_text) cur = app->cursor_text;
    else if (app->current_cursor == OF_CURSOR_EW_RESIZE && app->cursor_ew_resize) cur = app->cursor_ew_resize;
    if (!cur || cur->image_count == 0) return;

    struct wl_cursor_image* img = cur->images[0];
    struct wl_buffer* buf = wl_cursor_image_get_buffer(img);
    if (!buf) return;

    wl_pointer_set_cursor(
        app->pointer,
        app->last_pointer_enter_serial,
        app->cursor_surface,
        (int32_t)img->hotspot_x,
        (int32_t)img->hotspot_y
    );
    wl_surface_attach(app->cursor_surface, buf, 0, 0);
    wl_surface_damage_buffer(app->cursor_surface, 0, 0, (int32_t)img->width, (int32_t)img->height);
    wl_surface_commit(app->cursor_surface);
}

static void pointer_enter(void* data, struct wl_pointer* p, uint32_t serial, struct wl_surface* surf, wl_fixed_t sx, wl_fixed_t sy) {
    (void)p; (void)surf;
    WaylandApp* app = (WaylandApp*)data;
    app->last_pointer_enter_serial = serial;
    app->pointer_x = (float)wl_fixed_to_double(sx);
    app->pointer_y = (float)wl_fixed_to_double(sy);
    apply_cursor(app);

    OpenFilesEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.kind = OF_EVENT_POINTER_MOTION;
    ev.x = app->pointer_x;
    ev.y = app->pointer_y;
    ev.modifiers = app->modifiers;
    push_event(app, &ev);
}

static void pointer_leave(void* data, struct wl_pointer* p, uint32_t serial, struct wl_surface* surf) {
    (void)data; (void)p; (void)serial; (void)surf;
}

static void pointer_motion(void* data, struct wl_pointer* p, uint32_t time, wl_fixed_t sx, wl_fixed_t sy) {
    (void)p; (void)time;
    WaylandApp* app = (WaylandApp*)data;
    app->pointer_x = (float)wl_fixed_to_double(sx);
    app->pointer_y = (float)wl_fixed_to_double(sy);

    OpenFilesEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.kind = OF_EVENT_POINTER_MOTION;
    ev.x = app->pointer_x;
    ev.y = app->pointer_y;
    ev.modifiers = app->modifiers;
    push_event(app, &ev);
}

static void pointer_button(void* data, struct wl_pointer* p, uint32_t serial, uint32_t time, uint32_t button, uint32_t state) {
    (void)p; (void)time;
    WaylandApp* app = (WaylandApp*)data;
    app->last_input_serial = serial;

    uint32_t mapped = 0;
    if (button == 272) mapped = OF_BTN_LEFT;
    else if (button == 273) mapped = OF_BTN_RIGHT;
    else if (button == 274) mapped = OF_BTN_MIDDLE;
    else if (button == 275) mapped = OF_BTN_BACK;
    else if (button == 276) mapped = OF_BTN_FWD;
    else mapped = button;

    OpenFilesEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.kind = OF_EVENT_POINTER_BUTTON;
    ev.button_or_key = mapped;
    ev.pressed = (state == WL_POINTER_BUTTON_STATE_PRESSED) ? 1 : 0;
    ev.x = app->pointer_x;
    ev.y = app->pointer_y;
    ev.modifiers = app->modifiers;
    push_event(app, &ev);
}

static void pointer_axis(void* data, struct wl_pointer* p, uint32_t time, uint32_t axis, wl_fixed_t value) {
    (void)p; (void)time;
    WaylandApp* app = (WaylandApp*)data;
    float v = (float)wl_fixed_to_double(value);

    OpenFilesEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.kind = OF_EVENT_POINTER_AXIS;
    ev.x = app->pointer_x;
    ev.y = app->pointer_y;
    ev.modifiers = app->modifiers;
    if (axis == WL_POINTER_AXIS_VERTICAL_SCROLL) ev.dy = v;
    else ev.dx = v;
    push_event(app, &ev);
}

static void pointer_frame(void* d, struct wl_pointer* p) { (void)d; (void)p; }
static void pointer_axis_source(void* d, struct wl_pointer* p, uint32_t s) { (void)d; (void)p; (void)s; }
static void pointer_axis_stop(void* d, struct wl_pointer* p, uint32_t t, uint32_t a) { (void)d; (void)p; (void)t; (void)a; }
static void pointer_axis_discrete(void* d, struct wl_pointer* p, uint32_t a, int32_t disc) { (void)d; (void)p; (void)a; (void)disc; }

static const struct wl_pointer_listener pointer_listener = {
    .enter = pointer_enter,
    .leave = pointer_leave,
    .motion = pointer_motion,
    .button = pointer_button,
    .axis = pointer_axis,
    .frame = pointer_frame,
    .axis_source = pointer_axis_source,
    .axis_stop = pointer_axis_stop,
    .axis_discrete = pointer_axis_discrete,
};

// --- wl_keyboard ---
static void keyboard_keymap(void* data, struct wl_keyboard* kb, uint32_t format, int32_t fd, uint32_t size) {
    (void)kb;
    WaylandApp* app = (WaylandApp*)data;
    if (format != WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1) {
        close(fd);
        return;
    }

    char* map_shm = (char*)mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0);
    if (map_shm == MAP_FAILED) {
        close(fd);
        return;
    }

    if (app->xkb_state) { xkb_state_unref(app->xkb_state); app->xkb_state = NULL; }
    if (app->xkb_keymap) { xkb_keymap_unref(app->xkb_keymap); app->xkb_keymap = NULL; }

    app->xkb_keymap = xkb_keymap_new_from_string(
        app->xkb_ctx, map_shm, XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS
    );
    munmap(map_shm, size);
    close(fd);

    if (app->xkb_keymap) {
        app->xkb_state = xkb_state_new(app->xkb_keymap);
    }
}

static void keyboard_enter(void* data, struct wl_keyboard* kb, uint32_t serial, struct wl_surface* surf, struct wl_array* keys) {
    (void)kb; (void)serial; (void)surf; (void)keys;
    WaylandApp* app = (WaylandApp*)data;
    OpenFilesEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.kind = OF_EVENT_FOCUS;
    ev.pressed = 1;
    push_event(app, &ev);
}

static void keyboard_leave(void* data, struct wl_keyboard* kb, uint32_t serial, struct wl_surface* surf) {
    (void)kb; (void)serial; (void)surf;
    WaylandApp* app = (WaylandApp*)data;
    app->repeat_active = 0;
    OpenFilesEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.kind = OF_EVENT_FOCUS;
    ev.pressed = 0;
    push_event(app, &ev);
}

static void keyboard_key(void* data, struct wl_keyboard* kb, uint32_t serial, uint32_t time, uint32_t key, uint32_t state) {
    (void)kb; (void)time;
    WaylandApp* app = (WaylandApp*)data;
    app->last_input_serial = serial;

    uint32_t xkb_key = key + 8;
    uint32_t pressed = (state == WL_KEYBOARD_KEY_STATE_PRESSED) ? 1 : 0;

    if (pressed) {
        emit_key_event(app, xkb_key, 1);
        if (app->xkb_keymap && xkb_keymap_key_repeats(app->xkb_keymap, xkb_key) && app->repeat_rate > 0) {
            app->repeat_active = 1;
            app->repeat_key = xkb_key;
            app->next_repeat_ms = monotonic_ms() + (uint64_t)app->repeat_delay_ms;
        }
    } else {
        if (app->repeat_active && app->repeat_key == xkb_key) {
            app->repeat_active = 0;
        }
        emit_key_event(app, xkb_key, 0);
    }
}

static void keyboard_modifiers(void* data, struct wl_keyboard* kb, uint32_t serial, uint32_t depressed, uint32_t latched, uint32_t locked, uint32_t group) {
    (void)kb; (void)serial;
    WaylandApp* app = (WaylandApp*)data;
    if (app->xkb_state) {
        xkb_state_update_mask(app->xkb_state, depressed, latched, locked, 0, 0, group);
        update_modifiers(app);
    }
}

static void keyboard_repeat_info(void* data, struct wl_keyboard* kb, int32_t rate, int32_t delay) {
    (void)kb;
    WaylandApp* app = (WaylandApp*)data;
    app->repeat_rate = rate;
    app->repeat_delay_ms = delay;
}

static const struct wl_keyboard_listener keyboard_listener = {
    .keymap = keyboard_keymap,
    .enter = keyboard_enter,
    .leave = keyboard_leave,
    .key = keyboard_key,
    .modifiers = keyboard_modifiers,
    .repeat_info = keyboard_repeat_info,
};

// --- wl_seat ---
static void seat_capabilities(void* data, struct wl_seat* seat, uint32_t caps) {
    WaylandApp* app = (WaylandApp*)data;
    if ((caps & WL_SEAT_CAPABILITY_POINTER) && !app->pointer) {
        app->pointer = wl_seat_get_pointer(seat);
        wl_pointer_add_listener(app->pointer, &pointer_listener, app);
    }
    if ((caps & WL_SEAT_CAPABILITY_KEYBOARD) && !app->keyboard) {
        app->keyboard = wl_seat_get_keyboard(seat);
        wl_keyboard_add_listener(app->keyboard, &keyboard_listener, app);
    }
}

static void seat_name(void* data, struct wl_seat* seat, const char* name) {
    (void)data; (void)seat; (void)name;
}

static const struct wl_seat_listener seat_listener = {
    .capabilities = seat_capabilities,
    .name = seat_name,
};

// --- wl_data_offer / wl_data_device / wl_data_source ---
static void data_offer_offer(void* data, struct wl_data_offer* offer, const char* mime_type) {
    WaylandApp* app = (WaylandApp*)data;
    if (!mime_type) return;
    if (strcmp(mime_type, "text/uri-list") == 0 || strcmp(mime_type, "x-special/gnome-copied-files") == 0) {
        if (offer == app->dnd_offer) app->dnd_has_uri_list = 1;
        else app->pending_offer_has_uri_list = 1;
    } else if (strcmp(mime_type, "text/plain;charset=utf-8") == 0 || strcmp(mime_type, "text/plain") == 0) {
        if (offer != app->dnd_offer) app->pending_offer_has_text = 1;
    }
}

static void data_offer_source_actions(void* d, struct wl_data_offer* o, uint32_t a) { (void)d; (void)o; (void)a; }
static void data_offer_action(void* d, struct wl_data_offer* o, uint32_t a) { (void)d; (void)o; (void)a; }

static const struct wl_data_offer_listener data_offer_listener = {
    .offer = data_offer_offer,
    .source_actions = data_offer_source_actions,
    .action = data_offer_action,
};

static char* read_offer_fd(WaylandApp* app, struct wl_data_offer* offer, const char* mime_type, int* out_len) {
    int fds[2];
    if (pipe(fds) != 0) return NULL;
    wl_data_offer_receive(offer, mime_type, fds[1]);
    close(fds[1]);
    wl_display_flush(app->display);

    // Non-blocking bounded read so an unresponsive clipboard owner cannot stall the UI
    int flags = fcntl(fds[0], F_GETFL, 0);
    if (flags >= 0) {
        fcntl(fds[0], F_SETFL, flags | O_NONBLOCK);
    }

    char* buf = (char*)malloc(MAX_CLIPBOARD_BYTES);
    if (!buf) {
        close(fds[0]);
        return NULL;
    }

    int total = 0;
    uint64_t deadline = monotonic_ms() + 350ULL;
    while (total < MAX_CLIPBOARD_BYTES - 1) {
        ssize_t n = read(fds[0], buf + total, (size_t)(MAX_CLIPBOARD_BYTES - 1 - total));
        if (n > 0) {
            total += (int)n;
            continue;
        }
        if (n == 0) {
            break;
        }
        if (errno != EAGAIN && errno != EWOULDBLOCK && errno != EINTR) {
            break;
        }
        uint64_t now = monotonic_ms();
        if (now >= deadline) {
            break;
        }
        struct pollfd pfd = { .fd = fds[0], .events = POLLIN, .revents = 0 };
        int rem = (int)(deadline - now);
        if (poll(&pfd, 1, rem) <= 0) {
            break;
        }
    }
    close(fds[0]);
    buf[total] = '\0';
    if (out_len) *out_len = total;
    return buf;
}

static void data_device_data_offer(void* data, struct wl_data_device* dev, struct wl_data_offer* offer) {
    (void)dev;
    WaylandApp* app = (WaylandApp*)data;
    app->pending_offer_has_uri_list = 0;
    app->pending_offer_has_text = 0;
    wl_data_offer_add_listener(offer, &data_offer_listener, app);
}

static void data_device_enter(void* data, struct wl_data_device* dev, uint32_t serial, struct wl_surface* surf, wl_fixed_t x, wl_fixed_t y, struct wl_data_offer* offer) {
    (void)dev; (void)surf;
    WaylandApp* app = (WaylandApp*)data;
    app->dnd_offer = offer;
    app->dnd_has_uri_list = 0;
    app->dnd_x = (float)wl_fixed_to_double(x);
    app->dnd_y = (float)wl_fixed_to_double(y);
    if (offer) {
        wl_data_offer_accept(offer, serial, "text/uri-list");
        wl_data_offer_set_actions(
            offer,
            WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY | WL_DATA_DEVICE_MANAGER_DND_ACTION_MOVE,
            WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY
        );
    }
}

static void data_device_leave(void* data, struct wl_data_device* dev) {
    (void)dev;
    WaylandApp* app = (WaylandApp*)data;
    if (app->dnd_offer) {
        wl_data_offer_destroy(app->dnd_offer);
        app->dnd_offer = NULL;
    }
}

static void data_device_motion(void* data, struct wl_data_device* dev, uint32_t time, wl_fixed_t x, wl_fixed_t y) {
    (void)dev; (void)time;
    WaylandApp* app = (WaylandApp*)data;
    app->dnd_x = (float)wl_fixed_to_double(x);
    app->dnd_y = (float)wl_fixed_to_double(y);
}

static void data_device_drop(void* data, struct wl_data_device* dev) {
    (void)dev;
    WaylandApp* app = (WaylandApp*)data;
    if (!app->dnd_offer) return;
    int len = 0;
    char* uris = read_offer_fd(app, app->dnd_offer, "text/uri-list", &len);
    wl_data_offer_finish(app->dnd_offer);
    wl_data_offer_destroy(app->dnd_offer);
    app->dnd_offer = NULL;

    if (uris && len > 0) {
        free(app->dropped_uris);
        app->dropped_uris = uris;
        app->dropped_x = app->dnd_x;
        app->dropped_y = app->dnd_y;

        OpenFilesEvent ev;
        memset(&ev, 0, sizeof(ev));
        ev.kind = OF_EVENT_DND_DROP;
        ev.x = app->dnd_x;
        ev.y = app->dnd_y;
        push_event(app, &ev);
    } else {
        free(uris);
    }
}

static void data_device_selection(void* data, struct wl_data_device* dev, struct wl_data_offer* offer) {
    (void)dev;
    WaylandApp* app = (WaylandApp*)data;
    if (app->selection_offer && app->selection_offer != offer) {
        wl_data_offer_destroy(app->selection_offer);
    }
    app->selection_offer = offer;
    if (offer) {
        app->selection_has_uri_list = app->pending_offer_has_uri_list;
        app->selection_has_text = app->pending_offer_has_text;
    } else {
        app->selection_has_uri_list = 0;
        app->selection_has_text = 0;
    }
    app->pending_offer_has_uri_list = 0;
    app->pending_offer_has_text = 0;
}

static const struct wl_data_device_listener data_device_listener = {
    .data_offer = data_device_data_offer,
    .enter = data_device_enter,
    .leave = data_device_leave,
    .motion = data_device_motion,
    .drop = data_device_drop,
    .selection = data_device_selection,
};

static void data_source_target(void* d, struct wl_data_source* s, const char* m) { (void)d; (void)s; (void)m; }
static void data_source_send(void* data, struct wl_data_source* source, const char* mime_type, int32_t fd) {
    (void)source; (void)mime_type;
    WaylandApp* app = (WaylandApp*)data;
    if (app->clipboard_data) {
        size_t len = strlen(app->clipboard_data);
        size_t off = 0;
        while (off < len) {
            ssize_t w = write(fd, app->clipboard_data + off, len - off);
            if (w <= 0) break;
            off += (size_t)w;
        }
    }
    close(fd);
}
static void data_source_cancelled(void* data, struct wl_data_source* source) {
    WaylandApp* app = (WaylandApp*)data;
    if (app->clipboard_source == source) {
        wl_data_source_destroy(source);
        app->clipboard_source = NULL;
        free(app->clipboard_data);
        app->clipboard_data = NULL;
        free(app->clipboard_mime);
        app->clipboard_mime = NULL;
    }
}
static void data_source_dnd_drop_performed(void* d, struct wl_data_source* s) { (void)d; (void)s; }
static void data_source_dnd_finished(void* d, struct wl_data_source* s) { (void)d; (void)s; }
static void data_source_action(void* d, struct wl_data_source* s, uint32_t a) { (void)d; (void)s; (void)a; }

static const struct wl_data_source_listener data_source_listener = {
    .target = data_source_target,
    .send = data_source_send,
    .cancelled = data_source_cancelled,
    .dnd_drop_performed = data_source_dnd_drop_performed,
    .dnd_finished = data_source_dnd_finished,
    .action = data_source_action,
};

// --- wl_registry ---
static void registry_global(void* data, struct wl_registry* reg, uint32_t name, const char* iface, uint32_t version) {
    WaylandApp* app = (WaylandApp*)data;
    if (strcmp(iface, wl_compositor_interface.name) == 0) {
        uint32_t v = version >= 4 ? 4 : version;
        app->compositor = (struct wl_compositor*)wl_registry_bind(reg, name, &wl_compositor_interface, v);
    } else if (strcmp(iface, wl_shm_interface.name) == 0) {
        app->shm = (struct wl_shm*)wl_registry_bind(reg, name, &wl_shm_interface, 1);
    } else if (strcmp(iface, xdg_wm_base_interface.name) == 0) {
        uint32_t v = version >= 2 ? 2 : 1;
        app->wm_base = (struct xdg_wm_base*)wl_registry_bind(reg, name, &xdg_wm_base_interface, v);
        xdg_wm_base_add_listener(app->wm_base, &wm_base_listener, app);
    } else if (strcmp(iface, zxdg_decoration_manager_v1_interface.name) == 0) {
        app->deco_manager = (struct zxdg_decoration_manager_v1*)wl_registry_bind(reg, name, &zxdg_decoration_manager_v1_interface, 1);
    } else if (strcmp(iface, wl_seat_interface.name) == 0) {
        uint32_t v = version >= 5 ? 5 : version;
        app->seat = (struct wl_seat*)wl_registry_bind(reg, name, &wl_seat_interface, v);
        wl_seat_add_listener(app->seat, &seat_listener, app);
    } else if (strcmp(iface, wl_data_device_manager_interface.name) == 0) {
        uint32_t v = version >= 3 ? 3 : version;
        app->data_dev_mgr = (struct wl_data_device_manager*)wl_registry_bind(reg, name, &wl_data_device_manager_interface, v);
    } else if (strcmp(iface, wl_output_interface.name) == 0) {
        uint32_t v = version >= 2 ? 2 : version;
        struct wl_output* out = (struct wl_output*)wl_registry_bind(reg, name, &wl_output_interface, v);
        wl_output_add_listener(out, &output_listener, app);
    }
}

static void registry_global_remove(void* d, struct wl_registry* r, uint32_t n) {
    (void)d; (void)r; (void)n;
}

static const struct wl_registry_listener registry_listener = {
    .global = registry_global,
    .global_remove = registry_global_remove,
};

WaylandApp* wl_app_create(
    const char* app_id,
    const char* title,
    uint32_t width,
    uint32_t height,
    char* err_buf,
    int err_cap
) {
    WaylandApp* app = (WaylandApp*)calloc(1, sizeof(WaylandApp));
    if (!app) {
        snprintf(err_buf, (size_t)err_cap, "Out of memory allocating WaylandApp");
        return NULL;
    }

    app->width = width > 0 ? width : 1200;
    app->height = height > 0 ? height : 760;
    app->scale = 1.0f;
    app->repeat_rate = 25;
    app->repeat_delay_ms = 400;

    app->xkb_ctx = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    if (!app->xkb_ctx) {
        snprintf(err_buf, (size_t)err_cap, "Failed to initialize xkbcommon context");
        wl_app_destroy(app);
        return NULL;
    }

    app->display = wl_display_connect(NULL);
    if (!app->display) {
        snprintf(err_buf, (size_t)err_cap, "Failed to connect to Wayland display (is WAYLAND_DISPLAY set?)");
        wl_app_destroy(app);
        return NULL;
    }

    app->registry = wl_display_get_registry(app->display);
    wl_registry_add_listener(app->registry, &registry_listener, app);
    wl_display_roundtrip(app->display);

    if (!app->compositor || !app->wm_base) {
        snprintf(err_buf, (size_t)err_cap, "Wayland compositor missing wl_compositor or xdg_wm_base");
        wl_app_destroy(app);
        return NULL;
    }

    if (app->data_dev_mgr && app->seat) {
        app->data_device = wl_data_device_manager_get_data_device(app->data_dev_mgr, app->seat);
        wl_data_device_add_listener(app->data_device, &data_device_listener, app);
    }

    if (app->shm) {
        const char* theme_name = getenv("XCURSOR_THEME");
        const char* size_env = getenv("XCURSOR_SIZE");
        int cursor_size = size_env ? atoi(size_env) : 24;
        if (cursor_size <= 0) cursor_size = 24;

        app->cursor_theme = wl_cursor_theme_load(theme_name, cursor_size, app->shm);
        if (app->cursor_theme) {
            app->cursor_default = wl_cursor_theme_get_cursor(app->cursor_theme, "left_ptr");
            app->cursor_pointer = wl_cursor_theme_get_cursor(app->cursor_theme, "hand2");
            if (!app->cursor_pointer) app->cursor_pointer = wl_cursor_theme_get_cursor(app->cursor_theme, "pointer");
            app->cursor_text = wl_cursor_theme_get_cursor(app->cursor_theme, "xterm");
            if (!app->cursor_text) app->cursor_text = wl_cursor_theme_get_cursor(app->cursor_theme, "text");
            app->cursor_ew_resize = wl_cursor_theme_get_cursor(app->cursor_theme, "ew-resize");
            if (!app->cursor_ew_resize) app->cursor_ew_resize = wl_cursor_theme_get_cursor(app->cursor_theme, "sb_h_double_arrow");
        }
        app->cursor_surface = wl_compositor_create_surface(app->compositor);
    }

    app->surface = wl_compositor_create_surface(app->compositor);
    app->xdg_surface = xdg_wm_base_get_xdg_surface(app->wm_base, app->surface);
    xdg_surface_add_listener(app->xdg_surface, &xdg_surface_listener, app);

    app->xdg_toplevel = xdg_surface_get_toplevel(app->xdg_surface);
    xdg_toplevel_add_listener(app->xdg_toplevel, &xdg_toplevel_listener, app);
    xdg_toplevel_set_app_id(app->xdg_toplevel, app_id ? app_id : "org.openfiles.OpenFiles");
    xdg_toplevel_set_title(app->xdg_toplevel, title ? title : "OpenFiles");
    xdg_toplevel_set_min_size(app->xdg_toplevel, 720, 480);

    if (app->deco_manager) {
        app->toplevel_deco = zxdg_decoration_manager_v1_get_toplevel_decoration(app->deco_manager, app->xdg_toplevel);
        zxdg_toplevel_decoration_v1_add_listener(app->toplevel_deco, &deco_listener, app);
        zxdg_toplevel_decoration_v1_set_mode(app->toplevel_deco, ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE);
    }

    wl_surface_commit(app->surface);
    while (!app->configured && !app->should_close) {
        if (wl_display_dispatch(app->display) < 0) break;
    }

    return app;
}

void wl_app_destroy(WaylandApp* app) {
    if (!app) return;
    free(app->clipboard_mime);
    free(app->clipboard_data);
    free(app->dropped_uris);
    if (app->clipboard_source) wl_data_source_destroy(app->clipboard_source);
    if (app->selection_offer) wl_data_offer_destroy(app->selection_offer);
    if (app->dnd_offer) wl_data_offer_destroy(app->dnd_offer);
    if (app->data_device) wl_data_device_destroy(app->data_device);
    if (app->data_dev_mgr) wl_data_device_manager_destroy(app->data_dev_mgr);
    if (app->toplevel_deco) zxdg_toplevel_decoration_v1_destroy(app->toplevel_deco);
    if (app->deco_manager) zxdg_decoration_manager_v1_destroy(app->deco_manager);
    if (app->xdg_toplevel) xdg_toplevel_destroy(app->xdg_toplevel);
    if (app->xdg_surface) xdg_surface_destroy(app->xdg_surface);
    if (app->surface) wl_surface_destroy(app->surface);
    if (app->cursor_surface) wl_surface_destroy(app->cursor_surface);
    if (app->cursor_theme) wl_cursor_theme_destroy(app->cursor_theme);
    if (app->pointer) wl_pointer_destroy(app->pointer);
    if (app->keyboard) wl_keyboard_destroy(app->keyboard);
    if (app->seat) wl_seat_destroy(app->seat);
    if (app->wm_base) xdg_wm_base_destroy(app->wm_base);
    if (app->shm) wl_shm_destroy(app->shm);
    if (app->compositor) wl_compositor_destroy(app->compositor);
    if (app->registry) wl_registry_destroy(app->registry);
    if (app->xkb_state) xkb_state_unref(app->xkb_state);
    if (app->xkb_keymap) xkb_keymap_unref(app->xkb_keymap);
    if (app->xkb_ctx) xkb_context_unref(app->xkb_ctx);
    if (app->display) wl_display_disconnect(app->display);
    free(app);
}

struct wl_display* wl_app_display(WaylandApp* app) { return app->display; }
struct wl_surface* wl_app_surface(WaylandApp* app) { return app->surface; }

int wl_app_poll_events(WaylandApp* app, OpenFilesEvent* out_events, int max_events, int timeout_ms) {
    if (!app || !app->display) return -1;

    while (wl_display_prepare_read(app->display) != 0) {
        if (wl_display_dispatch_pending(app->display) < 0) return -1;
    }

    if (wl_display_flush(app->display) < 0 && errno != EAGAIN) {
        wl_display_cancel_read(app->display);
        return -1;
    }

    int effective_timeout = (app->event_head != app->event_tail) ? 0 : timeout_ms;
    if (app->repeat_active && app->repeat_rate > 0) {
        uint64_t now = monotonic_ms();
        int rem = (app->next_repeat_ms > now) ? (int)(app->next_repeat_ms - now) : 0;
        if (effective_timeout < 0 || rem < effective_timeout) {
            effective_timeout = rem;
        }
    }

    struct pollfd pfd;
    pfd.fd = wl_display_get_fd(app->display);
    pfd.events = POLLIN;
    pfd.revents = 0;

    int ret = poll(&pfd, 1, effective_timeout);
    if (ret > 0 && (pfd.revents & POLLIN)) {
        wl_display_read_events(app->display);
        wl_display_dispatch_pending(app->display);
    } else {
        wl_display_cancel_read(app->display);
    }

    // Handle key repeat timer
    if (app->repeat_active && app->repeat_rate > 0) {
        uint64_t now = monotonic_ms();
        while (now >= app->next_repeat_ms && app->repeat_active) {
            emit_key_event(app, app->repeat_key, 1);
            uint64_t interval = (uint64_t)(1000 / app->repeat_rate);
            if (interval < 10) interval = 10;
            app->next_repeat_ms += interval;
        }
    }

    int count = 0;
    while (count < max_events && pop_event(app, &out_events[count])) {
        count++;
    }
    return count;
}

void wl_app_get_size(WaylandApp* app, uint32_t* out_w, uint32_t* out_h, float* out_scale) {
    if (out_w) *out_w = app->width;
    if (out_h) *out_h = app->height;
    if (out_scale) *out_scale = app->scale;
}

int wl_app_take_resized(WaylandApp* app) {
    int r = app->resized;
    app->resized = 0;
    return r;
}

void wl_app_set_title(WaylandApp* app, const char* title) {
    if (app && app->xdg_toplevel && title) {
        xdg_toplevel_set_title(app->xdg_toplevel, title);
    }
}

void wl_app_set_cursor(WaylandApp* app, uint32_t cursor_shape) {
    if (!app || app->current_cursor == cursor_shape) return;
    app->current_cursor = cursor_shape;
    apply_cursor(app);
}

int wl_app_has_server_decorations(WaylandApp* app) {
    return app ? app->server_decorations : 0;
}

void wl_app_minimize(WaylandApp* app) {
    if (app && app->xdg_toplevel) xdg_toplevel_set_minimized(app->xdg_toplevel);
}

void wl_app_toggle_maximize(WaylandApp* app) {
    if (!app || !app->xdg_toplevel) return;
    if (app->maximized) xdg_toplevel_unset_maximized(app->xdg_toplevel);
    else xdg_toplevel_set_maximized(app->xdg_toplevel);
}

void wl_app_interactive_move(WaylandApp* app) {
    if (app && app->xdg_toplevel && app->seat) {
        xdg_toplevel_move(app->xdg_toplevel, app->seat, app->last_input_serial);
    }
}

void wl_app_request_close(WaylandApp* app) {
    if (app) app->should_close = 1;
}

void wl_app_set_clipboard(WaylandApp* app, const char* mime_type, const char* data) {
    if (!app || !mime_type || !data) return;

    free(app->clipboard_mime);
    free(app->clipboard_data);
    app->clipboard_mime = strdup(mime_type);
    app->clipboard_data = strdup(data);

    if (!app->data_dev_mgr || !app->data_device) return;

    if (app->clipboard_source) {
        wl_data_source_destroy(app->clipboard_source);
        app->clipboard_source = NULL;
    }

    app->clipboard_source = wl_data_device_manager_create_data_source(app->data_dev_mgr);
    wl_data_source_add_listener(app->clipboard_source, &data_source_listener, app);
    wl_data_source_offer(app->clipboard_source, mime_type);
    if (strcmp(mime_type, "text/uri-list") == 0) {
        wl_data_source_offer(app->clipboard_source, "text/plain;charset=utf-8");
        wl_data_source_offer(app->clipboard_source, "text/plain");
    } else if (strcmp(mime_type, "text/plain;charset=utf-8") == 0) {
        wl_data_source_offer(app->clipboard_source, "text/plain");
    }
    wl_data_device_set_selection(app->data_device, app->clipboard_source, app->last_input_serial);
    wl_display_flush(app->display);
}

int wl_app_get_clipboard(WaylandApp* app, const char* mime_type, char* out_buf, int buf_cap) {
    if (!app || !mime_type || !out_buf || buf_cap <= 1) return 0;
    if (app->clipboard_data && app->clipboard_mime &&
        (app->clipboard_source != NULL || !app->data_dev_mgr || !app->data_device) &&
        (strcmp(app->clipboard_mime, mime_type) == 0 ||
         (strcmp(app->clipboard_mime, "text/uri-list") == 0 &&
          (strcmp(mime_type, "text/plain;charset=utf-8") == 0 || strcmp(mime_type, "text/plain") == 0)))) {
        int n = snprintf(out_buf, (size_t)buf_cap, "%s", app->clipboard_data);
        return n > buf_cap - 1 ? buf_cap - 1 : n;
    }
    if (!app->selection_offer) return 0;
    if ((strcmp(mime_type, "text/uri-list") == 0 || strcmp(mime_type, "x-special/gnome-copied-files") == 0) &&
        !app->selection_has_uri_list) {
        return 0;
    }
    if ((strcmp(mime_type, "text/plain;charset=utf-8") == 0 || strcmp(mime_type, "text/plain") == 0) &&
        !app->selection_has_text) {
        return 0;
    }
    int len = 0;
    char* res = read_offer_fd(app, app->selection_offer, mime_type, &len);
    if (!res) return 0;
    int copy_len = len < buf_cap - 1 ? len : buf_cap - 1;
    memcpy(out_buf, res, (size_t)copy_len);
    out_buf[copy_len] = '\0';
    free(res);
    return copy_len;
}

int wl_app_take_dropped_uris(WaylandApp* app, char* out_buf, int buf_cap, float* out_x, float* out_y) {
    if (!app || !app->dropped_uris || !out_buf || buf_cap <= 1) return 0;
    int len = (int)strlen(app->dropped_uris);
    int copy_len = len < buf_cap - 1 ? len : buf_cap - 1;
    memcpy(out_buf, app->dropped_uris, (size_t)copy_len);
    out_buf[copy_len] = '\0';
    if (out_x) *out_x = app->dropped_x;
    if (out_y) *out_y = app->dropped_y;
    free(app->dropped_uris);
    app->dropped_uris = NULL;
    return copy_len;
}
