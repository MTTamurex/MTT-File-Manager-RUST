//! Exercise the real rule catalog, scan and review with an isolated profile.

use super::*;
use crate::app::cleanup_state::CleanupState;
use crate::domain::cleanup::CleanupCategoryId::{self, *};
use std::path::Path;

const PROFILE: &str = "MTT_CLEANUP_TEST_PROFILE";
const CANDIDATES: &[(&str, CleanupCategoryId)] = &[
    (r"local\Temp\user.tmp", UserTemp),
    (r"system\Temp\system.tmp", SystemTemp),
    (r"local\D3DSCache\file.bin", DirectXShaderCache),
    (
        r"shared\Microsoft\Windows\WER\ReportQueue\report",
        ErrorReports,
    ),
    (r"local\CrashDumps\app.dmp", CrashDumps),
    (
        r"local\Microsoft\Windows\Explorer\thumbcache_1.db",
        ExplorerThumbnailCache,
    ),
    (r"local\npm-cache\_cacache\content", DevelopmentCaches),
    (r"local\pip\Cache\http\entry", DevelopmentCaches),
    (r"local\pip\Cache\http-v2\entry", DevelopmentCaches),
    (r"local\NuGet\v3-cache\entry", DevelopmentCaches),
    (
        r"user\AppData\LocalLow\NVIDIA\PerDriverVersion\DXCache\file.bin",
        GpuShaderCache,
    ),
    (r"local\AMD\DxCache\file.bin", GpuShaderCache),
    (r"local\Intel\ShaderCache\file.bin", GpuShaderCache),
    (
        r"local\Microsoft\Windows\WER\ReportArchive\report",
        UserErrorReports,
    ),
    (r"system\Minidump\file.DMP", WindowsMinidumps),
];

#[test]
fn cleanup_review_offers_ten_categories_and_keeps_non_cache_files_out() {
    // The catalog reads process-wide variables. Override them only for a
    // child running this test, leaving other tests and the user's data alone.
    if let Some(root) = std::env::var_os(PROFILE) {
        check_review(Path::new(&root));
        return;
    }
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let retained = [
        r"user\project\src\file.rs",
        r"user\project\node_modules\package\file.js",
        r"user\.nuget\packages\package\file.dll",
        r"local\npm-cache\config",
        r"local\pip\Cache\wheels\package.whl",
        r"local\NuGet\NuGet.Config",
        r"local\AMD\settings.ini",
        r"local\Microsoft\Windows\Explorer\thumbcache_notes.txt",
        r"system\Minidump\notes.txt",
        r"system\Minidump\folder\other.dmp",
    ];
    for relative in CANDIDATES.iter().map(|&(name, _)| name).chain(retained) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"test").unwrap();
    }
    let module = module_path!().split_once("::").unwrap().1;
    let name =
        format!("{module}::cleanup_review_offers_ten_categories_and_keeps_non_cache_files_out");
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name, "--nocapture"])
        .env(PROFILE, root)
        .env("TEMP", root.join(r"local\Temp"))
        .env("LOCALAPPDATA", root.join("local"))
        .env("USERPROFILE", root.join("user"))
        .env("SystemRoot", root.join("system"))
        .env("windir", root.join("system"))
        .env("ProgramData", root.join("shared"))
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn check_review(root: &Path) {
    let categories = categories_for_drive(root.ancestors().last().unwrap());
    assert_eq!(categories.len(), 10);
    assert!(categories
        .iter()
        .flat_map(|c| &c.roots)
        .all(|p| p.starts_with(root)));
    let mut state = CleanupState::new();
    state.set_age_filter(CleanupAge::Any);
    state.begin_scan(now_unix());
    let (sender, receiver) = mpsc::channel();
    run_cleanup_scan(CleanupScanJob {
        categories,
        cutoff_unix: state.scan_cutoff_unix,
        cancel: state.scan_cancel.clone(),
        progress: state.scan_progress.clone(),
        sender,
        generation: state.current_scan_generation(),
    });
    let CleanupScanMessage::Completed {
        candidates,
        truncated,
        ..
    } = receiver.recv().unwrap()
    else {
        panic!("scan failed");
    };
    assert!(!truncated);
    assert_eq!(candidates.len(), CANDIDATES.len());
    for &(relative, id) in CANDIDATES {
        assert!(
            candidates
                .iter()
                .any(|c| c.path == root.join(relative) && c.category_id == id),
            "{relative}"
        );
    }
    state.accept_scan_result(candidates, truncated);
    assert_eq!(state.selection.groups().len(), 10);
    assert_eq!(state.selection.selected_count(), 6);
    assert_eq!(state.selection.selected_bytes(), 24);
    for &(relative, id) in &CANDIDATES[6..] {
        state.selection.set_category_selected(id, true);
        assert!(state
            .selection
            .selected_items()
            .iter()
            .any(|c| c.path == root.join(relative)));
    }
    assert_eq!(state.selection.selected_count(), CANDIDATES.len());
}
