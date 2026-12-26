//! Main-window DX12 startup: rank cheap DXGI handles before opening devices.

use crate::infrastructure::windows::gpu_topology;
use eframe::wgpu::{self, hal::api::Dx12};
use windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_FLAG_SOFTWARE;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Priority {
    Display,
    Hardware,
    Software,
}

fn priority(software: bool, drives_display: bool) -> Priority {
    if software {
        Priority::Software
    } else if drives_display {
        Priority::Display
    } else {
        Priority::Hardware
    }
}

pub fn candidates(
    instance: &wgpu::Instance,
) -> Box<dyn Iterator<Item = wgpu::Adapter> + Send + '_> {
    // SAFETY: we only borrow the backend for the lifetime of this instance.
    let Some(dx12) = (unsafe { instance.as_hal::<Dx12>() }) else {
        return Box::new(std::iter::empty());
    };
    let monitor = gpu_topology::primary_monitor();
    let adapters = dx12.enumerate_adapters_by_key(|adapter| {
        let software = unsafe { adapter.GetDesc1() }
            .is_ok_and(|desc| desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0);
        priority(
            software,
            !software && gpu_topology::drives_monitor(adapter, monitor),
        )
    });
    Box::new(adapters.map(move |adapter| {
        // SAFETY: the iterator only yields adapters from this exact instance.
        unsafe { instance.create_adapter_from_hal::<Dx12>(adapter) }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_precedes_other_hardware_and_software_is_last() {
        assert!(priority(false, true) < priority(false, false));
        assert!(priority(false, false) < priority(true, false));
        assert_eq!(priority(true, true), Priority::Software);
    }

    #[test]
    #[ignore = "requires a working DX12 adapter"]
    fn retries_rejected_adapter_and_failed_device_then_stops() {
        use eframe::egui_wgpu::{RenderState, WgpuConfiguration, WgpuSetupCreateNew};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let mut setup = WgpuSetupCreateNew::without_display_handle();
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
        let attempts = Arc::new(AtomicUsize::new(0));
        let selection = attempts.clone();
        setup.native_adapter_selector = Some(Arc::new(move |adapters, surface| {
            assert_eq!(adapters.len(), 1);
            let required = match selection.fetch_add(1, Ordering::Relaxed) {
                0 => u32::MAX,
                _ => super::super::WGPU_REQUIRED_MAX_TEXTURE_DIMENSION_2D,
            };
            super::super::adapter_selector(required).unwrap()(adapters, surface)
        }));
        let devices = Arc::new(AtomicUsize::new(0));
        let requests = devices.clone();
        setup.device_descriptor = Arc::new(move |_| {
            let mut desc = wgpu::DeviceDescriptor::default();
            if requests.fetch_add(1, Ordering::Relaxed) == 0 {
                desc.required_limits.max_texture_dimension_2d = u32::MAX;
            }
            desc
        });
        let config = WgpuConfiguration {
            wgpu_setup: setup.into(),
            // Fresh handles let this exercise retries on a single-GPU machine.
            native_adapter_candidates: Some(|instance| {
                Box::new((0..4).map(move |index| {
                    assert!(index < 3, "probed another device after success");
                    candidates(instance).next().expect("DX12 adapter")
                }))
            }),
            ..Default::default()
        };
        let instance = pollster::block_on(config.wgpu_setup.new_instance());
        let state = pollster::block_on(RenderState::create(
            &config,
            &instance,
            None,
            Default::default(),
        ))
        .unwrap();
        assert_eq!(attempts.load(Ordering::Relaxed), 3);
        assert_eq!(devices.load(Ordering::Relaxed), 2);
        assert_eq!(state.available_adapters.len(), 1);
    }
}
