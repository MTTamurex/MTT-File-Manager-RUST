use super::{WgpuConfiguration, WgpuError, WgpuSetup, request_adapter};

pub(super) async fn open(
    config: &WgpuConfiguration,
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue, Vec<wgpu::Adapter>), WgpuError> {
    #[cfg(not(target_arch = "wasm32"))]
    if let WgpuSetup::CreateNew(setup) = &config.wgpu_setup
        && let (Some(candidates), Some(select)) = (
            config.native_adapter_candidates,
            &setup.native_adapter_selector,
        )
    {
        let mut last_error = WgpuError::CustomNativeAdapterSelectionError(
            "No native graphics adapters available".into(),
        );
        for candidate in candidates(instance) {
            let adapter = match select(std::slice::from_ref(&candidate), surface) {
                Ok(adapter) => adapter,
                Err(error) => {
                    last_error = WgpuError::CustomNativeAdapterSelectionError(error);
                    continue;
                }
            };
            let descriptor = (setup.device_descriptor)(&adapter);
            match adapter.request_device(&descriptor).await {
                Ok((device, queue)) => {
                    let available = vec![adapter.clone()];
                    return Ok((adapter, device, queue, available));
                }
                Err(error) => {
                    log::warn!("Device creation failed, trying the next adapter: {error}");
                    last_error = error.into();
                }
            }
        }
        return Err(last_error);
    }

    #[cfg(not(target_arch = "wasm32"))]
    let available = {
        let backends = match &config.wgpu_setup {
            WgpuSetup::CreateNew(setup) => setup.instance_descriptor.backends,
            WgpuSetup::Existing(_) => wgpu::Backends::all(),
        };
        instance.enumerate_adapters(backends).await
    };
    #[cfg(target_arch = "wasm32")]
    let available = Vec::new();

    match config.wgpu_setup.clone() {
        WgpuSetup::CreateNew(setup) => {
            let adapter = {
                #[cfg(target_arch = "wasm32")]
                {
                    request_adapter(instance, setup.power_preference, surface, &[]).await?
                }
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(select) = setup.native_adapter_selector {
                    select(&available, surface)
                        .map_err(WgpuError::CustomNativeAdapterSelectionError)?
                } else {
                    request_adapter(instance, setup.power_preference, surface, &available).await?
                }
            };
            let (device, queue) = {
                profiling::scope!("request_device");
                adapter
                    .request_device(&(setup.device_descriptor)(&adapter))
                    .await?
            };
            Ok((adapter, device, queue, available))
        }
        WgpuSetup::Existing(setup) => Ok((setup.adapter, setup.device, setup.queue, available)),
    }
}
