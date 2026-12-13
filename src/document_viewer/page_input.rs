use eframe::egui;

#[derive(Default)]
pub(crate) struct PageInput {
    text: String,
    edited: bool,
    pub(crate) has_focus: bool,
}

impl PageInput {
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        total: usize,
        current: usize,
    ) -> Option<usize> {
        if !self.edited {
            self.reset(current);
        }
        let font = egui::TextStyle::Body.resolve(ui.style());
        let digits = total.max(1).to_string().len();
        let digits_width = ui
            .painter()
            .layout_no_wrap("8".repeat(digits), font, egui::Color32::WHITE)
            .size()
            .x;
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.text)
                .desired_width(digits_width + 14.0)
                .horizontal_align(egui::Align::Center),
        );
        self.has_focus = response.has_focus();
        if response.changed() {
            self.text.retain(|ch| ch.is_ascii_digit());
            self.edited = self.text != (current + 1).to_string();
        }

        let lost_focus = response.lost_focus();
        let submitted =
            (self.has_focus || lost_focus) && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if self.has_focus && submitted {
            response.request_focus();
        }
        if lost_focus || submitted {
            return self.finish_edit(current, submitted);
        }
        None
    }

    pub(crate) fn reset(&mut self, current: usize) {
        self.text = (current + 1).to_string();
        self.edited = false;
    }

    fn finish_edit(&mut self, current: usize, submitted: bool) -> Option<usize> {
        let page = if self.edited || submitted {
            self.text
                .parse::<usize>()
                .ok()
                .map(|page| page.saturating_sub(1))
        } else {
            None
        };
        self.reset(current);
        page
    }
}

#[cfg(test)]
mod tests {
    use super::PageInput;

    #[test]
    fn blurring_an_unchanged_field_does_not_undo_scrolling() {
        let mut input = PageInput::default();
        input.reset(1);

        assert_eq!(input.finish_edit(5, false), None);
        assert_eq!(input.text, "6");
    }

    #[test]
    fn finishing_an_edit_navigates_once_to_the_typed_page() {
        let mut input = PageInput {
            text: "3".into(),
            edited: true,
            has_focus: true,
        };

        assert_eq!(input.finish_edit(5, false), Some(2));
        assert_eq!(input.finish_edit(2, false), None);
    }

    #[test]
    fn enter_can_explicitly_reopen_the_current_page() {
        let mut input = PageInput::default();
        input.reset(5);

        assert_eq!(input.finish_edit(5, true), Some(5));
    }
}
