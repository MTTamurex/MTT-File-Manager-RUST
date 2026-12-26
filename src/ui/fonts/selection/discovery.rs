use super::{egui, mpsc, Arc, Catalog};

pub(super) enum Discovery {
    Idle,
    Loading(mpsc::Receiver<Catalog>),
    Ready(Arc<Catalog>),
}

impl Discovery {
    /// The font picker already displays a spinner until a snapshot is ready.
    pub(super) fn get_or_start(&mut self, ctx: &egui::Context) -> Option<Arc<Catalog>> {
        match self {
            Self::Ready(catalog) => return Some(Arc::clone(catalog)),
            Self::Idle => {
                let (tx, rx) = mpsc::channel();
                let repaint = ctx.clone();
                let worker = std::thread::Builder::new()
                    .name("ui-font-catalog".into())
                    .spawn(move || {
                        let _ = tx.send(Catalog::discover());
                        repaint.request_repaint();
                    });
                if worker.is_ok() {
                    *self = Self::Loading(rx);
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    return None;
                }
            }
            Self::Loading(rx) => match rx.try_recv() {
                Ok(catalog) => {
                    let catalog = Arc::new(catalog);
                    *self = Self::Ready(Arc::clone(&catalog));
                    return Some(catalog);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    return None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            },
        }
        log::warn!("[FONTS] Font discovery failed; keeping the default family available");
        let catalog = Arc::new(Catalog::from_database(fontdb::Database::new()));
        *self = Self::Ready(Arc::clone(&catalog));
        Some(catalog)
    }
}
