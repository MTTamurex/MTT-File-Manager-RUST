//! egui consumes each texture delta once, even when a surface can't be presented.
use crate::RenderState;
use epaint::{TextureId, textures::TexturesDelta};

pub(super) struct TextureUpdates<'a> {
    state: &'a RenderState,
    free: &'a [TextureId],
    submitted: bool,
}

impl<'a> TextureUpdates<'a> {
    pub fn upload(state: &'a RenderState, delta: &'a TexturesDelta) -> Self {
        let updates = Self {
            state,
            free: &delta.free,
            submitted: false,
        };
        if !delta.set.is_empty() {
            let mut renderer = state.renderer.write();
            for (id, image) in &delta.set {
                renderer.update_texture(&state.device, &state.queue, *id, image);
            }
        }
        updates
    }

    pub fn submitted(mut self) {
        self.submitted = true;
    }
}

impl Drop for TextureUpdates<'_> {
    fn drop(&mut self) {
        // Flush queued writes even if acquiring the drawable failed (egui#7928).
        if !self.submitted {
            self.state.queue.submit([]);
        }
        // Destroying a texture before submission invalidates commands using it.
        if !self.free.is_empty() {
            let mut renderer = self.state.renderer.write();
            for id in self.free {
                renderer.free_texture(id);
            }
        }
    }
}
