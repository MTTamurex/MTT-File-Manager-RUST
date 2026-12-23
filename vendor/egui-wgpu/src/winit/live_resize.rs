//! A single synchronous root resize, scoped to the host's native callback.
//! Child viewports and ordinary paint events keep their own presentation path.

use crate::{RenderState, RendererOptions, renderer::ScreenDescriptor};
use egui::ViewportId;
use std::{cell::Cell, sync::Arc, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// DirectComposition can render at the proposed size before the HWND changes.
    Swapchain,
    /// A Win32 Vulkan surface may only accept the current HWND extent.
    Bitmap,
}

pub enum Frame {
    Swapchain(SwapchainFrame),
    Bitmap(Bitmap),
}

/// A DirectComposition visual is clipped to the client. Its backing texture
/// can extend beyond the right and bottom edges while the window is resizing.
pub struct SwapchainFrame {
    texture: wgpu::SurfaceTexture,
    pub size: [u32; 2],
}

impl SwapchainFrame {
    pub fn present(self) {
        self.texture.present();
        crate::present_record::record_root_present(self.size);
    }
}

/// One set of staging resources per resizing surface. Keeping a little spare
/// room avoids allocating new GPU and readback memory on every pixel of a drag.
pub(super) struct Buffers {
    texture: wgpu::Texture,
    buffer: wgpu::Buffer,
}

/// A completed readback. The next render can reuse its storage after the host
/// finishes copying the pixels, even if the window hasn't changed size yet.
pub struct Bitmap {
    buffers: Arc<Buffers>,
    size: [u32; 2],
}

/// Top-down rows. Only `size` pixels of the allocation contain this frame.
pub struct Pixels<'a> {
    pub data: &'a [u8],
    pub size: [u32; 2],
    /// Row pitch in pixels and allocated row count, including any padding.
    pub capacity: [u32; 2],
    pub format: wgpu::TextureFormat,
}

impl Bitmap {
    pub fn with_pixels<T>(&self, read: impl FnOnce(Pixels<'_>) -> T) -> T {
        let texture = &self.buffers.texture;
        read(Pixels {
            data: &self.buffers.buffer.slice(..).get_mapped_range(),
            size: self.size,
            capacity: [texture.width(), texture.height()],
            format: texture.format(),
        })
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        self.buffers.buffer.unmap();
    }
}

thread_local! {
    static TARGET: Cell<Option<Target>> = const { Cell::new(None) };
    static FRAME: Cell<Option<Frame>> = const { Cell::new(None) };
}

/// Render the prospective size without publishing it to the old client area.
pub fn prepare<T>(target: Target, draw: impl FnOnce() -> T) -> (T, Option<Frame>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TARGET.set(None);
            FRAME.set(None);
        }
    }
    if TARGET.get().is_some() {
        return (draw(), None);
    }
    let _reset = Reset;
    TARGET.set(Some(target));
    (draw(), FRAME.take())
}

pub fn supports_bitmap(format: wgpu::TextureFormat) -> bool {
    matches!(
        format,
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
    )
}

/// Called before a resize or paint. If winit dispatches a second root event
/// inside the callback, drop the previous drawable before configuring or
/// acquiring another one. Other viewports must leave it alone.
pub(super) fn begin_frame(id: ViewportId, options: &RendererOptions) -> Option<Target> {
    if id != ViewportId::ROOT || options.depth_stencil_format.is_some() || options.msaa_samples > 1
    {
        return None;
    }
    let target = TARGET.get()?;
    FRAME.set(None);
    Some(target)
}

fn capacity([width, height]: [u32; 2], limit: u32) -> Option<[u32; 2]> {
    if width > limit || height > limit {
        return None;
    }
    Some([
        width.next_multiple_of(512).min(limit),
        height.next_multiple_of(128).min(limit),
    ])
}

/// ResizeBuffers waits for the present queue to drain. Grow the visual only
/// when necessary and leave the exact-size configure pending for release.
pub(super) fn reuse_visual(surface: &super::SurfaceState, device: &wgpu::Device) -> bool {
    let Some(mut config) = surface.surface.get_configuration() else {
        return false;
    };
    let size = [surface.width, surface.height];
    // The compositor may still hold the previous buffers when we wait for
    // this submission. Allow one more frame during the drag to avoid a
    // missed refresh on alternate resizes. Normal paints restore host tuning.
    if config.desired_maximum_frame_latency < 3 || config.width < size[0] || config.height < size[1]
    {
        let Some(extent) = capacity(size, device.limits().max_texture_dimension_2d) else {
            return false;
        };
        config.desired_maximum_frame_latency = config.desired_maximum_frame_latency.max(3);
        [config.width, config.height] = extent;
        surface.surface.configure(device, &config);
    }
    true
}

fn completed(device: &wgpu::Device, submission: wgpu::SubmissionIndex) -> bool {
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_millis(100)),
        })
        .is_ok_and(|status| status.wait_finished())
}

pub(super) fn defer(
    device: &wgpu::Device,
    submission: wgpu::SubmissionIndex,
    texture: wgpu::SurfaceTexture,
    size: [u32; 2],
) {
    // A submitted but unfinished frame can miss the compositor interval
    // that applies the new client rectangle, especially with window effects.
    if completed(device, submission) {
        FRAME.set(Some(Frame::Swapchain(SwapchainFrame { texture, size })));
    }
}

fn allocate(state: &RenderState, size: [u32; 2]) -> Option<Buffers> {
    let device = &state.device;
    let limits = device.limits();
    let [width, height] = capacity(size, limits.max_texture_dimension_2d)?;
    let bytes = u64::from(width) * u64::from(height) * 4;
    if bytes > limits.max_buffer_size
        || !(width * 4).is_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
    {
        return None;
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("resize frame"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: state.target_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("resize pixels"),
        size: bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    Some(Buffers { texture, buffer })
}

pub(super) fn render_bitmap(
    cache: &mut Option<Arc<Buffers>>,
    state: &RenderState,
    screen: &ScreenDescriptor,
    primitives: &[epaint::ClippedPrimitive],
    clear: [f32; 4],
    mut encoder: wgpu::CommandEncoder,
    user_commands: Vec<wgpu::CommandBuffer>,
) {
    let [width, height] = screen.size_in_pixels;
    // A nested draw must never submit work to a still-mapped buffer.
    if cache
        .as_mut()
        .and_then(Arc::get_mut)
        .is_none_or(|buffers| buffers.texture.width() < width || buffers.texture.height() < height)
    {
        *cache = allocate(state, screen.size_in_pixels).map(Arc::new);
    }
    let Some(buffers) = cache.as_ref() else {
        state.queue.submit(user_commands);
        return;
    };
    let Buffers { texture, buffer } = buffers.as_ref();
    {
        let view = texture.create_view(&Default::default());
        let [r, g, b, a] = clear.map(f64::from);
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        state
            .renderer
            .read()
            .render(&mut pass.forget_lifetime(), primitives, screen);
    }
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer,
            layout: wgpu::TexelCopyBufferLayout {
                bytes_per_row: Some(texture.width() * 4),
                ..Default::default()
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let submission = state
        .queue
        .submit(user_commands.into_iter().chain([encoder.finish()]));
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
    if completed(&state.device, submission) && matches!(rx.try_recv(), Ok(Ok(()))) {
        FRAME.set(Some(Frame::Bitmap(Bitmap {
            buffers: Arc::clone(buffers),
            size: [width, height],
        })));
    } else {
        *cache = None;
    }
}
