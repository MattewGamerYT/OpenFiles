#version 450

layout(location = 0) in vec2 frag_local_pos;
layout(location = 1) in vec2 frag_half_size;
layout(location = 2) in vec4 frag_fill;
layout(location = 3) in vec4 frag_border;
layout(location = 4) in vec4 frag_params; // corner_radius, border_width, shadow_softness, unused
layout(location = 5) in vec4 frag_clip;   // clip_x, clip_y, clip_w, clip_h
layout(location = 6) in vec2 frag_screen_pos;

layout(location = 0) out vec4 out_color;

float rounded_box_sdf(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
    // Per-instance scissor clip
    if (frag_clip.z > 0.0 && frag_clip.w > 0.0) {
        if (frag_screen_pos.x < frag_clip.x ||
            frag_screen_pos.y < frag_clip.y ||
            frag_screen_pos.x > frag_clip.x + frag_clip.z ||
            frag_screen_pos.y > frag_clip.y + frag_clip.w) {
            discard;
        }
    }

    float min_half = min(frag_half_size.x, frag_half_size.y);
    float radius = clamp(frag_params.x, 0.0, max(min_half, 0.0));
    float border_w = frag_params.y;
    float shadow_soft = frag_params.z;

    float d = rounded_box_sdf(frag_local_pos, frag_half_size, radius);

    if (shadow_soft > 0.0) {
        float shadow_alpha = 1.0 - smoothstep(-shadow_soft * 0.25, shadow_soft, d);
        float a = frag_fill.a * shadow_alpha;
        if (a <= 0.001) {
            discard;
        }
        out_color = vec4(frag_fill.rgb, a);
        return;
    }

    // Crisp 1px anti-aliased edge
    float aa = 0.75;
    float outer_alpha = 1.0 - smoothstep(-aa, aa, d);
    if (outer_alpha <= 0.001) {
        discard;
    }

    vec4 col = frag_fill;
    if (border_w > 0.0 && frag_border.a > 0.0) {
        float inner_mask = smoothstep(-border_w - aa, -border_w + aa, d);
        col = mix(frag_fill, frag_border, inner_mask * frag_border.a);
        // Preserve border alpha when fill is transparent
        col.a = mix(frag_fill.a, max(frag_fill.a, frag_border.a), inner_mask);
    }

    out_color = vec4(col.rgb, col.a * outer_alpha);
}
