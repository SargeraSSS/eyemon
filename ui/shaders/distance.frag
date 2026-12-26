#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
};
layout(binding = 1) uniform sampler2D glyph;

void main() {
    const float reach = 24.0;
    vec2 step1 = vec2(1.0 / 128.0);
    float here = textureLod(glyph, qt_TexCoord0, 0.0).r;
    float side = here > 0.5 ? 1.0 : -1.0;
    float near = reach;
    for (float y = -reach; y <= reach; y += 1.0)
        for (float x = -reach; x <= reach; x += 1.0) {
            float there = textureLod(glyph, qt_TexCoord0 + vec2(x, y) * step1, 0.0).r;
            if ((there - 0.5) * side < 0.0)
                near = min(near, length(vec2(x, y)) - abs(there - 0.5));
        }
    if (abs(here - 0.5) < 0.5) near = min(near, abs(here - 0.5));
    fragColor = vec4(vec3(0.5 - 0.5 * side * near / reach), 1.0);
}
