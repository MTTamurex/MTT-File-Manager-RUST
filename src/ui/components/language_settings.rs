//! Interface language row of the General page.

use crate::ui::components::settings_ui::{self, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

/// Available languages with their locale codes and display names
pub(super) const LANGUAGES: &[(&str, &str)] = &[
    ("pt-BR", "Português (Brasil)"),
    ("en", "English"),
    ("zh-CN", "简体中文"),
    ("ru", "Русский"),
    ("el", "Ελληνικά"),
];

pub fn render_language_row(ui: &mut egui::Ui) -> bool {
    let (changed, ()) = SettingRow::new(&t!("settings.language"))
        .icon(SettingsIcon::Languages)
        .description(&t!("settings.language_description"))
        .show_with_body(
            ui,
            |ui| {
                let current_locale = rust_i18n::locale();
                let current = LANGUAGES
                    .iter()
                    .find(|&&(code, _)| code == &*current_locale)
                    .map_or(LANGUAGES[0].1, |&(_, name)| name);
                let mut chosen = None;
                egui::ComboBox::from_id_salt("settings_language")
                    .popup_style(crate::ui::theme::stable_menu_rows.into())
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for &(code, name) in LANGUAGES {
                            if ui.selectable_label(name == current, name).clicked() {
                                chosen = Some(code);
                            }
                        }
                    });
                let chosen = chosen.filter(|code| *code != &*current_locale);
                if let Some(code) = chosen {
                    rust_i18n::set_locale(code);
                }
                chosen.is_some()
            },
            |ui| settings_ui::hint(ui, &t!("settings.language_apply_immediately")),
        );
    changed
}

#[cfg(test)]
mod tests {
    #[test]
    fn chinese_locale_is_embedded_and_translates() {
        assert_eq!(
            rust_i18n::t!("settings.appearance", locale = "zh-CN").as_ref(),
            "外观"
        );
        assert_eq!(
            rust_i18n::t!("settings.theme_system", locale = "zh-CN").as_ref(),
            "跟随系统"
        );
    }

    #[test]
    fn chinese_locale_translates_a_positional_argument() {
        assert_eq!(
            rust_i18n::t!("status_bar.item_many", locale = "zh-CN", count = 3).as_ref(),
            "3 个项目"
        );
    }

    #[test]
    fn russian_locale_is_embedded_and_translates() {
        assert_eq!(
            rust_i18n::t!("settings.appearance", locale = "ru").as_ref(),
            "Внешний вид"
        );
        assert_eq!(
            rust_i18n::t!("settings.theme_system", locale = "ru").as_ref(),
            "Системная"
        );
    }

    #[test]
    fn russian_locale_translates_a_positional_argument() {
        assert_eq!(
            rust_i18n::t!("status_bar.item_many", locale = "ru", count = 3).as_ref(),
            "Элементов: 3"
        );
    }

    #[test]
    fn greek_locale_is_embedded_and_translates() {
        assert_eq!(
            rust_i18n::t!("settings.appearance", locale = "el").as_ref(),
            "Εμφάνιση"
        );
        assert_eq!(
            rust_i18n::t!("settings.theme_system", locale = "el").as_ref(),
            "Σύστημα"
        );
    }

    #[test]
    fn greek_locale_translates_a_positional_argument() {
        assert_eq!(
            rust_i18n::t!("status_bar.item_many", locale = "el", count = 3).as_ref(),
            "3 στοιχεία"
        );
    }
}
