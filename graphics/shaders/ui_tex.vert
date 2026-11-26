#version 450

layout(push_constant) uniform PushConstants {
    vec2 screen_size;
} pc;

layout(location = 0) in vec4 in_rect;   // x, y, w, h
layout(location = 1) in vec4 in_uv;     // u0, v0, u1, v1
layout(location = 2) in vec4 in_tint;   // r, g, b, a
layout(location = 3) in vec4 in_params; // mode (0=alpha glyph, 1=rgba), corner_radius, unused, unused
layout(location = 4) in vec4 in_clip;   // clip_x, clip_y, clip_w, clip_h

layout(location = 0) out vec2 frag_uv;
layout(location = 1) out vec4 frag_tint;
layout(location = 2) out vec4 frag_params;
layout(location = 3) out vec4 frag_clip;
layout(location = 4) out vec2 frag_screen_pos;
layout(location = 5) out vec2 frag_local_pos;
layout(location = 6) out vec2 frag_half_size;

void main() {
    vec2 corners[6] = vec2[](
        vec2(0.0, 0.0),
        vec2(1.0, 0.0),
        vec2(1.0, 1.0),
        vec2(0.0, 0.0),
        vec2(1.0, 1.0),
        vec2(0.0, 1.0)
    );

    vec2 c = corners[gl_VertexIndex];
    vec2 pos = in_rect.xy + c * in_rect.zw;
    vec2 ndc = (pos / pc.screen_size) * 2.0 - 1.0;

    gl_Position = vec4(ndc, 0.0, 1.0);

    frag_uv = mix(in_uv.xy, in_uv.zw, c);
    frag_tint = in_tint;
    frag_params = in_params;
    frag_clip = in_clip;
    frag_screen_pos = pos;
    frag_local_pos = pos - (in_rect.xy + in_rect.zw * 0.5);
    frag_half_size = in_rect.zw * 0.5;
}
