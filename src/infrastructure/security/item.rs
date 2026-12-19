use std::path::{Path, PathBuf};

use super::{
    components, sanitize_path_with_local_drive_fallback, symlink, SecurityConfig, SecurityError,
};

/// Validates `path` like [`sanitize_path_with_local_drive_fallback`] but keeps
/// its last component unresolved, so the result names the item itself.
///
/// Canonicalizing the whole path turns a junction or symbolic link into its
/// target, and an operation on the result would then recycle, delete, rename
/// or move the real folder instead of the link the user selected. Only the
/// containing folder is canonicalized and checked against the drive
/// allow-list; every component, the last one included, still passes the
/// traversal, stream and device-name checks.
pub fn sanitize_item_path(path: &Path, config: &SecurityConfig) -> Result<PathBuf, SecurityError> {
    let path_str = path.to_string_lossy();
    if path_str.contains('\0') {
        return Err(SecurityError::NullBytes(path_str.to_string()));
    }
    components::validate_path_components(path, config)?;

    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        // Drive roots and bare prefixes have no separate item to keep.
        return sanitize_path_with_local_drive_fallback(path, config);
    };
    if folder.as_os_str().is_empty() {
        // A bare relative name is resolved against the working folder.
        return sanitize_path_with_local_drive_fallback(path, config);
    }

    let item = sanitize_path_with_local_drive_fallback(folder, config)?.join(name);
    if !config.allow_symlinks {
        symlink::check_symlink(&item)?;
    }
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> SecurityConfig {
        SecurityConfig {
            allowed_drives: vec!["C:".to_string(), "Z:".to_string()],
            allow_symlinks: true,
            ..SecurityConfig::default()
        }
    }

    /// `<temp>\target` and the junction `<temp>\link` to it.
    fn junction() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().expect("temp dir");
        let target = root.path().join("target");
        let link = root.path().join("link");
        std::fs::create_dir(&target).expect("target");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .expect("mklink");
        assert!(made.status.success(), "junction not created");
        (root, target, link)
    }

    #[test]
    fn a_junction_names_itself_not_its_target() {
        let (root, _target, link) = junction();
        let folder = sanitize_path_with_local_drive_fallback(root.path(), &config()).unwrap();

        assert_eq!(
            sanitize_item_path(&link, &config()).unwrap(),
            folder.join("link")
        );
    }

    #[test]
    fn links_stay_refused_when_the_config_refuses_them() {
        let (_root, _target, link) = junction();
        let config = SecurityConfig {
            allow_symlinks: false,
            ..config()
        };

        assert!(matches!(
            sanitize_item_path(&link, &config),
            Err(SecurityError::SymlinkDetected(_))
        ));
    }

    #[test]
    fn a_missing_item_keeps_its_name_under_the_validated_folder() {
        let root = tempfile::tempdir().expect("temp dir");
        let folder = sanitize_path_with_local_drive_fallback(root.path(), &config()).unwrap();

        assert_eq!(
            sanitize_item_path(&root.path().join("new.txt"), &config()).unwrap(),
            folder.join("new.txt")
        );
    }

    #[test]
    fn the_last_component_is_still_checked() {
        for path in [
            r"Z:\vault\..",
            r"Z:\vault\file.txt:hidden",
            r"Z:\vault\CON",
            r"Z:\vault\nul.txt",
            "Z:\\vault\\file\0.txt",
        ] {
            assert!(
                sanitize_item_path(Path::new(path), &config()).is_err(),
                "{path:?} must be refused"
            );
        }
    }

    #[test]
    fn the_drive_allow_list_still_applies() {
        assert!(sanitize_item_path(Path::new(r"Y:\vault\file.txt"), &config()).is_err());
        assert_eq!(
            sanitize_item_path(Path::new(r"Z:\vault\file.txt"), &config()).unwrap(),
            PathBuf::from(r"Z:\vault\file.txt")
        );
    }
}
