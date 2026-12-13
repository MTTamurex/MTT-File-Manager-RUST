# MTT File Manager

**MTT File Manager** is a native Windows file manager built in Rust. Browse folders in tabs or side by side, find files with indexed search, and preview images, documents, and media without opening another application. Video thumbnails normally work **without installing additional codecs or codec packs**, using the bundled libmpv decoder. Built-in tools cover tags, archives, disk usage analysis, file cleanup, and automatic file organization.

**Featured in [MakeUseOf](https://www.makeuseof.com/mtt-file-manager-alternative-to-windows-file-explorer/)** — The October 2026 article covers MTT File Manager v0.2.5.

<img width="3840" height="2064" alt="main_app" src="https://github.com/user-attachments/assets/a0d6a2e2-798c-4fde-97f9-08bb62381f93" />

## Download & Install (Windows)

**[Download the latest release](../../releases/latest)**

1. On the release page, expand **Assets** and download **`MTT-File-Manager-Setup-<version>.exe`**. The **Source code** ZIP/TAR files are for developers, not installers.
2. Open the downloaded installer and approve the Windows administrator prompt. Administrator access is needed to install the background search and drive-information service; normal use of the file manager does not require it.
3. If the installer shows **Required Microsoft component**, click **Download from Microsoft**, open the downloaded Visual C++ Redistributable **x64** installer, and finish its installation. Restart Windows first if requested, then return to MTT setup and click **Check again** and **Next**.
4. Finish setup and open **MTT File Manager** from the Start menu. Global Search builds its index in the background; its initial results may be incomplete until indexing finishes.

### Installation help

- **Offline installation:** download the [Microsoft Visual C++ Redistributable x64](https://aka.ms/vs/17/release/vc_redist.x64.exe) beforehand, install it on the target computer, then run MTT setup.
- **Microsoft component still missing:** complete its installation, including a restart if requested, and click **Check again**. Installing the x86 version alone does not satisfy the x64 requirement.
- **An older MTT installer only displays a prerequisite warning:** install the Microsoft component using the link above, then run setup again.
- **Updating:** MTT checks normal GitHub releases at startup and shows the release notes. Use **Settings > About > Check for updates** to check manually or disable startup checks. **Download update** opens the official release page in your browser; download and run the installer manually. Upgrades preserve the existing search index cache instead of forcing a full rebuild. MTT does not download or execute installers, close itself to update, or include a separate updater executable.

## Key Features

### Interface & Navigation
- **Multilingual interface** — Available in English (`en`), Brazilian Portuguese (`pt-BR`), Simplified Chinese (`zh-CN`), Russian (`ru`), and Greek (`el`). Choose the application language in **Settings > General > Language**; changes apply immediately without restarting the file manager
- **Appearance themes** — Choose Light, Dark, Dark Deep, Midnight, or System in Settings > Appearance; saved between sessions and shared with image, PDF, DOCX, XLSX, and text viewers, including native title bar styling
- **Interface fonts and text size** — In **Settings > Appearance**, click a font to select it or use the arrow keys to preview and Enter to confirm. Save a separate text size for each font without resizing icons or document contents
- **Icon packs** — In **Settings > Appearance > Icon pack**, choose Windows system icons, Lucide, Phosphor, Fluent UI, Tabler, or Solar. Choose a line weight and where to use the pack: files, folders, drives and places, buttons and menus, symbols, or the tray menu
- **Auto-hide panels** — Right-click the sidebar or details panel button and choose **Auto-hide**, or configure both in **Settings > File browsing**. Move the pointer to the corresponding window edge to reveal a hidden panel over the files. Click its button to pin it open
- **Text and interface scaling** — Hover over or click the compact size-controls button at the right of the status bar to open the interface-scale and thumbnail-size sliders. Adjust interface scale from 100–200%; release it to apply and save the size. Text and controls grow together on top of Windows display scaling; 100% follows Windows scaling alone. Thumbnail size is independently adjustable in supported views, with slider values shown on hover or while dragging
- **Dual panel (split view)** — Side-by-side file browsing with independent left and right panels; toggle via the toolbar button or Ctrl+Shift+D, and use Tab to switch the active panel when not editing text or using a popup/dialog. Each panel maintains its own navigation history, sort order, view mode, and selection. File copy/move operations default to the opposite panel as the destination
- **Tabbed navigation** — Multiple tabs with independent history; overflowing main tabs scroll within a dedicated strip, keeping the new-tab button and window controls visible and revealing the active tab when it changes. Dual-panel mode also provides separate tabs for each pane, with independent navigation state and drag-hover activation. Right-click tabs to close, duplicate, close tabs to the left or right, or pin/unpin them. Pinned tabs stay on the left, cannot be closed until unpinned, and open other locations in a new tab instead of replacing their pinned location. Reopen closed main tabs from the context menu or with Ctrl+Shift+T
- **Saved tab groups** — Choose **Save all tabs as a group** from a main tab's context menu to save a named workspace in Quick Access, including locations, view modes, active tabs, and dual-panel tab layouts and split positions. Opening a group adds its tabs without replacing existing ones; current folder locks take precedence over saved view modes
- **Tab detaching and drag previews** — Drag a main or dual-panel tab outside the window to move it into a new window when multiple instances are enabled; animated previews show tab movement while dragging
- **Session restoration and startup location** — Continue the previous session with saved tabs, pane layouts, and view preferences, or start at This PC, Documents, the user profile, or a custom folder; restored Tag tabs display their names immediately. With previous-session startup and multiple instances enabled, exiting all instances together preserves their separate tab sessions for the next launch
- **New-tab preferences** — Choose the current location, This PC, Documents, the user profile, or a custom folder for new tabs, and optionally open archives in a new tab. Choose whether new tabs become active, with Ctrl reversing that preference for supported opening actions. Open multiple selected folders in separate tabs, drag folders from the file view onto an empty area of a main or dual-panel tab strip, or middle-click supported sidebar locations
- **System tray** — Optionally send the main window to the notification area when closing it. A shared icon with an instance-count badge provides a menu organized by instance, tab, and panel; restore a specific location, restore all instances, or exit all instances
- **Single or multiple instances** — Choose whether to allow multiple application instances in **Settings > General**. When disabled, launching MTT again restores the existing window, including from the system tray
- **Always on top** — Enable **Keep the window on top of other windows** in **Settings > General**
- **Grid, Details, Column List, and Miller's Columns views** — Switch between thumbnail, detailed table, horizontally scrolling list, and Finder-style hierarchical layouts. Miller's Columns keeps the folder hierarchy visible in side-by-side columns and supports keyboard navigation, multi-selection, rectangle selection, inline renaming, context menus, and drag-and-drop; click a selected item's name to enter rename
- **File grouping** — Group items by name, date, type, or size, including in Miller's Columns; reverse the group order, collapse individual sections, or use **Collapse all groups** and **Expand all groups** from a group header's context menu. Grouping preferences are saved between sessions. Enabled additional property and tag columns are also available as sorting and grouping criteria
- **Folder placement** — Choose **First**, **Last**, or **Mixed** from the toolbar. **Mixed** sorts files and folders together by the selected criterion
- **Command palette** — Click the status-bar button or press Ctrl+Shift+P (customizable). Search by name or browse categories with the keyboard, check shortcuts and descriptions, and use **Available only** to show commands you can run in the current view. Manage tabs, sort and group items, work with network drives, or run tools such as Disk Analysis
- **Configurable shortcuts and view controls** — Customize keyboard and mouse-wheel shortcuts in Settings, including Back, Forward, and Up navigation with support for assigning Backspace. Defaults also include Ctrl+, for Settings, Ctrl+I for Invert selection, Alt+P for the preview panel, and Ctrl+B for the left sidebar. Custom assignments take priority over defaults. Ctrl+mouse wheel cycles view modes by default, while Ctrl+Shift+mouse wheel adjusts thumbnail size in Grid view
- **Customizable columns** — Drag List view headers to reorder columns, right-click to show or hide columns, or use the searchable picker to add Windows file properties and tags; active columns appear first in the menu and picker without changing the saved layout. Column layouts are saved separately for regular folders, This PC, and the Recycle Bin
- **File-list preferences** — In **Settings > File browsing**, choose automatic content sizing, manual column widths remembered per folder, or **Fit columns to panel**. Wide lists scroll horizontally. Long names shorten in the middle in List, Column List, and Miller's Columns to keep both ends visible. Hover previews can be disabled independently
- **Colors** — In **Settings > Appearance**, enable alternating rows, color modified dates by age (last hour, day, week), or color filenames by type using editable extension lists. Choose separate disk space bar colors for normal usage and drives over 90% full
- **Date formats** — Choose DD/MM/YYYY, MM/DD/YYYY, or YYYY-MM-DD for displayed dates and Global Search date filters
- **Per-folder view locks** — Preserve the view mode, sorting, and folder position for one folder or for that folder and all of its subfolders; inherited locks identify their source folder
- **Smart address bar** — Direct path input with breadcrumbs; activating path editing selects the full path for copying or replacement. Local drives start with a **This PC** segment and show the drive's volume label, parent folders are dimmed so the current folder stands out, recognized Windows folders use shorter breadcrumb labels, and supported cloud roots show provider and account labels while editing retains the filesystem path
- **Folder navigation and search** — **Up** selects the folder you just left. The toolbar search filters the current folder by default; enable **Include subfolders** to search nested folders too. The results show a **Folder** column in List view, and **Open item location** opens the containing folder and selects the item
- **Sidebar** — Quick access to drives, libraries, Cloud Drives, and Recycle Bin; sections reclaim space when collapsed, with an adjustable drives area and a separate collapsible Network Locations section. Choose independent section scrolling or a unified scrollbar in **Settings > File browsing**. Right-click empty space or section headers to collapse or expand all sections. Enable **Synchronize folder tree with current location** from a tab context menu to follow navigation and active-tab or panel changes; manual tree expansion and collapse remain available when synchronization is disabled
- **Sidebar renaming** — Rename folders directly in the sidebar tree
- **Settings window** — Remembers its size and position between launches, stays within the application window, and provides scrollable content at smaller sizes
- **Network browsing** — Enter a UNC server address to list its shares; browse saved Windows Network Locations from the sidebar or This PC, and launch the Windows Add Network Location wizard. Use native Windows dialogs to map network shares to drive letters or disconnect mapped network drives
- **BitLocker-locked drives** — Opening a locked drive, including a mounted encrypted virtual disk, shows that it is locked and launches the Windows unlock prompt; drive lists and icons refresh after unlocking
- **Cloud Drives** — Detects Windows Cloud Files sync roots registered with Explorer and shows them in a dedicated sidebar section; tested with OneDrive, Proton Drive and Google Drive
- **Quick Access** — Pin folders via right-click or drag-and-drop; pin/unpin supported folder locations directly from tab context menus; reorder pinned folders and saved tab groups together via drag; choose a vertical sidebar section or horizontal bar in Settings > General
- **Archive navigation** — Open supported compressed files like folders and browse their contents directly (`.zip`, `.7z`, `.rar`, `.tar`, `.tar.gz`, `.tgz`, `.tar.bz2`, `.tbz2`, `.tar.xz`, `.txz`, `.tar.zst`, `.tzst`, `.gz`, `.gzip`)

### Tags
- **Persistent color tags** — Assign custom color tags to files and folders from the context menu
- **Hierarchical tags** — Organize tags under parents, expand or collapse sub-tags in the sidebar, and assign them through nested context menus. Assigning a sub-tag also assigns its parents; removing a parent assignment asks for confirmation when sub-tag assignments would also be removed
- **Dedicated Tag views** — Browse items assigned to a tag and its sub-tags from the resizable Tags section in the sidebar
- **Tag management** — Search tags, select one to edit its name, color, or parent, and create tags in a dedicated dialog from Settings or Manage Tags. Choose custom RGB colors saved between sessions; deleting a parent tag also deletes its sub-tags and assignments after confirmation, without deleting files or folders
- **Automatic tagging** — Configure watched-folder rules in **Settings > Tags > Auto-tag**, optionally include subfolders, enable or disable each rule, and use **Apply now** for existing items. Enabled rules also scan at startup, so manually removed matching tags can return on the next launch; deleting a rule keeps existing assignments
- **Global Search filters** — Show any tagged item or narrow search results to specific tags, including their sub-tags
- **File operation tracking** — Preserve tags across supported renames and moves, and clear them when files are deleted
- **Scalable browsing** — Load large Tag views in pages using cached file metadata while limiting thumbnail work to visible items; tag persistence and copy-destination rule checks run in the background, with updates limited to affected paths and views

### File & Media Preview
- **Document and source previews** — Read formatted Markdown, text, and syntax-highlighted source or configuration files directly in the preview panel; browse PDF pages or preview SVG images without opening a dedicated viewer. Content loads in the background, and large text files show a limited excerpt. These content previews do not apply to items inside archives; Markdown does not fetch remote images
- **Media metadata** — The preview panel extracts video and audio details such as codec, bitrate, channels, sample rate, and music tags
- **Video thumbnails without extra codec packs** — Generate video thumbnails using the bundled libmpv decoder rather than relying on codecs installed in Windows. H.264, HEVC/H.265, VP9, and AV1 have been tested; support depends on the bundled runtime and the file. Additional codecs are normally unnecessary; only the Windows fallback depends on installed thumbnail providers/codecs. See [Video Thumbnails](#video-thumbnails)
- **Smart thumbnail selection** — Prefer embedded MKV covers when available; otherwise, select frames from the middle portion of the video and retry nearly uniform black or white frames. Video decoding runs in an isolated helper process. Still images retain their image crate/WIC fast paths
- **Docked video playback** — Play videos inside the preview panel or detach playback; the docked video and its controls adapt to narrow panel widths, with playback time placed on a separate row when needed
- **Selection sizes** — Include folder contents in selection totals, with background calculation and progress updates while folder sizes are resolved; size sorting uses calculated folder sizes as they become available. Calculations for folders being deleted are suspended to avoid competing with deletion work
- **Animated GIF playback** — Animated preview on details panel

### Image, PDF, DOCX, XLSX & Text Viewers
- **Consistent dedicated windows** — Images, PDF documents, DOCX documents, XLSX workbooks, and text files open in lightweight viewer windows with the selected appearance theme, themed toolbars, and native title bar integration
- **Image viewer** — Uses a bounded sliding-window GPU texture cache, hidden-first startup, multi-threaded decoding, zoom controls, and drag-to-pan navigation for zoomed images; copy the displayed image as both a bitmap and file, delete through Windows Shell, crop with a rotation-aware selection and safe save workflow, or switch to full screen with F11. Crops can replace supported raster images after confirmation or be saved as PNG, JPEG, WebP, BMP, or TIFF; animated GIFs export the displayed frame
- **Image conversion** — Convert images in the background, including export to a single-page PDF, with safe destination replacement that preserves existing files on encoding failure and refuses to overwrite files changed after confirmation
- **PDF viewer** — Uses native PDFium rendering with asynchronous document loading, prioritized progressive rendering, virtualized pages and thumbnails, bounded texture caching, and keyboard navigation in the thumbnail sidebar; supports single-page, two-page, and two-page-with-cover layouts
- **DOCX viewer** — Read documents in single-page or two-page layouts, optionally keeping the cover separate. Jump to a page using thumbnails or a page number, zoom, search, and select or copy text. BetterOffice renders headers, footers, notes, and small caps. Double-clicking a DOCX file opens the Windows default application
- **XLSX viewer** — Browse read-only workbooks with BetterOffice. Switch worksheets using scrollable tabs or the previous and next buttons, zoom, search across sheets, and copy selected cell ranges
- **Text viewer** — Opens plain text, source code, logs, and markup files in a focused viewer with syntax highlighting for supported source/configuration formats, automatic UTF-8/UTF-16 and legacy-encoding detection, go-to-line controls, and search that highlights and navigates individual matches. Markdown opens as formatted content; searches and go-to-line actions use its source-text view

### Video Player
- **Standalone playback** — Opens video and audio files in an mpv-based player with a D3D11 GPU pipeline, without an app-imposed file-size limit
- **Video GPU selection** — Choose the GPU that decodes and renders videos in the preview panel and the player in **Settings > Graphics > Video GPU**: Automatic (the GPU connected to the monitor), High performance, or Power saving. NVIDIA RTX Video Super Resolution and RTX HDR controls are available when the selected GPU is an NVIDIA RTX adapter
- **Audio visualization** — Displays a real-time waveform while playing audio-only files
- **Playback controls** — Supports 5% volume steps with Up/Down and five-second seeking with the mouse wheel
- **Optical media playback** — Plays DVDs and Blu-rays from an optical drive's context menu
- **Optical media limitations** — DVD menus are not supported; protected DVDs depend on libdvdcss and physical-drive access, while AACS-protected Blu-rays require externally configured libaacs and keys

### Drive Information
- **System overview** — The This PC details panel shows the device name, CPU, installed RAM, GPU, Windows version, storage usage, motherboard, and BIOS information
- **Hardware details** — The details panel can show model, serial number, firmware, interface, standard, supported features, rotation, and current/maximum transfer modes for local drives
- **Health telemetry** — Reads standardized NVMe and ATA/SATA health data such as SMART status, temperature, remaining life, host reads/writes, power cycles, and power-on hours when the device protocol provides those values
- **NVMe link information** — Reports the current and maximum PCIe generation and link width when Windows exposes the corresponding PCI device properties
- **On-demand access** — Hardware queries run through the elevated `mtt-search-service` only when a local drive is shown in the details panel; successful results are cached for five minutes
- **Proactive health status** — Background scheduling preloads drive health when possible and surfaces distinct warning and critical badges in the sidebar, This PC, and drive details
- **Sidebar drive details** — Hover over a drive in the sidebar to see its label, filesystem, capacity, free space, and available hardware metadata
- **Compatibility limits** — Native NVMe and standard ATA/SATA paths are prioritized. SAT-compatible USB bridges are supported on a best-effort basis, while proprietary USB bridges, RAID controllers, multi-disk volumes, and vendor-specific counter formats may not expose all fields

### Disk Usage Analyzer
- **Standalone NTFS analysis** — Launch **Analyze disk usage** from a local NTFS drive's context menu to open an independent analyzer window backed by a full-volume snapshot from the `mtt-search-service` index
- **Visual navigation** — Explore usage through a colorblind-safe treemap, category breakdown, usage chart, and breadcrumb drill-down; open a selected folder directly in the main file manager
- **Metrics and filters** — Compare allocated size, logical size, or file count and narrow results by name or path, extension, category, and minimum or maximum size
- **Largest items report** — List the largest files and folders with file-count ranking and filter-adjusted values; visible controls independently select folders/files first, the sort column, and ascending or descending order, synchronized with clickable headers
- **Duplicate detection** — Run an on-demand, cancelable scan: exact size, validated 64 KiB prefix, then full BLAKE3 confirmation; short files are not read twice. Per-stage progress and actual bytes read, conservative or opt-in bounded parallel readers, cloud-placeholder protection, Recycle Bin exclusion, and hardlink-aware recoverable-space totals
- **Duplicate comparison and deletion** — Compare two selectable copies with full paths, sizes, dates and bounded image previews loaded in the background. Explicitly delete a selected file through the native Windows Shell, independently of the optional MTT operation engine: the Recycle Bin is requested, but Windows may permanently delete depending on settings/location, with native warnings enabled. Both displayed files are fully compared again before deletion, and an unchanged, physically independent copy must remain verifiable; a hardlink alone is not sufficient. The report updates after removal; a visible warning requests a fresh disk analysis for chart and size totals

Deletion validation and the native, path-based Windows operation are not an atomic filesystem transaction. The surviving file is held against writes and deletion during the operation, but unrelated software can still rename or replace the selected path between validation and Windows processing it.

### Global Search
- **Built-in indexed search** — Searches as you type, prioritizes the current query, and can display matches before the total count is available. Additional results load automatically up to the 10,000-result limit
- **Optional Everything engine** — Choose [Everything](https://www.voidtools.com/) to query its local index. Searches handled directly by Everything use its syntax and load results as you scroll, including beyond 10,000 matches. Searches that require MTT filtering, such as tag filters or regex combined with filters, retain the 10,000-result limit. Everything can list items Windows does not let you open. MTT is the default and takes over if Everything is unavailable or still loading
- **Drive indexing** — Use **Settings > Indexing** to choose drives for all users of the computer. Turning indexing off for a drive deletes its saved MTT index and excludes it from built-in search and Disk Analysis. You can still enable slower local scans for folder sizes. Turning indexing back on rebuilds the index. These settings do not change Everything's index
- **Filename patterns and regex** — Use case-insensitive `*` and `?` wildcards and semicolon-separated alternatives, such as `*.jpg;*.png`, for regular searches. In Global Search, enable **`.*`** to match file and folder names with regular expressions. MTT uses PCRE2 with case-insensitive matching by default; Everything's regex syntax depends on the Everything version
- **Hybrid volume indexing** — NTFS/ReFS via USN Journal; non-USN volumes via full-tree scan
- **Cached startup** — Reuse saved indexes after service restarts and installer upgrades. NTFS journal catch-up processes pending changes through the startup checkpoint before marking the index ready; non-USN volumes with a saved index defer rescanning until a change notification or scheduled refresh, keeping cached results available meanwhile
- **Live NTFS size updates** — Refresh logical size and stream allocation using complete NTFS file references, including after growth or truncation. Failed size loads are retried in the background
- **Background service** — Dedicated Windows Service for continuous indexing
- **Search window** — Press Ctrl+Shift+F to search. Choose compact or comfortable rows, see matches highlighted in filenames, and use **Filters** to refine results. Remove individual filters or reset them together without clearing the query
- **Category filters** — Show all results or narrow them to files, folders, images, videos, audio, documents, or applications; Applications includes executables, installers, application shortcuts, and scripts
- **Drive, size, and date filters** — Narrow results to a drive, set minimum and maximum file sizes, or specify a creation-date range
- **Tag filters** — Narrow global search results to any tagged item or to specific tags and their sub-tags
- **File interactions** — Select multiple results, use range selection, copy or cut files, rename inline, use **Move to** to choose a destination for eligible items from multiple folders, or drag results to folders or other applications. **Open item location** opens the containing folder and selects the result. Context menus combine MTT actions with native Windows entries where the selection supports them
- **Selected-result deletion** — Delete selected visible results with Delete or Shift+Delete, or through their context menu. The default Windows-based mechanism shows a consolidated confirmation for selections spanning multiple folders; the optional MTT engine uses its in-app confirmation
- **Responsive tagged search** — Tagged results are resolved asynchronously and stale requests are cancelled when the query or filters change
- **Initial indexing feedback** — When a full initial scan is observed, a persistent notification reports progress and live item counts until every indexed volume is ready; reusing an existing ready cache does not trigger this notification

> **Windows service:** MTT's built-in indexing and drive health queries require access to filesystem metadata and physical storage devices. The installer registers a dedicated service with the required privileges. Selecting Everything only changes the engine used by Global Search; indexed folder sizes and Disk Analysis still use the MTT service.

### File Operations
- **Core operations** — Copy, cut, paste, rename, delete
- **Paste as file** — When the clipboard contains text or an image instead of files, press Ctrl+V or choose **Paste as file** in a writable folder to create a `.txt` or `.png` file
- **Move to and Copy path** — Choose **Move to** to move a selection from one or more folders without changing the clipboard. **Copy path** (`Ctrl+Shift+C`) copies one path per line, with quotes and backslashes by default. **Settings > File browsing** lets you omit quotes or use forward slashes
- **MTT file operation engine (experimental)** — Enable it in **Settings > File operations**. It is off by default and handles filesystem copies, manual moves, deletions, and emptying the Recycle Bin. Organizer jobs, archive extraction, and other virtual Shell items use their own mechanisms. Copy/move conflicts offer replace, skip, keep both, or folder merge as appropriate
- **Verify copies** — With the MTT engine enabled, turn on **Verify copies** to compare each copied file's main data stream byte for byte with the source. For cross-drive moves, verification runs before source removal. This extra read takes time and is off by default
- **Operation window** — Monitor active files, transfer rates, verification progress, and separate counts for recycled and permanently deleted items. Pause or resume transfers, minimize the window to keep jobs running, or close it to cancel remaining work. Completed changes are not undone. Dismiss results individually or configure automatic dismissal for successful transfers and deletions in **Settings > File operations**. Errors and cancellations remain for review
- **Same-volume folder moves** — The MTT engine can move a single folder to an unused same-volume destination without enumerating its contents first; cross-volume moves and existing destination folders retain normal preparation and conflict handling
- **Windows Shell recycling** — Sending files and folders to the Recycle Bin uses Windows Shell APIs by default. The optional MTT engine retains its themed confirmation, progress, cancellation, and results around the Shell operation
- **Fast same-volume recycling (experimental)** — With the MTT engine enabled, turn on **Fast same-volume recycling** in **Settings > File operations** to move eligible files and folders directly into the Recycle Bin on fixed NTFS drives. This option is off by default. [RustyFiles](https://github.com/gelenmedya/rustyfiles) inspired the approach; MTT implements it independently
  - Restore items from the Recycle Bin. **Ctrl+Z in File Explorer cannot undo direct recycling**
  - MTT uses Windows Shell when drive type, policy, available space, path length, or other checks prevent direct recycling. MTT does not purge older items to make room; Windows may do so during fallback
  - A power loss during the move can leave an item in storage without a visible Recycle Bin entry. Use **Check and repair Recycle Bin…** to find it
- **MTT engine safeguards and limits** — Delete asks for recycling confirmation unless **Ask before sending items to the Recycle Bin** is disabled; if recycling is unavailable, permanent deletion requires separate consent, with an optional operation-local **Apply to all** choice. Shift+Delete also requires confirmation. Selected symlink/reparse paths are refused. Copy/move support does not provide automatic elevation, persistent resume, filesystem snapshots, or crash recovery; it is not a backup or undo system. See the [engine documentation](crates/mtt-copy-engine/README.md) for supported scope and limitations
- **TeraCopy / FastCopy integration** — With the optional MTT engine disabled, eligible manual clipboard and drag-and-drop transfers are handed to Windows Shell when TeraCopy's copy handler is registered. FastCopy also works indirectly through this handoff. Configure only one application as the default copy/move handler: enabling both TeraCopy and FastCopy as defaults can launch both for the same operation. Organizer jobs and archive extraction are not redirected
- **Clipboard feedback** — Distinct markers identify copied and cut files and folders, with faded icons for items marked for moving; choose separate copy/cut highlight colors or disable both highlights and cut-icon fading in **Settings > Appearance**
- **Internal drag-and-drop** — Move items between folders, hold Ctrl to copy, or hold Alt to create shortcuts. Drop items from the file view onto address bar breadcrumbs, pinned Quick Access folders, or existing folder tabs. Copies and shortcuts can also be dropped into the source folder, with copies receiving a separate name
- **Basic file cleanup** — Choose **Clean up files…** from the context menu of a drive with supported cleanup locations. The tool scans only predefined locations for temporary files, caches, error reports, and crash dumps. Filter items by age and review the selection before removal. Cleanup deletes selected items permanently by default or sends them to the Recycle Bin if you choose that option. The operations panel shows progress and lets you cancel remaining work; the completion details list skipped items
- **Permanent deletion** — Use Shift+Delete or hold Shift while clicking Delete in the context menu or toolbar to bypass the Recycle Bin
- **Selection controls** — Select all, clear selection, or invert selection from the status bar
- **Folder access assistance** — For access-denied folders, request permanent full control for your Windows account through an administrator-authorized helper; the main file manager stays unelevated. A warning explains that the grant also applies to inheriting files/subfolders and can be used by other programs running under your account
- **Batch rename** — Select two or more eligible items and press F2 or click **Rename**. Edit names individually, swap names, or set a shared pattern with a numbered prefix or suffix, separators, starting number, step, and padding. Reorder items by dragging or using the arrow keys. Review conflicts, invalid names, and unavailable destinations before applying changes
- **Folder listing export** — Save or copy a folder listing or selection as CSV, TSV, TXT, or HTML. Search grouped columns, arrange the export order, preview headers, and choose sorting. Optionally include subfolders, calculate folder sizes, or use a tree layout for recursive TXT exports
- **Windows Shell context menu** — Integrates native Shell entries with MTT actions. Right-click an empty folder area for **View**, **Sort by**, **Refresh**, **Open in CMD**, **Open in CMD (Admin)**, and folder **Properties**; **New > Folder** retains its keyboard shortcut alongside available Windows document-creation entries
- **Properties** — Inspect files, folders, drives, or multiple items. Depending on the selection, edit attributes, review permissions and digital signatures, or calculate and copy SHA-256, SHA-384, SHA-512, SHA-1, MD5, or CRC32 hashes. Signature checks run offline without checking certificate revocation. Choose **Windows properties…** for additional Shell tabs
- **Archive creation** — Compress selected files and folders to ZIP or 7Z from the context menu, with byte-level progress, cancellation, conflict-free archive naming, and temporary output cleanup after failures
- **Archive extraction** — Access the Windows Shell **Extract All** action directly from the context menu for supported archive files
- **External drag-and-drop** — Drag files from MTT File Manager to Windows Explorer and other compatible Windows applications
- **Tag assignment** — Add, remove, or switch file/folder tags from the context menu; tags are preserved on supported renames/moves and cleared when files are deleted
- **Recycle Bin** — Browse with progressive loading and automatic refresh after Windows reports changes, restore items, or permanently delete them; drag selected items to the Recycle Bin target in Quick Access to send them there. **Empty Recycle Bin** uses themed confirmation, progress, cancellation, and results when the MTT engine is enabled, or native Windows confirmation and progress otherwise. The themed operation permanently removes the items captured for confirmation; cancellation does not restore removed items. With the MTT engine, permanently deleting selected Recycle Bin items finds them directly instead of listing the whole Recycle Bin, and both that and **Empty Recycle Bin** remove your account's items directly, several at a time, instead of one by one through Windows Shell; items that need administrator permission or belong elsewhere still go through Windows Shell. The files inside a deleted folder are also removed several at a time, and cancelling stops between files. Permanently deleting Recycle Bin items, with or without the MTT engine, and the themed **Empty Recycle Bin** also remove the index record Windows leaves behind for each deleted item
- **Check and repair Recycle Bin** — Choose **Check and repair Recycle Bin…** from the Recycle Bin's empty-area context menu to check your account's Recycle Bin folders on every fixed and removable drive. Index records whose item is gone are removed automatically and counted. Items that take up space but no longer appear in the Recycle Bin, so they cannot be restored or deleted there, are listed with size and date: recover selected items to a folder you choose, or delete them permanently after a separate confirmation. Their original names and locations are not available. Every item is checked again before it is moved or deleted, and the check never runs while the Recycle Bin is being emptied. A Recycle Bin folder that cannot be read is skipped and counted; cancelling a recovery or deletion stops before the next item and still shows what was completed
- **Cloud Files support** — Sync status badges for cloud-only, locally available, syncing, and pinned files; supports Windows Cloud Files actions such as "Always keep on this device" and "Free up space"
- **Google Drive integration** — Read Google Drive sync status through its Windows Shell integration and resolve folder shortcuts for navigation
- **ISO mounting** — Mount ISO files as virtual drives, detect images mounted before the app starts, and eject them from the sidebar

### Automatic File Organizer
- **Persistent rules** — Automatically move files from a source folder to a destination based on file extensions
- **Extension presets** — Quickly configure rules for documents, images, videos, audio, archives, and executables, or enter custom extensions
- **Conflict policies** — Resolve destination conflicts manually, skip them, automatically rename the source, or redirect it to a designated conflict folder; existing files are never overwritten
- **Pending conflict management** — Keep collisions pending, safely rename the source, rename the occupied destination after confirmation, or cancel the conflict with file identity checks before every change
- **Operation history** — Track organizer moves and their status with configurable retention, retry eligible operations using the current rule, and safely undo completed moves while file identities remain valid
- **Rule controls and recovery** — Enable or disable individual rules, or use **Enable/disable all rules** to suspend organizer moves across launches while letting an ongoing move finish. Re-enabling preserves individually disabled rules; inspect live monitoring status, create missing folders with confirmation, and recover automatically from watcher failures and event queue overflow
- **Safe folder monitoring** — Existing and newly created matching files are processed only after remaining stable for two seconds; source, destination, and conflict folders are monitored so resolved collisions can be reprocessed automatically
- **Protected moves and rule validation** — Cyclic rules are rejected, source files are checked before moving, and cross-drive copies are verified before their sources are removed
- **Preview and notifications** — Preview how many files match a disabled rule and receive batched details about completed moves, policy-based skips, pending conflicts, and failures

### Performance & Cache
- **Preview controls** — In **Settings > Appearance**, turn file thumbnails and folder previews on or off independently. Turn either off to reveal the option to clear its disk cache
- **Multi-level cache** — Memory, disk (SQLite), and GPU textures
- **Cached folder previews** — Display cached artwork before background source validation and decode cached previews concurrently within a bounded memory budget. Regenerate composed previews when their cache format is incompatible while reusing valid individual video thumbnails
- **Tag view cache** — Persistent metadata cache and paged loading make large Tag views appear quickly without preloading thumbnails or increasing GPU texture cache limits
- **Async workers** — Background processing keeps UI responsive
- **UI virtualization** — Efficient rendering of large directories
- **Bounded background work** — Folder loading, thumbnail generation, and search rescans use concurrency limits to avoid resource spikes and improve shutdown behavior
- **Folder summaries** — Reuse completed background calculations for folder sizes and details-panel file/subfolder counts; retain previously calculated values while refreshing them in the background
- **Idle memory trimming** — Trims the Windows process working set after idle periods when it exceeds a configured threshold
- **Startup memory trimming** — Backends using the low-memory policy also request a one-time working-set trim after startup settles, deferring it while loading or other protected activity is in progress
- **File-operation memory policy** — Reduce offscreen thumbnail, folder-preview, and icon cache retention during file operations while keeping visible content available
- **Per-folder monitoring** — Default `notify` crate watcher with opt-in drive-wide `ReadDirectoryChangesW`; event bursts are coalesced into debounced reloads

## Optional Windows Integration

These options are available in **Settings > General**. They modify the current user's Registry settings without requiring administrator privileges or UAC confirmation.

Windows Explorer integration uses classic context-menu entries.

> **Warning:** Both options are experimental. Some antivirus software may detect this Registry-modifying behavior as malware and report a false positive.

### Set MTT as the default file manager

Use MTT as the default handler for filesystem folders and drives through Windows' existing **Open** action, without adding duplicate folder context-menu entries. Obsolete MTT entries belonging to the current installation are cleaned up. Virtual folders such as Control Panel retain their native Windows handlers.

### Open MTT with Win+E

This separate option redirects Win+E and Explorer launch requests to MTT.

Pressing Win+E and running explorer.exe will open MTT instead of Windows File Explorer. In situations where specific execution of explorer.exe is required, this will not be possible. This option modifies the current user's Registry settings.

## Graphics Backend

The app supports three rendering backend choices, selectable in **Settings > Graphics > Graphics Backend** (requires app restart). On systems with more than one GPU, the main window and the viewers always render on the GPU connected to the monitor, avoiding frame copies between GPUs:

### Wgpu — DirectX 12 (Default)
- Default backend for the main window on Windows
- Uses `wgpu` DX12 with a DirectComposition visual for presentation
- Avoids transient black frames when the borderless window is minimized
- If DX12 initialization fails, startup automatically retries Vulkan and then Glow + OpenGL

### Wgpu — Vulkan
- Optional Vulkan backend for the main window
- Keeps the Vulkan-specific thumbnail and grid performance tuning
- Does not use the DX12 DirectComposition presentation path

### Glow — OpenGL (Fallback)
- Fallback when DirectX 12 or Vulkan is unavailable or unstable on your system.
- Uses eframe's `Glow` renderer directly instead of `wgpu`'s OpenGL backend
- OpenGL texture uploads can be synchronous on the CPU thread, leading to some stutter.
- If scrolling stutters with OpenGL, try disabling **Scroll interpolation** in **Settings > Graphics**.

Dedicated image, PDF, DOCX, XLSX, and text viewer windows launched from MTT inherit the main window's **active** backend, including one selected by startup fallback. Changing the saved preference does not change the running backend until restart. These child viewers do not independently switch backends if initialization fails.

Independently launched viewers use the saved preference: DirectX 12/default can fall back to Vulkan and then Glow; Vulkan can fall back to Glow; an explicit Glow preference uses Glow only. Fallback applies only to renderer initialization failures before viewer creation, not to file-loading or runtime errors. DirectX 12 viewers use DirectComposition, present updated content during resizing, and hide after close acceptance before graphics resources are released.

## Known Issues

### RivaTuner Statistics Server memory leak in DirectX 12 applications on multi-GPU systems

**Symptom:** RivaTuner Statistics Server (RTSS), the overlay and frame rate limiter distributed with MSI Afterburner, leaks memory inside DirectX 12 applications that it hooks on some multi-GPU systems. This affects any such application, MTT included: its memory use grows steadily while the window is redrawn (scrolling, animations, video playback) and is released only when the application is closed.

**When it happens:** only when all of the following apply:

- **RTSS** is running and hooks the application, which it does by default while it is open.
- The computer has an **NVIDIA GPU**.
- The application renders with **DirectX 12** on a GPU that is **not** NVIDIA. MTT renders on the GPU connected to the monitor, so for MTT this happens when the monitor is driven by an integrated GPU, including laptops where the integrated GPU drives the display (NVIDIA Optimus).

If any of these conditions is missing, memory stays stable.

**Cause:** on every presented frame, the RTSS hook calls NVIDIA's NVAPI library inside the hooked application. When the frame comes from a non-NVIDIA GPU, each call creates a DXGI factory that is never released. A minimal DirectX 12 test program that only presents empty frames leaks the same way while RTSS is running and not at all once RTSS is closed or the program is excluded from RTSS, so the leak is not in MTT, its rendering library (`wgpu`), or the graphics drivers.

**Measurements** (RTSS 7.3.7, Intel UHD Graphics 730, DirectX 12):

| RTSS configuration | Memory growth per frame |
|---|---|
| Default settings | about 115 KB |
| **Inject NVIDIA Reflex latency markers** disabled | about 16 KB |
| Frame rate limit, frame rate limiter, or On-Screen Display support also disabled | about 16 KB (no change) |
| RTSS closed, or the application excluded from detection | none |

AMD integrated GPUs were not tested; they are expected to behave the same, because RTSS loads NVAPI whenever an NVIDIA GPU is present.

**Workarounds:**

1. **Exclude MTT from RTSS (recommended).** Open RTSS, click **Add**, select `mtt-file-manager.exe` in MTT's installation folder, and with the new profile selected set **Application detection level** to **None**. The standalone viewers run from the same executable, so this profile covers them too. RTSS overlays and frame limiting keep working in other applications.
2. **Use Vulkan.** Select **Vulkan** in **Settings > Graphics** and restart MTT. No memory growth was observed with Vulkan while RTSS was running.
3. **Reduce the growth.** If MTT must stay hooked by RTSS, disable **Inject NVIDIA Reflex latency markers** in RTSS **Setup**. This removes about 85% of the growth, but not all of it.

## Prerequisites

- **Windows 10 or newer, 64-bit** — The installer targets x64-compatible Windows systems.
- **Rust 1.99 or newer for source builds** — Required by the workspace. The application packages use Rust edition 2021; the pinned BetterOffice DOCX and XLSX crates use edition 2024.
- **Microsoft Visual C++ Redistributable 2015-2022 (x64)** — Required by the native runtime dependencies. The official Microsoft installer is available at: https://aka.ms/vs/17/release/vc_redist.x64.exe
- **Administrator permission during installation** — Required to install and start the Global Search and drive telemetry Windows Service (`mtt-search-service.exe`).
- **No additional video codec pack is needed for the primary thumbnail extractor** — It uses the bundled libmpv runtime. Windows fallback support depends on installed providers/codecs. See [Video Thumbnails](#video-thumbnails).

The main file manager does not need to run as administrator for normal file browsing and file operations. Elevated service access is isolated in `mtt-search-service.exe`, which indexes NTFS/ReFS volumes using low-level filesystem data and performs on-demand health queries against physical storage devices. The installer registers this dedicated Windows Service with the required privileges instead of requiring the whole application to run elevated.

### Search-service security

- **Connection permissions** — Ordinary local processes can connect as clients but cannot create additional server endpoints on the service's communication channel; remote clients are rejected.
- **Client verification** — Search, folder-size, and change-check requests reject clients identified as using an unexpected executable or installation directory. When client identity cannot be inspected, these requests are subject to the caller's filesystem permissions. Index warm-up, service status, drive health, and Disk Analysis requests require verified clients.
- **Permission-scoped results** — Disk Analysis and indexed folder sizes only reveal folders the current user can open. Contents of other folders, such as another account's profile, are withheld: those folders appear by name, their combined size is shown as **Restricted items**, and folder size totals exclude them. Elevated administrators see the complete volume.
- **Bounded connections** — Connection limits, timeouts, and bounded rejection handling prevent clients that stop reading responses from blocking new connections or indefinitely occupying connection slots.

## Technologies

| Category | Technology | Version | Purpose |
|----------|-----------|---------|---------|
| **Language** | Rust | Edition 2021 | Performance and safety |
| **GUI** | eframe/egui | 0.35 | Modern immediate-mode GUI (features: `persistence`, `wgpu`, `glow`) |
| **GPU Backend (Default)** | wgpu DirectX 12 via eframe | 29.x | DirectComposition presentation; requires app restart |
| **GPU Backend (Alternative)** | wgpu Vulkan via eframe | 29.x | Optional Vulkan renderer; requires app restart |
| **GPU Backend (Fallback)** | Glow OpenGL via eframe | via eframe | OpenGL fallback; requires app restart |
| **Windows API** | windows-rs | 0.62 | Native Windows integration |
| **Video** | libmpv2 / bundled libmpv | 5.0.3 (Rust player wrapper) | Video playback and isolated video thumbnail decoding |
| **PDF** | pdfium (pdfium-render) | 0.8.37 | Native PDF rendering (requires pdfium.dll) |
| **DOCX** | BetterOffice DOCX parse/layout/raster | 0.3.0 | Native OOXML pagination and read-only page rendering |
| **XLSX** | BetterOffice XLSX model/parse/render/raster | 0.3.0 | Native workbook reading and read-only sheet rendering |
| **Database** | SQLite (rusqlite) | 0.32 | Reliable persistence |
| **Images** | image crate | 0.25 | Image processing |
| **Archives** | zip + sevenz-rust/sevenz-rust2 + tar + flate2/bzip2/xz2/zstd | 9 / 0.6/0.21.1 / 0.4 / 1 / 0.5 / 0.1 / 0.13 | Native archive browsing plus ZIP/7Z creation |
| **RAR** | unrar | 0.5 | Native RAR handling via the upstream UnRAR source |
| **Parallelism** | rayon | 1.10 | Parallel processing |
| **IPC** | Named Pipes + bincode | 1.3 | App ↔ search service communication |
| **Service** | windows-service | 0.7 | Background indexing and on-demand drive telemetry service |
| **i18n** | rust-i18n | 3 | Multi-language support (en, pt-BR, zh-CN, ru, el) |

### Runtime Dependencies
- **libmpv-2.dll** — Bundled runtime used for video playback and primary video thumbnail extraction
- **pdfium.dll** — Required for PDF viewer
- **Windows video providers/codecs** — Used only by the video thumbnail fallback; not required by the libmpv extraction path

## Privacy

### No tracking or automatic data uploads

MTT does not collect user or machine information for analytics, advertising, or profiling, and does not automatically upload diagnostic reports. File browsing, search indexing, previews, and hardware information are processed on your computer; file metadata and device information used by these features are not sent to the project or the update service.

### Internet access and updates

MTT's built-in Internet requests are used exclusively to check for application updates and retrieve release notes from the official GitHub repository over HTTPS, without account credentials or uploads of files, search terms, diagnostics, or machine identifiers. Opening the release page launches the browser; downloading and running an installer are manual actions outside MTT.

Update requests identify the application and its version in the User-Agent header. Like any Internet connection, they expose the connection's public IP address to the service provider; this is not an anonymous connection. GitHub handles these requests under its own [privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

Startup checks are enabled by default and can be disabled in **Settings > About**. Manual checks remain available; installation is manual.

### Optional local diagnostics

- Enable **Settings > Diagnostics** only when needed for troubleshooting. It records technical information about the application's operation, such as errors, timings, counters, and resource usage, along with the application version, operating-system family, and architecture.
- Before writing diagnostic text, the logger filters recognized file and folder names, filesystem paths, network server/share names, drive labels, search terms, and other sensitive identifiers. Filtering reduces exposure but is not a guarantee that every possible identifier will be recognized; inspect the plain-text file before sharing it.
- The diagnostic file stays on your computer. It is never uploaded automatically, including during updates. You decide whether, when, and with whom to share it.
- Diagnostic mode auto-disables after 24 hours and limits the file to approximately 10 MiB while retaining recent filtered events.
- These are technical privacy measures for data minimization and safer troubleshooting, not a standalone legal certification of LGPD or any other regulatory compliance.

## Video Thumbnails

**Additional video codecs or codec packs are normally not required.** MTT generates
video thumbnails primarily through the **bundled libmpv**. No separate FFmpeg
executable is needed. H.264, HEVC/H.265, VP9, and AV1 have been tested;
actual format support depends on the bundled runtime and the file.

If libmpv cannot extract a thumbnail, MTT can fall back to Windows thumbnail
providers and Media Foundation. **Only this fallback depends on the providers
and codecs installed in Windows**; installing a codec pack is not a prerequisite
for the primary extractor.

- **Embedded MKV covers:** JPEG attachments named exactly `cover.jpg` or
  `cover.jpeg` are preferred. Missing/unreadable covers use adaptive video frames.
  If libmpv cannot decode the cover because its MIME/extension is incorrect, a
  bounded recovery path recognizes JPEG, PNG, or WebP from the attachment bytes;
  the accepted attachment names remain unchanged. The source file is never rewritten.
  An already cached video frame remains until thumbnail refresh; the preview
  panel's reload-thumbnail button refreshes the selected file without clearing other entries.
- **Adaptive frames:** selects positions in the middle half of the video, retries
  nearly uniform black/white frames, and scales thumbnails to at most 512 pixels
  on the largest side while preserving aspect ratio.
- **Isolation:** decoding runs in a supervised child of the same executable,
  independently of the player. A stuck/crashed helper is terminated and can be
  restarted for a later request. This is crash/hang isolation, not a security sandbox.
- **Windows fallback:** if libmpv extraction fails, MTT tries Windows Shell
  thumbnail providers, then Media Foundation. This fallback depends on Windows
  providers/codecs and is not guaranteed to support every file. Cancellation,
  unsafe-to-read files, and requests that only time out waiting for the shared
  extractor do not trigger fallback. Windows providers retain their own blocking behavior;
  the libmpv helper deadline does not impose a hard timeout on those APIs.
- **Thumbnail cache:** MTT reuses valid cached thumbnails, including those
  generated by Windows. When a thumbnail needs to be generated, MTT tries libmpv
  first.

The same extraction path serves folder browsing, folder previews, and bulk
thumbnail generation. Source builds use normal `cargo build --release` or
`cargo run --release`; no experimental thumbnail feature flag is required.

## Credits

This project includes and builds upon work from the following projects:

- [ModernH](https://github.com/HarkeshBhatia/ModernH), by Harkesh Bhatia. Our OSC file originated from this project and is used here with small modifications.
- [RTX HDR / RTX VSR toggle gist](https://gist.github.com/anthonybaldwin/1e49b28b49babf64f159cb793c506333), by anthonybaldwin. This gist served as an early development reference while experimenting with RTX HDR / RTX VSR behavior in mpv; the current repository implementation has since been reworked independently.
- [BetterOffice](https://github.com/openooxml/betteroffice), by Elia Hilse and The OpenOOXML Project. MTT uses its Apache-2.0 DOCX and XLSX engines for the read-only document and workbook viewers; the upstream attribution notice is included in `third_party_licenses/` and public installers.
- [BetterCopy](https://github.com/articulite/BetterCopy). The optional MTT copy engine adapts its Win32 copy-callback and storage-profiling approach under the MIT license; the upstream GUI, hotkeys, clipboard, move, and deletion routines are not bundled. Attribution and license text are included in `third_party_licenses/BetterCopy-MIT.txt`.

### Translations

- **Chinese (Simplified)** — contributed by [@cdtsuipo](https://github.com/cdtsuipo)
- **Russian** — contributed by [@Nekiplay](https://github.com/Nekiplay)

### Icons

MTT embeds selected SVGs from [Lucide](https://lucide.dev/) (ISC, with MIT-licensed Feather portions), [Phosphor](https://phosphoricons.com/) (MIT), [Fluent UI System Icons](https://github.com/microsoft/fluentui-system-icons) (MIT), and [Tabler Icons](https://tabler.io/icons) (MIT). The command palette button uses Lucide's `command` icon with every pack.

The [Solar Icon Set](https://www.figma.com/community/file/1166831539721848736) by **480 Design** is licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). MTT wraps and renames selected Line Duotone icons, mirrors two of them, and adjusts color and stroke width for display. See the [Solar attribution](third_party_licenses/SOLAR-ICONS-NOTICE.txt) and [icon sources and modifications](assets/icons/ICON-PACKS.md).

## License

Except where otherwise noted, the original code and documentation authored for this repository are licensed under the **Apache License, Version 2.0**. See the top-level `LICENSE` and `NOTICE` files.

Apache-2.0 was chosen because it fits the current Rust stack well and gives a clear attribution baseline: anyone redistributing the Apache-licensed portions of this project must preserve the copyright notice, the license text, and any applicable `NOTICE` entries. In practice, this lets the project require retention of legal attribution, but it does **not** force public branding, UI credits, or endorsement for every downstream project.

This repository also contains or redistributes third-party components that remain under their own licenses and are not relicensed under Apache-2.0. Key examples include:

- The [embedded icons](#icons). Keep the [license texts and attribution notices](third_party_licenses/README.md) with distributions that include these assets.
- `mpv_ui/portable_config/scripts/modernH.lua` and `mpv_ui/portable_config/script-opts/osc.conf`, derived from ModernH and kept under LGPL-2.1.
- `mpv_ui/portable_config/scripts/autoload.lua`, copied from upstream mpv tooling and governed by upstream mpv licensing.
- `target\release\libmpv-2.dll`, whose redistribution terms depend on the exact binary build shipped.
- `target\release\pdfium.dll`, which carries upstream PDFium licensing and notice obligations independent of the Rust bindings.
- `mpv_ui/portable_config/fonts/Material-Design-Iconic-Font.ttf`, which has its own upstream asset license.
- `unrar`, whose Rust wrapper is permissive but whose embedded UnRAR sources retain the upstream UnRAR license.
- `pcre2-oxide`, used by the built-in search engine under BSD-3-Clause with the PCRE2 exception; its Unicode tables use Unicode License V3. Both license texts are in `third_party_licenses/`.
- `crates/mtt-copy-engine/`, which includes BetterCopy-derived code under MIT; its license is preserved in the crate and in `third_party_licenses/BetterCopy-MIT.txt`.
- BetterOffice's DOCX and XLSX engines, under Apache-2.0, and the shared Yrs
  0.27.3 dependency, under MIT. The upstream attribution notice and applicable
  license texts are included with the installer; the vendored Yrs copy contains
  a documented stable-Rust compatibility change. Raster/ZIP dependencies also
  retain their BSD-3-Clause, MIT, and Zlib notices in `third_party_licenses/`.

The official Windows installer is therefore a multi-license distribution, not
an Apache-only artifact. Public redistribution is intended to be allowed when
the installer keeps the bundled notices/license texts, the matching source code
or source locations remain available, and third-party components are not
described as being relicensed under Apache-2.0.

For practical release guidance, see `THIRD_PARTY_NOTICES.md` and the
`third_party_licenses/` bundle. Public installers include that directory, which
contains full license texts, attribution notes, source availability notes, and
release-sensitive binary provenance.
