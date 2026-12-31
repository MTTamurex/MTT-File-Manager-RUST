# Icon packs

The `lucide/`, `phosphor/`, `fluent/`, `tabler/` and `solar/` folders hold a curated subset of
third-party SVG icons used by the "Icon pack" appearance setting. Each file is
renamed to the app's semantic icon name, so every pack exposes the same file
names. The root `assets/icons/*.svg` files are the default (Windows) pack.

| Pack | Upstream | Commit | Path | License |
| --- | --- | --- | --- | --- |
| Lucide | https://github.com/lucide-icons/lucide | `c7977adf07596b573bb01ff83e9c29501d1e341b` | `icons/<name>.svg` | ISC; Feather portions under MIT (`third_party_licenses/LUCIDE-LICENSE.txt`) |
| Phosphor | https://github.com/phosphor-icons/core | `2b75f3ad12b420c9504ef05df8d2564a28f8500e` | `assets/regular/<name>.svg` | MIT (`third_party_licenses/PHOSPHOR-LICENSE.txt`) |
| Phosphor Light / Thin | same | same | `assets/light/<name>-light.svg`, `assets/thin/<name>-thin.svg` | same |
| Fluent UI System Icons | https://github.com/microsoft/fluentui-system-icons | `b9d852d0c2b4d4a8e3c23873b83afae8964d74e1` | `assets/<Name>/SVG/ic_fluent_<name>_24_regular.svg` | MIT (`third_party_licenses/FLUENTUI-SYSTEM-ICONS-LICENSE.txt`) |
| Fluent 20 px | same | same | `assets/<Name>/SVG/ic_fluent_<name>_20_regular.svg` | same |
| Tabler Icons | https://github.com/tabler/tabler-icons | `ee6275cfcf4b3b656d5615ec1f0916053fe626a5` | `icons/outline/<name>.svg` | MIT (`third_party_licenses/TABLER-ICONS-LICENSE.txt`) |
| Solar (Line Duotone) by 480 Design | npm `@iconify-json/solar` (https://icon-sets.iconify.design/solar/) | version `1.2.18` | `icons.json`, icon `<name>-line-duotone` | CC BY 4.0 (`third_party_licenses/SOLAR-ICONS-NOTICE.txt`) |

Normalisation:
- Fluent: `fill="#212121"` replaced with `fill="currentColor"` so icons can be
  recoloured. Two icons only exist at 20 px and use the `_20_regular` file.
- Tabler: the leading `<!-- tags ... -->` metadata comment is removed.
- Solar: each icon body is taken from the Iconify JSON and wrapped in a
  24×24 `<svg>` element; the paths are unmodified.
  `rotate_ccw` has no upstream counterpart, so it wraps the `restart` body
  in a horizontal mirror (`<g transform="matrix(-1 0 0 1 24 0)">`).
  `text_wrap` has no upstream counterpart either, so it wraps the
  `undo-left-round` body in a vertical mirror (`<g transform="matrix(1 0 0 -1 0 24)">`).
- Lucide and Phosphor: unmodified.

Icon weight (Thin / Medium / Regular setting):
- Lucide and Tabler: one file per icon; the root `stroke-width="2"` is
  rewritten at load time to 1 (Thin), 1.5 (Medium) or kept at 2 (Regular).
- Solar: one file per icon; its upstream `stroke-width="1.5"` is kept for
  Medium and rewritten to 1 (Thin) or 2 (Regular).
- Phosphor: `phosphor-thin/`, `phosphor-light/` (Medium) and `phosphor/` (Regular),
  with the same upstream names as the regular column below.
- Fluent: `fluent-20/` (Medium; its 20 px grid draws thinner lines) and
  `fluent/` (Regular). Same names as below, with the `_20_regular` suffix.
  Thin is not offered: upstream has a Light style for only part of these icons,
  and a saved Thin choice draws as Medium.

The `actions.svg` gear with a check mark is original project artwork. Its
variants follow each pack's geometry and line weights and have no upstream source.

Pack-independent icons: `assets/icons/command.svg` (command palette button) is
the unmodified Lucide `command` icon from the same commit and license. It is not
in the pack list, so every pack falls back to it and it never changes.

To add an icon, add `<name>.svg` to all eight folders and the name to the list
in `src/embedded_assets/icon_packs.rs`; a missing file fails the build.

## Semantic name → upstream name

| Semantic name | Lucide | Phosphor (regular) | Fluent (`_24_regular`) | Tabler (outline) | Solar (`-line-duotone`) |
| --- | --- | --- | --- | --- | --- |
| `activity` | `activity` | `pulse` | `pulse` | `activity` | `pulse-2` |
| `bookmark` | `bookmark` | `bookmark-simple` | `bookmark` | `bookmark` | `bookmark` |
| `broom` | `brush-cleaning` | `broom` | `broom` | `eraser` | `broom` |
| `calendar` | `calendar` | `calendar-blank` | `calendar_ltr` | `calendar` | `calendar` |
| `check_circle` | `circle-check` | `check-circle` | `checkmark_circle` | `circle-check` | `check-circle` |
| `chevron_left` | `chevron-left` | `caret-left` | `chevron_left` | `chevron-left` | `alt-arrow-left` |
| `chevron_right` | `chevron-right` | `caret-right` | `chevron_right` | `chevron-right` | `alt-arrow-right` |
| `clock` | `clock` | `clock` | `clock` | `clock` | `clock-circle` |
| `close` | `x` | `x` | `dismiss` | `x` | `close-circle` |
| `cloud` | `cloud` | `cloud` | `cloud` | `cloud` | `cloud` |
| `compress` | `archive` | `archive` | `archive` | `archive` | `archive-down-minimalistic` |
| `computer` | `computer` | `desktop-tower` | `desktop_tower` | `device-desktop` | `laptop` |
| `copy` | `copy` | `copy` | `copy` | `copy` | `copy` |
| `cpu` | `cpu` | `cpu` | `developer_board` | `cpu` | `cpu` |
| `crop` | `crop` | `crop` | `crop` | `crop` | `crop` |
| `cut` | `scissors` | `scissors` | `cut` | `cut` | `scissors` |
| `database` | `database` | `database` | `database` | `database` | `database` |
| `delete` | `trash` | `trash` | `delete` | `trash` | `trash-bin-trash` |
| `desktop` | `monitor` | `desktop` | `desktop` | `device-imac` | `monitor` |
| `disk_analysis` | `chart-pie` | `chart-pie` | `data_pie` | `chart-pie` | `pie-chart-2` |
| `documents` | `files` | `files` | `document_multiple` | `files` | `documents` |
| `downloads` | `folder-down` | `download-simple` | `arrow_download` | `folder-down` | `download-minimalistic` |
| `drive` | `hard-drive` | `hard-drive` | `hard_drive` | `database` | `server-minimalistic` |
| `drive_network` | `server` | `hard-drives` | `server` | `server` | `server-path` |
| `drive_optical` | `disc` | `disc` | `record` | `disc` | `vinyl` |
| `drive_removable` | `usb` | `usb` | `usb_stick` | `device-usb` | `flash-drive` |
| `dual_panel` | `columns-2` | `square-split-horizontal` | `split_vertical` | `columns-2` | `columns-2` |
| `eject` | `eject` | `eject` | `arrow_eject` (20 px) | `player-eject` | `round-arrow-up` |
| `export_listing` | `file-output` | `export` | `document_arrow_right` | `file-export` | `export` |
| `external-link` | `external-link` | `arrow-square-out` | `open` | `external-link` | `square-arrow-right-up` |
| `extract_all` | `package-open` | `package` | `archive_arrow_back` | `package-export` | `archive-up-minimalistic` |
| `eye` | `eye` | `eye` | `eye` | `eye` | `eye` |
| `file` | `file` | `file` | `document` | `file` | `file` |
| `file_archive` | `file-archive` | `file-zip` | `folder_zip` | `file-zip` | `file-zip` |
| `file_audio` | `file-music` | `file-audio` | `music_note_2` | `file-music` | `file-audio` |
| `file_code` | `file-code` | `file-code` | `code` | `file-code` | `file-code` |
| `file_disk_image` | `disc-3` | `disc` | `storage` | `disc` | `diskette` |
| `file_document` | `file-text` | `file-doc` | `document_text` | `file-text` | `document-text` |
| `file_executable` | `app-window` | `app-window` | `app_generic` | `app-window` | `window-frame` |
| `file_font` | `type` | `text-aa` | `text_font` | `file-typography` | `text-square` |
| `file_image` | `file-image` | `file-image` | `image` | `photo` | `file-image` |
| `file_pdf` | `file-text` | `file-pdf` | `document_pdf` | `file-type-pdf` | `document` |
| `file_presentation` | `presentation` | `file-ppt` | `slide_text` | `presentation` | `presentation-graph` |
| `file_shortcut` | `file-symlink` | `link` | `link` | `file-symlink` | `link` |
| `file_spreadsheet` | `file-spreadsheet` | `file-xls` | `document_table` | `file-spreadsheet` | `file-spreadsheet` |
| `file_text` | `file-type` | `file-text` | `notepad` | `file-type-txt` | `file-text` |
| `file_video` | `file-video-camera` | `file-video` | `video_clip` | `movie` | `file-video-camera` |
| `folder` | `folder` | `folder` | `folder` | `folder` | `folder` |
| `folder_filled` | `folder` | `folder` | `folder` | `folder` | `folder` |
| `folder_new` | `folder-plus` | `folder-plus` | `folder_add` | `folder-plus` | `add-folder` |
| `folders` | `folders` | `folders` | `folder_multiple` | `folders` | `folders` |
| `group` | `layers` | `stack` | `group_list` | `stack-2` | `layers-minimalistic` |
| `grip` | `grip-vertical` | `dots-six-vertical` | `re_order_dots_vertical` | `grip-vertical` | `menu-dots-vertical` |
| `headphones` | `headphones` | `headphones` | `headphones` | `headphones` | `headphones-round` |
| `home` | `house` | `house` | `home` | `home` | `home` |
| `image` | `image` | `image` | `image` | `photo` | `gallery` |
| `info` | `info` | `info` | `info` | `info-circle` | `info-circle` |
| `invert_selection` | `arrow-right-left` | `selection-inverse` | `arrow_swap` | `arrows-exchange` | `transfer-horizontal` |
| `keyboard` | `keyboard` | `keyboard` | `keyboard` | `keyboard` | `keyboard` |
| `languages` | `languages` | `translate` | `translate` | `language` | `translate` |
| `list_ordered` | `list-ordered` | `list-numbers` | `text_number_list_ltr` | `list-numbers` | `list-ordered` |
| `lock` | `lock` | `lock` | `lock_closed` | `lock` | `lock` |
| `lock_open` | `lock-open` | `lock-open` | `lock_open` | `lock-open` | `lock-unlocked` |
| `maximize` | `maximize` | `arrows-out` | `full_screen_maximize` | `maximize` | `full-screen` |
| `maximize_2` | `maximize-2` | `arrows-out-simple` | `arrow_maximize` | `arrows-maximize` | `maximize` |
| `message` | `message-circle` | `chat-circle` | `chat` | `message-circle` | `chat-round` |
| `minimize` | `minimize` | `arrows-in` | `full_screen_minimize` | `minimize` | `quit-full-screen` |
| `minimize_2` | `minimize-2` | `arrows-in-simple` | `arrow_minimize` | `arrows-minimize` | `minimize` |
| `music` | `list-music` | `music-notes` | `music_note_2` | `music` | `music-notes` |
| `nav_back` | `arrow-left` | `arrow-left` | `arrow_left` | `arrow-left` | `arrow-left` |
| `nav_forward` | `arrow-right` | `arrow-right` | `arrow_right` | `arrow-right` | `arrow-right` |
| `nav_up` | `arrow-up` | `arrow-up` | `arrow_up` | `arrow-up` | `arrow-up` |
| `network` | `network` | `network` | `globe` | `network` | `global` |
| `palette` | `palette` | `palette` | `color` | `palette` | `palette-2` |
| `paste` | `clipboard-paste` | `clipboard` | `clipboard_paste` | `clipboard` | `clipboard` |
| `pause` | `pause` | `pause` | `pause` | `player-pause` | `pause` |
| `pictures` | `images` | `images` | `image_multiple` | `library-photo` | `gallery-wide` |
| `pin` | `pin` | `push-pin` | `pin` | `pin` | `pin` |
| `play` | `play` | `play` | `play` | `player-play` | `play` |
| `properties` | `sliders-horizontal` | `sliders-horizontal` | `options` | `adjustments-horizontal` | `tuning-2` |
| `recycle_bin` | `trash` | `trash-simple` | `bin_recycle` | `recycle` | `trash-bin-minimalistic` |
| `refresh` | `refresh-cw` | `arrow-clockwise` | `arrow_clockwise` | `refresh` | `refresh` |
| `rename` | `pencil` | `pencil-simple` | `rename` | `pencil` | `pen` |
| `rotate_ccw` | `rotate-ccw` | `arrow-counter-clockwise` | `arrow_rotate_counterclockwise` | `rotate` | `restart` (mirrored) |
| `rotate_cw` | `rotate-cw` | `arrow-clockwise` | `arrow_rotate_clockwise` | `rotate-clockwise` | `restart` |
| `search` | `search` | `magnifying-glass` | `search` | `search` | `magnifer` |
| `search_computer` | `scan-search` | `binoculars` | `globe_search` | `device-desktop-search` | `database-search` |
| `select_all` | `list-checks` | `selection-all` | `select_all_on` | `select-all` | `checklist` |
| `select_none` | `list-x` | `selection-slash` | `select_all_off` | `deselect` | `list-cross` |
| `settings` | `settings` | `gear` | `settings` | `settings` | `settings` |
| `shield_check` | `shield-check` | `shield-check` | `shield_checkmark` | `shield-check` | `shield-check` |
| `sidebar_left_panel` | `panel-left` | `sidebar-simple` | `panel_left` | `layout-sidebar` | `panel-left` |
| `sort` | `arrow-up-down` | `arrows-down-up` | `arrow_sort` | `arrows-sort` | `sort-vertical` |
| `sync` | `refresh-ccw` | `arrows-clockwise` | `arrow_sync` | `refresh-dot` | `restart` |
| `tabs` | `app-window` | `tabs` | `tab_desktop` | `browser` | `window-frame` |
| `tag` | `tag` | `tag` | `tag` | `tag` | `tag` |
| `terminal` | `square-terminal` | `terminal-window` | `window_console` (20 px) | `terminal-2` | `programming` |
| `text_wrap` | `text-wrap` | `arrow-u-down-left` | `text_wrap` | `text-wrap` | `undo-left-round` (mirrored) |
| `transfer` | `arrow-left-right` | `arrows-left-right` | `arrow_swap` | `arrows-left-right` | `transfer-horizontal` |
| `videos` | `film` | `film-strip` | `video` | `video` | `video-library` |
| `view_columns` | `columns-3` | `columns` | `column_triple` | `columns-3` | `columns-3` |
| `view_details` | `table` | `table` | `table` | `table` | `table` |
| `view_grid` | `layout-grid` | `squares-four` | `grid` | `layout-grid` | `widget` |
| `view_list` | `list` | `list` | `list` | `list` | `list` |
| `view_miller` | `columns-4` | `kanban` | `panel_left_text` | `layout-columns` | `columns-4` |
| `vol_high` | `volume-2` | `speaker-high` | `speaker_2` | `volume` | `volume-loud` |
| `vol_mute` | `volume-x` | `speaker-x` | `speaker_mute` | `volume-off` | `volume-cross` |
| `warning` | `triangle-exclamation-point` | `warning` | `warning` | `alert-triangle` | `danger-triangle` |
| `zap` | `zap` | `lightning` | `flash` | `bolt` | `bolt` |
| `zoom_in` | `zoom-in` | `magnifying-glass-plus` | `zoom_in` | `zoom-in` | `magnifer-zoom-in` |
| `zoom_out` | `zoom-out` | `magnifying-glass-minus` | `zoom_out` | `zoom-out` | `magnifer-zoom-out` |
