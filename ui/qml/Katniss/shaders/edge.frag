#version 440
// Working: a comet of her light runs the pill's edge (no spinner). A rounded rectangle's border, lit by an angular
// head that travels round once per loop, with a fading tail.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float phase;     // 0..1 around the edge
    float w;
    float h;
    float radius;
    float line;      // border width in px
    float still;     // 1: a still accent edge (confirm, reduce motion)
    vec4 tint;
};

float sdRound(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
    vec2 p = (qt_TexCoord0 - 0.5) * vec2(w, h);
    float d = sdRound(p, vec2(w, h) * 0.5 - line * 0.5, radius);
    float border = 1.0 - smoothstep(0.0, line, abs(d));
    float halo = exp(-max(-d, 0.0) / 6.0) * step(d, 0.0) * 0.22;
    float ang = atan(p.y, p.x) / 6.2831853 + 0.5;          // 0..1 around
    float behind = fract(phase - ang);                      // 0 at the head, growing along the tail
    float comet = pow(1.0 - behind, 6.0) + 0.10;
    float lit = mix(comet, 0.85, still);
    float a = clamp((border + halo) * lit, 0.0, 1.0);
    fragColor = vec4(tint.rgb * a, a) * tint.a * qt_Opacity;
}
