//! A claimed request must release its UI marker exactly once, even if the
//! worker panics before delivery or during the subsequent disk-cache write.
use super::{egui, IOPriority, Sender, ThumbnailData};
use crate::workers::thumbnail::{ThumbnailLoadId, ThumbnailWorkerResult};
use std::path::Path;

pub(super) struct ThumbnailReply<'a> {
    pending: Option<&'a Sender<ThumbnailWorkerResult>>,
    load_id: Option<ThumbnailLoadId>,
}

impl<'a> ThumbnailReply<'a> {
    pub(super) fn new(
        sender: &'a Sender<ThumbnailWorkerResult>,
        load_id: Option<ThumbnailLoadId>,
    ) -> Self {
        Self {
            pending: Some(sender),
            load_id,
        }
    }

    pub(super) fn send(&mut self, data: ThumbnailData) {
        if let Some(sender) = self.pending.take() {
            // The bounded channel supplies backpressure. Dropping a result on
            // a full channel would strand the UI's loading marker.
            let _ = sender.send(ThumbnailWorkerResult {
                load_id: self.load_id,
                data,
            });
        }
    }

    pub(super) fn cancel(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        generation: usize,
        request_epoch: u64,
        priority: IOPriority,
    ) {
        if self.pending.is_none() {
            return;
        }
        self.send(ThumbnailData {
            path: path.to_owned(),
            image_data: Default::default(),
            width: 0,
            height: 0,
            requested_bucket: 0,
            generation,
            request_epoch,
            priority,
            not_found: false,
            premultiplied: false,
        });
        ctx.request_repaint();
    }
}

#[test]
fn recovery_releases_unanswered_requests_without_cancelling_delivered_pixels() {
    let ctx = egui::Context::default();
    let path = Path::new("image.png");
    let priority = IOPriority::Interactive;
    for delivered in [false, true] {
        let (tx, rx) = crossbeam_channel::unbounded();
        let id = ThumbnailLoadId::new(42);
        let mut reply = ThumbnailReply::new(&tx, id);
        if delivered {
            reply.send(ThumbnailData {
                path: path.to_owned(),
                image_data: vec![255; 4].into(),
                width: 1,
                height: 1,
                requested_bucket: 512,
                generation: 7,
                request_epoch: 2,
                priority,
                not_found: false,
                premultiplied: true,
            });
        }
        reply.cancel(&ctx, path, 7, 2, priority);
        let result = rx.try_recv().unwrap();
        assert!(rx.is_empty());
        assert_eq!(result.load_id, id);
        let result = result.data;
        assert_eq!(result.path, path);
        assert_eq!((result.generation, result.request_epoch), (7, 2));
        assert_eq!(result.image_data.is_empty(), !delivered);
        assert!(!result.not_found);
    }
}
