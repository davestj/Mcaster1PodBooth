// SPDX-License-Identifier: GPL-3.0-or-later
//! Every color, size and distance of the window. MC1 Gold and Corp Blue lead; Mcaster Blue, DNAS
//! Green and Mcaster Cyan are accents. Brand source: https://mediacast.one/press.php

use std::sync::Arc;

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Theme, Visuals,
    epaint::text::{FontTweak, VariationCoords},
};

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// Brand colors.
/// The main action, what is selected, and focus. Text on it is navy.
pub const GOLD: Color32 = hex(0xffc42e);
/// Ordinary buttons and fills, with white text. Too dark for text on navy.
pub const CORP: Color32 = hex(0x1565c0);
pub const NAVY: Color32 = hex(0x0d2342);
/// Links and progress.
pub const BLUE: Color32 = hex(0x0ea5e9);
/// Ready, good level, done.
pub const GREEN: Color32 = hex(0x22c55e);
/// Waveforms.
pub const CYAN: Color32 = hex(0x06b6d4);
/// Recording, clipping and errors. Nothing else.
pub const RED: Color32 = hex(0xef4444);

// Shades chosen to go with them.
pub const WINDOW: Color32 = hex(0x081a33);
pub const RAISED: Color32 = hex(0x17365f);
pub const GOLD_HOVER: Color32 = hex(0xffd566);
pub const CORP_HOVER: Color32 = hex(0x1976d2);
pub const TEXT: Color32 = hex(0xf1f5f9);
pub const DIM: Color32 = hex(0xa9bad1);
/// Red that stays readable as text on navy.
pub const RED_TEXT: Color32 = hex(0xfca5a5);
/// Panels in front of the booth.
pub const GLASS: Color32 = Color32::from_rgba_premultiplied(10, 27, 51, 226);
pub const EDGE: Color32 = hex(0x24456f);

// Sizes, in points.
pub const SMALL: f32 = 11.0;
pub const BODY: f32 = 12.0;
pub const TITLE: f32 = 14.5;
pub const GAP: f32 = 8.0;
pub const PAD: i8 = 10;
pub const ROUND: u8 = 12;
/// Height of buttons, fields and lists.
pub const BUTTON: f32 = 24.0;
/// The one gold button of a room.
pub const MAIN: f32 = 30.0;
/// A line with two rows of text in a list.
pub const ROW: f32 = 40.0;
pub const SLIDER: f32 = 100.0;
/// Width of the picture of a camera.
pub const CAMERA: f32 = 190.0;
/// The bar at the top, and the rooms at the bottom of a small window.
pub const BAR: f32 = 38.0;
pub const TABS: f32 = 44.0;

/// The three layouts, by the width of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Compact,
    Regular,
    Wide,
}

impl Size {
    pub fn of(width: f32) -> Self {
        match width {
            w if w < 840.0 => Self::Compact,
            w if w < 1260.0 => Self::Regular,
            _ => Self::Wide,
        }
    }
}

pub fn heavy(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(HEAVY.into()))
}

const HEAVY: &str = "heavy";

pub fn apply(ctx: &Context) {
    ctx.set_fonts(fonts());
    let mut v = Visuals::dark();
    v.panel_fill = WINDOW;
    v.window_fill = NAVY;
    v.window_stroke = Stroke::new(1.0, EDGE);
    v.extreme_bg_color = hex(0x0a1e3a);
    v.text_edit_bg_color = Some(hex(0x0a1e3a));
    v.override_text_color = None;
    v.hyperlink_color = BLUE;
    v.selection.bg_fill = CORP;
    v.selection.stroke = Stroke::new(1.5, GOLD);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, EDGE);
    for (w, fill, line) in [
        (&mut v.widgets.inactive, CORP, EDGE),
        (&mut v.widgets.hovered, CORP_HOVER, GOLD),
        (&mut v.widgets.active, CORP, GOLD),
        (&mut v.widgets.open, CORP, GOLD),
    ] {
        w.weak_bg_fill = fill;
        w.bg_fill = RAISED;
        w.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        w.bg_stroke = Stroke::new(1.0, line);
        w.corner_radius = CornerRadius::same(7);
        w.expansion = 0.0;
    }
    v.window_corner_radius = CornerRadius::same(ROUND);
    v.menu_corner_radius = CornerRadius::same(ROUND);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = [GAP, 5.0].into();
        style.spacing.button_padding = [9.0, 3.0].into();
        style.spacing.interact_size.y = BUTTON;
        style.spacing.window_margin = 16.into();
        style.spacing.menu_margin = 12.into();
        for (text, size) in [(TextStyle::Body, BODY), (TextStyle::Button, BODY), (TextStyle::Small, SMALL)] {
            style.text_styles.insert(text, FontId::proportional(size));
        }
        style.text_styles.insert(TextStyle::Heading, heavy(TITLE));
        style.text_styles.insert(TextStyle::Monospace, FontId::monospace(BODY));
    });
    ctx.set_theme(Theme::Dark);
    ctx.set_visuals(v);
}

/// The system's own font: regular, heavy and monospace.
#[cfg(target_os = "macos")]
const SYSTEM: [&str; 3] =
    ["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/SFNSMono.ttf"];
#[cfg(windows)]
const SYSTEM: [&str; 3] =
    ["C:\\Windows\\Fonts\\segoeui.ttf", "C:\\Windows\\Fonts\\segoeuib.ttf", "C:\\Windows\\Fonts\\consola.ttf"];
#[cfg(not(any(target_os = "macos", windows)))]
const SYSTEM: [&str; 3] = [
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
];

/// egui's fonts remain for what the system's don't have.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let heavy = FontFamily::Name(HEAVY.into());
    fonts.families.insert(heavy.clone(), fallback);
    // One Mac file holds every weight; other systems ignore the setting.
    let families = [(FontFamily::Proportional, 430.0), (heavy, 800.0), (FontFamily::Monospace, 600.0)];
    for ((family, weight), path) in families.into_iter().zip(SYSTEM) {
        let Ok(bytes) = std::fs::read(path) else { continue };
        let name = format!("system {family}");
        let tweak = FontTweak { coords: VariationCoords::new([(b"wght", weight)]), ..Default::default() };
        fonts.font_data.insert(name.clone(), Arc::new(FontData::from_owned(bytes).tweak(tweak)));
        fonts.families.entry(family).or_default().insert(0, name);
    }
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let f = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let (a, b) = (light(a) + 0.05, light(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_is_readable() {
        for (name, text, ground) in [
            ("text", TEXT, NAVY),
            ("secondary text", DIM, NAVY),
            ("text on gold", NAVY, GOLD),
            ("text on gold, pointed at", NAVY, GOLD_HOVER),
            ("text on Corp Blue", Color32::WHITE, CORP),
            ("text on Corp Blue, pointed at", Color32::WHITE, CORP_HOVER),
            ("gold text", GOLD, NAVY),
            ("green text", GREEN, NAVY),
            ("blue text", BLUE, NAVY),
            ("errors", RED_TEXT, NAVY),
        ] {
            let ratio = contrast(text, ground);
            assert!(ratio >= 4.5, "{name}: {ratio:.1}");
        }
    }
}
