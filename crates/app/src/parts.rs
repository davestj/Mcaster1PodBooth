// SPDX-License-Identifier: GPL-3.0-or-later
//! The pieces that rooms are made of.

use eframe::egui::{
    Align, Align2, Button, Color32, ColorImage, DragValue, Frame, Image, InnerResponse, Layout, Rect, Response, RichText, Role,
    Sense, Slider, Stroke, StrokeKind, TextEdit, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, WidgetInfo,
    load::SizedTexture, pos2, vec2,
};

use podbooth_core::{Cue, EVERYONE, Marker, Span, Take};

use crate::cameras::{Eye, Sight};
use crate::cover::Cover;
use crate::icons::{self, Icon, icon};
use crate::screens::Screen;
use crate::state::{DETAIL, Level};
use crate::theme::{self, BLUE, CORP, CYAN, DIM, EDGE, GLASS, GOLD, GREEN, NAVY, RED, TEXT};

/// As in 1:02:03, or 02:03.
pub fn time(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

/// With tenths, as in 02:03.4.
pub fn exact(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round();
    format!("{}.{}", time(tenths / 10.0 + 0.01), tenths as u64 % 10)
}

pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 1.0 { format!("{} KB", bytes / 1000) } else { format!("{mb:.1} MB") }
}

/// Where a level is on a meter that begins at -60 dB.
pub fn scale(level: f32) -> f32 {
    (1.0 + 20.0 * level.max(1e-6).log10() / 60.0).clamp(0.0, 1.0)
}

pub fn glass<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let frame = Frame::new().fill(GLASS).stroke(Stroke::new(1.0, EDGE)).corner_radius(theme::ROUND).inner_margin(theme::PAD);
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        contents(ui)
    })
}

/// Draws into a part of the window, whatever comes before or after.
pub fn within<R>(ui: &mut Ui, name: &str, rect: Rect, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let place = UiBuilder::new().id_salt(name).max_rect(rect).layout(Layout::top_down(Align::Min));
    ui.scope_builder(place, contents).inner
}

/// The one main action of a room, in gold.
pub fn main_button(ui: &mut Ui, text: &str, on: bool) -> Response {
    let words = RichText::new(text).font(theme::heavy(theme::BODY)).color(NAVY);
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = GOLD;
        w.hovered.weak_bg_fill = theme::GOLD_HOVER;
        w.active.weak_bg_fill = GOLD;
        ui.add_enabled(on, Button::new(words).min_size(vec2(0.0, theme::MAIN)))
    })
    .inner
}

/// Is true for as long as it is held down. `on` also when a key does the same.
pub fn hold(ui: &mut Ui, text: &str, name: &str, on: bool, about: &str) -> bool {
    let words = RichText::new(text).color(if on { NAVY } else { TEXT });
    let button = ui.scope(|ui| {
        if on {
            let w = &mut ui.visuals_mut().widgets;
            for look in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                look.weak_bg_fill = GOLD;
            }
        }
        ui.button(words)
    });
    let button = button.inner;
    button.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let down = button.is_pointer_button_down_on();
    button.on_hover_text(about);
    down
}

/// Where the same word stands in several rows.
pub fn named_checkbox(ui: &mut Ui, on: &mut bool, text: &str, name: &str) -> Response {
    let response = ui.checkbox(on, text);
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, name));
    response
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::heavy(theme::TITLE)).color(TEXT));
}

pub fn dim(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text).color(DIM))
}

/// A named line to type in. The name stays visible.
pub fn field(ui: &mut Ui, name: &str, hint: &str, text: &mut String) -> Response {
    entry(ui, name, TextEdit::singleline(text).hint_text(RichText::new(hint).color(theme::DIM.gamma_multiply(0.7))))
}

pub fn secret(ui: &mut Ui, name: &str, hint: &str, text: &mut String) -> Response {
    entry(
        ui,
        name,
        TextEdit::singleline(text).password(true).hint_text(RichText::new(hint).color(theme::DIM.gamma_multiply(0.7))),
    )
}

pub fn lines(ui: &mut Ui, name: &str, rows: usize, text: &mut String) -> Response {
    entry(ui, name, TextEdit::multiline(text).desired_rows(rows))
}

fn entry(ui: &mut Ui, name: &str, edit: TextEdit) -> Response {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let label = ui.label(RichText::new(name).size(theme::SMALL).color(DIM));
        let edit = edit.desired_width(f32::INFINITY).margin(vec2(7.0, 4.0)).text_color(TEXT);
        ui.add(edit).labelled_by(label.id)
    })
    .inner
}

/// A 3D icon to press. The name is read out by screen readers and shown when pointed at.
pub fn icon_button(ui: &mut Ui, which: Icon, side: f32, name: &str, on: bool) -> Response {
    let sense = if on { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(side.max(theme::BUTTON)), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, on, name));
    let down = response.is_pointer_button_down_on();
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand(3.0), 12, Stroke::new(2.0, GOLD), StrokeKind::Outside);
    }
    let place = Rect::from_center_size(rect.center() + vec2(0.0, if down { 1.5 } else { 0.0 }), Vec2::splat(side));
    let tint = match () {
        () if !on => Color32::from_white_alpha(90),
        () if down => Color32::from_gray(205),
        () => Color32::WHITE,
    };
    if on && response.hovered() {
        ui.painter().circle_filled(rect.center(), side * 0.56, GOLD.gamma_multiply(0.16));
    }
    icon(ui.ctx(), which, side).tint(tint).paint_at(ui, snap(ui, place));
    response.on_hover_text(name)
}

/// Whole pixels keep pictures as sharp as they were drawn.
fn snap(ui: &Ui, rect: Rect) -> Rect {
    let scale = ui.ctx().pixels_per_point();
    let corner = pos2((rect.left() * scale).round() / scale, (rect.top() * scale).round() / scale);
    Rect::from_min_size(corner, rect.size())
}

/// Goes to a room. In the compact layout the name is below the icon.
pub fn room_tab(ui: &mut Ui, which: Icon, name: &str, chosen: bool, space: Vec2, below: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(space, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, chosen, name));
    let paint = ui.painter();
    if chosen {
        paint.rect(rect, 11, CORP, Stroke::new(1.5, GOLD), StrokeKind::Inside);
    } else if response.hovered() || response.has_focus() {
        paint.rect(rect, 11, theme::RAISED, Stroke::new(1.0, GOLD), StrokeKind::Inside);
    }
    let color = if chosen { Color32::WHITE } else { DIM };
    let (at, words, anchor) = if below {
        (rect.center_top() + vec2(0.0, 13.0), rect.center_bottom() - vec2(0.0, 3.0), Align2::CENTER_BOTTOM)
    } else {
        (rect.left_center() + vec2(19.0, 0.0), rect.left_center() + vec2(35.0, 0.0), Align2::LEFT_CENTER)
    };
    let size = if below { theme::SMALL } else { theme::BODY };
    paint.text(words, anchor, name, theme::heavy(size), color);
    icon(ui.ctx(), which, icons::SMALL).paint_at(ui, snap(ui, Rect::from_center_size(at, Vec2::splat(icons::SMALL))));
    response
}

/// What a level means, in words: color alone doesn't tell everyone.
pub fn verdict(level: &Level) -> (&'static str, Color32) {
    match 20.0 * level.held.max(1e-6).log10() {
        d if d >= -1.0 => ("Too loud", theme::RED_TEXT),
        d if d >= -24.0 => ("Good", GREEN),
        d if d >= -45.0 => ("Quiet", GOLD),
        _ => ("No sound", DIM),
    }
}

pub fn meter(ui: &mut Ui, level: &Level, height: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, format!("Level: {}", verdict(level).0)));
    let paint = ui.painter();
    paint.rect(rect, 5, theme::WINDOW, Stroke::new(1.0, EDGE), StrokeKind::Inside);
    let inside = rect.shrink(3.0);
    let bars = (inside.width() / 6.0) as usize;
    for i in 0..bars {
        let part = i as f32 / bars.max(1) as f32;
        let color = match part {
            p if p >= scale(0.891) => RED,  // -1 dB
            p if p >= scale(0.501) => GOLD, // -6 dB
            _ => GREEN,
        };
        let lit = part < scale(level.now) || (level.held > 0.001 && (part - scale(level.held)).abs() < 0.5 / bars as f32);
        let bar = Rect::from_min_size(inside.min + vec2(i as f32 * 6.0, 0.0), vec2(4.0, inside.height()));
        paint.rect_filled(bar, 1, if lit { color } else { color.gamma_multiply(0.13) });
    }
}

/// What a track shows. All in seconds.
pub struct Strip<'a> {
    pub view: Span,
    pub at: f64,
    pub markers: &'a [Marker],
    pub cuts: &'a [Span],
    pub cues: &'a [Cue],
    pub selection: Option<Span>,
}

/// What was done to a track, in seconds.
pub enum Touch {
    Go(f64),
    Select(Span),
    Zoom { factor: f64, around: f64 },
    Move(f64),
}

/// A track with its markers, its cuts and the place being heard.
pub fn waveform(ui: &mut Ui, name: &str, outline: &[f32], strip: &Strip, height: f32) -> Option<Touch> {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::labeled(Role::Slider, true, format!("Track {name}")));
    let paint = ui.painter().with_clip_rect(rect);
    paint.rect_filled(rect, 8, theme::WINDOW);
    let (from, to) = strip.view;
    let wide = (to - from).max(1e-6);
    let x_of = |s: f64| rect.left() + ((s - from) / wide) as f32 * rect.width();
    let time_of = |x: f32| from + f64::from(((x - rect.left()) / rect.width()).clamp(0.0, 1.0)) * wide;
    if let Some((a, b)) = strip.selection {
        paint.rect_filled(rect.with_min_x(x_of(a)).with_max_x(x_of(b)), 0, GOLD.gamma_multiply(0.22));
    }
    let columns = (rect.width() / 3.0) as usize;
    let most = outline.iter().fold(0.05f32, |m, v| m.max(*v));
    let step = wide / columns.max(1) as f64;
    for i in 0..columns {
        let time = from + i as f64 * step;
        let bar = |s: f64| (s * DETAIL) as usize;
        let peak =
            outline.get(bar(time)..bar(time + step).max(bar(time) + 1)).into_iter().flatten().fold(0.0f32, |m, v| m.max(*v));
        let x = rect.left() + i as f32 * 3.0 + 1.5;
        let tall = (peak / most * (height * 0.5 - 8.0)).max(1.0);
        let color = match () {
            () if strip.cuts.iter().any(|(a, b)| (*a..*b).contains(&time)) => EDGE,
            () if time < strip.at => GOLD,
            () => CYAN,
        };
        paint.vline(x, rect.center().y - tall..=rect.center().y + tall, Stroke::new(2.0, color));
    }
    // A line across tells a cut from silence, without needing the color.
    for (a, b) in strip.cuts {
        let (left, right) = (x_of(*a).max(rect.left()), x_of(*b).min(rect.right()));
        if left < right {
            paint.hline(left..=right, rect.center().y, Stroke::new(2.0, DIM));
            for x in [left, right] {
                paint.vline(x, rect.y_range(), Stroke::new(1.0, DIM));
            }
        }
    }
    if let Some((a, b)) = strip.selection {
        for s in [a, b] {
            paint.vline(x_of(s), rect.y_range(), Stroke::new(1.5, GOLD));
        }
    }
    for cue in strip.cues {
        let bar =
            Rect::from_x_y_ranges(x_of(cue.at)..=x_of(cue.at + cue.clip.seconds), rect.bottom() - 9.0..=rect.bottom() - 3.0);
        paint.rect_filled(bar, 3, BLUE);
    }
    for m in strip.markers {
        let x = x_of(m.at);
        paint.vline(x, rect.y_range(), Stroke::new(1.5, GREEN));
        paint.add(eframe::egui::Shape::convex_polygon(
            vec![pos2(x, rect.top()), pos2(x + 11.0, rect.top() + 6.0), pos2(x, rect.top() + 12.0)],
            GREEN,
            Stroke::NONE,
        ));
    }
    paint.vline(x_of(strip.at), rect.y_range(), Stroke::new(2.0, Color32::WHITE));
    let tag = paint.layout_no_wrap(name.to_owned(), theme::heavy(theme::SMALL), TEXT);
    let ground = Rect::from_min_size(rect.min + vec2(16.0, 6.0), tag.size()).expand2(vec2(7.0, 3.0));
    paint.rect_filled(ground, 6, NAVY.gamma_multiply(0.9));
    paint.galley(ground.min + vec2(7.0, 3.0), tag, TEXT);
    ui.painter().rect_stroke(rect, 8, Stroke::new(1.0, if response.has_focus() { GOLD } else { EDGE }), StrokeKind::Inside);

    // On release the pointer has forgotten where it was pressed, so we remember.
    let begun = response.id.with("begun");
    if response.drag_started()
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
    {
        ui.data_mut(|d| d.insert_temp(begun, time_of(p.x)));
    }
    if (response.dragged() || response.drag_stopped())
        && let (Some(a), Some(p)) = (ui.data(|d| d.get_temp::<f64>(begun)), response.interact_pointer_pos())
    {
        let b = time_of(p.x);
        return Some(Touch::Select((a.min(b), a.max(b))));
    }
    if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        return Some(Touch::Go(time_of(p.x)));
    }
    let over = response.hover_pos()?;
    let (zoom, slide) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta().x));
    if zoom != 1.0 {
        return Some(Touch::Zoom { factor: 1.0 / f64::from(zoom), around: time_of(over.x) });
    }
    (slide != 0.0).then(|| Touch::Move(-f64::from(slide / rect.width()) * wide))
}

/// A value to drag, or to type after a click on the number.
pub fn slider(ui: &mut Ui, name: &str, value: &mut f32, most: std::ops::RangeInclusive<f32>, unit: &str) -> bool {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.spacing_mut().slider_width = theme::SLIDER;
        let label = ui.label(RichText::new(name).size(theme::SMALL).color(DIM));
        let slider = Slider::new(value, most).suffix(unit).max_decimals(1).trailing_fill(true);
        ui.add(slider).labelled_by(label.id).changed()
    })
    .inner
}

/// Where a voice is heard, from left to right. It stays in the middle when it is near it.
pub fn side(ui: &mut Ui, value: &mut f32) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.spacing_mut().slider_width = theme::SLIDER;
        let label = ui.label(RichText::new("Left or right").size(theme::SMALL).color(DIM));
        let mut percent = *value * 100.0;
        let words = |v: f64, _: std::ops::RangeInclusive<usize>| match v.round() as i32 {
            0 => "Middle".to_owned(),
            v if v < 0 => format!("Left {}", -v),
            v => format!("Right {v}"),
        };
        let read = |text: &str| {
            let number: f64 = text.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect::<String>().parse().unwrap_or(0.0);
            Some(if text.trim_start().to_lowercase().starts_with(['l', '-']) { -number } else { number })
        };
        let slider = Slider::new(&mut percent, -100.0..=100.0).custom_formatter(words).custom_parser(read);
        if ui.add(slider).labelled_by(label.id).changed() {
            *value = if percent.abs() < 4.0 { 0.0 } else { percent.round() / 100.0 };
        }
    });
}

/// A volume to drag or to type.
pub fn volume(ui: &mut Ui, name: &str, gain: &mut f32) -> bool {
    let value = DragValue::new(gain).range(-30.0..=12.0).speed(0.2).max_decimals(1).suffix(" dB");
    let response = ui.add(value);
    let words = format!("Volume of {name}");
    response.widget_info(|| WidgetInfo::labeled(Role::SpinButton, true, &words));
    response.on_hover_text("Volume. Drag it, or click to type. 0 is as loud as a voice.").changed()
}

/// Which part of the whole is shown. Returns the second to put in the middle.
pub fn overview(ui: &mut Ui, view: Span, length: f64) -> Option<f64> {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 15.0), Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::labeled(Role::ScrollBar, true, "Part that is shown"));
    ui.painter().rect(rect, 6, theme::WINDOW, Stroke::new(1.0, EDGE), StrokeKind::Inside);
    let x_of = |s: f64| rect.left() + (s / length.max(1e-6)) as f32 * rect.width();
    let (left, right) = (x_of(view.0), x_of(view.1));
    let handle = Rect::from_x_y_ranges(left..=right.max(left + 14.0).min(rect.right()), rect.shrink(3.0).y_range());
    let color = if response.hovered() || response.dragged() { theme::CORP_HOVER } else { CORP };
    ui.painter().rect_filled(handle, 4, color);
    let at = response.interact_pointer_pos().filter(|_| response.clicked() || response.dragged())?;
    Some(f64::from(((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0)) * length)
}

/// The cover of a show, or the place for one.
pub fn cover(ui: &mut Ui, cover: Option<&Cover>, waiting: bool, side: f32) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    let name = if cover.is_some() { "Cover picture" } else { "No cover picture yet" };
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, name));
    let Some(cover) = cover else {
        ui.painter().rect(rect, 10, theme::WINDOW, Stroke::new(1.0, EDGE), StrokeKind::Inside);
        if waiting {
            ui.put(rect.shrink(side * 0.35), eframe::egui::Spinner::new().color(GOLD));
        } else {
            icon(ui.ctx(), Icon::Show, icons::LARGE)
                .paint_at(ui, snap(ui, Rect::from_center_size(rect.center(), Vec2::splat(icons::LARGE))));
        }
        return;
    };
    let id = eframe::egui::Id::unique("cover");
    let kept = ui.ctx().data(|d| d.get_temp::<(String, TextureHandle)>(id)).filter(|(file, _)| *file == cover.file);
    let texture = kept.map(|(_, t)| t).unwrap_or_else(|| {
        let size = [cover.small.width() as usize, cover.small.height() as usize];
        let picture = ColorImage::from_rgba_unmultiplied(size, &cover.small);
        let texture = ui.ctx().load_texture("cover", picture, TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(id, (cover.file.clone(), texture.clone())));
        texture
    });
    Image::from_texture(SizedTexture::new(texture.id(), Vec2::splat(side))).corner_radius(10).paint_at(ui, rect);
    ui.painter().rect_stroke(rect, 10, Stroke::new(1.0, EDGE), StrokeKind::Inside);
}

/// What a camera recorded at this second. A gold frame marks the one that viewers see. True if it was clicked.
pub fn screen(ui: &mut Ui, screen: &mut Screen, at: f64, seen: bool, names: &[(String, (usize, usize))]) -> bool {
    let size = vec2(theme::CAMERA, theme::CAMERA * 9.0 / 16.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, seen, format!("Show {}", screen.name)));
    ui.painter().rect_filled(rect, 8, theme::WINDOW);
    let known = screen.shown.as_ref().map(|(_, part, number)| (*part, *number));
    let picture = screen.picture(at);
    if let Some((part, new)) = picture.as_ref().filter(|(part, new)| known != Some((*part, new.number))) {
        let image = ColorImage::from_rgba_unmultiplied([new.width, new.height], &new.data);
        match &mut screen.shown {
            Some((texture, p, number)) => {
                texture.set(image, TextureOptions::LINEAR);
                (*p, *number) = (*part, new.number);
            }
            shown => *shown = Some((ui.ctx().load_texture("film", image, TextureOptions::LINEAR), *part, new.number)),
        }
    }
    if let (Some((texture, ..)), Some(_)) = (&screen.shown, picture) {
        fill(ui, rect, texture);
    } else if let Some(why) = screen.problem(at) {
        let label =
            eframe::egui::Label::new(RichText::new(why).size(theme::SMALL).color(theme::RED_TEXT)).wrap().selectable(false);
        ui.put(rect.shrink(10.0), label);
    }
    if let Some((name, _)) = names.first() {
        caption(ui, rect, name);
    }
    frame(ui, rect, &screen.name, seen || response.has_focus(), seen);
    response.clicked()
}

/// All cameras together, as viewers would see them.
pub fn everyone(ui: &mut Ui, screens: &[Screen], at: f64, seen: bool, names: &[(String, (usize, usize))]) -> bool {
    let size = vec2(theme::CAMERA, theme::CAMERA * 9.0 / 16.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, seen, "Show everyone"));
    ui.painter().rect_filled(rect, 8, Color32::BLACK);
    let there: Vec<_> = screens.iter().filter(|s| s.there(at)).take(4).collect();
    let part = size.x / podbooth_camera::WIDTH as f32;
    let cells = podbooth_camera::cells(there.len());
    let place = |[x, y, w, h]: [usize; 4]| {
        Rect::from_min_size(rect.min + vec2(x as f32, y as f32) * part, vec2(w as f32, h as f32) * part)
    };
    for (screen, cell) in there.iter().zip(&cells) {
        if let Some((texture, ..)) = &screen.shown {
            let (whole, cell) = (texture.resolution_vec2(), place(*cell));
            let [x, y, w, h] = podbooth_camera::middle(whole.into(), cell.size().into());
            let uv = Rect::from_min_size(pos2(x / whole.x, y / whole.y), vec2(w / whole.x, h / whole.y));
            ui.painter().with_clip_rect(rect.shrink(1.0)).image(texture.id(), cell, uv, Color32::WHITE);
        }
    }
    for (name, (i, count)) in names.iter().filter(|_| seen) {
        if let Some(cell) = cells.get(*i).filter(|_| *count == cells.len()) {
            caption(ui, place(*cell), name);
        }
    }
    frame(ui, rect, "Everyone", seen || response.has_focus(), seen);
    response.clicked()
}

/// A name of a camera above its picture. Gold if viewers see it.
fn frame(ui: &Ui, rect: Rect, name: &str, gold: bool, seen: bool) {
    let tag = ui.painter().layout_no_wrap(name.to_owned(), theme::heavy(theme::SMALL), TEXT);
    let ground = Rect::from_min_size(rect.min + vec2(14.0, 8.0), tag.size()).expand2(vec2(7.0, 3.0));
    ui.painter().rect_filled(ground, 6, NAVY.gamma_multiply(0.9));
    ui.painter().galley(ground.min + vec2(7.0, 3.0), tag, TEXT);
    let line = Stroke::new(if seen { 3.0 } else { 1.0 }, if gold { GOLD } else { EDGE });
    ui.painter().rect_stroke(rect, 8, line, StrokeKind::Inside);
}

/// The name that viewers read now, about where they read it.
fn caption(ui: &Ui, cell: Rect, name: &str) {
    let paint = ui.painter().with_clip_rect(cell.shrink(3.0));
    let text = paint.layout_no_wrap(name.to_owned(), theme::heavy(theme::SMALL), TEXT);
    let size = text.size() + vec2(9.0, 4.0);
    let ground = Rect::from_min_size(pos2(cell.left() + 8.0, cell.bottom() - 8.0 - size.y), size);
    paint.rect_filled(ground, 0, NAVY.gamma_multiply(0.9));
    paint.rect_filled(ground.with_max_x(ground.left() + 2.0), 0, GOLD);
    paint.galley(ground.min + vec2(6.0, 2.0), text, TEXT);
}

/// Who is seen when, above the tracks and with the same scale.
pub fn angles(ui: &mut Ui, take: &Take, (from, to): Span, at: f64) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let cameras = take.cameras();
    let changes = take.angles().len();
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, format!("Who is seen: {changes} changes")));
    let paint = ui.painter().with_clip_rect(rect);
    let x_of = |s: f64| rect.left() + ((s - from) / (to - from).max(1e-6)) as f32 * rect.width();
    let mut starts = vec![0.0];
    starts.extend(take.angles().iter().map(|a| a.at).filter(|a| *a > 0.0));
    for (i, start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(take.seconds());
        let Some(seen) = take.seen(*start) else { continue };
        let which = cameras.iter().position(|(id, _)| id == seen);
        if which.is_none() && seen != EVERYONE {
            continue;
        }
        let part = Rect::from_x_y_ranges(x_of(*start)..=x_of(end), rect.y_range());
        // Names tell them apart too, not only the colors.
        let colors = [(CORP, TEXT), (CYAN, NAVY), (GREEN, NAVY), (theme::RAISED, TEXT)];
        let (color, ink) = which.map_or((GOLD, NAVY), |w| colors[w % 4]);
        let name = which.map_or("Everyone", |w| &cameras[w].1);
        paint.rect_filled(part.shrink2(vec2(0.5, 0.0)), 4, color);
        let left = part.left().max(rect.left()) + 6.0;
        let name = paint.layout_no_wrap(name.to_owned(), theme::heavy(theme::SMALL), ink);
        if left + name.size().x < part.right().min(rect.right()) - 2.0 {
            paint.galley(pos2(left, rect.center().y - name.size().y / 2.0), name, ink);
        }
    }
    paint.vline(x_of(at), rect.y_range(), Stroke::new(2.0, Color32::WHITE));
}

/// Pictures of any shape keep it.
fn fill(ui: &Ui, rect: Rect, texture: &TextureHandle) {
    let size = texture.resolution_vec2();
    let size = size * (rect.width() / size.x).min(rect.height() / size.y);
    let image = Image::from_texture(SizedTexture::new(texture.id(), size)).corner_radius(8);
    image.paint_at(ui, Rect::from_center_size(rect.center(), size));
}

/// What a camera sees, or why it sees nothing.
pub fn camera(ui: &mut Ui, eye: &mut Eye) {
    let wide = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(wide, wide * 9.0 / 16.0), Sense::hover());
    let live = eye.film.as_ref().is_some_and(|f| !f.stopping);
    let state = if live { "Camera, recording" } else { "Camera" };
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, state));
    ui.painter().rect_filled(rect, 8, theme::WINDOW);
    let Sight::On(camera) = &eye.sight else {
        match &eye.trouble {
            Some(why) => {
                let label = eframe::egui::Label::new(RichText::new(why).size(theme::SMALL).color(theme::RED_TEXT))
                    .wrap()
                    .selectable(false);
                ui.put(rect.shrink(10.0), label);
            }
            None => {
                ui.put(Rect::from_center_size(rect.center(), Vec2::splat(24.0)), eframe::egui::Spinner::new().color(GOLD));
            }
        }
        return;
    };
    let known = eye.shown.as_ref().map_or(0, |(_, n)| *n);
    if let Some(new) = camera.after(known) {
        let picture = ColorImage::from_rgba_unmultiplied([new.width, new.height], &new.data);
        match &mut eye.shown {
            Some((texture, number)) => {
                texture.set(picture, TextureOptions::LINEAR);
                *number = new.number;
            }
            shown => *shown = Some((ui.ctx().load_texture("camera", picture, TextureOptions::LINEAR), new.number)),
        }
    }
    if let Some((texture, _)) = &eye.shown {
        fill(ui, rect, texture);
    }
    let color = if live { theme::RED } else { EDGE };
    ui.painter().rect_stroke(rect, 8, Stroke::new(if live { 2.0 } else { 1.0 }, color), StrokeKind::Inside);
}

pub fn progress(ui: &mut Ui, part: f32, what: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let text = format!("{what}: {:.0}%", part * 100.0);
    response.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, &text));
    ui.painter().rect_filled(rect, 8, theme::WINDOW);
    let done = rect.with_max_x(rect.left() + rect.width() * part.clamp(0.0, 1.0));
    ui.painter().rect_filled(done, 8, CORP);
    ui.painter().rect_filled(done.with_min_y(done.bottom() - 3.0), 2, BLUE);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, theme::heavy(theme::SMALL), Color32::WHITE);
}
