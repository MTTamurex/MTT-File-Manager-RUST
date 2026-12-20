use super::TextViewerApp;
use eframe::egui;

impl eframe::App for TextViewerApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        // End the pre-jump gesture before egui combines its remaining
        // movement with a new wheel event, possibly in the other direction.
        if std::mem::take(&mut self.markdown_document.cancel_wheel_momentum) {
            input.events.insert(
                0,
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    phase: egui::TouchPhase::Cancel,
                    delta: egui::Vec2::ZERO,
                    modifiers: egui::Modifiers::NONE,
                },
            );
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if crate::viewer_runtime::poll_viewer_fonts(ctx) {
            self.markdown_document.invalidate_after_font_change(ctx);
        }
        self.run_idle_working_set_trim(ctx);

        if self.dark_mode.take().is_some() {
            crate::ui::theme::apply_viewer_visuals(ctx, crate::viewer_runtime::saved_theme_mode());

            use raw_window_handle::HasWindowHandle;
            if let Ok(handle) = frame.window_handle() {
                if let raw_window_handle::RawWindowHandle::Win32(handle) = handle.as_raw() {
                    let hwnd = windows::Win32::Foundation::HWND(handle.hwnd.get() as _);
                    self.native_hwnd = Some(handle.hwnd.get());
                    crate::infrastructure::windows::center_window_on_primary_monitor(hwnd);
                    crate::ui::theme::apply_native_title_bar(ctx, hwnd);
                }
            }

            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx_owned = ui.ctx().clone();
        let ctx = &ctx_owned;
        if let Some(mode) =
            crate::viewer_runtime::poll_saved_theme_change(ctx, &mut self.last_theme_poll)
        {
            crate::ui::theme::apply_viewer_visuals(ctx, mode);
            if let Some(raw) = self.native_hwnd {
                crate::ui::theme::apply_native_title_bar(
                    ctx,
                    windows::Win32::Foundation::HWND(raw as *mut _),
                );
            }
        }
        crate::viewer_runtime::schedule_saved_theme_poll(ctx, self.last_theme_poll);
        ui.set_style(ctx.global_style());
        self.syntax_highlighting.update(
            ctx,
            &self.file_path,
            std::sync::Arc::clone(&self.content),
            self.is_markdown,
            ui.visuals().dark_mode,
        );
        self.syntax_highlighting.poll(ctx);
        self.handle_search_shortcuts(ctx);
        self.handle_keyboard(ctx);

        let goto_button = self.show_toolbar(ui);
        self.show_status_bar(ui);

        let reading_area = egui::CentralPanel::default().show(ui, |ui| {
            self.show_content(ui);
        });
        let reading_area = reading_area.response.rect;
        self.show_search_panel(ctx, reading_area);
        self.show_goto_panel(ctx, reading_area, goto_button);
    }
}
