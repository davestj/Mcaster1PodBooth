// SPDX-License-Identifier: GPL-3.0-or-later
//! The 3D recording booth behind the controls. It shares egui's graphics device.
//! Drawn by the graphics card alone: every pixel is traced in `booth.wgsl`.
#![forbid(unsafe_code)]

use eframe::egui::{PaintCallbackInfo, Pos2, Rect, Shape};
use eframe::egui_wgpu::{Callback, CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};
use eframe::wgpu;

pub const BOOTH: &str = include_str!("booth.wgsl");
pub const ICONS: &str = include_str!("icons.wgsl");
/// The app's own icon, a scene of its own.
pub const APP_ICON: &str = include_str!("app_icon.wgsl");

struct Gpu {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
}

/// Makes a pipeline that fills its target with what a shader's `vs` and `fs` draw.
pub fn full_pipeline(device: &wgpu::Device, code: &str, format: wgpu::TextureFormat, samples: u32) -> wgpu::RenderPipeline {
    let module =
        device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(code.into()) });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            targets: &[Some(format.into())],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
        multiview_mask: None,
        cache: None,
    })
}

/// Call once at startup.
pub fn install(state: &RenderState, samples: u32) {
    let device = &state.device;
    let pipeline = full_pipeline(device, BOOTH, state.target_format, samples);
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("booth"),
        size: FLOATS as u64 * 4,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("booth"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
    });
    state.renderer.write().callback_resources.insert(Gpu { pipeline, uniform, group });
}

const FLOATS: usize = 12;

/// What the booth shows now.
#[derive(Debug, Clone, Copy)]
pub struct Booth {
    pub time: f32,
    /// Loudness of the voices, 0 to 1.
    pub level: f32,
    /// Red light, 0 to 1.
    pub recording: f32,
    /// How far it steps back behind the work, 0 to 1.
    pub dim: f32,
    /// Where the microphone stands.
    pub center: Pos2,
    /// Height that the microphone fills, in points.
    pub height: f32,
}

impl Booth {
    pub fn values(&self, rect: Rect, pixels_per_point: f32) -> [f32; FLOATS] {
        let at = (self.center - rect.min) * pixels_per_point;
        let unit = self.height.max(1.0) * pixels_per_point;
        let corner = rect.min.to_vec2() * pixels_per_point;
        [corner.x, corner.y, at.x, at.y, unit, self.time, self.level, self.recording, self.dim, 0.0, 0.0, 0.0]
    }

    pub fn shape(&self, rect: Rect, pixels_per_point: f32) -> Shape {
        let bytes = bytes(&self.values(rect, pixels_per_point));
        Shape::Callback(Callback::new_paint_callback(rect, Draw { bytes }))
    }
}

pub fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

struct Draw {
    bytes: Vec<u8>,
}

impl CallbackTrait for Draw {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(gpu) = resources.get::<Gpu>() {
            queue.write_buffer(&gpu.uniform, 0, &self.bytes);
        }
        Vec::new()
    }

    fn paint(&self, _info: PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        if let Some(gpu) = resources.get::<Gpu>() {
            pass.set_bind_group(0, &gpu.group, &[]);
            pass.set_pipeline(&gpu.pipeline);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::wgpu::naga::{front::wgsl, valid};

    /// Mistakes in them would only be found when the window opens.
    #[test]
    fn the_shaders_are_valid() {
        for (name, code) in [("booth", super::BOOTH), ("icons", super::ICONS), ("app icon", super::APP_ICON)] {
            let module = wgsl::parse_str(code).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(code)));
            let mut validator = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty());
            validator.validate(&module).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(code)));
        }
    }
}
