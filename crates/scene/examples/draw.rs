// SPDX-License-Identifier: GPL-3.0-or-later
//! Draws the pictures that the app ships with, or a view of the booth. Run by `cargo xtask icons`.
//!
//!     draw icons <folder>      icons.png, app.png and app.icns
//!     draw originals <folder>  every icon at 2048 x 2048
//!     draw booth <file.png>    the booth, and how long it takes

use std::path::Path;
use std::time::Instant;

use eframe::egui::{Rect, pos2, vec2};
use eframe::wgpu;
use podbooth_scene::{APP_ICON, BOOTH, Booth, ICONS, bytes, full_pipeline};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const COLUMNS: u32 = 4;
const ROWS: u32 = 3;
const CELL: u32 = 288;
const APP: u32 = 11;

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Gpu {
    fn draw(&self, code: &str, size: (u32, u32), values: &[f32], times: u32) -> Result<(image::RgbaImage, f64)> {
        let Self { device, queue } = self;
        let pipeline = full_pipeline(device, code, wgpu::TextureFormat::Rgba8Unorm, 1);
        let size = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let buffer =
            |size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false });
        let uniform = buffer(values.len() as u64 * 4, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        queue.write_buffer(&uniform, 0, &bytes(values));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        let stride = (size.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let result =
            buffer(u64::from(stride) * u64::from(size.height), wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
        let view = texture.create_view(&Default::default());
        let mut time = 0.0;
        // The first ones prepare things and don't count.
        for round in 0..times + 2 {
            let start = Instant::now();
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.draw(0..3, 0..1);
            }
            queue.submit([encoder.finish()]);
            device.poll(wgpu::PollType::wait_indefinitely())?;
            if round >= 2 {
                time += start.elapsed().as_secs_f64() * 1000.0;
            }
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None };
        encoder.copy_texture_to_buffer(texture.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &result, layout }, size);
        queue.submit([encoder.finish()]);
        result.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely())?;
        let data = result.slice(..).get_mapped_range()?;
        let pixels = data.chunks(stride as usize).flat_map(|row| row[..size.width as usize * 4].to_vec()).collect();
        let picture = image::RgbaImage::from_raw(size.width, size.height, pixels).ok_or("wrong size")?;
        Ok((picture, time / f64::from(times.max(1))))
    }

    /// One icon by itself. The shader draws a sheet, so the others are drawn too and cut away.
    fn icon(&self, id: u32, side: u32) -> Result<image::RgbaImage> {
        if id == APP {
            return Ok(self.draw(APP_ICON, (side, side), &[side as f32, 1.0, 0.0, 0.0], 0)?.0);
        }
        let code = ICONS.replace("let id = u32(cell.y * sheet.columns + cell.x);", &format!("let id = {id}u;"));
        Ok(self.draw(&code, (side, side), &[side as f32, 1.0, 0.0, 0.0], 0)?.0)
    }
}

/// PNG files keep color and opacity apart; the shader multiplies them.
fn straight(mut picture: image::RgbaImage) -> image::RgbaImage {
    for p in picture.pixels_mut() {
        let a = u32::from(p[3]).max(1);
        (0..3).for_each(|i| p[i] = (u32::from(p[i]) * 255 / a).min(255) as u8);
    }
    picture
}

/// Apple's icon file: a list of PNGs.
fn icns(pictures: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (kind, png) in pictures {
        out.extend_from_slice(*kind);
        out.extend((png.len() as u32 + 8).to_be_bytes());
        out.extend(png);
    }
    let mut file = b"icns".to_vec();
    file.extend((out.len() as u32 + 8).to_be_bytes());
    file.extend(out);
    file
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [what, to] = args.as_slice() else { return Err("usage: draw icons|originals|booth <where>".into()) };
    let to = Path::new(to);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))?;
    let gpu = Gpu { device, queue };
    match what.as_str() {
        "icons" => {
            let (sheet, _) = gpu.draw(ICONS, (CELL * COLUMNS, CELL * ROWS), &[CELL as f32, COLUMNS as f32, 0.0, 0.0], 0)?;
            let mut sheet = sheet;
            let app = gpu.icon(APP, CELL)?;
            image::imageops::replace(&mut sheet, &app, i64::from(APP % COLUMNS * CELL), i64::from(APP / COLUMNS * CELL));
            straight(sheet).save(to.join("icons.png"))?;
            let mut all = Vec::new();
            for (kind, side) in
                [(b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024)]
            {
                let picture = straight(gpu.icon(APP, side)?);
                if side == 256 {
                    picture.save(to.join("app.png"))?;
                }
                let mut png = std::io::Cursor::new(Vec::new());
                picture.write_to(&mut png, image::ImageFormat::Png)?;
                all.push((kind, png.into_inner()));
            }
            std::fs::write(to.join("app.icns"), icns(&all))?;
        }
        "originals" => {
            std::fs::create_dir_all(to)?;
            for id in 0..COLUMNS * ROWS {
                straight(gpu.icon(id, 2048)?).save(to.join(format!("icon-{id:02}.png")))?;
            }
        }
        "booth" => {
            let size = (2560, 1440);
            let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 720.0));
            let red = if to.to_string_lossy().contains("rec") { 1.0 } else { 0.0 };
            let booth =
                Booth { time: 2.0, level: 0.5 * red, recording: red, dim: 0.0, center: pos2(640.0, 330.0), height: 480.0 };
            let (picture, ms) = gpu.draw(BOOTH, size, &booth.values(rect, 2.0), 30)?;
            picture.save(to)?;
            println!("{}: {ms:.1} ms for {} x {}", adapter.get_info().name, size.0, size.1);
        }
        other => return Err(format!("{other}: not understood").into()),
    }
    Ok(())
}
