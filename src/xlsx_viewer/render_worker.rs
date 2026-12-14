use std::path::PathBuf;

use crossbeam_channel::{bounded, Receiver, Sender};
use eframe::egui;

use super::renderer::{OpenedWorkbook, XlsxRenderer, XlsxSearchMatch, XlsxViewportTile};
use super::viewer_app::RenderKey;

pub(super) enum WorkerEvent {
    Opened(OpenedWorkbook),
    SheetSelectionCompleted {
        generation: u64,
        result: Result<betteroffice_xlsx::SheetInfo, String>,
    },
    Rendered {
        generation: u64,
        key: RenderKey,
        geometry: betteroffice_xlsx::GridGeometry,
        pixels: Vec<XlsxViewportTile>,
    },
    RenderFailed {
        generation: u64,
        key: RenderKey,
        error: String,
    },
    SearchCompleted {
        generation: u64,
        query: String,
        matches: Vec<XlsxSearchMatch>,
    },
    RangeSelected {
        generation: u64,
        sheet_index: usize,
        result: Result<super::cell_selection::CellSelection, String>,
    },
    Failed(String),
}

enum WorkerRequest {
    SelectSheet {
        generation: u64,
        sheet_index: usize,
    },
    Render {
        generation: u64,
        key: RenderKey,
    },
    Search {
        generation: u64,
        query: String,
    },
    SelectRange {
        generation: u64,
        sheet_index: usize,
        start: (f32, f32),
        end: (f32, f32),
    },
}

pub(super) struct XlsxRenderWorker {
    request_tx: Sender<WorkerRequest>,
    event_rx: Receiver<WorkerEvent>,
}

impl XlsxRenderWorker {
    pub fn spawn(path: PathBuf) -> impl FnOnce(egui::Context) -> Self {
        let (request_tx, request_rx) = bounded(8);
        let (event_tx, event_rx) = bounded(1);
        let (context_tx, context_rx) = bounded(1);

        std::thread::Builder::new()
            .name("xlsx-render".to_owned())
            .spawn(move || worker_loop(path, request_rx, event_tx, context_rx))
            .expect("spawn XLSX render worker");

        move |ctx| {
            let _ = context_tx.send(ctx);
            Self {
                request_tx,
                event_rx,
            }
        }
    }

    pub fn request_sheet(&self, generation: u64, sheet_index: usize) -> bool {
        self.request_tx
            .try_send(WorkerRequest::SelectSheet {
                generation,
                sheet_index,
            })
            .is_ok()
    }

    pub fn request_render(&self, generation: u64, key: RenderKey) -> bool {
        self.request_tx
            .try_send(WorkerRequest::Render { generation, key })
            .is_ok()
    }

    pub fn request_search(&self, generation: u64, query: String) -> bool {
        self.request_tx
            .try_send(WorkerRequest::Search { generation, query })
            .is_ok()
    }

    pub fn request_range_selection(
        &self,
        generation: u64,
        sheet_index: usize,
        start: (f32, f32),
        end: (f32, f32),
    ) -> bool {
        self.request_tx
            .try_send(WorkerRequest::SelectRange {
                generation,
                sheet_index,
                start,
                end,
            })
            .is_ok()
    }

    pub fn drain_events(&self) -> Vec<WorkerEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.event_rx.try_recv() {
            events.push(event);
        }
        events
    }

    pub fn has_pending_results(&self) -> bool {
        !self.event_rx.is_empty()
    }
}

fn worker_loop(
    path: PathBuf,
    request_rx: Receiver<WorkerRequest>,
    event_tx: Sender<WorkerEvent>,
    context_rx: Receiver<egui::Context>,
) {
    // Parse while the native window and graphics backend are starting.
    let result = XlsxRenderer::open(&path);
    let Ok(repaint) = context_rx.recv() else {
        return;
    };
    let (mut renderer, opened) = match result {
        Ok(result) => result,
        Err(error) => {
            let _ = event_tx.send(WorkerEvent::Failed(error));
            repaint.request_repaint();
            return;
        }
    };

    if event_tx.send(WorkerEvent::Opened(opened)).is_err() {
        return;
    }
    repaint.request_repaint();

    while let Ok(request) = request_rx.recv() {
        let event = match request {
            WorkerRequest::SelectSheet {
                generation,
                sheet_index,
            } => WorkerEvent::SheetSelectionCompleted {
                generation,
                result: renderer.select_sheet(sheet_index),
            },
            WorkerRequest::Render { generation, key } => {
                let result = renderer.render_viewport(key.sheet_index, key.viewport);
                match result {
                    Ok((geometry, pixels)) => WorkerEvent::Rendered {
                        generation,
                        key,
                        geometry,
                        pixels,
                    },
                    Err(error) => WorkerEvent::RenderFailed {
                        generation,
                        key,
                        error,
                    },
                }
            }
            WorkerRequest::Search { generation, query } => WorkerEvent::SearchCompleted {
                generation,
                matches: renderer.search(&query),
                query,
            },
            WorkerRequest::SelectRange {
                generation,
                sheet_index,
                start,
                end,
            } => WorkerEvent::RangeSelected {
                generation,
                sheet_index,
                result: super::cell_selection::select_range(
                    &renderer.workbook,
                    sheet_index,
                    start,
                    end,
                ),
            },
        };
        if event_tx.send(event).is_err() {
            break;
        }
        repaint.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::{WorkerEvent, XlsxRenderWorker};
    use crossbeam_channel::bounded;

    #[test]
    fn reports_events_waiting_for_the_ui() {
        let (request_tx, _) = bounded(1);
        let (event_tx, event_rx) = bounded(1);
        let worker = XlsxRenderWorker {
            request_tx,
            event_rx,
        };
        assert!(!worker.has_pending_results());
        assert!(event_tx.send(WorkerEvent::Failed(String::new())).is_ok());
        assert!(worker.has_pending_results());
    }
}
