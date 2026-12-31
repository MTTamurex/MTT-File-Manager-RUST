//! Third-party icon packs embedded at compile time.
//!
//! Every pack folder holds one `<name>.svg` per name listed below (see
//! `assets/icons/ICON-PACKS.md`), so a missing file fails the build.

use crate::domain::icon_pack::{IconPack, IconStyle, IconWeight};
use std::borrow::Cow;

macro_rules! icon_packs {
    ($($name:literal),+ $(,)?) => {
        /// Every icon name that the third-party packs provide.
        #[cfg(test)]
        pub const NAMES: &[&str] = &[$($name),+];

        /// Upstream SVG bytes of `name`; `None` for the Windows pack or an unknown name.
        fn raw(pack: IconPack, weight: IconWeight, name: &str) -> Option<&'static [u8]> {
            macro_rules! folder {
                ($dir:literal) => {
                    match name {
                        $($name => Some(include_bytes!(concat!("../../assets/icons/", $dir, "/", $name, ".svg")).as_slice()),)+
                        _ => None,
                    }
                };
            }
            match (pack, pack.drawn_weight(weight)) {
                (IconPack::Windows, _) => None,
                (IconPack::Lucide, _) => folder!("lucide"),
                (IconPack::Tabler, _) => folder!("tabler"),
                (IconPack::Solar, _) => folder!("solar"),
                (IconPack::Phosphor, IconWeight::Regular) => folder!("phosphor"),
                (IconPack::Phosphor, IconWeight::Medium) => folder!("phosphor-light"),
                (IconPack::Phosphor, IconWeight::Thin) => folder!("phosphor-thin"),
                (IconPack::Fluent, IconWeight::Regular) => folder!("fluent"),
                // Fluent has no lighter style; its 20 px grid draws thinner lines.
                (IconPack::Fluent, IconWeight::Medium | IconWeight::Thin) => folder!("fluent-20"),
            }
        }
    };
}

/// Stroke width the stroke packs draw upstream; `None` for the filled packs.
fn upstream_stroke_width(pack: IconPack) -> Option<&'static str> {
    match pack {
        IconPack::Lucide | IconPack::Tabler => Some("2"),
        IconPack::Solar => Some("1.5"),
        IconPack::Windows | IconPack::Phosphor | IconPack::Fluent => None,
    }
}

/// Stroke width of `weight` on the 24-unit grid shared by the stroke packs.
fn stroke_width(weight: IconWeight) -> &'static str {
    match weight {
        IconWeight::Thin => "1",
        IconWeight::Medium => "1.5",
        IconWeight::Regular => "2",
    }
}

/// SVG bytes of `name` in `style`; `None` for the Windows pack or an unknown name.
pub fn svg(style: IconStyle, name: &str) -> Option<Cow<'static, [u8]>> {
    let bytes = raw(style.pack, style.weight, name)?;
    let width = stroke_width(style.weight);
    let Some(upstream) = upstream_stroke_width(style.pack).filter(|up| *up != width) else {
        return Some(Cow::Borrowed(bytes));
    };
    let text = std::str::from_utf8(bytes).ok()?.replace(
        &format!("stroke-width=\"{upstream}\""),
        &format!("stroke-width=\"{width}\""),
    );
    Some(Cow::Owned(text.into_bytes()))
}

icon_packs!(
    // Interface icons (same names as the default SVGs).
    "actions",
    "bookmark",
    "broom",
    "compress",
    "copy",
    "cut",
    "delete",
    "disk_analysis",
    "drive",
    "dual_panel",
    "export_listing",
    "external-link",
    "extract_all",
    "eye",
    "folder",
    "folder_filled",
    "folder_new",
    "group",
    "headphones",
    "home",
    "image",
    "info",
    "invert_selection",
    "languages",
    "lock",
    "lock_open",
    "maximize",
    "minimize",
    "minimize_2",
    "nav_back",
    "nav_forward",
    "nav_up",
    "paste",
    "pause",
    "pin",
    "play",
    "properties",
    "refresh",
    "rename",
    "search",
    "search_computer",
    "select_all",
    "select_none",
    "settings",
    "sidebar_left_panel",
    "sort",
    "tag",
    "terminal",
    "view_columns",
    "view_details",
    "view_grid",
    "view_list",
    "view_miller",
    "vol_high",
    "vol_mute",
    "grip",
    "warning",
    // File types.
    "file",
    "file_archive",
    "file_audio",
    "file_code",
    "file_disk_image",
    "file_document",
    "file_executable",
    "file_font",
    "file_image",
    "file_pdf",
    "file_presentation",
    "file_shortcut",
    "file_spreadsheet",
    "file_text",
    "file_video",
    // Drives and places.
    "cloud",
    "computer",
    "desktop",
    "documents",
    "downloads",
    "drive_network",
    "drive_optical",
    "drive_removable",
    "music",
    "network",
    "pictures",
    "recycle_bin",
    "videos",
    // Glyph replacements.
    "close",
    "eject",
    "sync",
    // Settings window.
    "activity",
    "calendar",
    "check_circle",
    "clock",
    "cpu",
    "database",
    "folders",
    "keyboard",
    "message",
    "palette",
    "shield_check",
    "tabs",
    "transfer",
    "zap",
    // Image viewer.
    "chevron_left",
    "chevron_right",
    "crop",
    "maximize_2",
    "rotate_ccw",
    "rotate_cw",
    "zoom_in",
    "zoom_out",
    // Text viewer.
    "list_ordered",
    "text_wrap",
);

#[cfg(test)]
mod tests {
    use super::*;

    fn style(pack: IconPack, weight: IconWeight) -> IconStyle {
        IconStyle { pack, weight }
    }

    #[test]
    fn stroke_packs_thin_their_strokes() {
        for pack in [IconPack::Lucide, IconPack::Tabler, IconPack::Solar] {
            for weight in IconWeight::ALL {
                let svg = svg(style(pack, weight), "folder").unwrap();
                let text = std::str::from_utf8(&svg).unwrap();
                let expected = format!("stroke-width=\"{}\"", stroke_width(weight));
                assert!(text.contains(&expected), "{pack:?} {weight:?}");
            }
        }
    }

    #[test]
    fn filled_packs_use_a_lighter_variant_below_regular() {
        for pack in [IconPack::Phosphor, IconPack::Fluent] {
            let regular = svg(style(pack, IconWeight::Regular), "folder").unwrap();
            let medium = svg(style(pack, IconWeight::Medium), "folder").unwrap();
            assert_ne!(regular, medium, "{pack:?}");
        }
        let medium = svg(style(IconPack::Phosphor, IconWeight::Medium), "folder").unwrap();
        let thin = svg(style(IconPack::Phosphor, IconWeight::Thin), "folder").unwrap();
        assert_ne!(medium, thin);
        assert!(svg(style(IconPack::Windows, IconWeight::Thin), "folder").is_none());
    }
}
