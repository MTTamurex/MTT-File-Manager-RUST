# Icon packs

The `lucide/`, `phosphor/`, `fluent/` and `tabler/` folders hold a curated subset of
third-party SVG icons used by the "Icon pack" appearance setting. Each file is
renamed to the app's semantic icon name, so every pack exposes the same file
names. The root `assets/icons/*.svg` files are the default (Windows) pack.

| Pack | Upstream | Commit | Path | License |
| --- | --- | --- | --- | --- |
| Lucide | https://github.com/lucide-icons/lucide | `c7977adf07596b573bb01ff83e9c29501d1e341b` | `icons/<name>.svg` | ISC (`third_party_licenses/LUCIDE-LICENSE.txt`) |
| Phosphor | https://github.com/phosphor-icons/core | `2b75f3ad12b420c9504ef05df8d2564a28f8500e` | `assets/regular/<name>.svg` | MIT (`third_party_licenses/PHOSPHOR-LICENSE.txt`) |
| Phosphor Light / Thin | same | same | `assets/light/<name>-light.svg`, `assets/thin/<name>-thin.svg` | same |
| Fluent UI System Icons | https://github.com/microsoft/fluentui-system-icons | `b9d852d0c2b4d4a8e3c23873b83afae8964d74e1` | `assets/<Name>/SVG/ic_fluent_<name>_24_regular.svg` | MIT (`third_party_licenses/FLUENTUI-SYSTEM-ICONS-LICENSE.txt`) |
| Fluent 20 px | same | same | `assets/<Name>/SVG/ic_fluent_<name>_20_regular.svg` | same |
| Tabler Icons | https://github.com/tabler/tabler-icons | `ee6275cfcf4b3b656d5615ec1f0916053fe626a5` | `icons/outline/<name>.svg` | MIT (`third_party_licenses/TABLER-ICONS-LICENSE.txt`) |

Normalisation:
- Fluent: `fill="#212121"` replaced with `fill="currentColor"` so icons can be
  recoloured. Two icons only exist at 20 px and use the `_20_regular` file.
- Tabler: the leading `<!-- tags ... -->` metadata comment is removed.
- Lucide and Phosphor: unmodified.

Icon weight (Thin / Medium / Regular setting):
- Lucide and Tabler: one file per icon; the root `stroke-width="2"` is
  rewritten at load time to 1 (Thin), 1.5 (Medium) or kept at 2 (Regular).
- Phosphor: `phosphor-thin/`, `phosphor-light/` (Medium) and `phosphor/` (Regular),
  with the same upstream names as the regular column below.
- Fluent: `fluent-20/` (Medium; its 20 px grid draws thinner lines) and
  `fluent/` (Regular). Same names as below, with the `_20_regular` suffix.
  Thin is not offered: upstream has a Light style for only part of these icons,
  and a saved Thin choice draws as Medium.

To add an icon, add `<name>.svg` to all seven folders and the name to the list
in `src/embedded_assets/icon_packs.rs`; a missing file fails the build.

## Semantic name → upstream name

| Semantic name | Lucide | Phosphor (regular) | Fluent (`_24_regular`) | Tabler (outline) |
| --- | --- | --- | --- | --- |
| `broom` | `brush-cleaning` | `broom` | `broom` | `eraser` |
| `close` | `x` | `x` | `dismiss` | `x` |
| `cloud` | `cloud` | `cloud` | `cloud` | `cloud` |
| `compress` | `archive` | `archive` | `archive` | `archive` |
| `computer` | `computer` | `desktop-tower` | `desktop_tower` | `device-desktop` |
| `copy` | `copy` | `copy` | `copy` | `copy` |
| `cut` | `scissors` | `scissors` | `cut` | `cut` |
| `delete` | `trash` | `trash` | `delete` | `trash` |
| `desktop` | `monitor` | `desktop` | `desktop` | `device-imac` |
| `disk_analysis` | `chart-pie` | `chart-pie` | `data_pie` | `chart-pie` |
| `documents` | `files` | `files` | `document_multiple` | `files` |
| `downloads` | `folder-down` | `download-simple` | `arrow_download` | `folder-down` |
| `drive` | `hard-drive` | `hard-drive` | `hard_drive` | `database` |
| `drive_network` | `server` | `hard-drives` | `server` | `server` |
| `drive_optical` | `disc` | `disc` | `record` | `disc` |
| `drive_removable` | `usb` | `usb` | `usb_stick` | `device-usb` |
| `dual_panel` | `columns-2` | `square-split-horizontal` | `split_vertical` | `columns-2` |
| `eject` | `eject` | `eject` | `arrow_eject` (20 px) | `player-eject` |
| `export_listing` | `file-output` | `export` | `document_arrow_right` | `file-export` |
| `external-link` | `external-link` | `arrow-square-out` | `open` | `external-link` |
| `extract_all` | `package-open` | `package` | `archive_arrow_back` | `package-export` |
| `eye` | `eye` | `eye` | `eye` | `eye` |
| `file` | `file` | `file` | `document` | `file` |
| `file_archive` | `file-archive` | `file-zip` | `folder_zip` | `file-zip` |
| `file_audio` | `file-music` | `file-audio` | `music_note_2` | `file-music` |
| `file_code` | `file-code` | `file-code` | `code` | `file-code` |
| `file_disk_image` | `disc-3` | `disc` | `storage` | `disc` |
| `file_document` | `file-text` | `file-doc` | `document_text` | `file-text` |
| `file_executable` | `app-window` | `app-window` | `app_generic` | `app-window` |
| `file_font` | `type` | `text-aa` | `text_font` | `file-typography` |
| `file_image` | `file-image` | `file-image` | `image` | `photo` |
| `file_pdf` | `file-text` | `file-pdf` | `document_pdf` | `file-type-pdf` |
| `file_presentation` | `presentation` | `file-ppt` | `slide_text` | `presentation` |
| `file_shortcut` | `file-symlink` | `link` | `link` | `file-symlink` |
| `file_spreadsheet` | `file-spreadsheet` | `file-xls` | `document_table` | `file-spreadsheet` |
| `file_text` | `file-type` | `file-text` | `notepad` | `file-type-txt` |
| `file_video` | `file-video-camera` | `file-video` | `video_clip` | `movie` |
| `folder` | `folder` | `folder` | `folder` | `folder` |
| `folder_filled` | `folder` | `folder` | `folder` | `folder` |
| `folder_new` | `folder-plus` | `folder-plus` | `folder_add` | `folder-plus` |
| `group` | `layers` | `stack` | `group_list` | `stack-2` |
| `headphones` | `headphones` | `headphones` | `headphones` | `headphones` |
| `home` | `house` | `house` | `home` | `home` |
| `image` | `image` | `image` | `image` | `photo` |
| `info` | `info` | `info` | `info` | `info-circle` |
| `invert_selection` | `arrow-right-left` | `selection-inverse` | `arrow_swap` | `arrows-exchange` |
| `languages` | `languages` | `translate` | `translate` | `language` |
| `lock` | `lock` | `lock` | `lock_closed` | `lock` |
| `lock_open` | `lock-open` | `lock-open` | `lock_open` | `lock-open` |
| `maximize` | `maximize` | `arrows-out` | `full_screen_maximize` | `maximize` |
| `minimize` | `minimize` | `arrows-in` | `full_screen_minimize` | `minimize` |
| `minimize_2` | `minimize-2` | `arrows-in-simple` | `arrow_minimize` | `arrows-minimize` |
| `music` | `list-music` | `music-notes` | `music_note_2` | `music` |
| `nav_back` | `arrow-left` | `arrow-left` | `arrow_left` | `arrow-left` |
| `nav_forward` | `arrow-right` | `arrow-right` | `arrow_right` | `arrow-right` |
| `nav_up` | `arrow-up` | `arrow-up` | `arrow_up` | `arrow-up` |
| `network` | `network` | `network` | `globe` | `network` |
| `paste` | `clipboard-paste` | `clipboard` | `clipboard_paste` | `clipboard` |
| `pause` | `pause` | `pause` | `pause` | `player-pause` |
| `pictures` | `images` | `images` | `image_multiple` | `library-photo` |
| `pin` | `pin` | `push-pin` | `pin` | `pin` |
| `play` | `play` | `play` | `play` | `player-play` |
| `properties` | `sliders-horizontal` | `sliders-horizontal` | `options` | `adjustments-horizontal` |
| `recycle_bin` | `trash` | `trash-simple` | `bin_recycle` | `recycle` |
| `refresh` | `refresh-cw` | `arrow-clockwise` | `arrow_clockwise` | `refresh` |
| `rename` | `pencil` | `pencil-simple` | `rename` | `pencil` |
| `search` | `search` | `magnifying-glass` | `search` | `search` |
| `search_computer` | `scan-search` | `binoculars` | `globe_search` | `device-desktop-search` |
| `select_all` | `list-checks` | `selection-all` | `select_all_on` | `select-all` |
| `select_none` | `list-x` | `selection-slash` | `select_all_off` | `deselect` |
| `settings` | `settings` | `gear` | `settings` | `settings` |
| `sidebar_left_panel` | `panel-left` | `sidebar-simple` | `panel_left` | `layout-sidebar` |
| `sort` | `arrow-up-down` | `arrows-down-up` | `arrow_sort` | `arrows-sort` |
| `sync` | `refresh-ccw` | `arrows-clockwise` | `arrow_sync` | `refresh-dot` |
| `tag` | `tag` | `tag` | `tag` | `tag` |
| `terminal` | `square-terminal` | `terminal-window` | `window_console` (20 px) | `terminal-2` |
| `videos` | `film` | `film-strip` | `video` | `video` |
| `view_columns` | `columns-3` | `columns` | `column_triple` | `columns-3` |
| `view_details` | `table` | `table` | `table` | `table` |
| `view_grid` | `layout-grid` | `squares-four` | `grid` | `layout-grid` |
| `view_list` | `list` | `list` | `list` | `list` |
| `view_miller` | `columns-4` | `kanban` | `panel_left_text` | `layout-columns` |
| `vol_high` | `volume-2` | `speaker-high` | `speaker_2` | `volume` |
| `vol_mute` | `volume-x` | `speaker-x` | `speaker_mute` | `volume-off` |
