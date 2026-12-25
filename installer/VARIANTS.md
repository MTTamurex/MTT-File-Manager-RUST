# Installer editions

The standard edition checks for updates and opens the official release page in
the browser. The no-update edition omits update checks. Both editions are built
from the same source tree.

## Cargo feature

`online-updates` is enabled by default. It controls the update state, network
client, release-note renderer, and update UI. Its exclusive dependencies
(`reqwest`, `semver`) are optional. Both editions use `egui_commonmark` in the
text viewer and preview panel, with external image and HTTP loaders disabled.
Neither edition builds or packages `mtt-updater.exe`. The standard edition opens
the official release page only after the user clicks **Download update**.

```powershell
# Standard edition (default features).
cargo build --release --workspace --locked

# No-update edition; keep filesystem watching enabled.
cargo build --release --workspace --locked --no-default-features --features notify-watcher
```

Use the installer script below for release packaging, rather than packaging
arbitrary binaries from the shared `target/release` directory.

## Build installers

Run from the repository root with the usual Rust, native-library, Inno Setup,
and runtime DLL prerequisites available:

```powershell
# Standard edition (equivalent to -Variant Standard).
.\installer\build_installer.ps1

# No-update edition only.
.\installer\build_installer.ps1 -Variant NoUpdate

# Both installers, sequentially, from this source tree.
.\installer\build_installer.ps1 -Variant Both
```

The script uses separate Cargo target directories:

- Standard: `target/installer-browser-updates/release`
- No-update: `target/installer-no-update/release`

Each directory receives verified runtime DLLs staged from `target/release` if
they are not already present. The existing DLL hash checks remain mandatory.
The installer no longer builds or registers a signed MSIX package or Explorer
command DLL. Obsolete integration files are removed during installation; no MSIX
registration or unregistration scripts are packaged or executed.
An inert `RunOnceId` override prevents older uninstall logs from invoking the
removed package-cleanup script during a later uninstall.

The script passes the selected build directory to Inno Setup. Neither package
includes a helper, even if an unrelated helper exists elsewhere.
`-SkipBuild` requires a build of the same edition that passed the path check.
It rechecks executable and DLL hashes and scans the binaries again. Run without
`-SkipBuild` after source changes and the first time you use the path check.

### Local paths in release binaries

For installer builds, the script remaps the profile, Cargo home and repository
prefixes in Rust output and trims native source paths with MSVC. Before starting
Inno Setup it checks both executables for those prefixes in UTF-8 and UTF-16LE.
If a compiler leaves a prefix in place, packaging stops. This check covers the
specified paths only. Keep the Cargo target directories and build logs private.

The script scopes `CARGO_ENCODED_RUSTFLAGS` and `_CL_` to the Cargo invocation.
Cargo gives the encoded flags precedence over `rustflags` in configuration files.
Pass any required additional compiler options through `RUSTFLAGS` or
`CARGO_ENCODED_RUSTFLAGS`. Ordinary Cargo builds are unchanged.

### Installer files

Outputs in `installer/output`:

- `MTT-File-Manager-Setup-<version>.exe`
- `MTT-File-Manager-Setup-<version>-no-update.exe`

Both installers use the same application identity and installation location.
Only one edition is installed at a time. Existing update preferences are left
untouched when switching; the no-update edition neither reads nor acts on them.
The previous automatic-install preference is ignored, not erased. Both editions
remove `mtt-updater.exe` left in the application directory by older installations;
neither edition builds, packages, or invokes it. The standard target directory
remains separate from earlier integrated-updater builds. The standard installer
retains its original asset name so already-installed integrated updaters can
find this release.

## Validation and release hashes

```powershell
cargo check --workspace --all-targets --locked
cargo check --workspace --all-targets --locked --no-default-features --features notify-watcher
.\installer\tests\test_build_paths.ps1
.\installer\tests\test_update_variants.ps1
.\installer\tests\test_retired_cleanup.ps1
```

The installer test uses temporary stand-in files and directs both compiler
checks to the temporary directory. Inno Setup cleans its output directory even
with `/O-`, so the test must always override `OutputDir`.
The retired-cleanup test runs minimal installers only inside its temporary
directory, without registering an installed application or creating services.
It checks missing files, repeated installation, removal of retired files, and
suppression of the obsolete command retained in an earlier uninstall log.

Rebuilding changes the artifact hashes. Recompute SHA-256 values and scan the
exact final installers before referring to their results in release notes.
`SHA256SUMS-0.2.9.txt` identifies the already-prepared v0.2.9 files only, not future
rebuilds. Renaming an existing installer does not change its hash.
