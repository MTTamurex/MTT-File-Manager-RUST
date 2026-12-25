# Third-Party Notices

This file highlights bundled, copied, or otherwise redistribution-sensitive
third-party components used by this repository. It is not a full inventory of
every transitive Cargo dependency in Cargo.lock.

Most Rust crates used through Cargo in this project are permissively licensed,
commonly MIT or MIT OR Apache-2.0. The entries below focus on components that
are shipped as files, runtime DLLs, copied scripts, fonts, or statically linked
code with separate terms.

Full license texts and release-sensitive binary provenance are kept in
`third_party_licenses/`. Public installers copy that directory into the
installation folder alongside this notice file.

## Practical Public Distribution Rules

MTT File Manager is intended to be published as a free and open-source project.
The current Windows installer may still include third-party components under
non-Apache terms, especially `libmpv-2.dll` and copied mpv Lua scripts.

For public releases:

- Do not describe the installer as Apache-2.0-only. The repository-authored
  code is Apache-2.0, while the installer is a multi-license bundle.
- Keep `LICENSE`, `NOTICE`, this file, and `third_party_licenses/` with the
  installer.
- Keep the source repository available for the MTT File Manager code shipped in
  each public release.
- Treat the currently shipped `libmpv-2.dll` as GPLv2+ unless it is replaced by
  a confirmed LGPL-compatible build. GPLv2+ is not a distribution ban; it means
  public releases must preserve GPL notices and provide corresponding source
  access or source-location information for the GPL component.
- Do not use UnRAR source code to develop RAR compression or a RAR-compatible
  archiver. The current use is archive handling/extraction.

Source-location notes for public installers are kept in
`third_party_licenses/SOURCE-AVAILABILITY.md`.

## Bundled or copied files

### pcre2-oxide

- Source: https://github.com/BrineStorm/pcre2-oxide
- The app and search service use this Rust port of PCRE2 in Global Search's regex mode.
- License: BSD-3-Clause with the PCRE2 exception; the Unicode tables use Unicode License V3.
- Full texts: `third_party_licenses/PCRE2.txt` and `third_party_licenses/PCRE2-Unicode.txt`.

### BetterCopy

- Source: https://github.com/articulite/BetterCopy
- Reviewed revision: `a3e239bb6bbe60b79df93e6e04ad5e113c40934c`.
- License: MIT; Copyright (c) 2026 BetterCopy Contributors.
- `crates/mtt-copy-engine/` adapts the Win32 copy callback and storage profiling
  approach. The application integration, planning and no-clobber staging are
  local implementations. Upstream GUI, hotkeys, clipboard, move and deletion
  routines are not bundled.
- Preserve the full license at `third_party_licenses/BetterCopy-MIT.txt` with
  distributions. The crate also carries its own copy of the license.

### ModernH

Files:
- `mpv_ui/portable_config/scripts/modernH.lua`
- `mpv_ui/portable_config/script-opts/osc.conf`

Source:
- https://github.com/HarkeshBhatia/ModernH

License:
- LGPL-2.1

Notes:
- These files originate from ModernH and may contain local modifications.
- If you redistribute modified versions, preserve upstream notices and comply
  with applicable LGPL-2.1 obligations for the modified files.
- Full LGPL-2.1 text is included at `third_party_licenses/LGPL-2.1.txt`.

### mpv autoload script

Files:
- `mpv_ui/portable_config/scripts/autoload.lua`

Source:
- https://github.com/mpv-player/mpv/blob/master/TOOLS/lua/autoload.lua

License:
- Upstream mpv project licensing. The mpv repository states GPLv2+ by default,
  or LGPLv2.1+ when built with `-Dgpl=false`.

Notes:
- Treat this file as an upstream mpv component and keep the relevant upstream
  mpv licensing materials with redistributions.
- GPL-2.0 and LGPL-2.1 texts are included in `third_party_licenses/` because
  the applicable terms depend on the exact mpv source/build used.
- mpv license mode notes are included at
  `third_party_licenses/MPV-COPYRIGHT-NOTICE.txt`.
- Source-location notes are included at
  `third_party_licenses/SOURCE-AVAILABILITY.md`.

### mpv OSC backup file

Files:
- `mpv_ui/portable_config/scripts/osc.lua.bak`

Source:
- Backup copy derived from mpv OSC sources.

License:
- Upstream mpv project licensing. The mpv repository states GPLv2+ by default,
  or LGPLv2.1+ when built with `-Dgpl=false`.

Notes:
- This backup file is kept in the repository for reference and is not installed
  by the current installer configuration.
- GPL-2.0 and LGPL-2.1 texts are included in `third_party_licenses/` because
  the applicable terms depend on the exact mpv source/build used.
- mpv license mode notes are included at
  `third_party_licenses/MPV-COPYRIGHT-NOTICE.txt`.
- Source-location notes are included at
  `third_party_licenses/SOURCE-AVAILABILITY.md`.

### Material Design Iconic Font

Files:
- `mpv_ui/portable_config/fonts/Material-Design-Iconic-Font.ttf`

Source:
- https://github.com/zavoloklom/material-design-iconic-font

License:
- The upstream repository `License.md` currently contains the Creative Commons
  Attribution-ShareAlike 4.0 International text.

Notes:
- Upstream project materials have historically referenced multiple license
  descriptors. Review the upstream distribution materials if you plan to
  redistribute this font asset separately or modify it.
- Attribution and the upstream license reference are included at
  `third_party_licenses/MATERIAL-DESIGN-ICONIC-FONT-NOTICE.txt`.

### Lucide icons

Files:
- `assets/icons/lucide/*.svg` (embedded in the executable)
- `assets/icons/command.svg` (command palette button, shared by all packs)

Source:
- https://github.com/lucide-icons/lucide

License:
- ISC License; parts derived from Feather icons are under the MIT License.
- Full text: `third_party_licenses/LUCIDE-LICENSE.txt`.

### Phosphor icons

Files:
- `assets/icons/phosphor/*.svg` (embedded in the executable)
- `assets/icons/phosphor-light/*.svg` and `assets/icons/phosphor-thin/*.svg`

Source:
- https://github.com/phosphor-icons/core

License:
- MIT License. Full text: `third_party_licenses/PHOSPHOR-LICENSE.txt`.

### Fluent UI System Icons

Files:
- `assets/icons/fluent/*.svg` (embedded in the executable)
- `assets/icons/fluent-20/*.svg` (20 px variants)

Source:
- https://github.com/microsoft/fluentui-system-icons

License:
- MIT License. Full text:
  `third_party_licenses/FLUENTUI-SYSTEM-ICONS-LICENSE.txt`.

### Tabler Icons

Files:
- `assets/icons/tabler/*.svg` (embedded in the executable)

Source:
- https://github.com/tabler/tabler-icons

License:
- MIT License. Full text: `third_party_licenses/TABLER-ICONS-LICENSE.txt`.

### Solar Icon Set

Files:
- `assets/icons/solar/*.svg` (embedded in the executable)

Source:
- Solar Icon Set by 480 Design, Line Duotone style:
  https://www.figma.com/community/file/1166831539721848736
- Taken from the npm package `@iconify-json/solar` 1.2.18.

License:
- Creative Commons Attribution 4.0 International (CC BY 4.0).
  Attribution and changes: `third_party_licenses/SOLAR-ICONS-NOTICE.txt`.

Notes:
- Upstream versions and the semantic-name mapping for all five icon packs are
  recorded in `assets/icons/ICON-PACKS.md`.

## Runtime components distributed with builds or installer

### libmpv runtime

Files:
- `target/release/libmpv-2.dll`
- Installer/runtime copies of `libmpv-2.dll`

Source:
- https://github.com/mpv-player/mpv
- https://crates.io/crates/libmpv2 (Rust bindings only)

License:
- The `libmpv2` Rust crate is LGPL-2.1.
- The mpv project states GPLv2+ by default, or LGPLv2.1+ when built with
  `-Dgpl=false`.

Notes:
- The applicable redistribution terms depend on the exact `libmpv-2.dll` binary
  you ship.
- Prefer a shared-library LGPL build if you want simpler downstream
  redistribution terms.
- The currently staged `libmpv-2.dll` is the shinchiro SourceForge package
  `mpv-dev-x86_64-20260419-git-06f4ce7.7z`, has version metadata
  `v0.41.0-514-g06f4ce75a`, SHA-256
  `AE7B7B6B3ECCC7AEEFF3CBEF30FD175F97B27F1B815F89D0BD0CCA926C8C2D99`, and an
  embedded comment stating that mpv is distributed under the GNU GPL version 2
  or later.
- Before publishing a public installer, record the exact DLL source/build
  evidence in `third_party_licenses/PROVENANCE.md`. Treat the DLL as GPLv2+
  unless that evidence proves LGPLv2.1+ eligibility for the shipped binary and
  its linked dependencies.
- mpv license mode notes are included at
  `third_party_licenses/MPV-COPYRIGHT-NOTICE.txt`.
- Source-location notes are included at
  `third_party_licenses/SOURCE-AVAILABILITY.md`.

### PDFium runtime

Files:
- `target/release/pdfium.dll`
- Installer/runtime copies of `pdfium.dll`

Source:
- https://pdfium.googlesource.com/pdfium/
- https://github.com/bblanchon/pdfium-binaries

License:
- `pdfium-render` `0.9.8` (Rust bindings, `pdfium_8179` and `thread_safe`) is MIT OR Apache-2.0.
- PDFium itself remains under its upstream license and third-party notices.
- The `pdfium-binaries` packaging repository is MIT, but that does not replace
  PDFium's own licensing obligations.

Notes:
- Keep the license information and notices that correspond to the specific
  PDFium build you redistribute.
- `pdfium.dll` comes from the [chromium/8230 Windows x64 package](https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8230/pdfium-win-x64.tgz).
  Its `VERSION` records `162.0.8230.0` and `args.gn` specifies a standalone
  build with Rust enabled and V8/XFA disabled.
- The matching package license bundle is copied to
  `third_party_licenses/pdfium-win-x64/` and is included by public installers.

## DOCX and XLSX viewer dependencies

### BetterOffice OOXML engines

Components:
- DOCX: `betteroffice-docx-edit`, `betteroffice-docx-layout`,
  `betteroffice-docx-parse`, `betteroffice-docx-raster`, and
  `betteroffice-ooxml-text`, and `betteroffice-ooxml-diff`.
- XLSX: `betteroffice-xlsx`, `betteroffice-xlsx-calc`,
  `betteroffice-xlsx-model`, `betteroffice-xlsx-ops`,
  `betteroffice-xlsx-parse`, `betteroffice-xlsx-raster`, and
  `betteroffice-xlsx-render`.
- Shared: `betteroffice-drawingml` and `betteroffice-opc`.
- All listed crates are pinned to version `0.3.0` in the resolved dependency
  graph.

Source:
- https://github.com/openooxml/betteroffice
- https://crates.io/crates/betteroffice-docx-parse
- https://crates.io/crates/betteroffice-xlsx

License:
- The pinned BetterOffice DOCX and XLSX crates declare Apache-2.0. The complete
  license text is included in the top-level `LICENSE` file.

Attribution:
- The upstream notice is reproduced in
  `third_party_licenses/BETTEROFFICE-NOTICE.txt` and included in public
  installers.
- The application uses BetterOffice's native OOXML parsing, layout/model, and
  rendering crates for read-only DOCX and XLSX viewers. It does not redistribute
  BetterOffice's editor UI or font assets.

### Yrs

Component:
- Yrs `0.27.3`, required transitively by BetterOffice and vendored under
  `vendor/yrs`. `vendor/yrs/src/block.rs` has one equivalent syntax change so
  the dependency builds with stable Rust; the patch is documented in
  `vendor/yrs/PATCHES.md`.

Source:
- https://github.com/y-crdt/y-crdt
- https://crates.io/crates/yrs/0.27.3

License:
- MIT. The full text is included in `third_party_licenses/YRS-LICENSE.txt`
  and `vendor/yrs/LICENSE`.

Attribution:
- Copyright (c) 2020 Bartosz Sypytkowski and Kevin Jahns.

### Shared raster and ZIP support

Components:
- `dashmap` `6.2.1`, MIT; its license text is in
  `third_party_licenses/DASHMAP-LICENSE.txt`.
- `quick-xml` `0.41.0`, MIT; its license text is in
  `third_party_licenses/QUICK-XML-LICENSE.txt`.
- `zip` `9.10.1`, MIT; its license text is in
  `third_party_licenses/ZIP-8-LICENSE.txt`.
- `tiny-skia` and `tiny-skia-path` `0.12.0`, used by BetterOffice's native
  DOCX/XLSX raster backends; both are BSD-3-Clause.
- `libz-rs-sys` and `zlib-rs` `0.5.5`, used by BetterOffice's OPC ZIP reader;
  both use the Zlib license.
- `ryu-js` `1.0.3`, used by BetterOffice serialization. Its Apache-2.0 OR
  BSL-1.0 terms are used under the Apache-2.0 option.

License texts:
- `third_party_licenses/DASHMAP-LICENSE.txt`
- `third_party_licenses/QUICK-XML-LICENSE.txt`
- `third_party_licenses/ZIP-8-LICENSE.txt`
- `third_party_licenses/TINY-SKIA-LICENSE.txt`
- `third_party_licenses/ZLIB-RS-LICENSE.txt`
- The Apache-2.0 text is in the top-level `LICENSE`.

## Statically linked or embedded code

### Search protocol, syntax highlighting and service allocator

- [serde-wincode](https://crates.io/crates/serde-wincode/0.1.2) `0.1.2` and
  [wincode](https://crates.io/crates/wincode/0.6.3) `0.6.3` use Apache-2.0.
  `pastey` `0.2.4` is used under its Apache-2.0 option. The license text is
  in the top-level `LICENSE`.
- [syntect](https://github.com/trishume/syntect/tree/8e5b9a72db01a99037efde3e8852e217947d929d)
  supplies the embedded syntax and theme data. This Git revision uses
  `serde-wincode`. The syntax definitions come from
  [Sublime Text Packages](https://github.com/sublimehq/Packages/tree/69457400c2f16440b8b711d28448c5c6fd31c08b).
  The theme sources and their licenses are in syntect's `testdata` submodules.
- [mimalloc](https://github.com/microsoft/mimalloc/tree/v3.3.2) `3.3.2` is
  linked into the search service through the Rust crates `mimalloc` `0.1.52`
  and `libmimalloc-sys` `0.1.49`.

Sublime Text Packages, except where individual files specify other terms:

```text
Permission to copy, use, modify, sell and distribute this
software is granted. This software is provided "as is" without
express or implied warranty, and with no claim as to its
suitability for any purpose.
```

MIT License (syntect, Rust and YAML syntax definitions, bundled themes,
mimalloc and its Rust bindings):

```text
Copyright (c) 2017 Tristan Hume, Keith Hall, Google Inc and other contributors
Copyright (c) 2015 FichteFoll
Copyright (c) 2015 Seth Lopez
Copyright (c) 2016 Koen Lageveen
Copyright (c) 2013 Gadzhi Kharkharov
Copyright (c) 2018-2025 Microsoft Corporation, Daan Leijen
Copyright 2019 Octavian Oncescu

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### Archive and database libraries

- `sevenz-rust2` `0.30.0` and `lzma-rust2` `0.26.1` and `0.27.0` use
  Apache-2.0. The text is in the top-level `LICENSE`.
- `zstd`, `zstd-safe` and `zstd-sys` bundle Zstandard `1.6.0`. The BSD
  notices are in `third_party_licenses/ZSTD-LICENSE.txt`.
- `rusqlite` `0.41.1` and `libsqlite3-sys` `0.39.1` use the MIT license in
  `third_party_licenses/RUSQLITE-LICENSE.txt`. The bundled SQLite `3.54.1`
  source is in the public domain (https://sqlite.org/copyright.html).

### unrar

Component:
- UnRAR `7.01` archive extraction support compiled via `unrar_sys` `0.5.8`.

Source:
- https://github.com/muja/unrar.rs
- https://crates.io/crates/unrar_sys

License:
- The Rust bindings are MIT OR Apache-2.0.
- The embedded UnRAR sources use the upstream UnRAR license.

Notes:
- Distributing binaries with UnRAR support may trigger additional upstream
  notice obligations.
- The upstream UnRAR license text is included at
  `third_party_licenses/UNRAR-LICENSE.txt`.

## Historical references

The README credits the anthonybaldwin RTX HDR / RTX VSR gist as an early
development reference. The current `mpv_ui/portable_config/scripts/vsr.lua`
implementation has been reworked in-repository and is not treated here as a
copied third-party file.
