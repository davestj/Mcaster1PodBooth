// SPDX-License-Identifier: GPL-3.0-or-later
//! Several cameras in one picture, and names on it. Works on the two planes that cameras and compressors use.

use crate::{HEIGHT, Label, Picture, WIDTH};

/// Pixels between two cameras.
const GAP: usize = 8;
/// Seconds in which a name appears and goes.
const FADE: f64 = 0.3;

/// Left, top, width and height, all even.
pub type Cell = [usize; 4];

/// Where each camera goes: two next to each other, three and four in two rows.
pub fn cells(count: usize) -> Vec<Cell> {
    let (w, h) = ((WIDTH - GAP) / 2, (HEIGHT - GAP) / 2);
    let (right, below) = (w + GAP, h + GAP);
    match count {
        0 => Vec::new(),
        1 => vec![[0, 0, WIDTH, HEIGHT]],
        2 => vec![[0, 0, w, HEIGHT], [right, 0, w, HEIGHT]],
        3 => vec![[0, 0, w, h], [right, 0, w, h], [(WIDTH - w) / 2 / 2 * 2, below, w, h]],
        _ => vec![[0, 0, w, h], [right, 0, w, h], [0, below, w, h], [right, below, w, h]],
    }
}

/// The part of a picture that fills a cell of another shape: its middle. Left, top, width and height.
pub fn middle(size: [f32; 2], cell: [f32; 2]) -> [f32; 4] {
    let scale = (size[0] / cell[0]).min(size[1] / cell[1]);
    let (w, h) = (cell[0] * scale, cell[1] * scale);
    [(size[0] - w) / 2.0, (size[1] - h) / 2.0, w, h]
}

/// A plane of someone else: its bytes, and how many there are from one row to the next.
#[derive(Clone, Copy)]
pub struct Plane<'a> {
    pub data: &'a [u8],
    pub row: usize,
}

/// Brightness, and color at half the size.
pub struct Canvas {
    pub luma: Vec<u8>,
    pub chroma: Vec<u8>,
}

impl Canvas {
    pub fn black() -> Self {
        Self { luma: vec![16; WIDTH * HEIGHT], chroma: vec![128; WIDTH * HEIGHT / 2] }
    }

    /// Puts a camera into a cell. Alone it is seen completely, with others only its middle.
    pub fn put(&mut self, luma: Plane, chroma: Plane, size: (usize, usize), cell: Cell, whole: bool) {
        let [mut x, mut y, mut w, mut h] = cell;
        let from = if whole {
            let scale = (w as f32 / size.0 as f32).min(h as f32 / size.1 as f32);
            let even = |v: f32| (v / 2.0).round() as usize * 2;
            let (a, b) = (even(size.0 as f32 * scale).min(w), even(size.1 as f32 * scale).min(h));
            (x, y) = (x + (w - a) / 4 * 2, y + (h - b) / 4 * 2);
            (w, h) = (a, b);
            [0.0, 0.0, size.0 as f32, size.1 as f32]
        } else {
            middle([size.0 as f32, size.1 as f32], [w as f32, h as f32])
        };
        scale::<1>(luma, size, from, &mut self.luma, [x, y, w, h]);
        let half = (size.0 / 2, size.1 / 2);
        scale::<2>(chroma, half, from.map(|v| v / 2.0), &mut self.chroma, [x / 2, y / 2, w / 2, h / 2]);
    }

    /// Lays a name over it, if it is on at this second.
    pub fn name(&mut self, label: &Label, seconds: f64) {
        let there = ((seconds - label.from).min(label.to - seconds) / FADE).clamp(0.0, 1.0) as f32;
        let Picture { width, height, data, .. } = &label.picture;
        if there <= 0.0 || data.len() != width * height * 4 {
            return;
        }
        let pixel = |x: usize, y: usize| {
            let p = &data[(y * width + x) * 4..][..4];
            (yuv([p[0], p[1], p[2]]), f32::from(p[3]) / 255.0 * there)
        };
        let mix = |old: &mut u8, new: f32, part: f32| *old = (f32::from(*old) * (1.0 - part) + new * part).round() as u8;
        for y in 0..(*height).min(HEIGHT.saturating_sub(label.y)) {
            for x in 0..(*width).min(WIDTH.saturating_sub(label.x)) {
                let ([l, cb, cr], part) = pixel(x, y);
                let (to_x, to_y) = (label.x + x, label.y + y);
                mix(&mut self.luma[to_y * WIDTH + to_x], l, part);
                if to_x % 2 == 0 && to_y % 2 == 0 {
                    let at = to_y / 2 * WIDTH + to_x;
                    mix(&mut self.chroma[at], cb, part);
                    mix(&mut self.chroma[at + 1], cr, part);
                }
            }
        }
    }
}

/// Brightness and the two colors, BT.709 in the usual range.
pub fn yuv(rgb: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|v| f32::from(v) / 255.0);
    let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [16.0 + 219.0 * l, 128.0 + 224.0 * (b - l) / 1.8556, 128.0 + 224.0 * (r - l) / 1.5748]
}

/// Straight lines between pixels of `N` values. At half the size that is the mean of four.
fn scale<const N: usize>(from: Plane, size: (usize, usize), part: [f32; 4], to: &mut [u8], cell: Cell) {
    let [x, y, w, h] = cell;
    // The source is a different one for each column, but the same in every row.
    let place = |i: usize, start: f32, step: f32, most: usize| {
        let at = (start + (i as f32 + 0.5) * step - 0.5).clamp(0.0, (most - 1) as f32);
        let first = at as usize;
        (first, (first + 1).min(most - 1), ((at - first as f32) * 256.0) as u32)
    };
    if w == 0 || h == 0 || size.0 == 0 || size.1 == 0 || from.data.len() < from.row * (size.1 - 1) + size.0 * N {
        return;
    }
    let columns: Vec<_> = (0..w).map(|i| place(i, part[0], part[2] / w as f32, size.0)).collect();
    for j in 0..h {
        let (above, below, down) = place(j, part[1], part[3] / h as f32, size.1);
        let (a, b) = (&from.data[above * from.row..], &from.data[below * from.row..]);
        let out = &mut to[((y + j) * (WIDTH / N) + x) * N..][..w * N];
        for (pixel, (left, right, across)) in out.as_chunks_mut::<N>().0.iter_mut().zip(&columns) {
            for (n, value) in pixel.iter_mut().enumerate() {
                let line = |row: &[u8]| u32::from(row[left * N + n]) * (256 - across) + u32::from(row[right * N + n]) * across;
                *value = ((line(a) * (256 - down) + line(b) * down + (1 << 15)) >> 16) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_even_and_never_touch() {
        for count in 1..=4 {
            let cells = cells(count);
            assert_eq!(cells.len(), count);
            for (i, [x, y, w, h]) in cells.iter().enumerate() {
                assert!([x, y, w, h].iter().all(|v| *v % 2 == 0) && x + w <= WIDTH && y + h <= HEIGHT);
                let apart = |[a, b, c, d]: &Cell| x + w < *a || a + c < *x || y + h < *b || b + d < *y;
                assert!(cells[..i].iter().all(apart), "{cells:?}");
            }
        }
    }

    #[test]
    fn two_cameras_share_the_picture() {
        // Brightness rises from left to right, so we see which part of it is used.
        let luma: Vec<u8> = (0..WIDTH * HEIGHT).map(|i| (i % WIDTH / 10) as u8).collect();
        let chroma = vec![90; WIDTH * HEIGHT / 2];
        let (l, c) = (Plane { data: &luma, row: WIDTH }, Plane { data: &chroma, row: WIDTH });
        let mut canvas = Canvas::black();
        canvas.put(l, c, (WIDTH, HEIGHT), cells(2)[1], false);
        let row = &canvas.luma[500 * WIDTH..][..WIDTH];
        assert_eq!((row[0], row[950]), (16, 16), "the left half is still free");
        // The middle of the camera, without being scaled.
        assert_eq!([row[964], row[1441], row[1919]], [luma[482], luma[959], luma[1437]]);
        assert_eq!((canvas.chroma[100], canvas.chroma[1500]), (128, 90));
        // Alone, an upright picture is seen completely, between black.
        let mut canvas = Canvas::black();
        let small = vec![200; 90 * 160];
        let color = vec![128; 90 * 80];
        canvas.put(Plane { data: &small, row: 90 }, Plane { data: &color, row: 90 }, (90, 160), cells(1)[0], true);
        let row = &canvas.luma[..WIDTH];
        assert_eq!((row[600], row[960], row[1300]), (16, 200, 16));
        // One that is too short is left out.
        canvas.put(Plane { data: &small[1..], row: 90 }, Plane { data: &[], row: 90 }, (90, 160), cells(2)[0], false);
    }

    #[test]
    fn names_fade_in_and_out() {
        let picture = Picture { width: 4, height: 4, data: vec![255; 64], number: 0 };
        let label = Label { from: 1.0, to: 6.0, picture, x: 10, y: 20 };
        let light = |at: f64| {
            let mut canvas = Canvas::black();
            canvas.name(&label, at);
            canvas.luma[21 * WIDTH + 12]
        };
        assert_eq!([0.9, 3.0, 6.1].map(light), [16, 235, 16]);
        assert!((120..130).contains(&light(1.15)), "{}", light(1.15));
        // At the edge, what doesn't fit is left out.
        Canvas::black().name(&Label { x: WIDTH - 2, y: HEIGHT - 1, ..label.clone() }, 3.0);
    }
}
