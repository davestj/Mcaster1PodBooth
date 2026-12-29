// SPDX-License-Identifier: GPL-3.0-or-later
//! Names for the video: white letters on navy, with a gold bar.

use ab_glyph::{Font as _, FontArc, FontVec, GlyphId, PxScale, ScaleFont as _, point};
use podbooth_camera::Picture;

use crate::theme::{DIM, GOLD, NAVY, TEXT};

/// The bold font of the Mac, and one with nearly all letters of the world. The font of our window may not be used in videos.
const FONTS: [(&str, u32); 2] =
    [("/System/Library/Fonts/HelveticaNeue.ttc", 1), ("/System/Library/Fonts/Supplemental/Arial Unicode.ttf", 0)];
/// Heights and distances in a video of 1080 lines.
const NAME: f32 = 50.0;
const LINE: f32 = 33.0;
const PAD: f32 = 22.0;
const BAR: usize = 10;

pub struct Pen(Vec<FontArc>);

impl Pen {
    pub fn new() -> Self {
        let read = |(path, index): &(&str, u32)| FontVec::try_from_vec_and_index(std::fs::read(path).ok()?, *index).ok();
        let mut fonts: Vec<FontArc> = FONTS.iter().filter_map(read).map(FontArc::new).collect();
        fonts.extend(FontArc::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT));
        Self(fonts)
    }

    /// Letters at their places, and how wide it all is. Those that no font has are left out.
    fn set(&self, text: &str, height: f32) -> (Vec<(usize, GlyphId, f32)>, f32) {
        let (mut all, mut x) = (Vec::new(), 0.0);
        let mut last: Option<(usize, GlyphId)> = None;
        for letter in text.trim().chars().filter(|c| !c.is_control()) {
            let Some(font) = self.0.iter().position(|f| f.glyph_id(letter).0 != 0) else { continue };
            let (id, scaled) = (self.0[font].glyph_id(letter), self.0[font].as_scaled(PxScale::from(height)));
            if let Some((_, before)) = last.filter(|(f, _)| *f == font) {
                x += scaled.kern(before, id);
            }
            all.push((font, id, x));
            x += scaled.h_advance(id);
            last = Some((font, id));
        }
        (all, x)
    }

    /// One or two lines, not wider than `most`: longer ones get smaller.
    pub fn label(&self, name: &str, line: &str, most: usize) -> Picture {
        let room = most as f32 - PAD * 2.0 - BAR as f32;
        let fit = |text: &str, height: f32| height * (room / self.set(text, height).1.max(1.0)).min(1.0);
        let lines = [(name, NAME, TEXT), (line, LINE, DIM)];
        let lines = lines.into_iter().filter(|(text, ..)| !text.trim().is_empty());
        let lines: Vec<_> = lines.map(|(text, height, color)| (text, fit(text, height), color)).collect();
        let wide = lines.iter().map(|(text, height, _)| self.set(text, *height).1).fold(0.0, f32::max);
        let tall: f32 = lines.iter().map(|(_, height, _)| height * 1.1).sum();
        let even = |v: f32| (v / 2.0).ceil() as usize * 2;
        let (width, height) = (even(wide + PAD * 2.0) + BAR, even(tall + PAD * 1.3));
        let mut data: Vec<u8> = Vec::with_capacity(width * height * 4);
        for i in 0..width * height {
            let ([r, g, b, _], a) = if i % width < BAR { (GOLD.to_array(), 255) } else { (NAVY.to_array(), 225) };
            data.extend([r, g, b, a]);
        }
        let mut top = PAD * 0.65;
        for (text, size, color) in lines {
            for (font, id, x) in self.set(text, size).0 {
                let scaled = self.0[font].as_scaled(PxScale::from(size));
                let at = point(BAR as f32 + PAD + x, top + scaled.ascent());
                let Some(outline) = self.0[font].outline_glyph(id.with_scale_and_position(size, at)) else { continue };
                let edge = outline.px_bounds().min;
                outline.draw(|x, y, part| {
                    let (x, y) = (edge.x + x as f32, edge.y + y as f32);
                    if x < 0.0 || y < 0.0 || x as usize >= width || y as usize >= height {
                        return;
                    }
                    let pixel = &mut data[(y as usize * width + x as usize) * 4..][..4];
                    for (old, new) in pixel.iter_mut().zip([color.r(), color.g(), color.b(), 255]) {
                        *old = (f32::from(*old) + (f32::from(new) - f32::from(*old)) * part.min(1.0)).round() as u8;
                    }
                });
            }
            top += size * 1.1;
        }
        Picture { width, height, data, number: 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_fit() {
        let pen = Pen::new();
        let light = |p: &Picture| p.data.as_chunks::<4>().0.iter().filter(|p| p[0] > 200 && p[2] > 200).count();
        let short = pen.label("Dave", "", 800);
        let two = pen.label("Dave", "Host of Friday Night Talk", 800);
        assert!(short.width < two.width && short.height < two.height && light(&short) > 300);
        let long = pen.label(&"A very long name ".repeat(8), "\u{7}", 800);
        assert!(long.width <= 804 && long.width.is_multiple_of(2) && long.height.is_multiple_of(2), "{}", long.width);
        assert_eq!(long.data.len(), long.width * long.height * 4);
        pen.label("", "", 800);
    }
}
