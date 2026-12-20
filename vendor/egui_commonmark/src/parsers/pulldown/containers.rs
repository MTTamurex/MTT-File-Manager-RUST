// Container layout from egui_commonmark 0.24.0 with local quote and item handling.
use super::*;

// A list inside a quote belongs to the quote, even when that quote is
// itself inside a list item. Leave the boundary for the enclosing layout.
fn container_events<'e>(
    events: &mut Peekable<impl Iterator<Item = EventIteratorItem<'e>>>,
    boundary: impl Fn(&Event<'e>) -> bool,
) -> Vec<(Event<'e>, Range<usize>)> {
    let mut depth = 0usize;
    let mut collected = Vec::new();
    while let Some((_, (event, span))) =
        events.next_if(|(_, (event, _))| depth != 0 || !boundary(event))
    {
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        collected.push((event, span));
    }
    collected
}

impl CommonMarkViewerInternal {
    pub(super) fn wrap_item<'e>(
        &mut self,
        events: &mut Peekable<impl Iterator<Item = EventIteratorItem<'e>>>,
        max_width: f32,
        cache: &mut CommonMarkCache,
        options: &CommonMarkOptions,
        ui: &mut Ui,
    ) {
        let Some(end) = self.item_end.take() else {
            return;
        };
        let item_events = container_events(events, |event| {
            matches!(event, Event::End(tag) if *tag == end)
                || (end == TagEnd::Item && matches!(event, Event::Start(Tag::List(_))))
        });

        // Lists in a quote, definition or footnote have their own markers
        // and indentation, independent of any surrounding list.
        let outer_list = std::mem::take(&mut self.list);
        // Render the first block beside its marker. Tight lists can omit
        // paragraph tags, so preceding blocks must still end their own line.
        let outer_line = std::mem::take(&mut self.line);
        self.line.should_start_newline = false;
        ui.horizontal_wrapped(|ui| {
            let mut inner = item_events.into_iter().enumerate().peekable();
            while let Some((index, (event, span))) = inner.next() {
                self.line.should_end_newline_forced = inner.peek().is_some();
                self.process_event(ui, &mut inner, event, span, cache, options, max_width);
                if index == 0 {
                    self.line.should_not_start_newline_forced = false;
                    self.line.should_start_newline = !self.list.is_inside_a_list();
                }
            }
        });
        self.line = outer_line;
        self.list = outer_list;
    }

    pub(super) fn blockquote<'e>(
        &mut self,
        events: &mut Peekable<impl Iterator<Item = EventIteratorItem<'e>>>,
        max_width: f32,
        cache: &mut CommonMarkCache,
        options: &CommonMarkOptions,
        ui: &mut Ui,
    ) {
        if !std::mem::take(&mut self.is_blockquote) || self.inside_quote {
            return;
        }
        let mut collected = container_events(events, |event| {
            matches!(event, Event::End(TagEnd::BlockQuote(_)))
        });
        if let Some((_, closing)) = events.next() {
            collected.push(closing);
        }

        self.line.try_insert_start(ui);
        self.line.should_not_start_newline_forced = false;
        let alert = crate::alert_prefix::take_alert(&options.alerts, &mut collected);
        self.inside_quote = true;
        self.text_style.quote = alert.is_none();
        let render = |ui: &mut Ui| {
            // Keep the single quote frame, but consume tables and lists
            // with the local iterator so they cannot eat following blocks.
            let mut inner = collected.into_iter().enumerate().peekable();
            while let Some((_, (event, span))) = inner.next() {
                self.process_event(ui, &mut inner, event, span, cache, options, max_width);
            }
        };
        if let Some(alert) = alert {
            egui_commonmark_backend::alert_ui(alert, ui, render);
        } else {
            blockquote(ui, ui.visuals().weak_text_color(), render);
        }
        self.text_style.quote = false;
        self.inside_quote = false;
        if events.peek().is_none() {
            self.line.should_end_newline_forced = false;
        }
        self.line.try_insert_end(ui);
    }

    pub(super) fn table<'e>(
        &mut self,
        events: &mut Peekable<impl Iterator<Item = EventIteratorItem<'e>>>,
        cache: &mut CommonMarkCache,
        options: &CommonMarkOptions,
        ui: &mut Ui,
        max_width: f32,
    ) {
        if self.is_table {
            self.line.try_insert_start(ui);

            let id = ui.id().with("_table").with(self.curr_table);
            self.curr_table += 1;

            egui::Frame::group(ui.style()).show(ui, |ui| {
                let Table { header, rows } = parse_table(events);

                egui::Grid::new(id).striped(true).show(ui, |ui| {
                    for col in header {
                        ui.horizontal(|ui| {
                            for (e, src_span) in col {
                                let tmp_start =
                                    std::mem::replace(&mut self.line.should_start_newline, false);
                                let tmp_end =
                                    std::mem::replace(&mut self.line.should_end_newline, false);
                                self.event(ui, e, src_span, cache, options, max_width);
                                self.line.should_start_newline = tmp_start;
                                self.line.should_end_newline = tmp_end;
                            }
                        });
                    }

                    ui.end_row();

                    for row in rows {
                        for col in row {
                            ui.horizontal(|ui| {
                                for (e, src_span) in col {
                                    let tmp_start = std::mem::replace(
                                        &mut self.line.should_start_newline,
                                        false,
                                    );
                                    let tmp_end =
                                        std::mem::replace(&mut self.line.should_end_newline, false);
                                    self.event(ui, e, src_span, cache, options, max_width);
                                    self.line.should_start_newline = tmp_start;
                                    self.line.should_end_newline = tmp_end;
                                }
                            });
                        }

                        ui.end_row();
                    }
                });
            });

            self.is_table = false;
            if events.peek().is_none() {
                self.line.should_end_newline_forced = false;
            }

            self.line.try_insert_end(ui);
        }
    }
}
