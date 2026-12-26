# Lazy DX12 adapter enumeration

Source: `wgpu-hal` 29.0.4 from crates.io, excluding examples and packaging metadata.
The local change in `src/dx12/instance.rs` lets the main window sort DXGI
handles before `Adapter::expose` creates each D3D12 device. The iterator uses
the upstream adapter exclusions, device factory and capability checks. Standard
enumeration still collects all adapters in DXGI order.
