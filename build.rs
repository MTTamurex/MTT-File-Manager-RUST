fn main() {
    register_locale_rebuild_inputs();

    // Unoptimized startup and UI frames can exceed MSVC's 1 MiB main-stack
    // default. Reserve address space, not committed RAM, for debug builds only.
    // Keep the event loop on the main thread and leave release builds unchanged.
    if std::env::var("TARGET").is_ok_and(|target| target.ends_with("-windows-msvc")) {
        if std::env::var("PROFILE").as_deref() == Ok("debug") {
            println!("cargo:rustc-link-arg-bin=mtt-file-manager=/STACK:8388608");
        }

        // File browsing doesn't need the playback DLL before main. The first
        // player creates its instance through mpv_config::create_player.
        println!("cargo:rustc-link-arg-bin=mtt-file-manager=/DELAYLOAD:libmpv-2.dll");
        println!("cargo:rustc-link-arg-bin=mtt-file-manager=delayimp.lib");
    }

    #[cfg(target_os = "windows")]
    stage_pdfium_runtime();

    #[cfg(target_os = "windows")]
    stage_mpv_ui();

    // Embed Windows icon resource
    #[cfg(target_os = "windows")]
    {
        use std::env;
        use std::path::PathBuf;

        // Get the manifest directory (project root)
        let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
        let icon_path = PathBuf::from(&manifest_dir).join("appicon.ico");

        // Check if ICO file exists
        if icon_path.exists() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon(icon_path.to_str().unwrap());
            res.set("FileDescription", "MTT File Manager");
            res.set("ProductName", "MTT File Manager");
            res.set("CompanyName", "MTT");

            // Embed application manifest for Per-Monitor V2 DPI awareness
            // and Windows 10/11 compatibility.  Without this, the DWM applies
            // bitmap-scaling which adds overhead and visual blur.
            let manifest_path = PathBuf::from(&manifest_dir).join("app.manifest");
            if manifest_path.exists() {
                println!("cargo:rerun-if-changed={}", manifest_path.display());
                res.set_manifest_file(manifest_path.to_str().unwrap());
            }

            // Compile the resource
            if let Err(e) = res.compile() {
                eprintln!("Warning: Could not embed icon: {}", e);
            } else {
                println!("cargo:rerun-if-changed={}", icon_path.display());
            }
        } else {
            eprintln!("Warning: appicon.ico not found at {}", icon_path.display());
            eprintln!("Using default Windows icon.");
        }
    }
}

fn register_locale_rebuild_inputs() {
    use std::env;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn visit_locale_files(dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit_locale_files(&path);
                continue;
            }

            let extension = path.extension().and_then(|ext| ext.to_str());
            if matches!(extension, Some("yml" | "yaml" | "json" | "toml")) {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let locales_dir = manifest_dir.join("locales");
    println!("cargo:rerun-if-changed={}", locales_dir.display());
    visit_locale_files(&locales_dir);
}

#[cfg(target_os = "windows")]
fn stage_mpv_ui() {
    use std::path::PathBuf;

    // Give cargo run (including --release) the same layout as the installer.
    // Neither player needs to search the working directory or the source tree.
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let profile = out.ancestors().nth(3).expect("Cargo profile directory");
    let config = "mpv_ui/portable_config";
    for asset in [
        "mpv.conf",
        "input.conf",
        "scripts/autoload.lua",
        "scripts/modernH.lua",
        "scripts/vsr.lua",
        "script-opts/osc.conf",
        "fonts/Material-Design-Iconic-Font.ttf",
    ] {
        let source = PathBuf::from(config).join(asset);
        println!("cargo:rerun-if-changed={}", source.display());
        let destination = profile.join(&source);
        std::fs::create_dir_all(destination.parent().unwrap()).expect("stage mpv UI directory");
        std::fs::copy(source, destination).expect("stage mpv UI resource");
    }
}

#[cfg(target_os = "windows")]
fn stage_pdfium_runtime() {
    use std::env;
    use std::fs;
    use std::path::{Path, PathBuf};

    println!("cargo:rerun-if-env-changed=PDFIUM_DYNAMIC_LIB_PATH");
    println!("cargo:rerun-if-env-changed=PDFIUM_SKIP_HASH_CHECK");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let target_dir = PathBuf::from(env::var("OUT_DIR").unwrap())
        .ancestors()
        .nth(3)
        .map(Path::to_path_buf);

    let Some(target_dir) = target_dir else {
        eprintln!("Warning: could not resolve target directory for pdfium.dll staging");
        return;
    };

    let dll_name = "pdfium.dll";
    let source = env::var_os("PDFIUM_DYNAMIC_LIB_PATH")
        .map(PathBuf::from)
        .map(|dir| dir.join(dll_name))
        .filter(|path| path.exists())
        .or_else(|| {
            [
                manifest_dir.join("vendor").join(dll_name),
                manifest_dir.join("vendor").join("pdfium").join(dll_name),
            ]
            .into_iter()
            .find(|path| path.exists())
        });

    let Some(source) = source else {
        println!("cargo:warning=pdfium.dll not found in vendor/ or PDFIUM_DYNAMIC_LIB_PATH; standalone PDF viewer will require the runtime to be staged manually.");
        return;
    };

    // SEC: Verify pdfium.dll integrity before staging. Supply-chain attack
    // via PDFIUM_DYNAMIC_LIB_PATH could replace the DLL with a malicious one.
    // Set PDFIUM_SKIP_HASH_CHECK=1 only during intentional pdfium upgrades
    // (ignored in release builds — always verify).
    let is_release = env::var("PROFILE").as_deref() == Ok("release");
    let skip_requested = env::var("PDFIUM_SKIP_HASH_CHECK").as_deref() == Ok("1");
    if is_release || !skip_requested {
        verify_pdfium_hash(&source);
    }

    let destination = target_dir.join(dll_name);

    if let Err(err) = fs::copy(&source, &destination) {
        eprintln!(
            "Warning: failed to stage pdfium.dll from {} to {}: {}",
            source.display(),
            destination.display(),
            err
        );
    } else {
        println!("cargo:rerun-if-changed={}", source.display());
    }
}

#[cfg(target_os = "windows")]
fn verify_pdfium_hash(path: &std::path::Path) {
    use sha2::{Digest, Sha256};

    // Known good SHA-256 hash of the vendored pdfium.dll.
    // Update this value when upgrading the pdfium binary.
    const EXPECTED_SHA256: &str =
        "1E87882FD4E480FC1CED12D6FB5C1B39F0D920F00A228832422CC8BBC128CB8F";

    let data = std::fs::read(path).unwrap_or_else(|e| {
        panic!(
            "Failed to read pdfium.dll at {} for hash verification: {}",
            path.display(),
            e,
        );
    });

    let hash = Sha256::digest(&data);
    let hex = format!("{:X}", hash);

    if hex != EXPECTED_SHA256 {
        panic!(
            "\n\n*** PDFIUM INTEGRITY CHECK FAILED ***\n\
             Source:   {}\n\
             Expected: {}\n\
             Actual:   {}\n\n\
             If you are intentionally upgrading pdfium.dll, update EXPECTED_SHA256\n\
             in build.rs to the new hash, or set PDFIUM_SKIP_HASH_CHECK=1 for this build.\n",
            path.display(),
            EXPECTED_SHA256,
            hex,
        );
    }
}
