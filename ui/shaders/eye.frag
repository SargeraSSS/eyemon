#version 440

layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    float time;
    float drift;
    float open;
    float pupil;
    float alert;
    float critical;
    float haze;
    float life;
    float tears;
    float shock;
    float breath;
    float jitter;
    float texel;
    float solid;
    vec2 size;
    vec2 gaze;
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
layout(binding = 1) uniform sampler2D grain;

const float TAU = 6.2831853;

float luma(vec3 c) { return dot(c, vec3(0.299, 0.587, 0.114)); }

vec4 hash(vec2 p) {
    vec4 q = fract(p.xyxy * vec4(0.1031, 0.1030, 0.0973, 0.1099));
    q += dot(q, q.wzxy + 33.33);
    return fract((q.xxyz + q.yzzw) * q.zywx);
}

float glow(float d, float w) { return w * w / (d * d + w * w); }

float strands(float turn, float r, float n, float seed, float w, float px, float inner) {
    float x = turn * n;
    float id = mod(floor(x), n);
    float f = fract(x) - 0.5;
    vec4 h = hash(vec2(id + seed, seed * 1.7));
    float bend = (h.x - 0.5) * 0.36 + 0.13 * sin(r * (4.0 + 7.0 * h.y) + h.z * TAU + time * 0.25 * (h.w - 0.5));
    float d = abs(f - bend) * TAU * r / n;
    float wide = max(w * (0.5 + h.y), 0.75 * px);
    float line = glow(d, wide) * w / wide * smoothstep(0.5, 0.28, abs(f));
    float from = inner + 0.03 + 0.22 * h.z * h.z;
    float to = 0.62 + 0.4 * sqrt(h.w);
    float body = smoothstep(from, from + 0.06, r) * smoothstep(to, to - 0.22, r);
    float pulse = fract(r * 0.9 - drift * (0.25 + 0.5 * h.x) + h.y * 7.0);
    return line * body * (0.3 + 0.7 * h.w * h.w + 2.2 * pow(pulse, 9.0) * smoothstep(1.0, 0.9, pulse));
}

void main() {
    float unit = min(size.y * 0.355, size.x * 0.305);
    float px = texel / unit;
    float tiny = smoothstep(25.0, 9.0, unit / texel);
    vec2 p = (qt_TexCoord0 - 0.5) * size / unit;
    p.y = -p.y;
    float paper = smoothstep(0.45, 0.55, luma(background.rgb));
    float hot = max(alert * 0.55, critical);
    vec3 heat = mix(alertColor.rgb, criticalColor.rgb, critical);

    vec2 lidPoint = p;
    float rise = p.y * 11.0 - time * 3.4;
    vec2 wob = vec2(sin(rise + 1.7 * sin(p.x * 5.0 + time * 0.9)) + 0.5 * sin(rise * 2.3 + p.x * 9.0), 0.5 * sin(p.x * 8.0 + rise * 0.7));
    p += wob * haze * 0.0075;

    float wide = min(size.x / unit * 0.5 * 0.97, 2.45);
    float shape = max(1.0 - (lidPoint.x * lidPoint.x) / (wide * wide), 0.0);
    float lidShape = pow(shape, 1.15);
    float seam = -0.30 * lidShape;
    float lift = gaze.y * 0.10;
    float upper = max((1.10 + lift) * open + 0.30 * open, 0.0);
    float lower = max((0.98 - lift) * min(open, 1.0) - 0.30 * min(open, 1.0), 0.0);
    float up = (lidPoint.y - seam) - upper * lidShape;
    float down = (seam - lidPoint.y) - lower * lidShape;
    float slope = 2.3 * abs(lidPoint.x) / (wide * wide);
    float stretchU = 1.0 / sqrt(1.0 + pow(slope * upper, 2.0));
    float stretchL = 1.0 / sqrt(1.0 + pow(slope * lower, 2.0));
    float dU = up * stretchU;
    float dL = down * stretchL;
    float lid = max(dU, dL);
    float inside = smoothstep(px, -px, lid) * step(abs(lidPoint.x), wide);

    float ball = 1.95;
    vec2 look = gaze * vec2(min(0.40, 0.17 * wide), 0.26);
    vec3 s = vec3(p / ball, 0.0);
    s.z = sqrt(max(1.0 - dot(s.xy, s.xy), 0.0));
    vec2 cs = cos(look);
    vec2 sn = sin(look);
    s = vec3(cs.x * s.x - sn.x * s.z, s.y, sn.x * s.x + cs.x * s.z);
    s = vec3(s.x, cs.y * s.y - sn.y * s.z, sn.y * s.y + cs.y * s.z);
    vec2 q = s.z > 0.0 ? s.xy * ball : vec2(9.0);
    float r = length(q);

    vec3 light = vec3(0.0);
    float ink = 0.0;
    vec3 fg = mix(foreground.rgb, 1.0 - foreground.rgb, paper);
    vec3 cHot = mix(pow(heat, vec3(2.8)) * 1.35, 1.0 - heat, paper);
    vec3 cIris = mix(iris.rgb, 1.0 - iris.rgb, paper);
    mat4 hues = mat4(mix(cpu, 1.0 - cpu, paper), mix(gpu, 1.0 - gpu, paper), mix(mem, 1.0 - mem, paper), mix(net, 1.0 - net, paper));

    if (inside > 0.0 && r < 2.4) {
        float turn = fract(atan(q.x, q.y) / TAU);
        vec4 veil = textureLod(grain, vec2(turn * 2.0, r * 0.35 - drift * 0.03), 0.0);
        float edge = pupil * (1.0 + 0.035 * (textureLod(grain, vec2(turn * 1.0, time * 0.03), 0.0).x - 0.5) * 2.0 + 0.012 * breath);

        vec2 deep = q * 1.10 + look * 0.26;
        vec2 mid = q * 1.04 + look * 0.12;
        float rd = length(deep);
        float rm = length(mid);
        float td = fract(atan(deep.x, deep.y) / TAU + (veil.x - 0.5) * 0.030);
        float tm = fract(atan(mid.x, mid.y) / TAU + (veil.y - 0.5) * 0.026);
        float tn = fract(turn + (veil.z - 0.5) * 0.022);

        float bold = texel > 1.0 ? 1.0 : 0.0;
        float far = strands(td, rd, mix(210.0, 72.0, bold), 3.0, mix(0.0050, 0.011, bold), px, edge);
        float middle = strands(tm, rm, mix(150.0, 52.0, bold), 17.0, mix(0.0034, 0.011, bold), px, edge);
        float near = strands(tn, r, mix(84.0, 34.0, bold), 41.0, mix(0.0034, 0.011, bold), px, edge);
        float fibres = far * 0.40 + middle * 0.8 + near * 1.1;
        float fall = exp(-max(r - edge, 0.0) * 1.5);
        float limb = smoothstep(1.03, 0.86, r);
        float cloud = 0.25 + 3.4 * veil.w * veil.w * veil.w * 2.0;
        vec3 fibre = mix(mix(fg, cIris, 0.35 * fall), cHot, min(hot * (0.35 + 0.9 * fall), 1.0));
        light += fibre * fibres * (0.16 + 1.35 * fall * fall) * cloud * limb * (1.0 + 2.6 * hot) * (1.0 + 1.3 * bold) * (1.0 - tiny);

        float beam = 0.5 + 0.5 * sin(turn * TAU + time * 0.21);
        beam = beam * beam + 0.3 * veil.y;
        float ember = (0.55 + 0.6 * beam) * exp(-max(r - edge, 0.0) * mix(9.0, 5.0, hot));
        light += mix(cIris, cHot, hot) * ember * (0.30 + 0.10 * breath + (1.3 + 0.35 * breath) * hot) * (0.5 + veil.w) * limb;
        light += mix(fg, cIris, 0.6) * 0.035 * limb * (1.0 + veil.x);

        for (int i = 0; i < 4; ++i) {
            float at = 0.93 - 0.115 * float(i);
            float value = levels[i];
            float d = r - at;
            float lit = smoothstep(0.004, -0.004, turn - value) * smoothstep(0.0, 0.010, turn) * step(0.002, value);
            float ticks = 252.0 - 28.0 * float(i);
            float gap = TAU * r / ticks;
            float tick = abs(fract(turn * ticks) - 0.5) * gap;
            float fine = smoothstep(2.0 * px, 4.5 * px, gap);
            float reachOut = mod(floor(turn * ticks), 7.0) < 0.5 ? 0.024 : 0.012;
            float notch = mix(0.22, smoothstep(0.0022 + px, 0.0022, tick), fine) * smoothstep(px, 0.0, abs(d) - reachOut);
            float hairWide = max(0.0022, 0.6 * px);
            float hair = glow(d + 0.012, hairWide) * 0.0022 / hairWide;
            vec3 c = hues[i].rgb;
            float tail = 0.30 + 0.70 * exp(-fract(value - turn) * 3.5);
            light += fg * (notch * 0.09 + hair * 0.06) * (1.0 - lit) * (1.0 - tiny);
            light += c * c * lit * (notch * 1.7 + hair * 2.4 + glow(d, 0.024) * 0.55 * tail) * (1.0 - 0.6 * tiny);
            light += c * c * lit * fibres * exp(-abs(d) * 15.0) * 2.2 * tail;
            float a = value * TAU;
            float head = length(q - at * vec2(sin(a), cos(a)));
            float on = step(0.002, value) * (1.0 - tiny);
            light += (mix(c, vec3(1.0), 0.5) * glow(head, 0.011) * 2.2 + c * glow(head, 0.05) * 0.45) * exp(-head * 6.0) * on;
        }

        float wave = shock > 0.0 ? glow(r - edge - (1.0 - shock) * 1.3, 0.03 + 0.05 * (1.0 - shock)) * shock : 0.0;
        light += mix(fg, cIris, 0.3) * wave * (0.6 + 2.0 * fibres);

        float rim = glow(r - edge - 0.008, 0.0045) * 1.7 + glow(r - edge - 0.008, 0.022) * 0.35;
        light += mix(mix(fg, cIris, 0.4), cHot, hot) * rim * (0.25 + 1.1 * beam) * (1.0 - tiny * 0.7);

        float hole = smoothstep(edge + 0.012, edge - 0.02, r);
        vec2 z = q * 0.8 + look * 0.5;
        light *= 1.0 - hole;
        float inner = glow(length(z) - edge * 0.56, 0.006) * (0.5 + 0.5 * sin(turn * TAU - time * 0.17)) * 0.16;
        vec2 cell = floor(z * 26.0);
        vec4 h = hash(cell + 9.0);
        float star = glow(length(fract(z * 26.0) - 0.2 - 0.6 * h.xy) / 26.0, 0.0018) * step(0.90, h.z) * (0.5 + 0.5 * sin(time * (0.4 + h.w) + h.x * TAU));
        light += mix(fg, cIris, 0.5) * hole * (inner + star * 0.3) * (1.0 - tiny);
        ink = hole;

        float outer = max(r - 0.97, 0.0);
        float thread = strands(fract(turn + (veil.z - 0.5) * 0.006 + 0.004 * sin(r * 2.0 + time * 0.1)), r * 0.60, mix(190.0, 60.0, bold), 71.0, mix(0.0030, 0.007, bold), px, 0.36) * smoothstep(0.92, 1.10, r);
        float mist = textureLod(grain, vec2(turn * 4.0, r * 0.06 - drift * 0.010), 0.0).z;
        float corona = (thread * 1.1 + 0.055) * (0.25 + 3.0 * mist * mist * mist) * exp(-outer * 2.6) * smoothstep(0.90, 1.0, r);
        light += mix(mix(fg, cIris, 0.45), cHot, hot * 0.8) * corona * (0.75 + 0.15 * breath + 0.6 * hot) * (1.0 - tiny);

        float disc = smoothstep(1.0 + px, 1.0 - px, r) * (1.0 - hole);
        light += mix(mix(fg, cIris, 0.35), cHot, hot) * disc * tiny * (0.34 + 0.5 * hot + 0.35 * smoothstep(1.0 - 2.6 * px, 1.0 - px, r));
    }

    float shade = smoothstep(0.0, 0.42, -dU) * smoothstep(0.0, 0.22, -dL);
    light *= inside * mix(1.0, 0.25 + 0.75 * shade, 1.0 - tiny);

    float reach = exp(-dot(p * vec2(0.80, 0.75), p * vec2(0.80, 0.75)));
    vec3 edgeColor = mix(mix(fg, cIris, 0.25), cHot, hot * 0.8);
    float corner = smoothstep(0.0, 0.35, shape);
    float side = step(abs(p.x), wide);
    float weight = (dU > dL ? 0.0062 : 0.0030) * (0.3 + 0.7 * shape);
    float thick = max(weight, 0.55 * px);
    float line = smoothstep(px, -0.4 * px, abs(lid) - thick);
    light += edgeColor * line * side * (0.10 + 0.95 * reach) * (0.75 + 0.5 * texture(grain, vec2(p.x * 0.3 - drift * 0.05, 0.4)).y) * (1.0 - tiny);
    light += edgeColor * (lid > 0.0 ? glow(lid, 0.045) * 0.20 : glow(lid, 0.02) * 0.12) * reach * corner * (1.0 - tiny);
    light += edgeColor * side * tiny * 1.35 * smoothstep(1.05 * px, 0.25 * px, abs(lid + 0.3 * px * min(open, 1.0)));

    if (lid > 0.0 && shape > 0.0 && tiny < 1.0) {
        float y = (p.y - seam) / max(lidShape, 0.001);
        float base = p.y > seam ? upper : lower;
        float limit = p.y > seam ? 2.5 : 1.9;
        float sway = 0.16 * sin(p.x * 1.5 + time * 0.13 + 0.8 * sin(p.y * 0.9 - time * 0.09)) + 0.05 * jitter * sin(p.x * 11.0 - time * 5.0);
        float raw = (abs(y) - base) / (limit - base);
        float k = 10.0 * sqrt(max(raw, 0.0)) + sway * smoothstep(0.0, 0.2, raw);
        float w = 10.0 * 0.5 / sqrt(max(raw, 0.0004)) / (limit - base) * px / max(lidShape, 0.02);
        w *= sqrt(1.0 + pow(slope * abs(y), 2.0));
        float id = floor(k + 0.5);
        float hair = smoothstep(w * 1.3, w * 0.2, abs(k - id)) * smoothstep(0.6, 0.2, w);
        float travel = 0.5 + 0.5 * sin(p.x * 1.9 - drift * 1.4 + id * 1.9);
        float fade = exp(-id * 0.24) * step(0.5, id) * step(id, 9.5) * smoothstep(0.0, 0.25, shape);
        vec2 border = min(qt_TexCoord0, 1.0 - qt_TexCoord0);
        fade *= smoothstep(0.0, 0.16, border.y) * smoothstep(0.0, 0.05, border.x);
        light += edgeColor * hair * fade * (0.10 + 0.62 * travel * travel * travel) * (0.25 + 0.9 * reach) * (1.0 - tiny);
    }

    if (tears > 0.0) {
        for (int i = 0; i < 2; ++i) {
            float x = i == 0 ? -0.42 : 0.55;
            float t = fract(time * 0.11 + float(i) * 0.47);
            float y0 = -0.30 - lower * pow(1.0 - x * x / (wide * wide), 1.15);
            float fallen = t < 0.4 ? 0.0 : pow((t - 0.4) / 0.6, 2.0) * 1.6;
            vec2 drop = p - vec2(x, y0 - fallen);
            float swell = smoothstep(0.0, 0.4, t);
            float bead = glow(length(drop * vec2(1.0, drop.y > 0.0 ? 0.45 : 1.0)), 0.022 * swell + 0.001);
            float trail = glow(drop.x, 0.005) * step(0.0, drop.y) * step(drop.y, fallen) * exp(-drop.y * 2.0) * 0.5;
            light += mix(fg, cHot, 0.35) * (bead * 1.5 + trail) * tears * (1.0 - smoothstep(0.85, 1.0, t));
        }
    }

    light *= life;
    light = max(light + (hash(gl_FragCoord.xy + fract(time) * 91.0).x - 0.5) / 255.0, 0.0);
    vec3 through = exp(-light * 1.25);
    vec3 ground = background.rgb;
    float hollow = ink * inside;
    ground = mix(ground, mix(ground * 0.22, foreground.rgb * 0.35, paper), hollow);
    vec3 col = mix(1.0 - (1.0 - ground) * through, ground * through, paper);
    if (paper > 0.5) col = mix(col, 1.0 - (1.0 - ground) * exp(-light * 0.4), hollow);
    float cover = 1.0 - min(min(through.r, through.g), through.b);
    float alpha = mix(max(cover, hollow), 1.0, solid);
    fragColor = vec4(clamp(col - background.rgb * (1.0 - alpha), 0.0, alpha), alpha) * qt_Opacity;
}
