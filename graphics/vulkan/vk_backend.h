#ifndef OPENFILES_VK_BACKEND_H
#define OPENFILES_VK_BACKEND_H

#include "openfiles_gfx.h"
#include <wayland-client.h>

typedef struct VkBackend VkBackend;

VkBackend* vk_backend_create(
    struct wl_display* display,
    struct wl_surface* surface,
    uint32_t fb_width,
    uint32_t fb_height,
    const OpenFilesShaderBlobs* shaders,
    char* err_buf,
    int err_cap
);

void vk_backend_destroy(VkBackend* vk);

void vk_backend_notify_resize(VkBackend* vk, uint32_t fb_width, uint32_t fb_height);

uint32_t vk_backend_upload_texture(
    VkBackend* vk,
    uint32_t slot,
    uint32_t width,
    uint32_t height,
    const uint8_t* pixels,
    int is_alpha_only
);

void vk_backend_free_texture(VkBackend* vk, uint32_t slot);

int vk_backend_render_frame(
    VkBackend* vk,
    float bg_r,
    float bg_g,
    float bg_b,
    float logical_w,
    float logical_h,
    float scale,
    const OpenFilesDrawCmd* cmds,
    uint32_t cmd_count,
    char* err_buf,
    int err_cap
);

const char* vk_backend_gpu_name(VkBackend* vk);

#endif // OPENFILES_VK_BACKEND_H
