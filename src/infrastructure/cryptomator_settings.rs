//! Read-only lookup of Cryptomator vault locations.
//!
//! Cryptomator keeps its vault list in `%APPDATA%\Cryptomator\settings.json`.
//! Each entry names the encrypted vault folder (`path`) and where it is
//! mounted (`mountPoint`, or the older `winDriveLetter`). Mapping a mounted
//! drive letter back to the vault folder tells us which physical disk really
//! serves its I/O. The file is only ever read, never written.

use std::path::PathBuf;

/// Longest volume label WinFsp reports.
const MAX_VOLUME_LABEL_CHARS: usize = 32;

/// Encrypted vault folder of the vault mounted at `drive_letter`, if any.
///
/// The entry must name the mounted volume (`volume_label`): several vaults
/// may share a letter, and a vault without a fixed letter can be mounted on
/// one configured for another. Anything ambiguous is `None`, never a guess.
pub fn vault_path_for_drive(drive_letter: char, volume_label: &str) -> Option<PathBuf> {
    let path = dirs::config_dir()?
        .join("Cryptomator")
        .join("settings.json");
    let contents = std::fs::read_to_string(path).ok()?;
    vault_path_in_settings(&contents, drive_letter, volume_label)
}

/// Drive letter of the folder `path`, when it is a plain `X:\...` path.
pub fn path_drive_letter(path: &std::path::Path) -> Option<char> {
    let text = path.to_str()?;
    let mut chars = text.chars();
    let letter = chars.next()?;
    (letter.is_ascii_alphabetic() && chars.next() == Some(':')).then(|| letter.to_ascii_uppercase())
}

fn vault_path_in_settings(
    contents: &str,
    drive_letter: char,
    volume_label: &str,
) -> Option<PathBuf> {
    let json: serde_json::Value = serde_json::from_str(contents).ok()?;
    let wanted = drive_letter.to_ascii_uppercase();
    let label = volume_label.trim();
    let candidates: Vec<(&str, String)> = json
        .get("directories")?
        .as_array()?
        .iter()
        .filter(|vault| match mount_target(vault) {
            MountTarget::Letter(letter) => letter == wanted,
            // Cryptomator picks a free letter itself: only the name can tell.
            MountTarget::Automatic => !label.is_empty(),
            MountTarget::Folder => false,
        })
        .filter_map(|vault| {
            let path = vault.get("path")?.as_str()?.trim();
            (!path.is_empty()).then(|| (path, mount_name(vault, path)))
        })
        .collect();

    let chosen = if label.is_empty() {
        // No name to check against: only an unambiguous entry is trusted.
        match candidates.as_slice() {
            [only] => only,
            _ => return None,
        }
    } else {
        // The letter may be held by a vault Cryptomator auto-assigned it to,
        // so even a single configured entry must carry the mounted name.
        let mut named = candidates.iter().filter(|(_, name)| {
            name == label
                // WinFsp truncates volume labels to 32 characters.
                || (label.chars().count() >= MAX_VOLUME_LABEL_CHARS && name.starts_with(label))
        });
        let first = named.next()?;
        if named.next().is_some() {
            return None;
        }
        first
    };
    Some(PathBuf::from(chosen.0))
}

/// Volume name Cryptomator gives a mounted vault: its display name, or the
/// vault folder name, with characters Windows rejects replaced by `_`.
fn mount_name(vault: &serde_json::Value, path: &str) -> String {
    let display = vault
        .get("displayName")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let folder = path
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default();
    display
        .unwrap_or(folder)
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// Where a vault's settings say it mounts.
enum MountTarget {
    Letter(char),
    Folder,
    /// No mount point configured: Cryptomator assigns a free letter.
    Automatic,
}

fn mount_target(vault: &serde_json::Value) -> MountTarget {
    let field = |name: &str| {
        vault
            .get(name)
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let Some(mount) = field("mountPoint").or_else(|| field("winDriveLetter")) else {
        return MountTarget::Automatic;
    };
    let trimmed = mount.trim_end_matches(['\\', '/']);
    let mut chars = trimmed.chars();
    match (chars.next(), chars.as_str()) {
        (Some(letter), "" | ":") if letter.is_ascii_alphabetic() => {
            MountTarget::Letter(letter.to_ascii_uppercase())
        }
        _ => MountTarget::Folder,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str = r#"{
        "directories": [
            { "id": "a", "path": "C:\\Users\\user\\Vaults\\Example", "mountPoint": "X:\\" },
            { "id": "b", "path": "D:\\Vaults\\Other", "mountPoint": "C:\\Users\\user\\Mount" },
            { "id": "c", "path": "E:\\Vaults\\Legacy", "mountPoint": null, "winDriveLetter": "Y" },
            { "id": "d", "path": "D:\\Vaults\\Photos", "displayName": "Photos", "mountPoint": "Z:\\" },
            { "id": "e", "path": "E:\\Vaults\\Music", "displayName": "", "mountPoint": "Z:\\" },
            { "id": "f", "path": "F:\\Vaults\\Notes", "displayName": "Notes", "mountPoint": null }
        ]
    }"#;

    #[test]
    fn finds_vault_mounted_at_drive_letter() {
        assert_eq!(
            vault_path_in_settings(SETTINGS, 'x', "Example"),
            Some(PathBuf::from("C:\\Users\\user\\Vaults\\Example"))
        );
        // Without a label only the lone entry for that letter is trusted.
        assert_eq!(
            vault_path_in_settings(SETTINGS, 'x', ""),
            Some(PathBuf::from("C:\\Users\\user\\Vaults\\Example"))
        );
    }

    #[test]
    fn finds_vault_without_fixed_letter_by_name_only() {
        assert_eq!(
            vault_path_in_settings(SETTINGS, 'W', "Notes"),
            Some(PathBuf::from("F:\\Vaults\\Notes"))
        );
        assert_eq!(vault_path_in_settings(SETTINGS, 'W', ""), None);
    }

    #[test]
    fn rejects_a_different_vault_on_a_configured_letter() {
        assert_eq!(vault_path_in_settings(SETTINGS, 'X', "Unrelated"), None);
    }

    #[test]
    fn folder_mount_points_have_no_letter() {
        assert_eq!(vault_path_in_settings(SETTINGS, 'C', ""), None);
    }

    #[test]
    fn falls_back_to_legacy_drive_letter_field() {
        assert_eq!(
            vault_path_in_settings(SETTINGS, 'Y', "Legacy"),
            Some(PathBuf::from("E:\\Vaults\\Legacy"))
        );
    }

    #[test]
    fn shared_letter_is_resolved_by_volume_label_only() {
        assert_eq!(
            vault_path_in_settings(SETTINGS, 'Z', "Photos"),
            Some(PathBuf::from("D:\\Vaults\\Photos"))
        );
        // Empty display name: Cryptomator names the volume after the folder.
        assert_eq!(
            vault_path_in_settings(SETTINGS, 'Z', "Music"),
            Some(PathBuf::from("E:\\Vaults\\Music"))
        );
        assert_eq!(vault_path_in_settings(SETTINGS, 'Z', ""), None);
        assert_eq!(vault_path_in_settings(SETTINGS, 'Z', "Other"), None);
        assert_eq!(vault_path_in_settings(SETTINGS, 'Z', "Photo"), None);
    }

    #[test]
    fn mount_name_replaces_characters_windows_rejects() {
        let vault = serde_json::json!({ "displayName": "a:b?c" });
        assert_eq!(mount_name(&vault, "D:\\Vaults\\x"), "a_b_c");
    }

    #[test]
    fn tolerates_missing_or_malformed_settings() {
        assert_eq!(vault_path_in_settings("{}", 'X', ""), None);
        assert_eq!(vault_path_in_settings("not json", 'X', ""), None);
        assert_eq!(
            vault_path_in_settings(r#"{"directories": 3}"#, 'X', ""),
            None
        );
    }

    #[test]
    fn reads_drive_letter_of_plain_paths_only() {
        assert_eq!(
            path_drive_letter(std::path::Path::new("d:\\Vaults\\Example")),
            Some('D')
        );
        assert_eq!(
            path_drive_letter(std::path::Path::new("\\\\server\\share\\Vault")),
            None
        );
    }
}
