#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
};

vec4 hash(vec2 p) {
    vec4 q = fract(p.xyxy * vec4(0.1031, 0.1030, 0.0973, 0.1099));
    q += dot(q, q.wzxy + 33.33);
    return fract((q.xxyz + q.yzzw) * q.zywx);
}

vec4 value(vec2 p, float period) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    vec2 j = mod(i + 1.0, period);
    i = mod(i, period);
    return mix(mix(hash(i), hash(vec2(j.x, i.y)), f.x), mix(hash(vec2(i.x, j.y)), hash(j), f.x), f.y);
}

void main() {
    vec2 uv = qt_TexCoord0;
    fragColor = value(uv * 8.0, 8.0) * 0.5 + value(uv * 16.0 + 3.0, 16.0) * 0.27
              + value(uv * 32.0 + 7.0, 32.0) * 0.15 + value(uv * 64.0 + 11.0, 64.0) * 0.08;
}
