// SPDX-License-Identifier: GPL-3.0-or-later
// The app's own icon: a studio microphone that stands in its booth and comes out of the frame.
// Traced as a solid scene. Units: the frame reaches from -1 to 1, y up, z towards the viewer.

struct Sheet { cell: f32, columns: f32, pad0: f32, pad1: f32 }
@group(0) @binding(0) var<uniform> sheet: Sheet;

const CORP = vec3f(0.082, 0.396, 0.753);
const GOLD = vec3f(1.0, 0.72, 0.13);
const FOAM = vec3f(0.055, 0.15, 0.33);
const CHROME = vec3f(0.78, 0.84, 0.92);
const WARM = vec3f(1.0, 0.70, 0.16);
const COOL = vec3f(0.05, 0.78, 0.95);
const SIZE = 0.80; // leaves room for the shadow
const MIC = vec3f(0.0, 0.0, 0.30);

struct Hit { d: f32, what: i32 }

fn box2(p: vec2f, half: vec2f, r: f32) -> f32 {
    let q = abs(p) - half + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - r;
}
/// A flat shape made thick, with rounded edges.
fn thick(d: f32, z: f32, h: f32, r: f32) -> f32 {
    let w = vec2f(d + r, abs(z) - h + r);
    return min(max(w.x, w.y), 0.0) + length(max(w, vec2f(0.0))) - r;
}
fn stick(p: vec3f, a: vec3f, b: vec3f, r: f32) -> f32 {
    let v = b - a;
    return length(p - a - v * clamp(dot(p - a, v) / dot(v, v), 0.0, 1.0)) - r;
}
fn drum(p: vec3f, r: f32, h: f32, soft: f32) -> f32 {
    let w = vec2f(length(p.xz) - r + soft, abs(p.y) - h + soft);
    return min(max(w.x, w.y), 0.0) + length(max(w, vec2f(0.0))) - soft;
}
fn closer(a: Hit, d: f32, what: i32) -> Hit { if d < a.d { return Hit(d, what); } return a; }

fn head(p: vec3f) -> f32 { return stick(p - MIC, vec3f(0.0, 0.42, 0.0), vec3f(0.0, 0.10, 0.0), 0.335); }

fn scene(p: vec3f) -> Hit {
    // The frame, hollow in front.
    let outer = thick(box2(p.xy, vec2f(1.0), 0.40), p.z, 0.34, 0.09);
    let room = thick(box2(p.xy, vec2f(0.80), 0.24), p.z - 0.30, 0.50, 0.03);
    var hit = Hit(max(outer, -room), 0);
    // A gold edge around the opening.
    let edge = vec2f(box2(p.xy, vec2f(0.815), 0.255), p.z - 0.335);
    hit = closer(hit, length(edge) - 0.032, 1);
    // Foam: wedges that turn from tile to tile.
    if abs(p.z) < 0.24 {
        let tile = floor(p.xy / 0.4 + 0.5);
        let q = p.xy - tile * 0.4;
        let turned = (i32(tile.x) + i32(tile.y)) % 2 == 0;
        let along = select(q.x, q.y, turned);
        let wave = abs(fract(along / 0.1333) - 0.5) * 2.0;
        hit = closer(hit, max(max((p.z + 0.19 - 0.12 * (1.0 - wave)) * 0.33, -0.24 - p.z), box2(p.xy, vec2f(0.81), 0.25)), 2);
    }
    // Strips of light on both sides.
    hit = closer(hit, stick(p, vec3f(-0.63, 0.46, -0.03), vec3f(-0.63, -0.46, -0.03), 0.045), 3);
    hit = closer(hit, stick(p, vec3f(0.63, 0.46, -0.03), vec3f(0.63, -0.46, -0.03), 0.045), 4);
    // The microphone: grille, band, cradle, stem and foot.
    let m = p - MIC;
    let ball = head(p);
    if ball < 0.06 {
        // Rows of dents make the grille.
        let turn = atan2(m.x, m.z);
        let row = m.y / 0.085;
        let shift = 0.5 * f32(i32(floor(row)) & 1);
        let c = vec2f(fract(turn / 0.2618 + shift) - 0.5, fract(row) - 0.5);
        let dent = smoothstep(0.38, 0.12, length(c)) * smoothstep(0.02, 0.07, abs(m.y - 0.14)) * smoothstep(0.72, 0.55, m.y);
        hit = closer(hit, (ball + 0.016 * dent) * 0.8, 5);
    } else {
        hit = closer(hit, ball, 5);
    }
    hit = closer(hit, drum(m - vec3f(0.0, 0.14, 0.0), 0.355, 0.045, 0.02), 6);
    let bow = vec2f(length(m.xy - vec2f(0.0, 0.08)) - 0.50, m.z);
    let low = length(vec3f(abs(m.x) - 0.50, m.y - 0.10, m.z)) - 0.068;
    hit = closer(hit, min(max(length(bow) - 0.062, m.y - 0.10), low), 6);
    hit = closer(hit, stick(m, vec3f(0.0, -0.45, 0.0), vec3f(0.0, -0.68, 0.0), 0.062), 6);
    hit = closer(hit, drum(m - vec3f(0.0, -0.71, 0.0), 0.36, 0.06, 0.05), 6);
    return hit;
}

fn slope(p: vec3f) -> vec3f {
    let e = vec2f(0.003, -0.003);
    return normalize(e.xyy * scene(p + e.xyy).d + e.yyx * scene(p + e.yyx).d + e.yxy * scene(p + e.yxy).d + e.xxx * scene(p + e.xxx).d);
}
fn shadow(p: vec3f, to: vec3f) -> f32 {
    var shade = 1.0;
    var t = 0.04;
    for (var i = 0; i < 26; i++) {
        let d = scene(p + to * t).d;
        shade = min(shade, 7.0 * d / t);
        t += clamp(d, 0.025, 0.14);
        if shade < 0.01 || t > 2.2 { break; }
    }
    return smoothstep(0.0, 1.0, clamp(shade, 0.0, 1.0));
}
/// What a strip adds to a surface.
fn strip(p: vec3f, n: vec3f, x: f32, color: vec3f) -> vec3f {
    let to = vec3f(x, clamp(p.y, -0.46, 0.46), 0.02) - p;
    let far = dot(to, to);
    return color * (0.25 + 0.75 * max(dot(n, to) / sqrt(far + 0.0001), 0.0)) * 0.035 / (far + 0.03);
}
/// The studio that shiny parts mirror.
fn studio(r: vec3f) -> vec3f {
    let sky = mix(vec3f(0.05, 0.10, 0.22), vec3f(0.62, 0.74, 0.92), smoothstep(-0.35, 0.9, r.y));
    let softbox = smoothstep(0.55, 0.72, r.y) * smoothstep(0.75, 0.35, abs(r.x + 0.25));
    return sky + vec3f(0.75) * softbox + WARM * 0.45 * smoothstep(0.65, 0.95, -r.x) + COOL * 0.45 * smoothstep(0.65, 0.95, r.x);
}

fn trace(uv: vec2f) -> vec4f {
    let back = normalize(vec3f(-0.20, 0.30, 1.0));
    let right = normalize(cross(vec3f(0.0, 1.0, 0.0), back));
    let up = cross(back, right);
    let start = (right * uv.x + up * uv.y) / SIZE + back * 1.8;
    let light = normalize(vec3f(-0.42, 0.72, 0.80));
    var t = 0.0;
    var hit = Hit(1.0, -1);
    for (var i = 0; i < 320; i++) {
        hit = scene(start - back * t);
        if hit.d < 0.0010 { break; }
        t += hit.d * 0.85;
        if t > 4.0 { break; }
    }
    if hit.d >= 0.01 {
        let ground = start - back * ((start.z + 0.34) / back.z);
        let d = box2(ground.xy + vec2f(-0.03, 0.10), vec2f(1.0), 0.40);
        return vec4f(0.0, 0.0, 0.0, 0.36 * (1.0 - smoothstep(-0.12, 0.2, d)));
    }
    let p = start - back * t;
    let n = slope(p);
    if hit.what == 3 { return vec4f(min(WARM * 1.1 + 0.35 * pow(max(dot(n, back), 0.0), 2.0), vec3f(1.0)), 1.0); }
    if hit.what == 4 { return vec4f(min(COOL * 1.1 + 0.35 * pow(max(dot(n, back), 0.0), 2.0), vec3f(1.0)), 1.0); }
    let lit = max(dot(n, light), 0.0) * shadow(p + n * 0.006, light);
    let mirrored = reflect(-back, n);
    let spark = pow(max(dot(mirrored, light), 0.0), 70.0) * lit;
    let rim = pow(1.0 - max(dot(n, back), 0.0), 3.0);
    let sky = 0.5 + 0.5 * n.y;
    var glow = vec3f(0.0);
    if hit.what != 0 || box2(p.xy, vec2f(0.79), 0.24) < 0.03 { glow = strip(p, n, -0.63, WARM) + strip(p, n, 0.63, COOL); }
    var color = vec3f(0.0);
    switch hit.what {
        case 0: { color = CORP * (0.45 + 0.28 * sky + 0.62 * lit) + 0.13 * studio(mirrored) * rim + spark * 0.5 + 0.10 * smoothstep(0.3, 0.8, mirrored.y); }
        case 1: { color = GOLD * (0.32 + 0.52 * studio(mirrored)) + spark * 0.7; }
        case 2: { color = FOAM * (0.45 + 0.35 * sky + 1.3 * lit) + glow * 0.8; }
        case 5: { color = GOLD * (0.24 + 0.16 * sky + 0.52 * lit) + GOLD * 0.16 * studio(mirrored) + spark * 0.55 + glow * 0.3; }
        default: { color = CHROME * (0.22 + 0.62 * studio(mirrored) + 0.28 * lit) + spark + glow * 0.5; }
    }
    return vec4f(clamp(color, vec3f(0.0), vec3f(1.0)), 1.0);
}

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {
    var sum = vec4f(0.0);
    for (var i = 0; i < 16; i++) {
        let sub = (vec2f(f32(i % 4), f32(i / 4)) + 0.5) / 4.0;
        let uv = (floor(at.xy) + sub) / sheet.cell * 2.0 - 1.0;
        let c = trace(vec2f(uv.x, -uv.y));
        sum += vec4f(c.rgb * c.a, c.a);
    }
    return sum / 16.0;
}
