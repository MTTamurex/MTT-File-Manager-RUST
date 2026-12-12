use crate::app::command_palette::search;
use eframe::egui;

pub(super) fn label_job(
    label: &str,
    query: &str,
    font: egui::FontId,
    color: egui::Color32,
    highlight: egui::Color32,
) -> egui::text::LayoutJob {
    let format = egui::TextFormat::simple(font, color);
    let mut job = egui::text::LayoutJob::default();
    if query.is_empty() {
        job.append(label, 0.0, format);
        return job;
    }

    let normalized = search::normalize(label);
    let matches: Vec<_> = query
        .split_whitespace()
        .flat_map(|term| {
            normalized
                .match_indices(term)
                .map(|(start, _)| start..start + term.len())
        })
        .collect();
    if matches.is_empty() {
        job.append(label, 0.0, format);
        return job;
    }

    // Map normalized bytes back to whole original characters. Expansions (e.g. Hangul
    // syllables) and combining marks must never produce partially sliced UTF-8.
    let mut start = 0;
    let mut offset = 0;
    let mut emphasized = false;
    let underlined = egui::TextFormat {
        underline: egui::Stroke::new(1.0, highlight),
        ..format.clone()
    };
    for (index, ch) in label.char_indices() {
        let mut encoded = [0; 4];
        let len = search::normalize(ch.encode_utf8(&mut encoded)).len();
        if len == 0 {
            continue;
        }
        let matched = matches
            .iter()
            .any(|range| range.start < offset + len && range.end > offset);
        if matched != emphasized {
            job.append(
                &label[start..index],
                0.0,
                if emphasized {
                    underlined.clone()
                } else {
                    format.clone()
                },
            );
            start = index;
            emphasized = matched;
        }
        offset += len;
    }
    job.append(
        &label[start..],
        0.0,
        if emphasized { underlined } else { format },
    );
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_only_name_matches_and_preserves_combining_characters() {
        let matched = "selec\u{0327}a\u{0303}o";
        let name = format!("Inverter {matched}");
        let job = label_job(
            &name,
            "files selecao",
            egui::FontId::default(),
            egui::Color32::WHITE,
            egui::Color32::GRAY,
        );
        assert_eq!(job.text, name);
        let highlights: Vec<_> = job
            .sections
            .iter()
            .filter(|section| !section.format.underline.is_empty())
            .map(|section| &job.text[section.byte_range.start.0..section.byte_range.end.0])
            .collect();
        assert_eq!(highlights, [matched]);
    }
}
