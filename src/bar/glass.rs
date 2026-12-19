use super::{DotGrid, BAR_COLS, BAR_ROWS};
use crate::glass_ui::color_to_linear_unpremul;
use bytemuck::{Pod, Zeroable};
use eframe::{
    egui::{self, Color32},
    egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor},
};
use std::sync::Arc;
use wgpu::util::DeviceExt as _;

const BLOOM_MIPS: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BarUniform {
    geometry_px: [f32; 4],
    pointer_px: [f32; 4],
    grid_px: [f32; 4],
    viewport_flags: [f32; 4],
    scan: [f32; 4],
    clean: [[f32; 4]; 9],
    empty_backing: [f32; 4],
    empty_dot: [f32; 4],
    bands: [[f32; 4]; 9],
    backings: [[f32; 4]; 9],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DustUniform {
    viewport_px: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BloomUniform {
    params: [f32; 4],
}

struct Targets {
    size: [u32; 2],
    scene_view: wgpu::TextureView,
    highlight_mips: [wgpu::TextureView; BLOOM_MIPS as usize],
    extract_bg: wgpu::BindGroup,
    downsample_bgs: [wgpu::BindGroup; (BLOOM_MIPS - 1) as usize],
    composite_bg: wgpu::BindGroup,
}

pub(super) struct StorageGlassResources {
    glass_pipeline: wgpu::RenderPipeline,
    dust_pipeline: wgpu::RenderPipeline,
    extract_pipeline: wgpu::RenderPipeline,
    downsample_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    bloom_bgl: wgpu::BindGroupLayout,
    linear_sampler: wgpu::Sampler,
    dot_tex: wgpu::Texture,
    bar_ubo: wgpu::Buffer,
    dust_ubo: wgpu::Buffer,
    dust_vbo: wgpu::Buffer,
    dust_capacity: usize,
    bloom_ubo: wgpu::Buffer,
    downsample_ubos: [wgpu::Buffer; (BLOOM_MIPS - 1) as usize],
    glass_bg: wgpu::BindGroup,
    dust_bg: wgpu::BindGroup,
    dummy_tex_view: wgpu::TextureView,
    targets: Option<Targets>,
    is_srgb_target: bool,
    uploaded_dots: Option<Arc<DotGrid>>,
    last_uniform: Option<BarUniform>,
}

impl StorageGlassResources {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("storage_bar_vulkan_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders.wgsl").into()),
        });

        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bar_linear_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let dot_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bar_dot_grid"),
            size: wgpu::Extent3d {
                width: BAR_COLS as u32,
                height: BAR_ROWS as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let dot_view = dot_tex.create_view(&Default::default());

        let dummy_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bar_dummy_1x1"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let dummy_tex_view = dummy_tex.create_view(&Default::default());

        let bar_ubo = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("bar_uniform"),
            contents: bytemuck::bytes_of(&BarUniform::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let dust_ubo = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("dust_uniform"),
            contents: bytemuck::bytes_of(&DustUniform::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let dust_capacity = 256usize;
        let dust_vbo = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dust_instances"),
            size: (dust_capacity * std::mem::size_of::<[f32; 8]>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bloom_ubo = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("bloom_uniform"),
            contents: bytemuck::bytes_of(&BloomUniform::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let downsample_ubos = std::array::from_fn(|_| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("bloom_ds_uniform"),
                contents: bytemuck::bytes_of(&BloomUniform::zeroed()),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            })
        });

        let glass_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bar_glass_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let dust_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bar_dust_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let bloom_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bar_bloom_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let glass_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bar_glass_bg"),
            layout: &glass_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: bar_ubo.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&dot_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&linear_sampler),
                },
            ],
        });

        let dust_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bar_dust_bg"),
            layout: &dust_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: dust_ubo.as_entire_binding(),
            }],
        });

        let glass_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bar_glass_pl"),
            bind_group_layouts: &[&glass_bgl],
            push_constant_ranges: &[],
        });
        let dust_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bar_dust_pl"),
            bind_group_layouts: &[&dust_bgl],
            push_constant_ranges: &[],
        });
        let bloom_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bar_bloom_pl"),
            bind_group_layouts: &[&bloom_bgl],
            push_constant_ranges: &[],
        });

        let make_fullscreen_pipeline =
            |label: &str,
             layout: &wgpu::PipelineLayout,
             vs_entry: &str,
             fs_entry: &str,
             format: wgpu::TextureFormat,
             blend: Option<wgpu::BlendState>| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(vs_entry),
                        buffers: &[],
                        compilation_options: Default::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(fs_entry),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend,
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
                })
            };

        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };

        let dust_vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<[f32; 8]>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 16,
                    shader_location: 1,
                },
            ],
        };

        let glass_pipeline = make_fullscreen_pipeline(
            "bar_glass_pipeline",
            &glass_layout,
            "vs_fullscreen",
            "fs_glass",
            wgpu::TextureFormat::Rgba16Float,
            None,
        );
        let dust_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bar_dust_pipeline"),
            layout: Some(&dust_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_dust"),
                buffers: &[dust_vertex_layout],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_dust"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend: Some(additive),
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
        let extract_pipeline = make_fullscreen_pipeline(
            "bar_bloom_extract_pipeline",
            &bloom_layout,
            "vs_fullscreen",
            "fs_bloom_extract",
            wgpu::TextureFormat::Rgba16Float,
            None,
        );
        let downsample_pipeline = make_fullscreen_pipeline(
            "bar_bloom_downsample_pipeline",
            &bloom_layout,
            "vs_fullscreen",
            "fs_bloom_downsample",
            wgpu::TextureFormat::Rgba16Float,
            None,
        );
        let composite_pipeline = make_fullscreen_pipeline(
            "bar_composite_pipeline",
            &bloom_layout,
            "vs_fullscreen",
            "fs_composite",
            target_format,
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        );

        Self {
            glass_pipeline,
            dust_pipeline,
            extract_pipeline,
            downsample_pipeline,
            composite_pipeline,
            bloom_bgl,
            linear_sampler,
            dot_tex,
            bar_ubo,
            dust_ubo,
            dust_vbo,
            dust_capacity,
            bloom_ubo,
            downsample_ubos,
            glass_bg,
            dust_bg,
            dummy_tex_view,
            targets: None,
            is_srgb_target: target_format.is_srgb(),
            uploaded_dots: None,
            last_uniform: None,
        }
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if self.targets.as_ref().is_some_and(|t| t.size == [width, height]) {
            return;
        }
        let scene_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bar_hdr_scene"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let scene_view = scene_tex.create_view(&Default::default());

        let hw = width.div_ceil(2).max(1);
        let hh = height.div_ceil(2).max(1);
        let hl_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bar_hdr_bloom"),
            size: wgpu::Extent3d {
                width: hw,
                height: hh,
                depth_or_array_layers: 1,
            },
            mip_level_count: BLOOM_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let highlight_mips: [wgpu::TextureView; BLOOM_MIPS as usize] = std::array::from_fn(|mip| {
            hl_tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("bar_hdr_bloom_mip"),
                base_mip_level: mip as u32,
                mip_level_count: Some(1),
                ..Default::default()
            })
        });
        let highlight_full = hl_tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("bar_hdr_bloom_full"),
            base_mip_level: 0,
            mip_level_count: Some(BLOOM_MIPS),
            ..Default::default()
        });

        let make_bloom_bg = |ubo: &wgpu::Buffer,
                             scene: &wgpu::TextureView,
                             bloom: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bar_bloom_bg"),
                layout: &self.bloom_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: ubo.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(scene),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(bloom),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
                    },
                ],
            })
        };

        let extract_bg = make_bloom_bg(&self.bloom_ubo, &scene_view, &self.dummy_tex_view);
        let downsample_bgs = std::array::from_fn(|i| {
            make_bloom_bg(
                &self.downsample_ubos[i],
                &self.dummy_tex_view,
                &highlight_mips[i],
            )
        });
        let composite_bg = make_bloom_bg(&self.bloom_ubo, &scene_view, &highlight_full);

        self.targets = Some(Targets {
            size: [width, height],
            scene_view,
            highlight_mips,
            extract_bg,
            downsample_bgs,
            composite_bg,
        });
        self.last_uniform = None;
    }

    fn update_viewport(&self, queue: &wgpu::Queue, width: u32, height: u32, scale: f32, margin: f32) {
        let bloom = BloomUniform {
            params: [
                width as f32,
                height as f32,
                scale,
                if self.is_srgb_target { 1.0 } else { 0.0 },
            ],
        };
        queue.write_buffer(&self.bloom_ubo, 0, bytemuck::bytes_of(&bloom));
        let dust = DustUniform {
            viewport_px: [width as f32, height as f32, scale, margin],
        };
        queue.write_buffer(&self.dust_ubo, 0, bytemuck::bytes_of(&dust));

        let half_w = width.div_ceil(2);
        let half_h = height.div_ceil(2);
        for (mip, buffer) in self.downsample_ubos.iter().enumerate() {
            let src_w = (half_w >> mip).max(1);
            let src_h = (half_h >> mip).max(1);
            let downsample = BloomUniform {
                params: [src_w as f32, src_h as f32, scale, 0.0],
            };
            queue.write_buffer(buffer, 0, bytemuck::bytes_of(&downsample));
        }
    }
}

pub(crate) fn init_resources(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
    resources: &mut CallbackResources,
) {
    if !resources.contains::<StorageGlassResources>() {
        resources.insert(StorageGlassResources::new(device, target_format));
    }
}

#[derive(Default)]
pub(super) struct GlassRim;

pub(super) struct BarPaintInput {
    pub frame: egui::Rect,
    pub pointer: Option<egui::Pos2>,
    pub bands: [[f32; 4]; 9],
    pub backings: [Color32; 9],
    pub scan: [f32; 4],
    pub clean: [[f32; 4]; 9],
    pub empty_backing: Color32,
    pub empty_dot: Color32,
    pub radius: f32,
    pub step_px: [f32; 2],
    pub frame_px: [f32; 2],
    pub dots: Arc<DotGrid>,
    pub dust: Vec<[f32; 8]>,
}

struct StorageBarCallback {
    callback_rect: egui::Rect,
    scale: f32,
    margin_px: f32,
    used_px: f32,
    radius_px: f32,
    pointer: Option<egui::Pos2>,
    frame_px: [f32; 2],
    step_px: [f32; 2],
    scan: [f32; 4],
    clean: [[f32; 4]; 9],
    empty_backing: [f32; 4],
    empty_dot: [f32; 4],
    bands: [[f32; 4]; 9],
    backings: [[f32; 4]; 9],
    dots: Arc<DotGrid>,
    dust: Vec<[f32; 8]>,
}

impl GlassRim {
    pub(super) fn paint(&self, ui: &egui::Ui, input: BarPaintInput) {
        let scale = ui.ctx().pixels_per_point();
        let margin_px = (20.0 * scale).round();
        let used_px = input.bands.iter().map(|b| b[3]).fold(0.0_f32, f32::max);
        let callback_rect = input.frame.expand(margin_px / scale);

        let bands = input.bands.map(|b| {
            [
                b[0].max(0.0).powf(2.2),
                b[1].max(0.0).powf(2.2),
                b[2].max(0.0).powf(2.2),
                b[3],
            ]
        });
        let backings = input.backings.map(color_to_linear_unpremul);
        let empty_backing = color_to_linear_unpremul(input.empty_backing);
        let empty_dot = color_to_linear_unpremul(input.empty_dot);

        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            callback_rect,
            StorageBarCallback {
                callback_rect,
                scale,
                margin_px,
                used_px,
                radius_px: input.radius * scale,
                pointer: input.pointer,
                frame_px: input.frame_px,
                step_px: input.step_px,
                scan: input.scan,
                clean: input.clean,
                empty_backing,
                empty_dot,
                bands,
                backings,
                dots: input.dots,
                dust: input.dust,
            },
        ));
    }
}

impl CallbackTrait for StorageBarCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen_descriptor: &ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if !callback_resources.contains::<StorageGlassResources>() {
            callback_resources.insert(StorageGlassResources::new(
                device,
                wgpu::TextureFormat::Bgra8Unorm,
            ));
        }
        let res = callback_resources
            .get_mut::<StorageGlassResources>()
            .expect("StorageGlassResources inserted");

        let vp_w = ((self.callback_rect.width() * screen_descriptor.pixels_per_point).round() as u32).max(1);
        let vp_h = ((self.callback_rect.height() * screen_descriptor.pixels_per_point).round() as u32).max(1);
        res.ensure_targets(device, vp_w, vp_h);

        // Compare against the last prepared frame. egui can discard an earlier
        // UI pass, so a CPU cache hit alone cannot tell us what the GPU has.
        let grid_changed = res.uploaded_dots.as_ref().is_none_or(|previous| {
            !Arc::ptr_eq(previous, &self.dots) && previous[..] != self.dots[..]
        });
        if grid_changed {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &res.dot_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&self.dots[..]),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some((BAR_COLS * 4) as u32),
                    rows_per_image: Some(BAR_ROWS as u32),
                },
                wgpu::Extent3d {
                    width: BAR_COLS as u32,
                    height: BAR_ROWS as u32,
                    depth_or_array_layers: 1,
                },
            );
        }

        let ptr = match self.pointer {
            Some(pos) => [
                (pos.x - self.callback_rect.min.x) * self.scale,
                (pos.y - self.callback_rect.min.y) * self.scale,
                1.0,
                self.frame_px[0],
            ],
            None => [0.0, 0.0, 0.0, self.frame_px[0]],
        };

        let bar_uniform = BarUniform {
            geometry_px: [self.scale, self.margin_px, self.used_px, self.radius_px],
            pointer_px: ptr,
            grid_px: [
                self.frame_px[0],
                self.frame_px[1],
                self.step_px[0],
                self.step_px[1],
            ],
            viewport_flags: [
                vp_w as f32,
                vp_h as f32,
                if res.is_srgb_target { 1.0 } else { 0.0 },
                self.dust.len() as f32,
            ],
            scan: self.scan,
            clean: self.clean,
            empty_backing: self.empty_backing,
            empty_dot: self.empty_dot,
            bands: self.bands,
            backings: self.backings,
        };
        let uniform_changed = res.last_uniform.as_ref().is_none_or(|previous| {
            bytemuck::bytes_of(previous) != bytemuck::bytes_of(&bar_uniform)
        });
        res.uploaded_dots = Some(Arc::clone(&self.dots));
        if !grid_changed && !uniform_changed && self.dust.is_empty() {
            return Vec::new();
        }
        if uniform_changed {
            // Target recreation clears last_uniform. A DPI change can also
            // change the scale or rounded margin at the same viewport size.
            if res.last_uniform.as_ref().is_none_or(|previous| {
                previous.geometry_px[..2] != bar_uniform.geometry_px[..2]
            }) {
                res.update_viewport(queue, vp_w, vp_h, self.scale, self.margin_px);
            }
            queue.write_buffer(&res.bar_ubo, 0, bytemuck::bytes_of(&bar_uniform));
            res.last_uniform = Some(bar_uniform);
        }

        if !self.dust.is_empty() {
            if self.dust.len() > res.dust_capacity {
                res.dust_capacity = self.dust.len().next_power_of_two();
                res.dust_vbo = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("dust_instances"),
                    size: (res.dust_capacity * std::mem::size_of::<[f32; 8]>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            queue.write_buffer(&res.dust_vbo, 0, bytemuck::cast_slice(&self.dust));
        }

        let targets = res.targets.as_ref().expect("targets ensured");

        // Pass 1: HDR Storage Lens + Refracted OLED Dot-Matrix into scene_tex.
        {
            let mut pass = egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bar_glass_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.scene_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&res.glass_pipeline);
            pass.set_bind_group(0, &res.glass_bg, &[]);
            pass.draw(0..3, 0..1);

            // Pass 2: Additive instanced dust sparks into scene_tex (only when sparks exist).
            if !self.dust.is_empty() {
                pass.set_pipeline(&res.dust_pipeline);
                pass.set_bind_group(0, &res.dust_bg, &[]);
                pass.set_vertex_buffer(0, res.dust_vbo.slice(..));
                pass.draw(0..6, 0..self.dust.len() as u32);
            }
        }

        // Pass 3a: Extract HDR highlights into mip 0 of highlights_tex.
        {
            let mut pass = egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bar_bloom_extract_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.highlight_mips[0],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&res.extract_pipeline);
            pass.set_bind_group(0, &targets.extract_bg, &[]);
            pass.draw(0..3, 0..1);
        }

        // Pass 3b: Downsample mip 0 -> 1 -> 2 -> 3 for multi-radius bloom.
        for mip in 1..(BLOOM_MIPS as usize) {
            let mut pass = egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bar_bloom_downsample_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.highlight_mips[mip],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&res.downsample_pipeline);
            pass.set_bind_group(0, &targets.downsample_bgs[mip - 1], &[]);
            pass.draw(0..3, 0..1);
        }

        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let Some(res) = callback_resources.get::<StorageGlassResources>() else {
            return;
        };
        let Some(targets) = &res.targets else {
            return;
        };
        render_pass.set_pipeline(&res.composite_pipeline);
        render_pass.set_bind_group(0, &targets.composite_bg, &[]);
        render_pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vulkan_storage_bar_pipelines_compile_to_spirv() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let Some(adapter) = crate::glass_ui::test_block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: false,
            },
        )) else {
            return;
        };
        assert_eq!(adapter.get_info().backend, wgpu::Backend::Vulkan);
        let (device, queue) = crate::glass_ui::test_block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("dopamine_bar_test_vk"),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
                ..Default::default()
            },
            None,
        ))
        .expect("Vulkan device creation should succeed");

        let mut res = StorageGlassResources::new(&device, wgpu::TextureFormat::Bgra8Unorm);
        res.ensure_targets(&device, 672, 144);
        let targets = res.targets.as_ref().expect("targets created");
        let dummy_dust: [[f32; 8]; 2] = [
            [40.0, 20.0, 2.0, 1.5, 1.0, 0.5, 0.2, 0.5],
            [80.0, 40.0, 1.5, 1.0, 0.2, 0.8, 1.0, 0.2],
        ];
        queue.write_buffer(&res.dust_vbo, 0, bytemuck::cast_slice(&dummy_dust));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("bar_test_encoder"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bar_test_glass_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.scene_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&res.glass_pipeline);
            pass.set_bind_group(0, &res.glass_bg, &[]);
            pass.draw(0..3, 0..1);

            pass.set_pipeline(&res.dust_pipeline);
            pass.set_bind_group(0, &res.dust_bg, &[]);
            pass.set_vertex_buffer(0, res.dust_vbo.slice(..));
            pass.draw(0..6, 0..2);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bar_test_extract_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.highlight_mips[0],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&res.extract_pipeline);
            pass.set_bind_group(0, &targets.extract_bg, &[]);
            pass.draw(0..3, 0..1);
        }
        for mip in 1..(BLOOM_MIPS as usize) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bar_test_ds_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.highlight_mips[mip],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&res.downsample_pipeline);
            pass.set_bind_group(0, &targets.downsample_bgs[mip - 1], &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit(Some(encoder.finish()));
    }
}
