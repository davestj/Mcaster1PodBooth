// SPDX-License-Identifier: GPL-3.0-or-later
//! The 3D icons. `cargo xtask icons` draws them from `crates/scene/src/icons.wgsl`.

use eframe::egui::{
    self, ColorImage, Context, Id, Image, Rect, TextureHandle, TextureOptions, Vec2, load::SizedTexture, pos2, vec2,
};
use image::RgbaImage;
use image::imageops::{FilterType, crop_imm, replace, resize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Icon {
    Plan,
    Mic,
    Wave,
    Antenna,
    Record,
    Stop,
    Play,
    Pause,
    Marker,
    Show,
    Settings,
    App,
}

const COLUMNS: u32 = 4;
const ROWS: u32 = 3;
/// Points. An icon is only ever shown at one of these, pixel by pixel, so it is always sharp.
pub const SMALL: f32 = 26.0;
pub const LARGE: f32 = 44.0;
pub const HUGE: f32 = 92.0;
const SIDES: [f32; 3] = [SMALL, LARGE, HUGE];

pub struct Icons {
    sheet: RgbaImage,
    scaled: Option<(f32, Vec<TextureHandle>)>,
}

impl Icons {
    pub fn new() -> Result<Self, String> {
        let sheet = image::load_from_memory(include_bytes!("../assets/icons.png")).map_err(|e| e.to_string())?;
        Ok(Self { sheet: sheet.into_rgba8(), scaled: None })
    }

    /// Makes them again when the window moves to a screen of another sharpness.
    pub fn update(&mut self, ctx: &Context) {
        let scale = ctx.pixels_per_point();
        if self.scaled.as_ref().is_some_and(|(s, _)| *s == scale) {
            return;
        }
        let textures = SIDES.map(|side| {
            let cell = ((side * scale).round() as u32).max(8);
            let from = self.sheet.width() / COLUMNS;
            let mut all = RgbaImage::new(cell * COLUMNS, cell * ROWS);
            // Each by itself, so that neighbors don't run into each other.
            for i in 0..COLUMNS * ROWS {
                let (c, r) = (i % COLUMNS, i / COLUMNS);
                let one = resize(&*crop_imm(&self.sheet, c * from, r * from, from, from), cell, cell, FilterType::Lanczos3);
                replace(&mut all, &one, i64::from(c * cell), i64::from(r * cell));
            }
            let size = [all.width() as usize, all.height() as usize];
            ctx.load_texture("icons", ColorImage::from_rgba_unmultiplied(size, &all), TextureOptions::LINEAR)
        });
        ctx.data_mut(|d| d.insert_temp(Id::unique("icons"), textures.each_ref().map(TextureHandle::id)));
        self.scaled = Some((scale, textures.into()));
    }
}

/// The picture of an icon, `side` being one of the three sizes.
pub fn icon(ctx: &Context, icon: Icon, side: f32) -> Image<'static> {
    let textures: Option<[egui::TextureId; 3]> = ctx.data(|d| d.get_temp(Id::unique("icons")));
    let at = SIDES.iter().position(|s| *s == side).unwrap_or(0);
    let (c, r) = (icon as u32 % COLUMNS, icon as u32 / COLUMNS);
    let part = vec2(1.0 / COLUMNS as f32, 1.0 / ROWS as f32);
    let uv = Rect::from_min_size(pos2(c as f32 * part.x, r as f32 * part.y), part);
    let id = textures.map(|t| t[at]).unwrap_or_default();
    Image::from_texture(SizedTexture::new(id, Vec2::splat(side))).uv(uv).fit_to_exact_size(Vec2::splat(side))
}
