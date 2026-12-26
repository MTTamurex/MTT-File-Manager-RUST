//! Both video players use the same installed resources, including in Cargo builds.
use std::os::windows::fs::MetadataExt;
use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, EnumDisplaySettingsW, DEVMODEW, DISPLAY_DEVICEW,
    DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, ENUM_CURRENT_SETTINGS,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

// mpv expands ~~/ against config-dir. Keeping the directory out of this list
// also avoids interpreting semicolons in the installation path as separators.
const SCRIPTS: &str = "~~/scripts/autoload.lua;~~/scripts/modernH.lua;~~/scripts/vsr.lua";

fn installed_config(exe_dir: &Path) -> Option<String> {
    if !exe_dir.is_absolute() {
        return None;
    }
    let ui = exe_dir.join("mpv_ui");
    let config = ui.join("portable_config");
    for dir in [
        &ui,
        &config,
        &config.join("scripts"),
        &config.join("script-opts"),
        &config.join("fonts"),
    ] {
        let meta = dir.symlink_metadata().ok()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return None;
        }
    }
    for resource in ["mpv.conf", "input.conf", "script-opts/osc.conf"]
        .into_iter()
        .chain(SCRIPTS.split(';').map(|script| &script[3..]))
    {
        let meta = config.join(resource).symlink_metadata().ok()?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return None;
        }
    }
    Some(config.to_str()?.replace('\\', "/"))
}

pub(crate) fn resolve() -> Option<String> {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|exe| installed_config(exe.parent()?));
    if dir.is_none() {
        log::warn!("Bundled mpv configuration unavailable; using internal controls");
    }
    dir
}

pub(crate) fn create_player(
    initialize: impl FnOnce(mpv::MpvInitializer) -> Result<(), mpv::Error>,
) -> Result<mpv::Mpv, mpv::Error> {
    #[cfg(target_env = "msvc")]
    {
        use std::sync::OnceLock;
        use windows::Win32::System::LibraryLoader::{
            LoadLibraryExW, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        };

        // The MSVC delay-load helper raises an exception for a missing DLL.
        // Check it first and keep the module loaded for the lifetime of the
        // imported functions, including any outstanding playback threads.
        static AVAILABLE: OnceLock<bool> = OnceLock::new();
        if !*AVAILABLE.get_or_init(|| {
            let flags = LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
            match unsafe { LoadLibraryExW(windows::core::w!("libmpv-2.dll"), None, flags) } {
                Ok(_) => true,
                Err(error) => {
                    log::error!("[MPV] Playback runtime unavailable: {error}");
                    false
                }
            }
        }) {
            return Err(mpv::Error::Null);
        }
    }
    mpv::Mpv::with_initializer(initialize)
}

pub(crate) fn configure(init: &mpv::MpvInitializer, dir: Option<&str>) -> Result<(), mpv::Error> {
    // Never scan script directories. Only enable configuration after mpv has
    // accepted the explicit directory; an error must not enable its defaults.
    init.set_option("load-scripts", false)?;
    // Both players open user-selected media and need linked MKV chapters.
    // Neither needs mpv to discover or launch external URL downloaders.
    init.set_option("ytdl", false)?;
    if let Some(dir) = dir {
        init.set_option("config-dir", dir)?;
        init.set_option("config", true)?;
        init.set_option("scripts", SCRIPTS)?;
    } else {
        init.set_option("config", false)?;
    }
    Ok(())
}

/// Preserve VSR's widest-active-display selection. EnumDisplaySettingsW
/// reports physical pixels even when the desktop uses DPI scaling.
pub(super) fn physical_display() -> Option<(u32, u32)> {
    let mut widest = None;
    for index in 0.. {
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: both output buffers are sized, initialized and live through each call.
        if !unsafe { EnumDisplayDevicesW(None, index, &mut device, 0) }.as_bool() {
            break;
        }
        if !device
            .StateFlags
            .contains(DISPLAY_DEVICE_ATTACHED_TO_DESKTOP)
        {
            continue;
        }
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let name = PCWSTR(device.DeviceName.as_ptr());
        if unsafe { EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool()
            && mode.dmPelsWidth > 0
            && mode.dmPelsHeight > 0
            && widest.is_none_or(|(width, _)| mode.dmPelsWidth > width)
        {
            widest = Some((mode.dmPelsWidth, mode.dmPelsHeight));
        }
    }
    widest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_bundle_next_to_the_executable_is_considered() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("Folder; ü");
        let config = base.join("mpv_ui/portable_config");
        for dir in ["scripts", "script-opts", "fonts"] {
            std::fs::create_dir_all(config.join(dir)).unwrap();
        }
        for file in [
            "mpv.conf",
            "input.conf",
            "script-opts/osc.conf",
            "scripts/modernH.lua",
            "scripts/autoload.lua",
        ] {
            std::fs::write(config.join(file), []).unwrap();
        }
        assert!(installed_config(&base).is_none());
        std::fs::write(config.join("scripts/vsr.lua"), []).unwrap();
        assert_eq!(
            installed_config(&base),
            Some(config.to_str().unwrap().replace('\\', "/"))
        );
        let nested = base.join("bin");
        std::fs::create_dir(&nested).unwrap();
        assert!(installed_config(&nested).is_none());
        assert!(installed_config(Path::new(".")).is_none());
    }

    #[test]
    fn libmpv_uses_only_bundled_scripts_or_no_external_scripts() {
        let staged = Path::new(env!("OUT_DIR")).ancestors().nth(3).unwrap();
        let dir = installed_config(staged).expect("Cargo must stage the mpv UI");
        for config in [None, Some(dir.as_str())] {
            let player = create_player(|init| {
                configure(&init, config)?;
                init.set_option("vo", "null")?;
                init.set_option("ao", "null")?;
                init.set_option("osc", false)?;
                init.set_option("script-opts", "vsr-width=1920,vsr-height=1080")
            })
            .unwrap();
            assert!(!player.get_property::<bool>("options/load-scripts").unwrap());
            assert!(!player.get_property::<bool>("options/ytdl").unwrap());
            assert_eq!(
                player.get_property::<bool>("options/config").unwrap(),
                config.is_some()
            );
            assert_eq!(
                player.get_property::<String>("options/scripts").unwrap(),
                config.map_or("", |_| SCRIPTS)
            );
            if let Some(config) = config {
                assert_eq!(
                    player.get_property::<String>("options/config-dir").unwrap(),
                    config
                );
            }
        }
    }
}
