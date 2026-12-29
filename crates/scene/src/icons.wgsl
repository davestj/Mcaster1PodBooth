// SPDX-License-Identifier: GPL-3.0-or-later
// Lighting and helpers from Mcaster1MovieMate, commit 9b7f3ff; the icons are our own.
// Icons as solid objects: each is up to three flat shapes, thickened, rounded and ray-traced
// with light, reflection and shadow. Shape units: the icon fills -1 to 1, y up.

struct Sheet { cell: f32, columns: f32, pad0: f32, pad1: f32 }
@group(0) @binding(0) var<uniform> sheet: Sheet;

const FAR = 9.0;
const NAVY = vec3f(0.12, 0.27, 0.50);
const BLUE = vec3f(0.055, 0.60, 0.93);
const DEEP = vec3f(0.08, 0.40, 0.78); // Corp Blue
const GREEN = vec3f(0.13, 0.77, 0.37);
const GOLD = vec3f(1.0, 0.72, 0.13);
const CYAN = vec3f(0.02, 0.71, 0.83);
const RED = vec3f(0.90, 0.20, 0.20);
const WHITE = vec3f(0.95, 0.97, 1.0);
const STEEL = vec3f(0.58, 0.66, 0.76);

struct Shape { d: vec3f, a: vec3f, b: vec3f, c: vec3f }

fn bar(p: vec2f, center: vec2f, half: vec2f, r: f32) -> f32 {
    let q = abs(p - center) - half + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - r;
}
fn line(p: vec2f, a: vec2f, b: vec2f, r: f32) -> f32 {
    let u = p - a;
    let v = b - a;
    return length(u - v * clamp(dot(u, v) / dot(v, v), 0.0, 1.0)) - r;
}
fn ring(p: vec2f, c: vec2f, radius: f32, w: f32) -> f32 { return abs(length(p - c) - radius) - w; }
fn cross2(a: vec2f, b: vec2f) -> f32 { return a.x * b.y - a.y * b.x; }
fn tri(p: vec2f, a: vec2f, b: vec2f, c: vec2f) -> f32 {
    let e0 = b - a; let e1 = c - b; let e2 = a - c;
    let v0 = p - a; let v1 = p - b; let v2 = p - c;
    let q0 = v0 - e0 * clamp(dot(v0, e0) / dot(e0, e0), 0.0, 1.0);
    let q1 = v1 - e1 * clamp(dot(v1, e1) / dot(e1, e1), 0.0, 1.0);
    let q2 = v2 - e2 * clamp(dot(v2, e2) / dot(e2, e2), 0.0, 1.0);
    let s = sign(cross2(e0, e2));
    let d = min(min(vec2f(dot(q0, q0), s * cross2(v0, e0)), vec2f(dot(q1, q1), s * cross2(v1, e1))),
        vec2f(dot(q2, q2), s * cross2(v2, e2)));
    return -sqrt(d.x) * sign(d.y);
}
/// Part of a ring: from straight up, `half` radians to each side of direction `mid`.
fn arc(p: vec2f, radius: f32, w: f32, mid: f32, half: f32) -> f32 {
    let c = cos(mid); let s = sin(mid);
    var q = vec2f(c * p.x - s * p.y, s * p.x + c * p.y);
    q.x = abs(q.x);
    let end = vec2f(sin(half), cos(half)) * radius;
    if (cross2(q, end) > 0.0 && half < 3.1416) || q.y * sin(half) > q.x * cos(half) {
        if atan2(q.x, q.y) <= half { return abs(length(q) - radius) - w; }
    }
    return length(q - end) - w;
}
fn mic(p: vec2f) -> f32 { return line(p, vec2f(0.0, 0.52), vec2f(0.0, 0.08), 0.34); }
fn cradle(p: vec2f) -> f32 {
    return min(min(arc(p - vec2f(0.0, 0.06), 0.56, 0.085, 3.14159, 1.45), bar(p, vec2f(0.0, -0.66), vec2f(0.085, 0.2), 0.02)),
        bar(p, vec2f(0.0, -0.86), vec2f(0.42, 0.095), 0.08));
}

fn shape(id: u32, p: vec2f) -> Shape {
    var s = Shape(vec3f(FAR), BLUE, NAVY, WHITE);
    switch id {
        case 0u: { // plan: a clipboard
            s.d.x = bar(p, vec2f(0.0, -0.06), vec2f(0.68, 0.84), 0.12);
            s.d.y = min(bar(p, vec2f(0.0, 0.76), vec2f(0.34, 0.15), 0.08), length(p - vec2f(0.0, 0.88)) - 0.14);
            s.d.z = min(min(line(p, vec2f(-0.36, 0.3), vec2f(0.36, 0.3), 0.075), line(p, vec2f(-0.36, -0.08), vec2f(0.36, -0.08), 0.075)),
                line(p, vec2f(-0.36, -0.46), vec2f(0.1, -0.46), 0.075));
            s.a = DEEP; s.b = GOLD; s.c = WHITE;
        }
        case 1u: { // record: a microphone
            s.d.x = cradle(p);
            s.d.y = mic(p);
            s.d.z = max(mic(p) + 0.02, min(min(abs(p.y - 0.62), abs(p.y - 0.44)), abs(p.y - 0.26)) - 0.035);
            s.d.z = max(s.d.z, abs(p.x) - 0.2);
            s.a = DEEP; s.b = GOLD; s.c = NAVY;
        }
        case 2u: { // edit: a waveform
            s.d.x = min(line(p, vec2f(-0.8, 0.14), vec2f(-0.8, -0.14), 0.12), line(p, vec2f(0.8, 0.2), vec2f(0.8, -0.2), 0.12));
            s.d.x = min(s.d.x, line(p, vec2f(0.4, 0.38), vec2f(0.4, -0.38), 0.12));
            s.d.y = min(line(p, vec2f(-0.4, 0.5), vec2f(-0.4, -0.5), 0.12), FAR);
            s.d.z = line(p, vec2f(0.0, 0.8), vec2f(0.0, -0.8), 0.12);
            s.a = DEEP; s.b = CYAN; s.c = GOLD;
        }
        case 3u: { // publish: an antenna
            let q = p - vec2f(0.0, 0.3);
            s.d.x = min(tri(p, vec2f(0.0, 0.3), vec2f(-0.46, -0.92), vec2f(0.46, -0.92)), FAR);
            s.d.x = max(s.d.x, -tri(p, vec2f(0.0, -0.1), vec2f(-0.22, -1.1), vec2f(0.22, -1.1)));
            s.d.y = min(min(arc(q, 0.46, 0.075, 1.5708, 0.62), arc(q, 0.46, 0.075, -1.5708, 0.62)),
                min(arc(q, 0.82, 0.075, 1.5708, 0.62), arc(q, 0.82, 0.075, -1.5708, 0.62)));
            s.d.z = length(q) - 0.2;
            s.a = DEEP; s.b = CYAN; s.c = GOLD;
        }
        case 4u: { // the record button
            s.d.x = length(p) - 0.97;
            s.d.y = ring(p, vec2f(0.0), 0.88, 0.09);
            s.d.z = length(p) - 0.56;
            s.a = NAVY; s.b = GOLD; s.c = RED;
        }
        case 5u: { // stop
            s.d.x = length(p) - 0.97;
            s.d.y = ring(p, vec2f(0.0), 0.88, 0.09);
            s.d.z = bar(p, vec2f(0.0), vec2f(0.4), 0.1);
            s.a = NAVY; s.b = RED; s.c = WHITE;
        }
        case 6u, 7u: { // play, pause
            s.d.x = length(p) - 0.97;
            s.d.y = ring(p, vec2f(0.0), 0.88, 0.09);
            if id == 6u {
                s.d.z = tri(p, vec2f(0.56, 0.0), vec2f(-0.3, 0.5), vec2f(-0.3, -0.5));
            } else {
                s.d.z = min(bar(p, vec2f(-0.24, 0.0), vec2f(0.14, 0.46), 0.05), bar(p, vec2f(0.24, 0.0), vec2f(0.14, 0.46), 0.05));
            }
            s.a = DEEP; s.b = GOLD; s.c = WHITE;
        }
        case 8u: { // marker: a flag
            s.d.x = line(p, vec2f(-0.6, 0.86), vec2f(-0.6, -0.86), 0.1);
            s.d.y = max(bar(p, vec2f(0.1, 0.38), vec2f(0.66, 0.44), 0.06), -tri(p, vec2f(0.4, 0.38), vec2f(1.0, 0.9), vec2f(1.0, -0.14)));
            s.a = STEEL; s.b = GOLD;
        }
        case 9u: { // a show: two people's bubbles
            s.d.x = min(bar(p, vec2f(-0.18, 0.26), vec2f(0.72, 0.5), 0.24), tri(p, vec2f(-0.6, -0.1), vec2f(-0.66, -0.62), vec2f(-0.12, -0.2)));
            s.d.y = min(bar(p, vec2f(0.32, -0.3), vec2f(0.6, 0.4), 0.2), tri(p, vec2f(0.3, -0.6), vec2f(0.72, -0.96), vec2f(0.76, -0.5)));
            s.d.z = min(min(length(p - vec2f(0.02, -0.3)), length(p - vec2f(0.32, -0.3))), length(p - vec2f(0.62, -0.3))) - 0.09;
            s.a = DEEP; s.b = GOLD; s.c = NAVY;
        }
        case 10u: { // settings: faders
            s.d.x = min(min(line(p, vec2f(-0.6, 0.78), vec2f(-0.6, -0.78), 0.09), line(p, vec2f(0.0, 0.78), vec2f(0.0, -0.78), 0.09)),
                line(p, vec2f(0.6, 0.78), vec2f(0.6, -0.78), 0.09));
            s.d.y = min(bar(p, vec2f(-0.6, 0.3), vec2f(0.24, 0.16), 0.06), bar(p, vec2f(0.6, 0.12), vec2f(0.24, 0.16), 0.06));
            s.d.z = bar(p, vec2f(0.0, -0.32), vec2f(0.24, 0.16), 0.06);
            s.a = STEEL; s.b = DEEP; s.c = GOLD;
        }
        case 11u: { // the app: the microphone in its booth
            s.d.x = bar(p, vec2f(0.0), vec2f(1.08), 0.32);
            let q = p * 1.45;
            s.d.y = min(cradle(q), FAR) / 1.45;
            s.d.z = mic(q) / 1.45;
            s.a = vec3f(0.07, 0.30, 0.62); s.b = WHITE; s.c = GOLD;
        }
        default: {}
    }
    return s;
}

const ROUND = 0.075;
const SIZE = 0.8; // leaves room for the shadow

fn thick(d: f32, z: f32, h: f32) -> f32 {
    let w = vec2f(d + ROUND, abs(z) - h + ROUND);
    return min(max(w.x, w.y), 0.0) + length(max(w, vec2f(0.0))) - ROUND;
}
fn layers(id: u32, p: vec3f) -> vec3f {
    let d = shape(id, p.xy).d;
    return vec3f(thick(d.x, p.z, 0.16), thick(d.y, p.z, 0.25), thick(d.z, p.z, 0.33));
}
fn solid(id: u32, p: vec3f) -> f32 {
    let l = layers(id, p);
    return min(l.x, min(l.y, l.z));
}

fn trace(id: u32, uv: vec2f) -> vec4f {
    // Seen from a little above and to the left.
    let back = normalize(vec3f(-0.20, 0.30, 1.0));
    let right = normalize(cross(vec3f(0.0, 1.0, 0.0), back));
    let up = cross(back, right);
    let start = (right * uv.x + up * uv.y) / SIZE + back * 1.6;
    let light = normalize(vec3f(-0.45, 0.75, 0.75));
    var t = 0.0;
    var hit = false;
    for (var i = 0; i < 56; i++) {
        let d = solid(id, start - back * t);
        if d < 0.002 { hit = true; break; }
        t += d * 0.9;
        if t > 3.4 { break; }
    }
    if !hit {
        // A soft shadow on the surface behind.
        let ground = start - back * ((start.z + 0.16) / back.z);
        let d = shape(id, ground.xy + vec2f(-0.03, 0.10)).d;
        return vec4f(0.0, 0.0, 0.0, 0.34 * (1.0 - smoothstep(-0.12, 0.2, min(d.x, min(d.y, d.z)))));
    }
    let p = start - back * t;
    let e = vec2f(0.004, -0.004);
    let n = normalize(e.xyy * solid(id, p + e.xyy) + e.yyx * solid(id, p + e.yyx)
        + e.yxy * solid(id, p + e.yxy) + e.xxx * solid(id, p + e.xxx));
    let l = layers(id, p);
    let s = shape(id, p.xy);
    var base = s.a;
    if l.y < l.x && l.y <= l.z { base = s.b; }
    if l.z < l.x && l.z < l.y { base = s.c; }
    // Shadow that raised parts throw on lower ones.
    var shade = 1.0;
    var k = 0.05;
    for (var i = 0; i < 14; i++) {
        let d = solid(id, p + light * k);
        shade = min(shade, 9.0 * d / k);
        k += clamp(d, 0.03, 0.15);
    }
    shade = clamp(shade, 0.0, 1.0);
    let diffuse = max(dot(n, light), 0.0) * shade;
    let sky = 0.5 + 0.5 * n.y;
    let mirrored = reflect(-back, n);
    // A softbox overhead gives the glossy streak.
    let gloss = smoothstep(0.35, 0.75, mirrored.y) * 0.22;
    let spark = pow(max(dot(mirrored, light), 0.0), 60.0) * 0.75 * shade;
    let rim = pow(1.0 - max(dot(n, back), 0.0), 3.0) * 0.25;
    let glow = 0.10 * p.y;
    let color = base * (0.42 + 0.20 * sky + 0.56 * diffuse + glow) + vec3f(gloss + spark + rim * sky);
    return vec4f(clamp(color, vec3f(0.0), vec3f(1.0)), 1.0);
}

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let corner = floor(at.xy);
    let cell = floor(corner / sheet.cell);
    let id = u32(cell.y * sheet.columns + cell.x);
    var sum = vec4f(0.0);
    for (var i = 0; i < 16; i++) {
        let sub = (vec2f(f32(i % 4), f32(i / 4)) + 0.5) / 4.0;
        let uv = (corner - cell * sheet.cell + sub) / sheet.cell * 2.0 - 1.0;
        let c = trace(id, vec2f(uv.x, -uv.y));
        sum += vec4f(c.rgb * c.a, c.a);
    }
    return sum / 16.0;
}
