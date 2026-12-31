# Lazy DX12 adapter enumeration

Source: `wgpu-hal` 29.0.4 from crates.io, excluding examples and packaging metadata.
The local change in `src/dx12/instance.rs` lets the main window sort DXGI
handles before `Adapter::expose` creates each D3D12 device. The iterator uses
the upstream adapter exclusions, device factory and capability checks. Standard
enumeration still collects all adapters in DXGI order.

# DX12 frame latency after resizing

The manager temporarily raises the frame latency to three during a drag.
DXGI signals the extra slots on an increase and leaves them available when
the limit drops. Repeated drags could therefore queue more frames on the next
scroll. When wgpu manages the waitable object, `src/dx12/mod.rs` keeps a slot
reserved until `Present` so replacing a deferred frame reuses that slot.
After `ResizeBuffers`, a lower limit retires the unused reservation first
and consumes any remaining excess with zero-timeout waits.
