#version 450

layout(push_constant) uniform PushConstants {
    vec2 screen_size;
} pc;

// Per-instance attributes (rect)
layout(location = 0) in vec4 in_rect;        // x, y, w, h (logical px scaled to framebuffer px)
layout(location = 1) in vec4 in_fill;        // r, g, b, a
layout(location = 2) in vec4 in_border;      // r, g, b, a
layout(location = 3) in vec4 in_params;      // corner_radius, border_width, shadow_softness, unused
layout(location = 4) in vec4 in_clip;        // clip_x, clip_y, clip_w, clip_h

layout(location = 0) out vec2 frag_local_pos;
layout(location = 1) out vec2 frag_half_size;
layout(location = 2) out vec4 frag_fill;
layout(location = 3) out vec4 frag_border;
layout(location = 4) out vec4 frag_params;
layout(location = 5) out vec4 frag_clip;
layout(location = 6) out vec2 frag_screen_pos;

void main() {
    // 6 vertices per quad (2 triangles)
    vec2 corners[6] = vec2[](
        vec2(0.0, 0.0),
        vec2(1.0, 0.0),
        vec2(1.0, 1.0),
        vec2(0.0, 0.0),
        vec2(1.0, 1.0),
        vec2(0.0, 1.0)
    );

    vec2 uv = corners[gl_VertexIndex];
    float pad = max(in_params.z * 2.0, 1.5);
    vec2 expanded_pos = in_rect.xy - vec2(pad);
    vec2 expanded_size = in_rect.zw + vec2(pad * 2.0);

    vec2 pos = expanded_pos + uv * expanded_size;
    vec2 ndc = (pos / pc.screen_size) * 2.0 - 1.0;

    gl_Position = vec4(ndc, 0.0, 1.0);

    vec2 center = in_rect.xy + in_rect.zw * 0.5;
    frag_local_pos = pos - center;
    frag_half_size = in_rect.zw * 0.5;
    frag_fill = in_fill;
    frag_border = in_border;
    frag_params = in_params;
    frag_clip = in_clip;
    frag_screen_pos = pos;
}
