// SPDX-License-Identifier: GPL-3.0-or-later
// A recording booth: a gold studio microphone in front of acoustic foam, lit in Corp Blue and
// MC1 Gold. One unit is the height that the microphone fills; the camera looks along -z.

struct Booth {
    corner: vec2f, // of the picture in the window, in pixels
    center: vec2f, // of the microphone in the picture
    unit: f32,
    time: f32,
    level: f32,
    recording: f32,
    dim: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
}
@group(0) @binding(0) var<uniform> booth: Booth;

// The brand's colors, in linear light.
const NAVY = vec3f(0.0040, 0.0168, 0.0545);
const GOLD = vec3f(1.0, 0.47, 0.020); // a little warmer, as bright light washes it out
const CORP = vec3f(0.0075, 0.130, 0.527);
const BLUE = vec3f(0.0044, 0.376, 0.815);
const CYAN = vec3f(0.0018, 0.468, 0.658);
const RED = vec3f(0.863, 0.0578, 0.0578);

const WALL = -1.5;
const DESK = -0.62;

fn capsule(p: vec3f, half: f32, r: f32) -> f32 {
    return length(vec3f(p.x, p.y - clamp(p.y, -half, half), p.z)) - r;
}
fn tube(p: vec3f, half: f32, r: f32, round: f32) -> f32 {
    let d = vec2f(length(p.xz) - r, abs(p.y) - half) + round;
    return min(max(d.x, d.y), 0.0) + length(max(d, vec2f(0.0))) - round;
}
fn hoop(p: vec3f, r: f32, w: f32) -> f32 {
    return length(vec2f(length(p.xz) - r, p.y)) - w;
}
fn stick(p: vec3f, a: vec3f, b: vec3f, r: f32) -> f32 {
    let v = b - a;
    return length(p - a - v * clamp(dot(p - a, v) / dot(v, v), 0.0, 1.0)) - r;
}

// The microphone leans a little toward the speaker.
fn lean(p: vec3f) -> vec3f {
    let c = 0.985; let s = 0.174;
    return vec3f(c * p.x + s * p.y, -s * p.x + c * p.y, p.z);
}

// Distance, and what it is: 1 grille, 2 gold, 3 dark metal, 4 foam, 5 desk, 6 light strip.
fn nearer(a: vec2f, d: f32, what: f32) -> vec2f {
    if d < a.x { return vec2f(d, what); }
    return a;
}
fn map(p: vec3f) -> vec2f {
    var r = vec2f(p.y - DESK, 5.0);
    // Foam: rows of wedges, turned from tile to tile.
    let tile = floor(p.xy / 0.5);
    let turned = (i32(tile.x) + i32(tile.y)) % 2 == 0;
    let along = select(p.y, p.x, turned);
    let wedge = abs(fract(along / 0.125) - 0.5) * 0.17;
    r = nearer(r, (p.z - WALL - wedge) * 0.55, 4.0);
    // Two light strips on the wall.
    let strip = vec3f(abs(p.x) - 1.12, p.y - 0.1, p.z - WALL - 0.17);
    r = nearer(r, length(vec3f(strip.x, strip.y - clamp(strip.y, -0.9, 0.9), strip.z)) - 0.014, 6.0);

    let far = length(p - vec3f(0.0, -0.05, 0.0)) - 0.85;
    if far > 0.25 { return nearer(r, far, 3.0); }
    let m = lean(p);
    r = nearer(r, capsule(m - vec3f(0.0, 0.25, 0.0), 0.10, 0.145), 1.0);
    r = nearer(r, tube(m - vec3f(0.0, 0.105, 0.0), 0.022, 0.158, 0.010), 2.0);
    // A band over the grille.
    let band = max(abs(length(m.xy - vec2f(0.0, 0.25 + clamp(m.y - 0.25, -0.10, 0.10))) - 0.150) - 0.006, abs(m.z) - 0.014);
    r = nearer(r, max(band, 0.1 - m.y), 2.0);
    r = nearer(r, tube(m - vec3f(0.0, -0.10, 0.0), 0.19, 0.128, 0.025), 3.0);
    r = nearer(r, tube(m - vec3f(0.0, -0.225, 0.0), 0.010, 0.133, 0.006), 2.0);
    r = nearer(r, length(m - vec3f(0.0, 0.0, 0.122)) - 0.021, 2.0);
    // Shock mount: two hoops and the bands between them.
    r = nearer(r, hoop(m - vec3f(0.0, 0.055, 0.0), 0.235, 0.011), 3.0);
    r = nearer(r, hoop(m - vec3f(0.0, -0.20, 0.0), 0.235, 0.011), 3.0);
    let side = abs(m.xz);
    let post = vec3f(max(side.x, side.y) , m.y, min(side.x, side.y));
    r = nearer(r, stick(post, vec3f(0.235, 0.055, 0.0), vec3f(0.235, -0.20, 0.0), 0.009), 3.0);
    // The stand.
    r = nearer(r, stick(p, vec3f(-0.03, -0.24, -0.235), vec3f(0.0, DESK, -0.27), 0.017), 3.0);
    r = nearer(r, tube(p - vec3f(0.0, DESK + 0.018, -0.27), 0.018, 0.20, 0.012), 3.0);
    r = nearer(r, hoop(p - vec3f(0.0, DESK + 0.037, -0.27), 0.17, 0.005), 2.0);
    return r;
}

fn normal(p: vec3f) -> vec3f {
    let e = vec2f(0.0012, -0.0012);
    return normalize(e.xyy * map(p + e.xyy).x + e.yyx * map(p + e.yyx).x + e.yxy * map(p + e.yxy).x + e.xxx * map(p + e.xxx).x);
}

fn shadow(p: vec3f, light: vec3f) -> f32 {
    var s = 1.0;
    var t = 0.03;
    for (var i = 0; i < 14; i++) {
        let d = map(p + light * t).x;
        s = min(s, 7.0 * d / t);
        t += clamp(d, 0.03, 0.16);
        if s < 0.02 || t > 1.7 { break; }
    }
    return clamp(s, 0.0, 1.0);
}

// What a polished surface sees: softboxes in gold and blue, over a dark room.
fn room(d: vec3f) -> vec3f {
    let left = smoothstep(0.55, 0.95, dot(d, normalize(vec3f(-0.75, 0.55, 0.55))));
    let right = smoothstep(0.62, 0.97, dot(d, normalize(vec3f(0.95, 0.15, 0.25))));
    let top = smoothstep(0.75, 0.98, d.y);
    return NAVY * 1.4 + vec3f(1.0, 0.86, 0.62) * left * 2.4 + mix(BLUE, RED, booth.recording) * right * 1.8 + vec3f(0.55, 0.7, 1.0) * top * 0.8;
}

fn glow() -> vec3f {
    return mix(mix(CORP, BLUE, 0.45), RED, booth.recording);
}

fn shade(p: vec3f, eye: vec3f, what: f32) -> vec3f {
    let n = normal(p);
    let mirrored = reflect(eye, n);
    let key = normalize(vec3f(-0.55, 0.75, 0.75));
    let lit = max(dot(n, key), 0.0) * shadow(p + n * 0.004, key);
    let rim = pow(1.0 - max(dot(n, -eye), 0.0), 3.0);
    let voice = booth.level;
    let ambient = 0.5 + 0.5 * n.y;
    if what < 1.5 {
        // Woven wire, with light inside that follows the voice.
        let m = lean(p);
        let turn = atan2(m.x, m.z) * 17.0;
        let weave = sin(turn + m.y * 130.0) * sin(turn - m.y * 130.0);
        let hole = smoothstep(-0.05, 0.4, weave);
        let wire = vec3f(0.62, 0.60, 0.56) * (0.10 + 0.55 * lit) + room(mirrored) * 0.42;
        let inside = mix(GOLD * 0.35, RED, booth.recording) * (0.10 + voice * 2.2);
        return mix(wire, inside + NAVY * 0.3, hole * 0.8) + glow() * rim * 0.5;
    }
    if what < 2.5 {
        return GOLD * (0.10 + 0.40 * lit + 0.12 * ambient) + GOLD * room(mirrored) * 1.05;
    }
    if what < 3.5 {
        return vec3f(0.010, 0.024, 0.060) * (0.6 + 2.2 * lit) + room(mirrored) * 0.17 + glow() * rim * 0.55;
    }
    // Light of the strips on the wall and the desk.
    let to = vec2f(abs(p.x) - 1.12, p.z - WALL - 0.17);
    let strip = 0.030 / (0.02 + dot(to, to));
    let washed = select(glow(), GOLD * 0.8, p.x < 0.0);
    if what < 4.5 {
        let deep = smoothstep(0.0, 0.085, p.z - WALL);
        let spot = exp(-dot(p.xy - vec2f(-0.1, 0.15), p.xy - vec2f(-0.1, 0.15)) * 1.1);
        let side = 0.35 + 0.65 * max(dot(n, normalize(vec3f(-sign(p.x) * -0.8, 0.2, 0.6))), 0.0);
        return NAVY * (0.35 + 0.9 * lit) * (0.3 + 0.7 * deep) + washed * strip * 0.16 * side * deep + glow() * spot * (0.035 + 0.10 * voice) * deep;
    }
    let near = 0.02 / (0.03 + dot(p.xz - vec2f(0.0, -0.27), p.xz - vec2f(0.0, -0.27)));
    return NAVY * (0.35 + 0.8 * lit) + washed * strip * 0.05 + glow() * near * 0.05;
}

fn march(start: vec3f, eye: vec3f, steps: i32, most: f32) -> vec2f {
    var t = 0.0;
    for (var i = 0; i < steps; i++) {
        let hit = map(start + eye * t);
        if hit.x < 0.0008 * (1.0 + t) { return vec2f(t, hit.y); }
        t += hit.x;
        if t > most { break; }
    }
    return vec2f(most, 0.0);
}

fn color(start: vec3f, eye: vec3f, hit: vec2f) -> vec3f {
    if hit.y < 0.5 { return NAVY * 0.4; }
    if hit.y > 5.5 { return select(mix(BLUE, RED, booth.recording) * 1.1, GOLD * 1.9, (start + eye * hit.x).x < 0.0) + 0.04; }
    return shade(start + eye * hit.x, eye, hit.y);
}

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}

@fragment fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let q = (at.xy - booth.corner - booth.center) / booth.unit * vec2f(1.0, -1.0);
    let sway = vec3f(sin(booth.time * 0.23) * 0.16, sin(booth.time * 0.17) * 0.05 + 0.10, 0.0);
    let start = vec3f(0.0, -0.03, 3.4) + sway;
    let back = normalize(start - vec3f(0.0, -0.03, 0.0));
    let right = normalize(cross(vec3f(0.0, 1.0, 0.0), back));
    let up = cross(back, right);
    let eye = normalize(right * q.x + up * q.y - back * 3.0);

    let hit = march(start, eye, 90, 9.0);
    var c = color(start, eye, hit);
    // The desk is polished.
    if hit.y > 4.5 && hit.y < 5.5 {
        let p = start + eye * hit.x + vec3f(0.0, 0.003, 0.0);
        let mirrored = reflect(eye, vec3f(0.0, 1.0, 0.0));
        let more = 0.10 + 0.6 * pow(1.0 - max(-eye.y, 0.0), 4.0);
        c += color(p, mirrored, march(p, mirrored, 40, 5.0)) * more;
    }
    // Rings of sound spread from the microphone.
    let away = length(q - vec2f(-0.045, 0.24));
    let ring = 0.5 + 0.5 * cos(away * 34.0 - booth.time * 5.0);
    c += glow() * pow(ring, 6.0) * booth.level * 0.35 * exp(-away * 2.2) * smoothstep(0.18, 0.34, away);

    // Darker toward the edges, and quiet behind the work.
    c *= 1.0 / (1.0 + dot(q, q) * 0.22);
    c = mix(c, NAVY * 0.45 + c * 0.16, booth.dim);
    c = c * (2.51 * c + 0.03) / (c * (2.43 * c + 0.59) + 0.14);
    let grain = fract(sin(dot(at.xy, vec2f(12.9898, 78.233))) * 43758.5453) / 255.0;
    return vec4f(pow(clamp(c, vec3f(0.0), vec3f(1.0)), vec3f(1.0 / 2.2)) + grain, 1.0);
}
