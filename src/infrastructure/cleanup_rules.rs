//! Built-in cleanup rule catalog
//!
//! The only source of cleanup category roots. Rules are curated constants —
//! the scanner never accepts roots from user input. Environment variables are
//! resolved at call time so the catalog reflects the current session's user
//! profile and Windows directories.

use crate::domain::cleanup::{CleanupCategory, CleanupCategoryId};
use crate::domain::organizer_conflict::validate_organizer_conflict_name;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf, Prefix};

/// Resolves `env_var + relative` into an absolute root. Returns `None` when
/// the variable is unset or the join is not absolute (guards against a
/// hostile/odd environment making a "root" relative or traversal-shaped).
fn env_root(env_var: &str, relative: &str) -> Option<PathBuf> {
    let base = std::env::var_os(env_var)?;
    let joined = PathBuf::from(base).join(relative);
    valid_cleanup_root(&joined).then_some(joined)
}

/// A redirected TEMP must never turn an entire drive or share into a cache.
/// The Shell must also be able to address every path component unambiguously.
pub(crate) fn valid_cleanup_root(path: &Path) -> bool {
    path.file_name().is_some() && valid_absolute_path(path, valid_cleanup_name)
}

/// An open tab can point at a drive root or use a literal `~` directory.
/// Resolve these for protection even though cleanup cannot act on them.
pub(crate) fn valid_panel_path(path: &Path) -> bool {
    valid_absolute_path(path, valid_shell_name)
}

fn valid_absolute_path(path: &Path, accept: fn(&OsStr) -> bool) -> bool {
    path.is_absolute()
        && path.components().all(|part| match part {
            Component::Prefix(prefix) => matches!(
                prefix.kind(),
                Prefix::Disk(_)
                    | Prefix::UNC(_, _)
                    | Prefix::VerbatimDisk(_)
                    | Prefix::VerbatimUNC(_, _)
            ),
            Component::RootDir => true,
            Component::Normal(name) => accept(name),
            Component::CurDir | Component::ParentDir => false,
        })
}

pub(super) fn valid_cleanup_name(name: &OsStr) -> bool {
    // The file operation worker also reserves the bare home shortcut.
    name != "~" && valid_shell_name(name)
}

fn valid_shell_name(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| validate_organizer_conflict_name(name).is_ok())
}

fn system_root(relative: &str) -> Option<PathBuf> {
    env_root("SystemRoot", relative).or_else(|| env_root("windir", relative))
}

fn user_local_root(relative: &str) -> Option<PathBuf> {
    env_root("LOCALAPPDATA", relative)
}

fn error_report_roots(base: &str) -> Vec<PathBuf> {
    ["ReportQueue", "ReportArchive"]
        .into_iter()
        .filter_map(|name| env_root(base, &format!(r"Microsoft\Windows\WER\{name}")))
        .collect()
}

fn gpu_shader_roots() -> Vec<PathBuf> {
    let mut roots: Vec<_> = [
        r"NVIDIA\DXCache",
        r"NVIDIA\GLCache",
        r"AMD\DxCache",
        r"AMD\DxcCache",
        r"AMD\GLCache",
        r"AMD\VkCache",
        r"Intel\ShaderCache",
    ]
    .into_iter()
    .filter_map(user_local_root)
    .collect();
    // Recent drivers can store shaders in LocalLow, separately from Local.
    if let Some(low) = env_root("USERPROFILE", r"AppData\LocalLow") {
        roots.push(low.join(r"NVIDIA\PerDriverVersion\DXCache"));
        roots.push(low.join(r"Intel\ShaderCache"));
    }
    roots
}

fn category_roots(id: CleanupCategoryId) -> Vec<PathBuf> {
    use CleanupCategoryId::*;
    let single = match id {
        UserTemp => env_root("TEMP", "").or_else(|| user_local_root("Temp")),
        SystemTemp => system_root("Temp"),
        DirectXShaderCache => user_local_root("D3DSCache"),
        ErrorReports => return error_report_roots("ProgramData"),
        CrashDumps => user_local_root("CrashDumps"),
        ExplorerThumbnailCache => user_local_root(r"Microsoft\Windows\Explorer"),
        DevelopmentCaches => {
            // Download caches only. In particular, NuGet's global packages
            // are referenced directly by projects and must stay installed.
            return [
                r"npm-cache\_cacache",
                r"pip\Cache\http",
                r"pip\Cache\http-v2",
                r"NuGet\v3-cache",
            ]
            .into_iter()
            .filter_map(user_local_root)
            .collect();
        }
        GpuShaderCache => return gpu_shader_roots(),
        UserErrorReports => return error_report_roots("LOCALAPPDATA"),
        WindowsMinidumps => system_root("Minidump"),
    };
    single.into_iter().collect()
}

/// Some roots also contain unrelated files. Apply these restrictions to
/// every first-level entry, regardless of the selected age.
pub(super) fn accepts_entry(id: CleanupCategoryId, path: &Path, is_dir: bool) -> bool {
    match id {
        CleanupCategoryId::ExplorerThumbnailCache => {
            !is_dir
                && path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|name| {
                        let name = name.to_ascii_lowercase();
                        name.ends_with(".db")
                            && (name.starts_with("thumbcache_") || name.starts_with("iconcache_"))
                    })
        }
        CleanupCategoryId::WindowsMinidumps => {
            !is_dir
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("dmp"))
        }
        _ => true,
    }
}

/// Builds the built-in category list. Roots that cannot be resolved (unset
/// environment variables) are silently omitted — a missing root is never an
/// error, it just yields no candidates.
pub fn builtin_categories() -> Vec<CleanupCategory> {
    CleanupCategoryId::ALL
        .into_iter()
        .filter_map(|id| {
            let roots = category_roots(id);
            (!roots.is_empty()).then_some(CleanupCategory { id, roots })
        })
        .collect()
}

/// Built-in categories restricted to the roots that live on `drive_root`'s
/// volume. Categories left without roots are dropped. Normally only the
/// system drive hosts any root; a redirected `%TEMP%` or profile moves its
/// categories to that drive.
pub fn categories_for_drive(drive_root: &Path) -> Vec<CleanupCategory> {
    filter_categories_by_drive(builtin_categories(), drive_root)
}

fn filter_categories_by_drive(
    categories: Vec<CleanupCategory>,
    drive_root: &Path,
) -> Vec<CleanupCategory> {
    let Some(drive) = volume_key(drive_root) else {
        return Vec::new();
    };
    categories
        .into_iter()
        .filter_map(|mut category| {
            category
                .roots
                .retain(|root| volume_key(root).as_deref() == Some(drive.as_str()));
            (!category.roots.is_empty()).then_some(category)
        })
        .collect()
}

/// Regular and verbatim names of a volume must be scanned together, so a
/// redirected TEMP cannot hide a more restrictive rule on the same volume.
pub(crate) fn volume_key(path: &Path) -> Option<String> {
    let Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            Some(format!("{}:", char::from(letter).to_ascii_uppercase()))
        }
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            Some(format!(r"\\{}\{}", server.to_str()?, share.to_str()?).to_uppercase())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_roots_are_absolute_without_parent_components() {
        for category in builtin_categories() {
            assert!(!category.roots.is_empty(), "category without roots");
            for root in &category.roots {
                assert!(valid_cleanup_root(root));
            }
        }
    }

    #[test]
    fn contains_path_enforces_prefix() {
        let category = CleanupCategory {
            id: CleanupCategoryId::UserTemp,
            roots: vec![PathBuf::from("C:\\Users\\user\\AppData\\Local\\Temp")],
        };
        assert!(category.contains_path(std::path::Path::new(
            "C:\\Users\\user\\AppData\\Local\\Temp\\junk.txt"
        )));
        assert!(!category.contains_path(std::path::Path::new(
            "C:\\Users\\user\\AppData\\Local\\TempE\\junk.txt"
        )));
        assert!(!category.contains_path(std::path::Path::new("C:\\Windows\\System32\\config")));
        let root = &category.roots[0];
        assert!(!category.contains_path(root));
        assert!(!category.contains_path(&root.join(r"folder\file.tmp")));
        assert!(!category.contains_path(&root.join(r"..\file.tmp")));
    }

    #[test]
    fn thumbnail_cache_category_restricts_to_database_files() {
        let id = CleanupCategoryId::ExplorerThumbnailCache;
        assert!(accepts_entry(id, Path::new("ThumbCache_1.db"), false));
        assert!(accepts_entry(id, Path::new("iconcache_2.DB"), false));
        assert!(!accepts_entry(id, Path::new("iconcache_2.db"), true));
        assert!(!accepts_entry(id, Path::new("iconcache_notes.txt"), false));
        assert!(!accepts_entry(id, Path::new("thumbcache_1.db.bak"), false));
        assert!(!accepts_entry(id, Path::new("other.db"), false));
    }

    #[test]
    fn development_roots_are_limited_to_download_caches() {
        let local = user_local_root("").expect("local app data");
        let roots = category_roots(CleanupCategoryId::DevelopmentCaches);
        assert_eq!(roots.len(), 4);
        for relative in [
            r"npm-cache\_cacache",
            r"pip\Cache\http",
            r"pip\Cache\http-v2",
            r"NuGet\v3-cache",
        ] {
            assert!(roots.contains(&local.join(relative)));
        }
    }

    #[test]
    fn gpu_caches_are_vendor_specific_and_separate_from_directx() {
        let roots = category_roots(CleanupCategoryId::GpuShaderCache);
        for relative in [r"NVIDIA\DXCache", r"AMD\DxCache", r"Intel\ShaderCache"] {
            assert!(roots.iter().any(|root| root.ends_with(relative)));
        }
        assert!(roots.iter().all(|root| {
            let name = root.file_name().unwrap().to_string_lossy();
            name.ends_with("Cache") && name != "D3DSCache"
        }));
    }

    #[test]
    fn user_reports_and_windows_minidumps_are_distinct_from_the_original_categories() {
        let reports = category_roots(CleanupCategoryId::UserErrorReports);
        assert_eq!(reports.len(), 2);
        for name in ["ReportQueue", "ReportArchive"] {
            let expected = user_local_root(&format!(r"Microsoft\Windows\WER\{name}")).unwrap();
            assert!(reports.contains(&expected));
        }
        let dumps = category_roots(CleanupCategoryId::WindowsMinidumps);
        assert_eq!(dumps.len(), 1);
        assert!(dumps.contains(&system_root("Minidump").unwrap()));
    }

    fn category_with_roots(id: CleanupCategoryId, roots: &[&str]) -> CleanupCategory {
        CleanupCategory {
            id,
            roots: roots.iter().map(PathBuf::from).collect(),
        }
    }

    #[test]
    fn drive_filter_keeps_only_roots_on_that_volume() {
        let categories = vec![
            category_with_roots(CleanupCategoryId::UserTemp, &["D:\\Temp"]),
            category_with_roots(CleanupCategoryId::SystemTemp, &["C:\\Windows\\Temp"]),
            category_with_roots(
                CleanupCategoryId::ErrorReports,
                &[
                    "C:\\ProgramData\\WER\\ReportQueue",
                    "D:\\WER\\ReportArchive",
                ],
            ),
        ];

        let on_c = filter_categories_by_drive(categories.clone(), Path::new("c:\\"));
        let ids: Vec<_> = on_c.iter().map(|category| category.id).collect();
        assert_eq!(
            ids,
            vec![
                CleanupCategoryId::SystemTemp,
                CleanupCategoryId::ErrorReports
            ]
        );
        assert_eq!(
            on_c[1].roots,
            vec![PathBuf::from("C:\\ProgramData\\WER\\ReportQueue")]
        );

        let on_d = filter_categories_by_drive(categories.clone(), Path::new("D:\\"));
        assert_eq!(on_d.len(), 2);

        assert!(filter_categories_by_drive(categories, Path::new("E:\\")).is_empty());
    }

    #[test]
    fn drive_filter_matches_verbatim_and_ordinary_volume_names() {
        for (drive, root) in [
            (r"C:\", r"\\?\c:\Temp"),
            (r"\\?\D:\", r"D:\Temp"),
            (r"\\server\share", r"\\?\UNC\SERVER\share\Temp"),
            (r"\\?\UNC\server\share", r"\\SERVER\share\Temp"),
        ] {
            let categories = vec![category_with_roots(CleanupCategoryId::UserTemp, &[root])];
            let result = filter_categories_by_drive(categories, Path::new(drive));
            assert_eq!(result.len(), 1, "{drive} should include {root}");
        }
        assert_ne!(
            volume_key(Path::new(r"\\server\share")),
            volume_key(Path::new(r"\\server\other"))
        );
    }

    #[test]
    fn cleanup_rejects_unsafe_or_ambiguous_roots() {
        for root in [
            r"C:\",
            r"\\server\share",
            r"\\.\PhysicalDrive0",
            r"C:\Users\user\..\..\Windows",
            r"C:\Temp.",
            r"C:\Temp \cache",
            r"relative\cache",
        ] {
            assert!(!valid_cleanup_root(Path::new(root)));
        }
        assert!(valid_cleanup_root(Path::new(r"D:\Temp\")));
        assert!(valid_cleanup_root(Path::new(r"\\server\share\Temp")));
    }

    #[test]
    fn panel_aliases_are_resolvable_without_allowing_them_as_cleanup_roots() {
        for path in [r"C:\", r"C:\~\folder", r"\\server\share"] {
            assert!(valid_panel_path(Path::new(path)));
            assert!(!valid_cleanup_root(Path::new(path)));
        }
        for path in [r"\\.\PhysicalDrive0", r"C:\Temp\NUL", r"C:\Temp\..\folder"] {
            assert!(!valid_panel_path(Path::new(path)));
        }
    }

    #[test]
    fn cleanup_rejects_names_the_shell_can_reinterpret() {
        for name in ["file.tmp.", "file.tmp ", "*.tmp", "NUL.txt", "file:stream"] {
            assert!(!valid_cleanup_name(name.as_ref()));
        }
        assert!(valid_cleanup_name("file.tmp".as_ref()));
    }
}
