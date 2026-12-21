//! One background per egui context. Properties shares the root's textures;
//! a standalone viewer owns its own textures and reads the same preference.
use super::{state, Applied, Effect, WindowAppearance};
use crate::domain::window_effects::{BackgroundSource, ImageFit, WindowBackground};
use crossbeam_channel::{bounded, Receiver, TryRecvError};
use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions};
use std::sync::Arc;

mod decode;
mod render;
#[cfg(test)]
pub(super) mod tests;
pub(super) use render::paint;
pub(crate) use render::{tray_image, TrayImage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageStatus {
    Empty,
    Loading,
    Failed,
    TooLarge,
    Ready { fit: ImageFit, blur: u8 },
}

pub(crate) fn image_status(ctx: &egui::Context) -> Option<ImageStatus> {
    state(ctx, egui::ViewportId::ROOT).image
}

#[derive(Clone)]
struct Level {
    texture: TextureHandle,
    preview: Arc<ColorImage>,
}

#[derive(Clone)]
struct Textures {
    levels: Vec<Level>,
    matte: Option<Color32>,
}

// The upper level in a crossfade must be opaque. Otherwise the lower image
// shows through twice in partially transparent areas as the slider moves.
fn over_theme(image: &Arc<ColorImage>, matte: Option<Color32>) -> Arc<ColorImage> {
    let Some(base) = matte else {
        return image.clone();
    };
    Arc::new(ColorImage::new(
        image.size,
        image
            .pixels
            .iter()
            .map(|&color| base.blend(color))
            .collect(),
    ))
}

impl Textures {
    fn upload(ctx: &egui::Context, decoded: decode::Decoded) -> Self {
        let matte = decoded
            .preview
            .pixels
            .iter()
            .any(|p| !p.is_opaque())
            .then(|| render::base(ctx));
        let mut levels = vec![Level {
            texture: ctx.load_texture("background", decoded.sharp, TextureOptions::LINEAR),
            preview: decoded.preview,
        }];
        levels.extend(decoded.blurred.into_iter().map(|preview| Level {
            texture: ctx.load_texture(
                "background_blur",
                over_theme(&preview, matte),
                TextureOptions::LINEAR,
            ),
            preview,
        }));
        Self { levels, matte }
    }

    // Only the small blurred levels of images with alpha depend on the
    // palette. The original stays transparent above the opaque theme fill.
    fn update_theme(&mut self, ctx: &egui::Context) {
        self.matte = Some(render::base(ctx));
        for level in &mut self.levels[1..] {
            level.texture.set(
                over_theme(&level.preview, self.matte),
                TextureOptions::LINEAR,
            );
        }
    }
}

#[derive(Clone)]
enum Load {
    Pending(Receiver<Result<decode::Decoded, decode::Failure>>),
    Ready(Arc<Textures>),
    Failed(decode::Failure),
}

impl Load {
    fn status(&self, bg: &WindowBackground) -> ImageStatus {
        match self {
            Self::Pending(_) => ImageStatus::Loading,
            Self::Ready(_) => ImageStatus::Ready {
                fit: bg.fit,
                blur: bg.blur,
            },
            Self::Failed(decode::Failure::Unavailable) => ImageStatus::Failed,
            Self::Failed(decode::Failure::TooLarge) => ImageStatus::TooLarge,
        }
    }
}

#[derive(Clone)]
struct Cache {
    path: Arc<str>,
    revision: u64,
    load: Load,
}

impl Cache {
    fn matches(&self, bg: &WindowBackground) -> bool {
        self.revision == bg.revision && self.path.as_ref() == bg.path
    }
}

fn cache_id() -> egui::Id {
    egui::Id::new("window_background_image")
}

fn cache(ctx: &egui::Context) -> Option<Cache> {
    ctx.data(|data| data.get_temp(cache_id()))
}

pub(super) fn release(ctx: &egui::Context) {
    if cache(ctx).is_some() {
        ctx.data_mut(|data| data.remove::<Cache>(cache_id()));
    }
}

// This marker outlives a discarded receiver. The next root frame after the
// worker finishes starts only the latest selection, even across source changes.
#[derive(Clone)]
struct Decoding;

fn start(ctx: &egui::Context, path: Arc<str>) -> Load {
    let (sender, receiver) = bounded(1);
    let limit = ctx.input(|i| i.max_texture_side);
    ctx.data_mut(|data| data.insert_temp(cache_id(), Decoding));
    let repaint = ctx.clone();
    let result = std::thread::Builder::new()
        .name("window-background".into())
        .spawn(move || {
            let decoded = std::panic::catch_unwind(|| decode::load(&path, limit))
                .unwrap_or(Err(decode::Failure::Unavailable));
            repaint.data_mut(|data| data.remove::<Decoding>(cache_id()));
            let _ = sender.send(decoded);
            repaint.request_repaint_of(egui::ViewportId::ROOT);
        });
    if result.is_ok() {
        Load::Pending(receiver)
    } else {
        ctx.data_mut(|data| data.remove::<Decoding>(cache_id()));
        Load::Failed(decode::Failure::Unavailable)
    }
}

pub(super) fn selection<'a>(
    ctx: &egui::Context,
    prefs: &'a WindowAppearance,
) -> Option<&'a WindowBackground> {
    let bg = &prefs.background;
    if bg.source != BackgroundSource::Image || prefs.effect.kind == Effect::Off {
        release(ctx);
        return None;
    }
    // Dragging through zero may keep the same image, never a replaced one.
    if prefs.effect.intensity == 0 && cache(ctx).is_some_and(|entry| !entry.matches(bg)) {
        release(ctx);
    }
    Some(bg)
}

pub(super) fn prepare(ctx: &egui::Context, bg: &WindowBackground, intensity: u8) -> ImageStatus {
    if intensity == 0 {
        return ImageStatus::Empty;
    }
    if bg.path.is_empty() {
        release(ctx);
        return ImageStatus::Empty;
    }
    let (path, load) = match cache(ctx).filter(|entry| entry.matches(bg)) {
        None => {
            release(ctx);
            if ctx.data(|data| data.get_temp::<Decoding>(cache_id()).is_some()) {
                return ImageStatus::Loading;
            }
            let path = Arc::<str>::from(bg.path.as_str());
            (path.clone(), start(ctx, path))
        }
        Some(Cache {
            path,
            load: Load::Pending(receiver),
            ..
        }) => {
            let load = match receiver.try_recv() {
                Err(TryRecvError::Empty) => return ImageStatus::Loading,
                Ok(Ok(image)) => Load::Ready(Arc::new(Textures::upload(ctx, image))),
                Ok(Err(reason)) => Load::Failed(reason),
                Err(TryRecvError::Disconnected) => Load::Failed(decode::Failure::Unavailable),
            };
            (path, load)
        }
        Some(Cache {
            path,
            load: Load::Ready(mut textures),
            ..
        }) if textures
            .matte
            .is_some_and(|color| color != render::base(ctx)) =>
        {
            Arc::make_mut(&mut textures).update_theme(ctx);
            (path, Load::Ready(textures))
        }
        Some(entry) => return entry.load.status(bg),
    };
    let status = load.status(bg);
    ctx.data_mut(|data| {
        data.insert_temp(
            cache_id(),
            Cache {
                path,
                revision: bg.revision,
                load,
            },
        )
    });
    status
}
