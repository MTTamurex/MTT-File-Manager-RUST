//! Both blend modes use egui's vertex format, shader and bind groups.
use super::RendererOptions;
use std::sync::OnceLock;

pub(super) struct Pipelines {
    pub normal: wgpu::RenderPipeline,
    destination_out: OnceLock<wgpu::RenderPipeline>,
    device: wgpu::Device,
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    options: RendererOptions,
}

impl Pipelines {
    pub fn new(
        device: &wgpu::Device,
        layout: wgpu::PipelineLayout,
        format: wgpu::TextureFormat,
        options: RendererOptions,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("egui"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../egui.wgsl").into()),
        });
        if format.is_srgb() {
            log::warn!(
                "Detected a linear (sRGBA aware) framebuffer {format:?}. egui prefers Rgba8Unorm or Bgra8Unorm"
            );
        }
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        Self {
            normal: create(device, &shader, &layout, format, options, blend),
            destination_out: OnceLock::new(),
            device: device.clone(),
            shader,
            layout,
            format,
            options,
        }
    }

    // Opaque windows and windows without popups never compile a second pipeline.
    pub fn destination_out(&self) -> &wgpu::RenderPipeline {
        self.destination_out.get_or_init(|| {
            let erase = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            };
            create(
                &self.device,
                &self.shader,
                &self.layout,
                self.format,
                self.options,
                wgpu::BlendState {
                    color: erase,
                    alpha: erase,
                },
            )
        })
    }
}

fn create(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    options: RendererOptions,
    blend: wgpu::BlendState,
) -> wgpu::RenderPipeline {
    profiling::scope!("create_render_pipeline");
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("egui_pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            entry_point: Some("vs_main"),
            module: shader,
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<epaint::Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Uint32],
            }],
            compilation_options: Default::default(),
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: options
            .depth_stencil_format
            .map(|format| wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
        multisample: wgpu::MultisampleState {
            count: options.msaa_samples.max(1),
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(if format.is_srgb() {
                "fs_main_linear_framebuffer"
            } else {
                "fs_main_gamma_framebuffer"
            }),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}
