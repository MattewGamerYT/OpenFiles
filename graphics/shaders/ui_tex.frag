#version 450

layout(set = 0, binding = 0) uniform sampler2D u_tex;

layout(location = 0) in vec2 frag_uv;
layout(location = 1) in vec4 frag_tint;
layout(location = 2) in vec4 frag_params; // mode (0=alpha glyph, 1=rgba), corner_radius, unused, unused
layout(location = 3) in vec4 frag_clip;
layout(location = 4) in vec2 frag_screen_pos;
layout(location = 5) in vec2 frag_local_pos;
layout(location = 6) in vec2 frag_half_size;

layout(location = 0) out vec4 out_color;

float rounded_box_sdf(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
    if (frag_clip.z > 0.0 && frag_clip.w > 0.0) {
        if (frag_screen_pos.x < frag_clip.x ||
            frag_screen_pos.y < frag_clip.y ||
            frag_screen_pos.x > frag_clip.x + frag_clip.z ||
            frag_screen_pos.y > frag_clip.y + frag_clip.w) {
            discard;
        }
    }

    vec4 sample_col = texture(u_tex, frag_uv);
    float corner_alpha = 1.0;

    if (frag_params.y > 0.0) {
        float r = clamp(frag_params.y, 0.0, min(frag_half_size.x, frag_half_size.y));
        float d = rounded_box_sdf(frag_local_pos, frag_half_size, r);
        corner_alpha = 1.0 - smoothstep(-0.75, 0.75, d);
        if (corner_alpha <= 0.001) {
            discard;
        }
    }

    if (frag_params.x < 0.5) {
        // Alpha-only glyph atlas (stored in R8_UNORM)
        float alpha = sample_col.r * frag_tint.a * corner_alpha;
        if (alpha <= 0.001) {
            discard;
        }
        out_color = vec4(frag_tint.rgb, alpha);
    } else {
        // Full RGBA8 texture (icons / thumbnails / previews)
        vec4 col = sample_col * frag_tint;
        col.a *= corner_alpha;
        if (col.a <= 0.001) {
            discard;
        }
        out_color = col;
    }
}
