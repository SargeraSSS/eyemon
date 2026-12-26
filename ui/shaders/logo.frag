#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float time;
    float drift;
    float alert;
    float critical;
    float life;
    float shock;
    float breath;
    float orbits;
    float solid;
    vec2 size;
    vec3 turn;
    vec4 levels;
    vec4 background;
    vec4 foreground;
    vec4 cpu;
    vec4 gpu;
    vec4 mem;
    vec4 net;
    vec4 iris;
    vec4 alertColor;
    vec4 criticalColor;
};
layout(binding = 1) uniform sampler2D field;

const float TAU = 6.2831853;
const float HALF = 0.17;

mat3 rotation(vec3 a) {
    vec3 c = cos(a);
    vec3 s = sin(a);
    mat3 x = mat3(1.0, 0.0, 0.0, 0.0, c.x, s.x, 0.0, -s.x, c.x);
    mat3 y = mat3(c.y, 0.0, -s.y, 0.0, 1.0, 0.0, s.y, 0.0, c.y);
    mat3 z = mat3(c.z, s.z, 0.0, -s.z, c.z, 0.0, 0.0, 0.0, 1.0);
    return z * x * y;
}

float body(vec3 p) {
    vec2 q = clamp(p.xy, -0.98, 0.98);
    float flat2 = (textureLod(field, vec2(q.x, -q.y) * 0.5 + 0.5, 0.0).r - 0.5) * 0.75 + length(p.xy - q);
    float depth = abs(p.z) - HALF;
    float bevel = (flat2 + depth + 0.09) * 0.7071;
    return max(max(flat2, depth), bevel);
}

vec3 normal(vec3 p) {
    vec2 e = vec2(0.012, -0.012);
    return normalize(e.xyy * body(p + e.xyy) + e.yyx * body(p + e.yyx) + e.yxy * body(p + e.yxy) + e.xxx * body(p + e.xxx));
}

vec4 shade(vec2 p) {
    float paper = smoothstep(0.45, 0.55, dot(background.rgb, vec3(0.299, 0.587, 0.114)));
    float hot = max(alert * 0.6, critical);
    vec3 fg = mix(foreground.rgb, 1.0 - foreground.rgb, paper);
    vec3 heat = mix(alertColor.rgb, criticalColor.rgb, critical);
    vec3 cHot = mix(pow(heat, vec3(2.2)) * 1.2, 1.0 - heat, paper);
    vec3 cIris = mix(iris.rgb * iris.rgb, 1.0 - iris.rgb, paper);
    mat4 hues = mat4(mix(cpu * cpu, 1.0 - cpu, paper), mix(gpu * gpu, 1.0 - gpu, paper), mix(mem * mem, 1.0 - mem, paper), mix(net * net, 1.0 - net, paper));

    float narrow = clamp(1.6 - size.x / size.y, 0.0, 0.6) / 0.6;
    mat3 m = rotation(turn);
    vec3 from = vec3(0.0, 0.0, 4.6);
    vec3 ray = normalize(vec3(p * mix(1.02, 1.22 + 0.26 * narrow, orbits), -4.6));
    vec3 o = from * m;
    vec3 d = ray * m;
    float b = dot(o, d);
    float c = dot(o, o) - 1.75;
    float disc = b * b - c;
    vec3 light = vec3(0.0);
    float hitAt = 1e9;
    if (disc > 0.0) {
        float t = -b - sqrt(disc);
        float end = -b + sqrt(disc);
        for (int i = 0; i < 72 && t < end; ++i) {
            float gap = body(o + d * t);
            if (gap < 0.004) {
                hitAt = t;
                break;
            }
            t += max(gap * 0.9, 0.006);
        }
    }
    if (hitAt < 1e8) {
        vec3 at = o + d * hitAt;
        vec3 n = m * normal(at);
        vec3 w = m * at;
        vec3 key = normalize(vec3(-0.55, 0.75, 0.85));
        float lit = max(dot(n, key), 0.0);
        float gloss = pow(max(dot(reflect(ray, n), key), 0.0), 18.0);
        float rim = pow(1.0 - max(dot(n, -ray), 0.0), 2.5);
        light = fg * (0.03 + 0.55 * lit * lit + 1.1 * gloss);
        for (int i = 0; i < 4; ++i) {
            float a = time * 0.23 + float(i) * TAU / 4.0;
            vec3 lamp = vec3(cos(a) * 1.7, sin(a * 1.0) * 1.5, 0.35 + 0.5 * sin(a * 1.7));
            vec3 to = lamp - w;
            float near = 1.0 / (0.35 + dot(to, to));
            light += hues[i].rgb * max(dot(n, normalize(to)), 0.0) * near * (0.16 + 1.7 * levels[i]);
        }
        light += cIris * rim * 0.35;
        light = mix(light, cHot * (0.10 + 1.1 * lit * lit + 0.6 * rim) + fg * gloss, hot * 0.75);
        float sweep = fract(drift * 0.16);
        light += mix(fg, cHot, hot) * 0.8 * exp(-abs(at.y + 1.3 - sweep * 5.0) * 14.0);
        light += fg * shock * exp(-abs(length(at) - (1.0 - shock) * 1.6) * 8.0) * 2.0;
    }

    if (orbits > 0.0) {
        for (int i = 0; i < 4; ++i) {
            float tilt = 1.30 + 0.05 * sin(time * 0.11 + float(i));
            float lean = 0.20 + 0.02 * float(i);
            vec3 up = vec3(sin(lean), cos(lean) * sin(tilt), cos(lean) * cos(tilt));
            up = normalize(vec3(up.x, up.y, up.z));
            float s = -dot(from, up) / dot(ray, up);
            vec3 at = from + ray * s;
            vec3 e1 = normalize(cross(up, vec3(0.0, 0.0, 1.0)));
            vec3 e2 = cross(up, e1);
            float r = length(at);
            float ring = (1.38 + 0.15 * float(i)) * (1.0 - 0.16 * narrow);
            float a = fract(atan(dot(at, e2), dot(at, e1)) / TAU - drift * 0.10 / (1.0 + 0.35 * float(i)) - float(i) * 0.21);
            float line = smoothstep(0.020, 0.004, abs(r - ring));
            float behind = 1.0 - a;
            float tail = behind < levels[i] ? 1.0 - 0.75 * behind / max(levels[i], 0.01) : 0.0;
            float hidden = step(hitAt, s);
            light += (hues[i].rgb * tail * 1.5 + fg * 0.05) * line * (1.0 - hidden) * orbits;
        }
    }

    light *= life * mix(1.6, 1.0, orbits);
    vec3 through = exp(-light * 1.5);
    vec3 col = mix(1.0 - (1.0 - background.rgb) * through, background.rgb * through, paper);
    float cover = 1.0 - min(min(through.r, through.g), through.b);
    float alpha = mix(max(cover, hitAt < 1e8 ? 0.9 : 0.0), 1.0, solid);
    return vec4(clamp(col - background.rgb * (1.0 - alpha), 0.0, alpha), alpha);
}

void main() {
    vec2 at = (qt_TexCoord0 - 0.5) * size;
    float scale = 2.0 / min(size.x, size.y);
    if (orbits > 0.0) {
        fragColor = shade(vec2(at.x, -at.y) * scale) * qt_Opacity;
        return;
    }
    vec4 sum = vec4(0.0);
    for (int i = 0; i < 9; ++i) {
        vec2 q = at + (vec2(float(i % 3), float(i / 3)) - 1.0) / 3.0;
        sum += shade(vec2(q.x, -q.y) * scale);
    }
    fragColor = sum / 9.0 * qt_Opacity;
}
