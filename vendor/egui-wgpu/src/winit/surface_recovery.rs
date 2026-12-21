//! Replace a lost surface or change the DXGI alpha mode before frame skipping.
use super::{Painter, root_alpha_requested};
use egui::ViewportId;
use std::{sync::Arc, time::Duration};
use web_time::Instant;
use winit::window::Window;

impl Painter {
    /// A false result skips presentation only. Texture deltas still belong to
    /// the shared renderer, including textures used by other viewports.
    pub(super) fn prepare_surface(&mut self, id: ViewportId, window: &Arc<Window>) -> bool {
        let (Some(old), Some(state)) = (self.surfaces.get_mut(&id), &self.render_state) else {
            return false;
        };
        if old.width == 0 || old.height == 0 {
            return false;
        }
        let supported = id == ViewportId::ROOT && state.root_alpha.supported();
        if let Some(deadline) = old.recreate_at {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                self.context.request_repaint_after_for(remaining, id);
                return false;
            }
        } else {
            // ResizeBuffers cannot change AlphaMode. Only the root switches;
            // child surfaces keep their independent transparent backbuffers.
            let translucent = old.alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied;
            if !supported || root_alpha_requested() || state.root_alpha.enabled() == translucent {
                return true;
            }
        }

        let surface = match self.instance.create_surface(Arc::clone(window)) {
            Ok(surface) => surface,
            Err(err) if old.recreate_at.is_some() => {
                log::error!("Failed to recreate surface for {id:?}: {err}");
                let delay = Duration::from_millis(250);
                old.recreate_at = Some(Instant::now() + delay);
                self.context.request_repaint_after_for(delay, id);
                return false;
            }
            Err(err) => {
                // The old surface is still usable with an opaque UI.
                log::warn!("Failed to switch root composition: {err}");
                state.root_alpha.set_supported(false);
                self.context.request_repaint_of(id);
                return false;
            }
        };
        let (width, height, resizing) = (old.width, old.height, old.resizing);
        // Release the old DirectComposition target before binding the new one.
        self.surfaces.remove(&id);
        self.install_surface(surface, id, width, height, resizing);
        if id == ViewportId::ROOT
            && self
                .render_state
                .as_ref()
                .is_some_and(|state| state.root_alpha.supported() != supported)
        {
            // The UI was painted for different capabilities. Let the host
            // resync DWM and its dependent viewports before presenting.
            self.context.request_repaint_of(id);
            return false;
        }
        true
    }
}
