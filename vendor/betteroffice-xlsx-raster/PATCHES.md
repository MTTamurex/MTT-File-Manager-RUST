# Direct RGBA output

Source: `betteroffice-xlsx-raster` 0.3.0 from crates.io, BetterOffice commit
`34b9e93a657158fcf3d1d1035df3202031625bdd`, `crates/xlsx-raster`.
LICENSE and NOTICE come from the same release. The embedded Carlito font
retains its OFL license under `assets`.

`src/lib.rs` exposes `render_rgba` so the viewer can consume the original
unpremultiplied pixels directly. The upstream `render_png` API uses the same
rendering path and retains its encoder settings.

The path agreement test uses the upstream fixture from
`packages/xlsx/test-fixtures` copied into `tests` for standalone builds.
