use super::*;
use crate::domain::icon_area::IconArea;
use std::path::Path;

/// Drives, network roots, special and provider folders keep their Windows icon;
/// other folders show the selected folder artwork.
pub(crate) fn uses_native_icon(path: &str, registered: bool) -> bool {
    let drive = path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .trim_end_matches(['\\', '/'])
        .as_bytes();
    registered
        || (drive.len() == 2 && drive[0].is_ascii_alphabetic() && drive[1] == b':')
        || crate::domain::network_path::is_network_location_root(Path::new(path))
        || crate::infrastructure::onedrive::is_special_icon_folder(Path::new(path))
}

impl IconLoader {
    /// Quick Access and tabs share the selected artwork, not cached native yellow folders.
    /// An archive opened as a folder shows its file icon.
    pub fn get_or_load_folder_navigation_icon(
        &mut self,
        ctx: &egui::Context,
        area: IconArea,
        path: &str,
    ) -> Option<egui::TextureHandle> {
        if crate::domain::file_entry::is_archive_extension(path.trim_end_matches(['\\', '/'])) {
            // If the Shell lookup fails, keep the native fallback. Looking up
            // the folder pack here would override the user's Files setting.
            return self
                .archive_navigation_icon(ctx, area, path)
                .or_else(|| self.native_folder_icon().cloned());
        }
        if uses_native_icon(path, self.has_registered_folder_icon(path)) {
            self.get_or_load_registered_folder_icon(ctx, area, path)
                .or_else(|| self.get_or_load_folder_path_icon(ctx, area, path))
        } else {
            crate::ui::icon_pack::folder_texture(ctx, area)
                .or_else(|| self.native_folder_icon().cloned())
                .or_else(|| self.get_or_load_folder_path_icon(ctx, area, path))
        }
    }

    /// Tabs and Quick Access show archives like list files ("Files" area);
    /// other areas keep their own pack choice.
    fn archive_navigation_icon(
        &mut self,
        ctx: &egui::Context,
        area: IconArea,
        path: &str,
    ) -> Option<egui::TextureHandle> {
        let pack_area = if area == IconArea::Folders {
            IconArea::Files
        } else {
            area
        };
        crate::ui::icon_pack::id_texture(
            ctx,
            pack_area,
            crate::ui::icon_pack::IconId::FileArchive,
            IconSize::Large,
        )
        // Archive icons are shared per extension and cached after the first
        // lookup, so a blocking extraction is cheap here.
        .or_else(|| {
            self.get_or_load_shell_icon_sized(ctx, Path::new(path), IconSize::Large, false, true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::folder_appearance::FolderAppearance;
    use crate::infrastructure::folder_compose::FolderComposer;

    #[test]
    fn regular_folders_follow_all_appearances_despite_cached_native_icons() {
        let ctx = egui::Context::default();
        let mut loader = IconLoader::new();
        let path = r"C:\Library\Folder";
        let native = ctx.load_texture(
            "native_folder",
            egui::ColorImage::filled([1, 1], egui::Color32::YELLOW),
            egui::TextureOptions::LINEAR,
        );
        loader
            .drive_icon_cache
            .put(path.to_lowercase(), native.clone());
        for appearance in FolderAppearance::ALL
            .into_iter()
            .chain([FolderAppearance::Original])
        {
            let (pixels, width, height) = FolderComposer::try_new()
                .unwrap()
                .with_appearance(appearance)
                .compose_empty();
            loader.set_folder_icon(&ctx, &pixels, width, height);
            let selected = loader.folder_icon().unwrap().id();
            let icon = loader
                .get_or_load_folder_navigation_icon(
                    &ctx,
                    crate::domain::icon_area::IconArea::Folders,
                    path,
                )
                .unwrap();
            assert_eq!(icon.id(), selected, "{appearance:?}");
            assert_ne!(icon.id(), native.id());
        }
    }

    #[test]
    fn tabs_follow_the_icon_pack_and_its_tabs_area() {
        use crate::domain::icon_area::{IconArea, IconAreas};
        use crate::domain::icon_pack::{IconPack, IconStyle};
        let ctx = egui::Context::default();
        let mut loader = IconLoader::new();
        loader.set_folder_icon(&ctx, &[70, 93, 112, 255], 1, 1);
        let style = IconStyle {
            pack: IconPack::Lucide,
            ..IconStyle::default()
        };
        let path = r"C:\Library\Folder";
        crate::ui::icon_pack::remember(&ctx, style, IconAreas::ALL);
        let icon = loader
            .get_or_load_folder_navigation_icon(&ctx, IconArea::Folders, path)
            .unwrap();
        let pack = crate::ui::icon_pack::folder_texture(&ctx, IconArea::Folders).unwrap();
        assert_eq!(icon.id(), pack.id());

        let mut areas = IconAreas::ALL;
        areas.set(IconArea::Folders, false);
        crate::ui::icon_pack::remember(&ctx, style, areas);
        let icon = loader
            .get_or_load_folder_navigation_icon(&ctx, IconArea::Folders, path)
            .unwrap();
        assert_eq!(icon.id(), loader.native_folder_icon().unwrap().id());
    }

    #[test]
    fn archive_tabs_follow_the_files_area() {
        use crate::domain::icon_area::IconAreas;
        use crate::domain::icon_pack::{IconPack, IconStyle};
        let ctx = egui::Context::default();
        let mut loader = IconLoader::new();
        loader.set_folder_icon(&ctx, &[70, 93, 112, 255], 1, 1);
        let style = IconStyle {
            pack: IconPack::Lucide,
            ..IconStyle::default()
        };
        let path = r"D:\Downloads\file.zip";
        let pack_archive = || {
            crate::ui::icon_pack::id_texture(
                &ctx,
                IconArea::Files,
                crate::ui::icon_pack::IconId::FileArchive,
                IconSize::Large,
            )
        };

        crate::ui::icon_pack::remember(&ctx, style, IconAreas::ALL);
        let icon = loader
            .get_or_load_folder_navigation_icon(&ctx, IconArea::Folders, path)
            .unwrap();
        assert_eq!(icon.id(), pack_archive().unwrap().id());

        let mut areas = IconAreas::ALL;
        areas.set(IconArea::Files, false);
        crate::ui::icon_pack::remember(&ctx, style, areas);
        let icon = loader.get_or_load_folder_navigation_icon(&ctx, IconArea::Folders, path);
        let pack_folder = crate::ui::icon_pack::folder_texture(&ctx, IconArea::Folders);
        assert!(pack_archive().is_none());
        assert_ne!(icon.map(|t| t.id()), pack_folder.map(|t| t.id()));

        let shell = ctx.load_texture(
            "native_archive",
            egui::ColorImage::filled([1, 1], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        loader
            .extension_cache
            .put("zip_Large".into(), shell.clone());
        let icon = loader.get_or_load_folder_navigation_icon(&ctx, IconArea::Folders, path);
        assert_eq!(icon.unwrap().id(), shell.id());
    }

    #[test]
    fn navigation_preserves_native_drive_network_and_registered_icons() {
        assert!(uses_native_icon("C:\\", false));
        assert!(uses_native_icon(r"\\?\C:\", false));
        assert!(uses_native_icon(r"\\server\share", false));
        assert!(uses_native_icon(r"C:\Library\Folder", true));
        assert!(!uses_native_icon(r"C:\Library\Folder", false));
    }

    #[test]
    fn special_locations_use_cached_native_icons_instead_of_selected_artwork() {
        let ctx = egui::Context::default();
        let mut loader = IconLoader::new();
        loader.set_folder_icon(&ctx, &[70, 93, 112, 255], 1, 1);
        for path in ["C:\\", r"\\server\share", r"C:\Library\Provider"] {
            let key = path.to_lowercase().trim_end_matches('\\').to_string();
            if path == r"C:\Library\Provider" {
                loader
                    .registered_folder_icon_resources
                    .insert(key.clone(), "provider.ico".into());
            }
            let native = ctx.load_texture(
                "special_location",
                egui::ColorImage::filled([1, 1], egui::Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            if path == r"C:\Library\Provider" {
                let cloud_key =
                    super::super::async_ops::cloud_root_icon_cache_key(path, Some("provider.ico"));
                loader.drive_icon_cache.put(cloud_key, native.clone());
            } else {
                loader.drive_icon_cache.put(key, native.clone());
            }
            let icon = loader
                .get_or_load_folder_navigation_icon(
                    &ctx,
                    crate::domain::icon_area::IconArea::Folders,
                    path,
                )
                .unwrap();
            assert_eq!(icon.id(), native.id());
            assert_ne!(icon.id(), loader.folder_icon().unwrap().id());
        }
    }
}
