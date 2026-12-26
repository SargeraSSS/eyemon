#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float glyphs;
    float solid;
    vec2 grid;
    vec4 background;
};
layout(binding = 1) uniform sampler2D cells;
layout(binding = 2) uniform sampler2D atlas;

void main() {
    vec2 at = qt_TexCoord0 * grid;
    vec2 cell = floor(at);
    vec4 c = textureLod(cells, (cell + 0.5) / grid, 0.0);
    float glyph = floor(c.a * 255.0 + 0.5);
    float cover = textureLod(atlas, vec2((glyph + at.x - cell.x) / glyphs, at.y - cell.y), 0.0).r;
    float alpha = mix(cover, 1.0, solid);
    fragColor = vec4(mix(background.rgb * solid, c.rgb, cover), alpha) * qt_Opacity;
}
