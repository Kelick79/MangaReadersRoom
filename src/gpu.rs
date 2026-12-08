//! GPU page rendering, drawn inside egui's render pass through a paint callback.

use std::collections::HashMap;

use eframe::egui;
use eframe::egui_wgpu::{self, wgpu};

use manga_readers_room::decode::DecodedPage;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Params {
    p0: [f32; 4],
    p1: [f32; 4],
    p2: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct Filters {
    pub high_quality: bool,
    pub sharpen: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub gamma: f32,
}

pub struct GpuPage {
    pub size: (u32, u32),
    pub levels: u32,
    pub bytes: usize,
    bind_group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    _texture: wgpu::Texture,
}

/// Turns decoded pages into textures. Cheap to clone and safe to use from any thread:
/// the decoder workers upload their own pages, so the copy of a page's pixels (tens of
/// megabytes) never runs on the UI thread.
#[derive(Clone)]
pub struct Uploader {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
}

/// Lives in egui_wgpu's `callback_resources`.
pub struct PageRenderer {
    pipeline: wgpu::RenderPipeline,
    target_is_srgb: bool,
    pub pages: HashMap<usize, GpuPage>,
}

impl PageRenderer {
    pub fn install(rs: &egui_wgpu::RenderState) -> Uploader {
        let device = &rs.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("page"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/page.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("page"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("page"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("page"),
            layout: Some(&pl),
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
                    format: rs.target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        rs.renderer.write().callback_resources.insert(PageRenderer {
            pipeline,
            target_is_srgb: rs.target_format.is_srgb(),
            pages: HashMap::new(),
        });
        Uploader {
            device: rs.device.clone(),
            queue: rs.queue.clone(),
            layout,
        }
    }
}

impl Uploader {
    pub fn upload(&self, page: &DecodedPage) -> GpuPage {
        let (device, queue) = (&self.device, &self.queue);
        let base = &page.levels[0];
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("page"),
            size: wgpu::Extent3d {
                width: base.width,
                height: base.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: page.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (i, l) in page.levels.iter().enumerate() {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: i as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &l.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * l.width),
                    rows_per_image: Some(l.height),
                },
                wgpu::Extent3d {
                    width: l.width,
                    height: l.height,
                    depth_or_array_layers: 1,
                },
            );
        }
        let view = texture.create_view(&Default::default());
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("page params"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("page"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniforms.as_entire_binding(),
                },
            ],
        });
        GpuPage {
            size: (base.width, base.height),
            levels: page.levels.len() as u32,
            bytes: page.byte_size(),
            bind_group,
            uniforms,
            _texture: texture,
        }
    }
}

/// Draw one page into `rect` (egui points). `ppp` = pixels per point.
pub fn paint_page(
    painter: &egui::Painter,
    rect: egui::Rect,
    ppp: f32,
    index: usize,
    gpu: &GpuPage,
    f: Filters,
) {
    let dst = (rect.width() * ppp, rect.height() * ppp);
    // Choose the mip level so the remaining downscale factor is in [1, 2).
    let ratio = gpu.size.0 as f32 / dst.0.max(1.0);
    let level = if ratio > 1.0 {
        ratio.log2().floor() as u32
    } else {
        0
    }
    .min(gpu.levels - 1);
    let params = Params {
        p0: [
            dst.0,
            dst.1,
            level as f32,
            if f.high_quality { 1.0 } else { 0.0 },
        ],
        p1: [f.sharpen, f.brightness, f.contrast, f.gamma.max(0.1)],
        // y: total shrink factor, for keeping line weight when a page is shrunk a lot
        p2: [0.0, ratio, 0.0, 0.0],
    };
    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        PagePaint { index, params },
    ));
}

struct PagePaint {
    index: usize,
    params: Params,
}

impl egui_wgpu::CallbackTrait for PagePaint {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        _sd: &egui_wgpu::ScreenDescriptor,
        _enc: &mut wgpu::CommandEncoder,
        res: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(r) = res.get::<PageRenderer>()
            && let Some(p) = r.pages.get(&self.index)
        {
            let mut params = self.params;
            params.p2[0] = if r.target_is_srgb { 0.0 } else { 1.0 };
            queue.write_buffer(&p.uniforms, 0, bytemuck::bytes_of(&params));
        }
        Vec::new()
    }

    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &egui_wgpu::CallbackResources,
    ) {
        let Some(r) = res.get::<PageRenderer>() else {
            return;
        };
        let Some(p) = r.pages.get(&self.index) else {
            return;
        };
        // egui clamps the viewport to the window, which would squash a zoomed page that
        // sticks out. Use the real rectangle; the scissor (clip rect) still crops it.
        let v = info.viewport;
        let ppp = info.pixels_per_point;
        pass.set_viewport(
            v.min.x * ppp,
            v.min.y * ppp,
            v.width() * ppp,
            v.height() * ppp,
            0.0,
            1.0,
        );
        pass.set_pipeline(&r.pipeline);
        pass.set_bind_group(0, &p.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
