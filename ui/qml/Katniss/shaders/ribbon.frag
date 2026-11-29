#version 440
// Her ribbon of light (PLAN A17.12, design system VoiceIsland): three thin sine threads whose height follows the voice
// level, tapered at both ends, with a soft glow. The person's voice and hers differ only by colour and speed.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float time;      // seconds, drives the drift
    float level;     // 0..1, the smoothed voice level
    float speed;     // drift speed (ribbonYou 1.0, ribbonHer ~1.5)
    float w;         // item size in px
    float h;
    float calm;      // 1: a still, flat line (heard, asking, reduce motion)
    vec4 tint;       // the colour (premultiplied by the shader)
};

float thread(float x, float y, float amp, float freq, float ph, float px) {
    float taper = pow(sin(3.14159265 * x), 1.4);
    float c = 0.5 + amp * taper * sin(6.2831853 * freq * x + time * speed * (1.0 + freq * 0.15) + ph);
    float d = abs(y - c) * h;           // distance in px
    float core = exp(-(d * d) / (px * px));
    float glow = exp(-d / (px * 3.5)) * 0.35;
    return (core + glow) * taper;
}

void main() {
    vec2 uv = qt_TexCoord0;
    float lv = mix(0.06 + 0.42 * level, 0.0, calm);
    float a = thread(uv.x, uv.y, lv, 1.6, 0.0, 1.3)
            + 0.55 * thread(uv.x, uv.y, lv * 0.72, 2.3, 1.3, 1.0)
            + 0.35 * thread(uv.x, uv.y, lv * 1.15, 1.05, 2.1, 0.9);
    a = clamp(a * (0.55 + 0.45 * max(level, calm * 0.6)), 0.0, 1.0);
    fragColor = vec4(tint.rgb * a, a) * tint.a * qt_Opacity;
}
