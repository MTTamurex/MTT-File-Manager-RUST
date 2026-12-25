# Third-Party Provenance

This file records the release-sensitive third-party components currently known
to be distributed by the installer or linked into release binaries.

## Runtime DLLs

| Component | Runtime file | Current identity | SHA-256 | License status for public release |
| --- | --- | --- | --- | --- |
| libmpv | `target/release/libmpv-2.dll` | Source family: shinchiro mpv Windows libmpv builds. Exact package: `mpv-dev-x86_64-20260419-git-06f4ce7.7z`, from `https://sourceforge.net/projects/mpv-player-windows/files/libmpv/mpv-dev-x86_64-20260419-git-06f4ce7.7z/download`. Version info: `v0.41.0-514-g06f4ce75a`. File size: `117972992` bytes. Embedded `Comments`: `mpv is distributed under the terms of the GNU General Public License Version 2 or later.` | `AE7B7B6B3ECCC7AEEFF3CBEF30FD175F97B27F1B815F89D0BD0CCA926C8C2D99` | Current binary metadata identifies this DLL as GPLv2+. Treat public installers containing this DLL as GPL-involving distributions unless the DLL is replaced with a confirmed LGPLv2.1+ build and the exact source/build evidence is recorded here. The SourceForge binary archive does not include license files; this repository provides upstream GPL/LGPL texts, notices, and source-location records in `third_party_licenses/`. |
| PDFium | `target/release/pdfium.dll`, `vendor/pdfium.dll` | [bblanchon/pdfium-binaries, chromium/8230](https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8230/pdfium-win-x64.tgz), version `162.0.8230.0`, [PDFium revision](https://pdfium.googlesource.com/pdfium/+/2be387ab2df44893ceeafda0a692c20c48bad941) from `revinfo.json`. Windows x64 standalone with Rust enabled, V8 and XFA disabled. `bin/pdfium.dll`: 7,876,608 bytes. | `1E87882FD4E480FC1CED12D6FB5C1B39F0D920F00A228832422CC8BBC128CB8F` | Distribute `third_party_licenses/pdfium-win-x64/` with the matching package `LICENSE`, `VERSION`, `args.gn` and `licenses/` notices. |

The `pdfium-win-x64.tgz` download is 4,169,186 bytes. Its SHA-256 is
`87e9e231c61305fb571cd18e2fa19f9d95a2f3604bd2214a82153da9bfaebdfa`.
Verify the archive before extracting `bin/pdfium.dll` to `vendor/pdfium.dll`,
then compare the DLL with the hash in the table.

The current `libmpv-2.dll` status is a distribution obligation, not a
distribution prohibition. If this DLL remains in the official installer, keep
the installer notices, keep MTT File Manager source available, and keep
`SOURCE-AVAILABILITY.md` synchronized with the exact mpv binary/source evidence
available for the release. If exact corresponding source evidence cannot be
kept for a future DLL, replace the DLL with a build whose source and build
provenance can be recorded.

## Rust Components With Embedded Native Code

| Component | Cargo package | Current version | License status for public release |
| --- | --- | --- | --- |
| UnRAR 7.01 | `unrar_sys` | `0.5.8` | The Rust bindings are MIT OR Apache-2.0. The embedded UnRAR source uses the upstream UnRAR license and may be used to handle RAR archives, but not to recreate the RAR compression algorithm or develop a RAR-compatible archiver. |
| SQLite 3.54.1 | `libsqlite3-sys` | `0.39.1` | Bundled SQLite is in the public domain. The bindings and `rusqlite` share the MIT notice in `RUSQLITE-LICENSE.txt`. |
| Zstandard 1.6.0 | `zstd-sys` | `2.2.1+zstd.1.6.0` | The Rust crates, generated bindings and legacy decoder notices are included in `ZSTD-LICENSE.txt`. |
| mimalloc 3.3.2 | `libmimalloc-sys` | `0.1.49` | The search service uses the bundled v3 allocator with `mimalloc` `0.1.52`. The MIT notices are in `THIRD_PARTY_NOTICES.md`. |

## Release Checklist

- Confirm the exact `libmpv-2.dll` source archive URL, build project,
  commit/tag, and build flags before each future upgrade. A known shinchiro
  source family is useful for provenance, but does not override the DLL's
  embedded GPL metadata.
- Keep `SOURCE-AVAILABILITY.md` synchronized with each public release.
- If using LGPL libmpv, record evidence that mpv was built without GPL-only
  files and that linked libraries, especially FFmpeg, do not make the resulting
  binary GPL.
- Keep the DLL SHA-256 values in this file and in
  `installer/build_installer.ps1` synchronized.
- Keep the matching PDFium license/notices with any PDFium binary upgrade.
- If `pdfium.dll` is upgraded, replace `third_party_licenses/pdfium-win-x64/`
  with the license bundle from the new binary package and update the package
  version/build args in this file.
- Keep the UnRAR license text with any release that includes RAR extraction.
