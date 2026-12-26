#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float glyphs;
};
layout(binding = 1) uniform sampler2D atlas;

float cover(float glyph, vec2 cell) {
    float sum = 0.0;
    for (int y = 0; y < 6; ++y)
        for (int x = 0; x < 6; ++x)
            sum += textureLod(atlas, vec2((glyph + (cell.x + (float(x) + 0.5) / 6.0) / 2.0) / glyphs, (cell.y + (float(y) + 0.5) / 6.0) / 3.0), 0.0).r;
    return sum / 36.0;
}

void main() {
    float glyph = floor(qt_TexCoord0.x * glyphs);
    fragColor = qt_TexCoord0.y < 0.5
        ? vec4(cover(glyph, vec2(0.0, 0.0)), cover(glyph, vec2(1.0, 0.0)), cover(glyph, vec2(0.0, 1.0)), 1.0)
        : vec4(cover(glyph, vec2(1.0, 1.0)), cover(glyph, vec2(0.0, 2.0)), cover(glyph, vec2(1.0, 2.0)), 1.0);
}
