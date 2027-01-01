use super::*;
use crate::app::shortcuts::ShortcutBinding;
use eframe::egui;

#[test]
fn every_page_has_unambiguous_localized_targets_and_search_terms() {
    for &(locale, _) in LANGUAGES {
        let translated = |key: &str| {
            let value = t!(key, locale = locale);
            assert!(!value.is_empty() && value != key, "{locale}: {key}");
        };
        for key in [
            "settings.search_hint",
            "settings.search_results",
            "search.clear_query",
            "search.no_results",
        ] {
            translated(key);
        }
        let entries = entries(locale, &ShortcutBindings::default(), false);
        for (section_key, _, section) in ENTRIES {
            translated(section_key);
            let mut titles = std::collections::HashSet::new();
            for entry in entries.iter().filter(|e| e.destination.section == section) {
                translated(entry.destination.key);
                assert!(
                    titles.insert(&entry.title),
                    "{locale}: {section:?} / {}",
                    entry.title
                );
            }
            assert!(!titles.is_empty(), "{section:?}");
            for &(group, rows) in catalog::groups(section) {
                if !group.is_empty() {
                    translated(group);
                }
                for &(key, terms) in rows {
                    for term in terms {
                        translated(term);
                    }
                    for &(_, child_terms) in catalog::children(key) {
                        for term in child_terms {
                            translated(term);
                        }
                    }
                }
            }
        }
        assert_eq!(
            entries.iter().any(|e| e.destination.key == "updates.check"),
            cfg!(feature = "online-updates")
        );
    }
}

#[test]
fn matches_title_group_category_description_and_nested_choices_in_any_order() {
    let mut results = Results::default();
    let shortcuts = ShortcutBindings::default();
    for (locale, query, key) in [
        ("pt-BR", "  icones   APARENCIA  ", "settings.icon_pack"),
        (
            "pt-BR",
            "copia   recortados",
            "settings.highlight_copied_cut_items",
        ),
        ("pt-BR", "NAVEGACAO  rar", "settings.archive_open_mode"),
        ("pt-BR", "RAR", "settings.archive_open_mode"),
        ("pt-BR", "operacoes aspas", "settings.copy_path_quotes"),
        (
            "pt-BR",
            "operacoes copiar barras",
            "settings.copy_path_forward_slashes",
        ),
        ("pt-BR", "escala da interface", "settings.interface_scale"),
        ("pt-BR", "escala", "settings.interface_scale"),
        ("pt-BR", "barra integrada", "settings.command_bar_layout"),
        (
            "en",
            "traditional command bar",
            "settings.command_bar_layout",
        ),
        ("pt-BR", "diagnostico", "settings.diagnostics_enable"),
        ("en", "interface scale", "settings.interface_scale"),
        (
            "pt-BR",
            "mover aba nova janela",
            "settings.allow_multiple_instances",
        ),
        ("pt-BR", "graficos   dedicada", "settings.video_gpu_title"),
        ("pt-BR", "tema escuro", "settings.themes"),
        ("pt-BR", "galeria", "settings.grid_layout"),
        ("pt-BR", "densidade compacta", "settings.grid_layout"),
        ("pt-BR", "quadrada", "settings.grid_layout"),
        ("en", "gallery layout", "settings.grid_layout"),
        ("en", "square thumbnails", "settings.grid_layout"),
        ("pt-BR", "icones espessura", "settings.icon_weight"),
        ("pt-BR", "icones botoes menus", "settings.icon_area_buttons"),
        ("pt-BR", "cores codigo", "disk_analysis.category_code"),
        ("pt-BR", "borda selecao", "settings.item_border_selected"),
        ("pt-BR", "borda mouse", "settings.item_border_hover"),
        ("pt-BR", "mica alt", "settings.window_effects"),
        ("pt-BR", "desfoque", "settings.window_background_blur"),
        ("pt-BR", "politica de conflito", "organizer.conflict_policy"),
        ("pt-BR", "pasta de conflito", "organizer.conflict_folder"),
        ("pt-BR", "incluir subpastas", "tags.auto_section"),
        ("en", "portugues", "settings.language"),
        ("en", "YYYY-MM-DD", "settings.date_format"),
        ("en", "OpenGL", "settings.backend_title"),
        ("en", "SSD", "settings.group_drives"),
        ("ru", "ЯЗЫК", "settings.language"),
        ("el", "γλωσσα", "settings.language"),
        ("zh-CN", "语言", "settings.language"),
    ] {
        assert!(results.update(query, locale, &shortcuts, false));
        assert_eq!(
            results.iter().next().map(|e| e.destination.key),
            Some(key),
            "{query}"
        );
        assert!(!results.update(query, locale, &shortcuts, false));
    }
    for query in ["   ", "GPU nonexistent-term", "\u{301}", "\u{301} \u{301}"] {
        results.update(query, "en", &shortcuts, false);
        assert_eq!(results.iter().len(), 0);
    }
}

#[test]
fn moved_settings_have_a_single_destination_in_their_current_group() {
    use SettingsSection::{Appearance, FileBrowsing, FileOperations};
    for &(locale, _) in LANGUAGES {
        let entries = entries(locale, &ShortcutBindings::default(), false);
        for (key, section, group) in [
            (
                "settings.archive_open_mode",
                FileBrowsing,
                "settings.group_archives",
            ),
            (
                "settings.copy_path_quotes",
                FileOperations,
                "settings.group_copy_path",
            ),
            (
                "settings.copy_path_forward_slashes",
                FileOperations,
                "settings.group_copy_path",
            ),
            (
                "settings.interface_scale",
                Appearance,
                "settings.group_interface_scale",
            ),
        ] {
            let mut found = entries.iter().filter(|entry| entry.destination.key == key);
            let entry = found.next().expect(key);
            assert_eq!(entry.destination.section, section, "{locale}: {key}");
            assert!(entry.path.ends_with(t!(group, locale = locale).as_ref()));
            assert!(found.next().is_none(), "{locale}: duplicate {key}");
        }
    }
}

#[test]
fn portuguese_diagnostics_keeps_accents_in_displayed_search_results() {
    let mut results = Results::default();
    results.update("diagnostico", "pt-BR", &ShortcutBindings::default(), false);
    let hit = results.iter().next().unwrap();
    assert_eq!(hit.destination.section, SettingsSection::Diagnostics);
    assert!(hit.path.starts_with("Diagnóstico"));
    assert_eq!(hit.title, "Ativar modo de diagnóstico");
}

#[test]
fn organizer_results_follow_the_current_form_without_indexing_a_rule() {
    let mut results = Results::default();
    let shortcuts = ShortcutBindings::default();
    for (editing, group) in [(false, "organizer.new_rule"), (true, "organizer.edit_rule")] {
        assert!(results.update("conflict folder", "en", &shortcuts, editing));
        let hit = results.iter().next().unwrap();
        assert_eq!(hit.destination.key, "organizer.conflict_folder");
        assert_eq!(hit.destination.parent, Some("organizer.conflict_policy"));
        assert!(hit.path.contains(t!(group, locale = "en").as_ref()));
    }
}

#[test]
fn results_reflect_language_and_binding_changes_even_with_the_same_query() {
    let mut results = Results::default();
    let mut shortcuts = ShortcutBindings::default();
    for locale in ["en", "pt-BR"] {
        assert!(results.update("GPU", locale, &shortcuts, false));
        assert!(results
            .iter()
            .any(|e| e.title == t!("settings.video_gpu_title", locale = locale)));
    }
    let action = ShortcutAction::ToggleCommandBar;
    let old = shortcuts.label(action);
    results.update(&old, "en", &shortcuts, false);
    assert_eq!(
        results.iter().next().unwrap().destination.key,
        action.translation_key()
    );
    shortcuts.set(
        action,
        ShortcutBinding::from_modifiers(
            egui::Key::K,
            egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
        ),
    );
    assert!(results.update(&old, "en", &shortcuts, false));
    assert!(results
        .iter()
        .all(|e| e.destination.key != action.translation_key()));
    for action in ShortcutAction::CONFIGURABLE {
        results.update(&shortcuts.label(action), "en", &shortcuts, false);
        assert!(results
            .iter()
            .any(|e| e.destination.key == action.translation_key()));
    }
}
