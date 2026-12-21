# Local adapter lifetime patch

The File Manager enables `WgpuConfiguration::release_unused_adapters` for
DX12. Selection still sees all adapters. After renderer creation, only the
selected adapter stays in `RenderState::available_adapters`. A short-lived
thread drops the enumeration handles to keep driver teardown off the UI thread.
The option defaults to false for other clients, including viewers.

# Local opaque-root-swapchain patch

Upstream: egui-wgpu 0.35.0 (crates.io), source otherwise unchanged.

eframe decides once, from the root viewport's `transparent` flag, whether every
wgpu surface gets an alpha-capable `CompositeAlphaMode`. MTT needs independent
alpha for floating tab previews, Properties and optional window effects.

An alpha-composited root swapchain made DWM blend the whole main window every
frame. On an integrated GPU that halved the presentation rate while scrolling
(frames alternated between 16 and 33 ms; CPU work stayed at 2-4 ms per frame).
With an opaque root swapchain the same scenario ran at a steady 60 fps.

`Painter::install_surface` keeps the root opaque unless the app requests
premultiplied alpha through `RenderState::root_alpha`. A change to this flag
replaces the root surface before frame skipping: DXGI `ResizeBuffers` cannot
change the alpha mode. The device, renderer, textures, window and child surfaces
stay alive. Active effects at positive intensity share the same surface. Zero
intensity restores the opaque surface. Set `MTT_WGPU_ROOT_ALPHA=1` to force the
upstream behavior for comparison.

Surface recreation or acquisition can fail after egui has consumed texture
updates. `TextureUpdates` submits pending writes and frees retired textures
on those paths too. A lost surface retries at most once every 250 ms after
a failed attempt, using the latest size. If alpha support changes, the host
gets a repaint to synchronize native materials before the next present.

In-window menus and tooltips use egui's standard premultiplied alpha blending
over the existing frame, including opaque thumbnail pixels. Only the completed
window surface is composited over the Windows backdrop.

# Local identical-frame skip patch

Background bookkeeping (drive polling, memory maintenance, worker results)
wakes eframe for a UI pass even when nothing on screen changes. Upstream renders
and presents every such frame, which shows up as periodic GPU activity while the
app sits idle in the background, on both adapters when the render and display
GPUs differ.

`Painter::paint_and_update_textures` now hashes everything that determines a
surface's pixels (`src/frame_skip.rs`: size, pixels-per-point, clear color, clip
rects, texture ids, vertices and indices). When the hash matches the frame last
presented on that surface, no texture changed, no screenshot is requested, no
paint callback is present and the surface needs no reconfiguration, the frame
is skipped before any buffer upload, swapchain acquire or present. The
compositor keeps showing the last presented image. Any surface (re)configure or
acquire failure clears the stored hash, so the next frame always paints.
Texture changes invalidate every viewport before presentation, including
updates received by a closing window with no drawable. This covers partial
updates to shared textures whose ids and geometry remain unchanged.

DWM does not keep the presented image across every window-manager transition:
after minimize/restore an unpainted window shows nothing. The skip is therefore
opt-in (`winit::set_identical_frame_skip`) and each stored hash carries a global
present epoch. A host that enables the skip must call
`winit::invalidate_presented_frames` whenever the OS may need new pixels. MTT
enables it from the main window subclass, which invalidates on `WM_SIZE`,
`WM_SHOWWINDOW`, `WM_DISPLAYCHANGE`, `WM_DPICHANGED` and `WM_PAINT` with a real
update region. Viewer processes do not opt in and keep upstream behavior.

Set `MTT_WGPU_PRESENT_UNCHANGED=1` to restore the upstream behavior for
comparison.

# Local root present size record

The host cloaks its main window during startup and reveals it once a frame
exists at the final window size. Counting egui passes is not enough: a pass can
run before the swapchain is reconfigured to the new size, and with a copy-based
present (Vulkan on Intel, "Composed: Copy with GPU GDI") the screen keeps
showing the previous, smaller frame after the reveal.

`Painter::paint_and_update_textures` records the surface size of every frame
presented on the root viewport (`src/present_record.rs`), and
`winit::last_root_present_size` exposes it to the host.
