use bytemuck::{Pod, Zeroable};
use eframe::{
    egui::{self, Color32, Rect, Rgba},
    egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor},
};
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU32, Ordering};
use wgpu::util::DeviceExt as _;

const GLASS_MARGIN: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum GlassMode {
    CapsulePill = 0,
    SwitchDroplet = 1,
    SegmentedThumb = 2,
    FrameRim = 3,
}

#[derive(Clone, Copy, Debug)]
pub struct GlassSpec {
    pub mode: GlassMode,
    pub corner_radius: f32,
    pub bevel: f32,
    pub dispersion: f32,
    pub press: f32,
    pub hover: f32,
    pub tint: Color32,
    pub tint_opacity: f32,
    pub rim: Color32,
    pub backdrop_a: Color32,
    pub backdrop_b: Color32,
    pub backdrop_split: f32,
    pub focus: Color32,
    pub alpha: f32,
}

impl Default for GlassSpec {
    fn default() -> Self {
        Self {
            mode: GlassMode::CapsulePill,
            corner_radius: 0.0,
            bevel: 4.5,
            dispersion: 1.0,
            press: 0.0,
            hover: 0.0,
            tint: Color32::from_rgb(0x2C, 0x2C, 0x2E),
            tint_opacity: 0.55,
            rim: Color32::WHITE,
            backdrop_a: Color32::from_rgb(0x00, 0x00, 0x00),
            backdrop_b: Color32::TRANSPARENT,
            backdrop_split: 0.0,
            focus: Color32::TRANSPARENT,
            alpha: 1.0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GlassUniform {
    pub rect_px: [f32; 4],
    pub params: [f32; 4],
    pub pointer_px: [f32; 4],
    pub tint_rgba: [f32; 4],
    pub rim_rgba: [f32; 4],
    pub backdrop_a: [f32; 4],
    pub backdrop_b: [f32; 4],
    pub focus_rgba: [f32; 4],
    pub viewport_and_flags: [f32; 4],
}

pub fn align_up(value: u64, alignment: u64) -> u64 {
    let align = alignment.max(1);
    value.div_ceil(align) * align
}

pub fn color_to_linear_unpremul(c: Color32) -> [f32; 4] {
    if c.a() == 0 {
        return [0.0, 0.0, 0.0, 0.0];
    }
    let rgba = Rgba::from(c);
    let a = rgba.a();
    let inv = 1.0 / a.max(1e-5);
    [rgba.r() * inv, rgba.g() * inv, rgba.b() * inv, a]
}

struct LiquidGlassRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    slot_stride: u64,
    capacity_slots: u32,
    next_slot: u32,
    last_frame_nr: u64,
    is_srgb_target: bool,
    staging: Vec<u8>,
    dirty_flush: bool,
}

impl LiquidGlassRenderer {
    const INITIAL_SLOTS: u32 = 64;

    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("liquid_glass_ui_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("glass_ui.wgsl").into()),
        });

        let uniform_size = std::mem::size_of::<GlassUniform>() as u64;
        let min_align = device.limits().min_uniform_buffer_offset_alignment as u64;
        let slot_stride = align_up(uniform_size, min_align.max(16));

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("liquid_glass_ui_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(uniform_size),
                },
                count: None,
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("liquid_glass_ui_pipeline_layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("liquid_glass_ui_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let (uniform_buffer, bind_group) =
            Self::create_uniform_buffer(device, &bind_group_layout, slot_stride, Self::INITIAL_SLOTS);
        let staging = vec![0u8; (slot_stride * Self::INITIAL_SLOTS as u64) as usize];

        Self {
            pipeline,
            bind_group_layout,
            uniform_buffer,
            bind_group,
            slot_stride,
            capacity_slots: Self::INITIAL_SLOTS,
            next_slot: 0,
            last_frame_nr: u64::MAX,
            is_srgb_target: target_format.is_srgb(),
            staging,
            dirty_flush: false,
        }
    }

    fn create_uniform_buffer(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        slot_stride: u64,
        slots: u32,
    ) -> (wgpu::Buffer, wgpu::BindGroup) {
        let total_bytes = slot_stride * slots as u64;
        let zeros = vec![0u8; total_bytes as usize];
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("liquid_glass_ui_uniforms"),
            contents: &zeros,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("liquid_glass_ui_bg"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffer,
                    offset: 0,
                    size: NonZeroU64::new(std::mem::size_of::<GlassUniform>() as u64),
                }),
            }],
        });
        (buffer, bind_group)
    }

    fn allocate_slot(&mut self, device: &wgpu::Device, frame_nr: u64) -> u32 {
        if self.last_frame_nr != frame_nr {
            self.last_frame_nr = frame_nr;
            self.next_slot = 0;
        }
        let slot = self.next_slot;
        self.next_slot += 1;
        if slot >= self.capacity_slots {
            self.capacity_slots = (self.capacity_slots * 2).max(slot + 1);
            let (buf, bg) = Self::create_uniform_buffer(
                device,
                &self.bind_group_layout,
                self.slot_stride,
                self.capacity_slots,
            );
            self.uniform_buffer = buf;
            self.bind_group = bg;
            self.staging
                .resize((self.slot_stride * self.capacity_slots as u64) as usize, 0);
            self.dirty_flush = true;
        }
        slot
    }

    fn write_slot(&mut self, slot: u32, uniform: &GlassUniform) {
        let off = (slot as u64 * self.slot_stride) as usize;
        let bytes = bytemuck::bytes_of(uniform);
        let previous = &mut self.staging[off..off + bytes.len()];
        if &*previous != bytes {
            previous.copy_from_slice(bytes);
            self.dirty_flush = true;
        }
    }

    fn flush(&mut self, queue: &wgpu::Queue) {
        if self.dirty_flush && self.next_slot > 0 {
            let active_bytes = (self.next_slot as u64 * self.slot_stride) as usize;
            queue.write_buffer(&self.uniform_buffer, 0, &self.staging[..active_bytes]);
            self.dirty_flush = false;
        }
    }
}

pub fn init_resources(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
    resources: &mut CallbackResources,
) {
    if !resources.contains::<LiquidGlassRenderer>() {
        resources.insert(LiquidGlassRenderer::new(device, target_format));
    }
}

struct GlassCallback {
    rect: Rect,
    callback_rect: Rect,
    pointer: Option<egui::Pos2>,
    spec: GlassSpec,
    frame_nr: u64,
    slot: AtomicU32,
}

impl CallbackTrait for GlassCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        screen_descriptor: &ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if !callback_resources.contains::<LiquidGlassRenderer>() {
            callback_resources.insert(LiquidGlassRenderer::new(
                device,
                wgpu::TextureFormat::Bgra8Unorm,
            ));
        }
        let renderer = callback_resources
            .get_mut::<LiquidGlassRenderer>()
            .expect("LiquidGlassRenderer inserted");

        let slot = renderer.allocate_slot(device, self.frame_nr);
        self.slot.store(slot, Ordering::Relaxed);

        let scale = screen_descriptor.pixels_per_point;
        let vp_origin_x = self.callback_rect.min.x * scale;
        let vp_origin_y = self.callback_rect.min.y * scale;
        let vp_w = (self.callback_rect.width() * scale).max(1.0);
        let vp_h = (self.callback_rect.height() * scale).max(1.0);

        let local_min_x = self.rect.min.x * scale - vp_origin_x;
        let local_min_y = self.rect.min.y * scale - vp_origin_y;
        let rect_w = (self.rect.width() * scale).max(1.0);
        let rect_h = (self.rect.height() * scale).max(1.0);

        let radius_pt = if self.spec.corner_radius > 0.0 {
            self.spec.corner_radius
        } else {
            self.rect.height() * 0.5
        };

        let (ptr_x, ptr_y, ptr_present) = match self.pointer {
            Some(pos) => (pos.x * scale - vp_origin_x, pos.y * scale - vp_origin_y, 1.0),
            None => (vp_w * 0.5, vp_h * 0.5, 0.0),
        };

        let tint = color_to_linear_unpremul(self.spec.tint);
        let rim = color_to_linear_unpremul(self.spec.rim);
        let bg_a = color_to_linear_unpremul(self.spec.backdrop_a);
        let bg_b = color_to_linear_unpremul(self.spec.backdrop_b);
        let focus = color_to_linear_unpremul(self.spec.focus);

        let uniform = GlassUniform {
            rect_px: [local_min_x, local_min_y, rect_w, rect_h],
            params: [
                radius_pt * scale,
                self.spec.bevel * scale,
                self.spec.dispersion,
                self.spec.press,
            ],
            pointer_px: [ptr_x, ptr_y, ptr_present, self.spec.hover],
            tint_rgba: [tint[0], tint[1], tint[2], self.spec.alpha],
            rim_rgba: [
                rim[0] * rim[3],
                rim[1] * rim[3],
                rim[2] * rim[3],
                self.spec.tint_opacity,
            ],
            backdrop_a: [bg_a[0], bg_a[1], bg_a[2], self.spec.backdrop_split],
            backdrop_b: [bg_b[0], bg_b[1], bg_b[2], (self.spec.mode as u32) as f32],
            focus_rgba: focus,
            viewport_and_flags: [
                vp_w,
                vp_h,
                scale,
                if renderer.is_srgb_target { 1.0 } else { 0.0 },
            ],
        };

        renderer.write_slot(slot, &uniform);
        Vec::new()
    }

    fn finish_prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(renderer) = callback_resources.get_mut::<LiquidGlassRenderer>() {
            renderer.flush(queue);
        }
        Vec::new()
    }

    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let Some(renderer) = callback_resources.get::<LiquidGlassRenderer>() else {
            return;
        };
        let slot = self.slot.load(Ordering::Relaxed);
        let dyn_offset = (slot as u64 * renderer.slot_stride) as u32;
        render_pass.set_pipeline(&renderer.pipeline);
        render_pass.set_bind_group(0, &renderer.bind_group, &[dyn_offset]);

        // The window rim has a transparent interior. Keep its original viewport
        // and shader coordinates, rasterizing four disjoint strips around it.
        if self.spec.mode == GlassMode::FrameRim
            && self.spec.corner_radius > 0.0
            && info.clip_rect.contains_rect(info.viewport)
        {
            let vp = info.viewport_in_pixels();
            let x = vp.left_px as u32;
            let y = vp.top_px as u32;
            let w = vp.width_px as u32;
            let h = vp.height_px as u32;
            let scale = info.pixels_per_point.max(1.0);
            let pad = ((self.spec.corner_radius + GLASS_MARGIN) * scale).ceil() as u32 + 1;
            if w > 2 * pad && h > 2 * pad {
                let middle = h - 2 * pad;
                for (left, top, width, height) in [
                    (x, y, w, pad),
                    (x, y + h - pad, w, pad),
                    (x, y + pad, pad, middle),
                    (x + w - pad, y + pad, pad, middle),
                ] {
                    render_pass.set_scissor_rect(left, top, width, height);
                    render_pass.draw(0..3, 0..1);
                }
                let clip = info.clip_rect_in_pixels();
                render_pass.set_scissor_rect(
                    clip.left_px as u32,
                    clip.top_px as u32,
                    clip.width_px as u32,
                    clip.height_px as u32,
                );
                return;
            }
        }
        render_pass.draw(0..3, 0..1);
    }
}

pub fn paint_glass(ui: &egui::Ui, rect: Rect, mut spec: GlassSpec) {
    // egui fades its shapes, but custom GPU callbacks must inherit the layer opacity explicitly.
    spec.alpha *= ui.opacity();
    if spec.alpha <= 0.002 || !rect.is_positive() {
        return;
    }
    let callback_rect = rect.expand(GLASS_MARGIN).intersect(ui.clip_rect());
    if !callback_rect.is_positive() {
        return;
    }
    let pointer = if spec.mode == GlassMode::FrameRim {
        None
    } else {
        ui.input(|i| i.pointer.hover_pos())
    };
    let frame_nr = ui.ctx().cumulative_pass_nr();
    ui.painter().add(egui_wgpu::Callback::new_paint_callback(
        callback_rect,
        GlassCallback {
            rect,
            callback_rect,
            pointer,
            spec,
            frame_nr,
            slot: AtomicU32::new(0),
        },
    ));
}

#[cfg(test)]
pub(crate) fn test_block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::pin::pin;
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};

    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }

    let waker = Waker::from(Arc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    let mut fut = pin!(fut);
    loop {
        if let Poll::Ready(out) = fut.as_mut().poll(&mut cx) {
            return out;
        }
        std::thread::yield_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_uniform_layout_is_16_byte_aligned() {
        let size = std::mem::size_of::<GlassUniform>();
        assert_eq!(size % 16, 0, "GlassUniform must be 16-byte aligned for WGSL");
        assert_eq!(align_up(size as u64, 256), 256);
    }

    #[test]
    fn vulkan_liquid_glass_pipeline_compiles_to_spirv() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let Some(adapter) = test_block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        })) else {
            return;
        };
        assert_eq!(adapter.get_info().backend, wgpu::Backend::Vulkan);
        let (device, _queue) = test_block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("dopamine_test_vk"),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
                ..Default::default()
            },
            None,
        ))
        .expect("Vulkan device creation should succeed");

        let _renderer = LiquidGlassRenderer::new(&device, wgpu::TextureFormat::Bgra8Unorm);
    }
}
