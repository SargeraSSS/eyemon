#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float glyphs;
    vec2 grid;
    vec4 background;
    vec4 foreground;
};
layout(binding = 1) uniform sampler2D scene;
layout(binding = 2) uniform sampler2D shape;

vec3 total = vec3(0.0);
float paper;
float full;

float ink(vec2 cell, float x, float y) {
    vec3 c = textureLod(scene, (cell + vec2((x + 0.5) / 2.0, (y + 0.5) / 3.0)) / grid, 0.0).rgb - background.rgb;
    c = max(c * (1.0 - 2.0 * paper), 0.0);
    total += c;
    return clamp(max(max(c.r, c.g), c.b) / full, 0.0, 1.0);
}

float hash(vec2 p) {
    vec3 q = fract(p.xyx * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

void main() {
    vec2 cell = floor(qt_TexCoord0 * grid);
    vec3 span = abs(foreground.rgb - background.rgb);
    full = max(max(span.r, span.g), max(span.b, 0.05));
    paper = step(0.5, dot(background.rgb, vec3(0.299, 0.587, 0.114)));
    vec3 a = vec3(ink(cell, 0.0, 0.0), ink(cell, 1.0, 0.0), ink(cell, 0.0, 1.0));
    vec3 b = vec3(ink(cell, 1.0, 1.0), ink(cell, 0.0, 2.0), ink(cell, 1.0, 2.0));
    float peak = max(max(max(a.r, a.g), max(a.b, b.r)), max(b.g, b.b));
    if (peak < 0.075) {
        fragColor = vec4(0.0);
        return;
    }
    float tone = pow(peak, 0.75);
    float grain = 1.0 + 0.36 * (hash(cell) - 0.5);
    vec3 wantA = pow(a / peak, vec3(1.6)) * tone * 0.50 * grain;
    vec3 wantB = pow(b / peak, vec3(1.6)) * tone * 0.50 * mix(1.0, 1.0 / grain, 0.6);
    float best = 1e9;
    float glyph = 0.0;
    for (float i = 1.0; i < glyphs; i += 1.0) {
        float x = (i + 0.5) / glyphs;
        vec3 da = textureLod(shape, vec2(x, 0.25), 0.0).rgb - wantA;
        vec3 db = textureLod(shape, vec2(x, 0.75), 0.0).rgb - wantB;
        float d = dot(da, da) + dot(db, db);
        if (d < best) {
            best = d;
            glyph = i;
        }
    }
    vec3 hue = total / max(max(max(total.r, total.g), total.b), 0.001);
    vec3 col = background.rgb + (1.0 - 2.0 * paper) * hue * full * mix(0.26, 1.25, smoothstep(0.0, 0.9, peak));
    fragColor = vec4(clamp(col, 0.0, 1.0), glyph / 255.0);
}
