# MTT File Manager

MTT File Manager is a native Windows file manager built in Rust, designed to combine a familiar user experience with advanced features, productivity, and performance.

Inspired by Windows File Explorer, its intuitive interface and familiar interaction patterns make the transition seamless, allowing users to perform everyday file management tasks naturally without having to relearn their usual workflows.

Beyond conventional file management, MTT offers tabbed navigation, side-by-side browsing, instant indexed search, integrated previews for images, documents, and multimedia, as well as built-in tools for file organization, tagging, archive management, disk usage analysis, and cleanup.

**[Download for Windows (x64)](https://github.com/MTTamurex/MTT-File-Manager-RUST/releases/latest)** · [Installation](#download--install-windows) · [Key features](#key-features) · [Known issues](#known-issues) · [Security](#security) · [Privacy](#privacy)

**Featured in [MakeUseOf](https://www.makeuseof.com/mtt-file-manager-alternative-to-windows-file-explorer/)** — The October 2026 article covers MTT File Manager v0.2.5.

<img width="3840" height="2062" alt="desktop" src="https://github.com/user-attachments/assets/9e30ba96-ecb6-4643-bd3f-940bad03de6e" />

## Download & Install (Windows)

1. Open the [latest release](https://github.com/MTTamurex/MTT-File-Manager-RUST/releases/latest), expand **Assets**, and download **`MTT-File-Manager-Setup-<version>.exe`**. The **Source code** ZIP and TAR files are for developers.
2. Open the downloaded installer and approve the Windows administrator prompt. Administrator access is needed to install the background search and drive-information service; normal use of the file manager does not require it.
3. If the installer shows **Required Microsoft component**, click **Download from Microsoft**, open the downloaded Visual C++ Redistributable **x64** installer, and finish its installation. Restart Windows first if requested, then return to MTT setup and click **Check again** and **Next**.
4. Finish setup and open **MTT File Manager** from the Start menu. Global Search builds its index in the background; its initial results may be incomplete until indexing finishes.

### Installation help

- **Offline installation:** download the [Microsoft Visual C++ Redistributable x64](https://aka.ms/vs/17/release/vc_redist.x64.exe) beforehand, install it on the target computer, then run MTT setup.
- **Microsoft component still missing:** complete its installation, including a restart if requested, and click **Check again**. Installing the x86 version alone does not satisfy the x64 requirement.
- **An older MTT installer only displays a prerequisite warning:** install the Microsoft component using the link above, then run setup again.
- **Updating:** MTT checks normal GitHub releases at startup and shows the release notes. Use **Settings > About > Check for updates** to check manually or disable startup checks. **Download update** opens the official release page in your browser; download and run the installer manually. Upgrades preserve the existing search index cache instead of forcing a full rebuild. MTT does not download or execute installers, close itself to update, or include a separate updater executable.

## Key Features

[Navigation](#interface--navigation) · [Appearance](#appearance) · [Tags](#tags) · [Previews](#file--media-preview) · [Viewers](#image-pdf-docx-xlsx--text-viewers) · [Video player](#video-player) · [Drives](#drive-information) · [Disk usage](#disk-usage-analyzer) · [Search](#global-search) · [File operations](#file-operations) · [Organizer](#automatic-file-organizer) · [Cache](#performance--cache)

### Interface & Navigation

#### Tabs and panes

- **Dual panel (split view)** — Press `Ctrl+Shift+D` or use the toolbar button to browse two folders side by side. Each pane has its own tabs, history, sort order, view mode, and selection
- **Transfer between panes** — Press `F6` to move selected items to the other pane. To copy, press `Ctrl+C`, switch panes with `Tab`, then press `Ctrl+V`. Paste uses the active pane's current folder. `Tab` switches panes when you're outside a text field, menu, or dialog
- **Tabs** — Each tab keeps its own history. The tab strip scrolls to keep the active tab visible. Right-click a tab to duplicate it, close tabs to either side, or pin it. Pinned tabs stay on the left and open other locations in a new tab. Unpin a tab before closing it. Press `Ctrl+Shift+T` to reopen a closed main tab
- **Customize tab** — Right-click a main tab or a tab in either pane to give it a name and color. Leave the name blank to use the automatic title. MTT keeps these choices when you duplicate a tab, restore a session, or reopen a saved tab group
- **Find open tabs** — Click the magnifying glass next to `+` on the main tab bar. Type part of a tab name or folder path to search the current window, including both panes. Use the arrow keys and `Enter` to switch to a match
- **Saved tab groups** — Right-click a main tab and choose **Save all tabs as a group**. Give the group a name and reopen it from **Quick Access** alongside your existing tabs. MTT remembers the locations, active tabs, view modes, and split positions. Folder view locks take precedence over saved views
- **Separate windows** — With multiple instances enabled, drag a main or pane tab outside the window to detach it. A preview follows the tab as you drag
- **Startup** — Restore the previous session with its tabs, pane layouts, and view preferences, or start at This PC, Documents, your user profile, or a custom folder. With session restoration enabled, exiting all instances together preserves each window's tabs for the next launch
- **New tabs** — In **Settings > General**, choose the current location, This PC, Documents, your user profile, or a custom folder as the starting point. Choose whether new tabs become active; hold `Ctrl` to reverse that preference for supported actions. Open several selected folders in separate tabs, drag a folder onto an empty part of a tab strip, or middle-click a supported sidebar location
- **Reuse open tabs** — Enable this option in **Settings > General** to avoid opening the same location twice in one tab bar. Use `+`, `Ctrl+T`, or **Duplicate tab** when you want a separate tab
- **System tray** — Optionally send the main window to the notification area when closing it. A shared icon with an instance-count badge provides a menu organized by instance, tab, and panel; restore a specific location, restore all instances, or exit all instances
- **Single or multiple instances** — Choose whether to allow multiple application instances in **Settings > General**. When disabled, launching MTT again restores the existing window, including from the system tray
- **Always on top** — Enable **Keep the window on top of other windows** in **Settings > General**

#### Views and controls

- **View modes** — Choose **Grid** for thumbnails, **Details** to compare file properties, or **Column List** for a compact list that scrolls horizontally. **Miller's Columns** keeps parent folders visible as you go deeper. Navigate with the keyboard, drag a rectangle to select several items, or click a selected item's name to rename it. Context menus and drag-and-drop work across columns
- **File grouping** — Group by name, date, type, size, or an enabled property or tag column. Reverse the group order, collapse a section, or right-click a group header for **Collapse all groups** and **Expand all groups**. MTT remembers grouping between sessions, including in Miller's Columns
- **Folder placement** — Choose **First**, **Last**, or **Mixed** from the toolbar. **Mixed** sorts files and folders together by the selected criterion
- **Command palette** — Press `Ctrl+Shift+P` or click the status-bar button. Search by name, browse categories with the keyboard, or turn on **Available only** to see what you can do in the current view. For example, select a drive in **This PC** to find **Open disk analyzer** or **Clean up drive…** when available
- **Command bar** — Press `Ctrl+Shift+B` or use **Hide command bar** in **Settings > General**. The choice applies to all tabs in the window and persists between sessions. When the bar is hidden, the sidebar and dual-panel buttons appear on the navigation bar if space permits
- **Search settings** — Press `Ctrl+,` to open **Settings**, then `Ctrl+F` to search by name, description, option, or keyboard shortcut. Click a result or use the arrow keys and `Enter` to jump to the matching control. Press `Esc` to clear the search
- **Keyboard and mouse shortcuts** — In **Settings > Keyboard Shortcuts**, customize navigation, tab, panel, and other shortcuts, including assigning `Backspace` to go up a folder. Custom bindings take priority. By default, `Ctrl+I` inverts the selection, `Ctrl` + mouse wheel cycles views, and `Ctrl+Shift` + mouse wheel adjusts Grid thumbnails
- **Customizable columns** — In **Details**, drag headers to reorder columns, right-click a header to show or hide columns, or search for Windows file properties and tags to add. Active columns appear first in the picker. MTT saves separate layouts for regular folders, This PC, and the Recycle Bin
- **File-list preferences** — In **Settings > File browsing**, choose automatic sizing, manual widths remembered per folder, or **Fit columns to panel**. Wide lists scroll horizontally. Details, Column List, and Miller's Columns shorten long names in the middle to keep both ends visible. You can disable hover previews separately
- **Date formats** — Choose DD/MM/YYYY, MM/DD/YYYY, or YYYY-MM-DD for displayed dates and Global Search date filters
- **Per-folder view locks** — Preserve the view mode, thumbnail layout, sorting, grouping, and folder placement for one folder or its entire tree. For example, lock a folder and its subfolders in Gallery, choose **Unlock only this folder** on the parent, switch to Details, then choose **Lock only this folder**. Existing and new subfolders keep Gallery unless they have their own settings

#### Finding your way

- **Address bar** — Press `Ctrl+L` to select the full path for copying or editing. As you type a path, use the up and down arrow keys to choose a matching file or folder. `Tab` completes the path, `Enter` opens the selection, and `Esc` dismisses suggestions
- **Breadcrumbs** — Click a parent folder to open it. Local paths start with **This PC** and the drive label. MTT shortens common Windows folder names and shows the provider and account for supported cloud locations. Edit the address to see the filesystem path
- **Typing in a folder** — In **Settings > File browsing > Typing in a folder**, choose **Select by name** (the default) to jump to the first name starting with what you type, or **Type in local search** to filter the list as you type
- **Folder navigation and search** — **Up** selects the folder you just left. The toolbar search filters the current folder by default. Click the folder icon in the search box to toggle **Include subfolders**. In **Details**, the **Folder** column shows where each match lives. Choose **Open item location** to select it in its folder
- **Sidebar modes** — Click the sidebar button or press `Ctrl+B` to cycle through **Normal** (names and folder trees), **Compact** (icons only), and **Auto-hide** across all tabs. Move the pointer to the left edge to reveal the hidden sidebar. You can also choose **Sidebar mode** in **Settings > File browsing**
- **Sidebar sections** — Browse drives, libraries, Cloud Drives, Network Locations, and the Recycle Bin. Resize the drives area or right-click empty space or a section header to collapse or expand all sections. In **Settings > File browsing**, choose separate scrollbars or one for the whole sidebar
- **Folder tree** — Rename folders directly in the tree. Turn on **Synchronize folder tree with current location** in a tab's context menu to follow the active folder as you navigate or switch tabs and panes, or expand and collapse folders manually
- **Settings window** — MTT remembers its size and position, keeps it inside the main window, and scrolls controls into view as you navigate with the keyboard
- **Network browsing** — Enter a UNC server address to list its shares; browse saved Windows Network Locations from the sidebar or This PC, and launch the Windows Add Network Location wizard. Use native Windows dialogs to map network shares to drive letters or disconnect mapped network drives
- **BitLocker-locked drives** — Opening a locked drive, including a mounted encrypted virtual disk, shows that it is locked and launches the Windows unlock prompt; drive lists and icons refresh after unlocking
- **Cloud Drives** — Detects Windows Cloud Files sync roots registered with Explorer and shows them in a dedicated sidebar section; tested with OneDrive, Proton Drive and Google Drive
- **Quick Access** — Pin a folder from its context menu, from a tab, or by dragging it into Quick Access. Drag pinned folders and tab groups to reorder them. In **Settings > General**, choose a sidebar section or a horizontal bar
- **Opening archives** — In **Settings > File browsing > Opening archives**, choose **Browse in the current tab** (default), **Browse in a new tab**, or **Open with the default app**. This controls double-clicks and `Enter`. To browse an archive in MTT regardless of that choice, hold `Ctrl` while double-clicking or choose **Open in new tab**
  - Supported formats: `.zip`, `.7z`, `.rar`, `.tar`, `.tar.gz`, `.tgz`, `.tar.bz2`, `.tbz2`, `.tar.xz`, `.txz`, `.tar.zst`, `.tzst`, `.gz`, `.gzip`

### Appearance
- **Language** — In **Settings > General > Language**, switch between English (`en`), Brazilian Portuguese (`pt-BR`), Simplified Chinese (`zh-CN`), Russian (`ru`), and Greek (`el`) without restarting MTT
- **Themes** — In **Settings > Appearance**, follow Windows with **System** or choose **Light**, **Soft Graphite**, **Warm Ivory**, **Dark**, **Dark Deep**, or **Midnight**. MTT remembers the theme and shares it with the image, PDF, DOCX, XLSX, and text viewers, including their title bars
- **Background effects** — In **Settings > Appearance**, choose **Transparency**, **Acrylic**, **Mica**, **Mica Alt**, or **Glass** and adjust **Intensity**. Effects also apply to the viewers and can increase GPU usage
  - **System background** uses Windows transparency and requires a compatible [graphics backend](#graphics-backend). Native Acrylic, Mica, and Mica Alt require Windows 11 22H2 or later
  - **Custom image** applies the effect to a JPG, PNG, WebP, or BMP image, keeping the desktop and other windows hidden. Choose **Fill**, **Fit**, or **Stretch** and adjust **Additional blur**. Select an effect and set its intensity above 0% to see the image
- **Fonts and text size** — In **Settings > Appearance**, click a font to select it or preview fonts with the arrow keys and press `Enter` to confirm. Save a separate text size for each font without resizing icons or document contents
- **Icon packs** — In **Settings > Appearance > Icon pack**, choose Windows system icons, Lucide, Phosphor, Fluent UI, Tabler, or Solar. Choose a line weight and where to use the pack: files, folders, drives and places, buttons and menus, symbols, or the tray menu. Windows file icons refresh when you change a file type's default app
- **Interface and thumbnail size** — Use **Settings > Appearance > Text and interface size** or the size controls on the right of the status bar to scale the interface from 100% (Windows display scaling alone) to 200%. Release the slider to apply and save the scale. The status bar also lets you adjust thumbnail size separately in supported views
- **Folder colors** — In **Settings > Appearance > Folder Colors**, choose a preset or **Custom color** for folder icons and previews throughout MTT. Choose **Original** to restore the default
- **Colors** — In **Settings > Appearance**, enable alternating rows, color modified dates by age (last hour, day, week), or color filenames by type using editable extension lists. Choose separate disk space bar colors for normal usage and drives over 90% full

### Tags
- **Color tags** — Right-click files or folders to assign, change, or remove tags. Items with the same tag can stay in different folders
- **Hierarchical tags** — Organize tags under parents, expand or collapse sub-tags in the sidebar, and assign them through nested context menus. Assigning a sub-tag also assigns its parents; removing a parent assignment asks for confirmation when sub-tag assignments would also be removed
- **Browse by tag** — Click a tag in the sidebar to see files and folders assigned to it or its sub-tags, wherever they're stored. To show or hide this section, go to **Settings > Tags > Show Tags in sidebar**
- **Tag management** — Search tags, select one to edit its name, color, or parent, and create tags in a dedicated dialog from Settings or Manage Tags. Choose custom RGB colors saved between sessions; deleting a parent tag also deletes its sub-tags and assignments after confirmation, without deleting files or folders
- **Automatic tagging** — Configure watched-folder rules in **Settings > Tags > Auto-tag**, optionally include subfolders, enable or disable each rule, and use **Apply now** for existing items. Enabled rules also scan at startup, so manually removed matching tags can return on the next launch; deleting a rule keeps existing assignments
- **Global Search filters** — Show any tagged item or narrow search results to specific tags, including their sub-tags
- **Tags and file operations** — Tags follow supported renames and moves. Deleting an item clears its tags. When you [undo an eligible deletion](#undo-last-operation) in the same window, MTT restores the item and its tags

### File & Media Preview
- **Details panel** — Press `Alt+P` to show or hide the panel in the active tab. The item name, location, and preview stay visible as you scroll through tags and grouped properties. Click any folder in the location trail to open it
- **Folder contents** — Select a folder to see its total size and counts of files and subfolders when folder sizes are enabled for the drive. To see cover images on folder icons while browsing, turn on **Show folder previews** in **Settings > Appearance**
- **Auto-hide** — Right-click the details panel button and choose **Auto-hide**, or enable **Auto-hide the details panel** in **Settings > File browsing**. With the panel hidden, move the pointer to the right edge to peek at the selection. Click the panel button to keep it open
- **Documents and code** — Browse PDF pages, preview SVG images, or read formatted Markdown, text, and syntax-highlighted source and configuration files. Content loads in the background. Large text files show an excerpt. Markdown skips remote images, and [SVG rendering](#pdf-and-svg-rendering) skips externally linked images. These previews are unavailable inside archives
- **Images and video** — Preview photos and animated GIFs, play videos in the panel, or detach playback. Video controls adapt to narrow panels
- **Media details** — Check duration, resolution, codec, bitrate, audio channels, sample rate, and music tags when available. MTT checks the contents of `.ts` files in the background to distinguish MPEG transport streams from TypeScript source code. Press `Space` to open the appropriate player or text viewer, including from Global Search
- **Video thumbnails** — The bundled libmpv decoder runs in a separate process. MTT prefers embedded MKV covers and otherwise looks for a representative frame near the middle of the video, skipping nearly solid black or white frames. See [Video Thumbnails](#video-thumbnails) for tested formats and Windows fallback behavior
- **Selection sizes** — Include folder contents in selection totals, with background calculation and progress updates while folder sizes are resolved; size sorting uses calculated folder sizes as they become available. Calculations for folders being deleted are suspended to avoid competing with deletion work

### Image, PDF, DOCX, XLSX & Text Viewers
- **Open a viewer** — Select a supported file outside an archive and press `Space` to open it in a separate viewer or player. This works in folders and Global Search results. You can read a DOCX or XLSX file this way and keep your usual Windows app for double-clicks
- **Image viewer** — Zoom, drag to pan, press `F11` for full screen, copy the image as both a bitmap and a file, or delete it through Windows Shell. The viewer and thumbnail generator can use installed Windows codecs for formats such as AVIF and HEIC
- **Cropping** — The selection follows image rotation. Replace a supported raster image after confirmation or save a crop as PNG, JPEG, WebP, BMP, or TIFF. For an animated GIF, MTT exports the displayed frame
- **Image conversion** — Convert images in the background, including export to a single-page PDF, with safe destination replacement that preserves existing files on encoding failure and refuses to overwrite files changed after confirmation
- **PDF viewer** — Read one page at a time or two pages side by side, with the option to keep the cover separate. Use the keyboard to navigate the thumbnail sidebar. PDFium renders pages in the background, prioritizing the ones in view
- **DOCX viewer** — Read documents in single-page or two-page layouts, optionally keeping the cover separate. Jump to a page using thumbnails or a page number, zoom, search, and select or copy text. BetterOffice renders headers, footers, notes, and small caps. Double-clicking a DOCX file opens the Windows default application
- **XLSX viewer** — Browse read-only workbooks at an initial zoom of 120%. Switch sheets with the scrollable tabs or previous and next buttons, and search across sheets. Click a header to select a row or column, hold `Ctrl` to select multiple ranges, or use `Shift` to extend a selection. Selections include whole merged cells so you can copy their values
- **Text viewer** — Read text, logs, and source files with automatic UTF-8, UTF-16, and legacy encoding detection. MTT highlights syntax for supported source and configuration files. Use `Ctrl+F` to search and `Ctrl+G` to go to a line
- **Markdown** — Search the formatted document with `Ctrl+F`. Matches can span different text styles, and the viewer highlights each match as you navigate. **Go to line** uses the Markdown source

### Video Player
- **Standalone playback** — Opens video and audio files in an mpv-based player with a D3D11 GPU pipeline, without an app-imposed file-size limit
- **Video GPU selection** — Choose the GPU that decodes and renders videos in the preview panel and the player in **Settings > Graphics > Video GPU**: Automatic (the GPU connected to the monitor), High performance, or Power saving. NVIDIA RTX Video Super Resolution and RTX HDR controls are available when the selected GPU is an NVIDIA RTX adapter
- **Audio visualization** — Displays a real-time waveform while playing audio-only files
- **Playback controls** — Supports 5% volume steps with Up/Down and five-second seeking with the mouse wheel
- **Optical media playback** — Plays DVDs and Blu-rays from an optical drive's context menu
- **Optical media limitations** — DVD menus are not supported; protected DVDs depend on libdvdcss and physical-drive access, while AACS-protected Blu-rays require externally configured libaacs and keys

### Drive Information
- **This PC** — Browse drives and saved network locations. Drive cards show capacity, free space, and available health warnings. The details panel for **This PC** shows the device name, CPU, installed RAM, GPU, Windows version, storage usage, motherboard, and BIOS information
- **Virtual drives** — In **Settings > Virtual Drives**, choose SSD or HDD behavior for each virtual drive. For Cryptomator, MTT tries to detect the disk that stores the vault. It uses the SSD setting when detection fails, and you can override the choice
- **Hardware details** — The details panel can show model, serial number, firmware, interface, standard, supported features, rotation, and current/maximum transfer modes for local drives
- **Health telemetry** — Reads standardized NVMe and ATA/SATA health data such as SMART status, temperature, remaining life, host reads/writes, power cycles, and power-on hours when the device protocol provides those values
- **NVMe link information** — Reports the current and maximum PCIe generation and link width when Windows exposes the corresponding PCI device properties
- **Health checks** — MTT requests drive health information from the elevated `mtt-search-service` when you view a supported drive's details and in the background when idle. It caches successful results for five minutes. Warning and critical badges appear in the sidebar, This PC, and drive details
- **Sidebar drive details** — Hover over a drive in the sidebar to see its label, filesystem, capacity, free space, and available hardware metadata
- **Compatibility limits** — Native NVMe and standard ATA/SATA paths are prioritized. SAT-compatible USB bridges are supported on a best-effort basis, while proprietary USB bridges, RAID controllers, multi-disk volumes, and vendor-specific counter formats may not expose all fields

### Disk Usage Analyzer
- **Analyze a drive** — Right-click an indexed local NTFS drive and choose **Analyze disk usage**, or run **Open disk analyzer** from the command palette while browsing a folder on that drive. The analyzer opens in a separate window and uses a snapshot of the entire drive from the MTT search index
- **Explore disk usage** — Check the drive summary and file type chart, then drill into folders on the treemap. Use the breadcrumbs to move back up or open a selected folder in the file manager
- **Metrics and filters** — Compare allocated size, logical size, or file count and narrow results by name or path, extension, category, and minimum or maximum size
- **Largest items** — Rank files and folders by size or file count. Use the column headers to sort, choose whether folders or files appear first, and apply filters to recalculate the totals
- **Find duplicates** — Start a scan when you need it and cancel at any time. MTT checks file sizes and the first 64 KiB before comparing full BLAKE3 hashes. You can monitor bytes read and enable parallel reads. The scan skips the Recycle Bin, avoids downloading cloud placeholders, and accounts for hard links when estimating recoverable space
- **Compare duplicates** — Choose two copies to see their full paths, sizes, dates, and available image previews side by side. MTT highlights differences in the metadata. Press `Esc` to close the comparison
- **Delete a duplicate** — MTT compares both files again before removal and verifies that an unchanged, independent copy will remain. A hard link alone is insufficient. The analyzer always uses Windows Shell and requests the Recycle Bin. Depending on the location and Windows settings, Windows may warn you that deletion will be permanent. The duplicate report updates after removal; rescan the drive to update the charts and totals

MTT protects the surviving copy from changes and deletion during this operation. Another program could still rename or replace the file you chose to delete between MTT's final check and Windows processing the request.

### Global Search
- **Search across drives** — Press `Ctrl+Shift+F` and enter part of a file or folder name. For example, search for `*.pdf` and use **Filters** to narrow the results by creation date. Select a file and press `Enter` to go to its folder or `Space` to open it in a supported viewer. For a search limited to the current folder or its subfolders, use the toolbar search
- **Filename patterns and regex** — Combine `*` and `?` wildcards with semicolon-separated alternatives, such as `*.jpg;*.png`. Enable **`.*`** to match file and folder names with regular expressions. MTT uses PCRE2 with case-insensitive matching by default. Everything's regex syntax depends on its version
- **Drive selection** — In **Filters**, check one or more drives under **Drive** before or after typing a query. Remove individual drives from the active filters or choose **All drives** to clear the drive restriction
- **Filters** — Narrow results by size, creation date, or [tags](#tags) and their sub-tags. Filter by files, folders, images, videos, audio, documents, or applications. **Applications** includes executables, installers, shortcuts, and scripts
- **Saved searches** — Enter a query, choose **Save search** (the bookmark with a `+`), and give it a name. MTT saves the query, engine, regular expression setting, filters, and sort order locally. Open **Saved searches** to run a search against the current index or remove it from the list
- **Search window** — Choose compact or comfortable rows and see matches highlighted in filenames. Remove individual filters or reset all filters without clearing the query
- **Work with results** — Select individual items or ranges, copy or cut files, rename inline, or drag results to folders or other applications. Use **Move to** to gather eligible items from several folders in one destination. Context menus combine MTT actions with native Windows entries. If an operation fails, use the warning icon in the search window to review the error
- **Delete results** — Use `Delete`, `Shift+Delete`, or the context menu to remove selected files and folders. With the default Windows handler, selections from several folders share one confirmation. The optional MTT engine uses its own [deletion settings](#transfer-and-deletion-settings)

#### Search engines and indexing

- **Built-in search** — MTT searches its local index as you type. Matches can appear before the total count is available. Scroll toward the end of the list to load more results, including beyond 10,000 matches. Tag filters run in the background and update when you change the query
- **Optional Everything engine** — Choose [Everything](https://www.voidtools.com/) to query its local index. Searches handled directly by Everything use its syntax and load results as you scroll, including beyond 10,000 matches. Everything searches that require MTT to filter the results, such as tag filters or regex combined with filters, are limited to 10,000 results. Everything can list items Windows does not let you open. MTT is the default and takes over if Everything is unavailable or still loading
- **Drive indexing** — Use **Settings > Indexing** to choose drives for all users of the computer. Turning indexing off for a drive deletes its saved MTT index and excludes it from built-in search and Disk Analysis. You can still enable slower local scans for folder sizes. Turning indexing back on rebuilds the index. These settings do not change Everything's index
- **Background indexing** — A Windows service tracks changes with the USN Journal on NTFS and ReFS and scans the folder tree on volumes without a journal. During the first full scan, a notification shows progress and item counts. On NTFS, MTT also updates file sizes and disk allocation as files change
- **Cached startup** — The service reuses saved indexes after restarts and upgrades. On NTFS it checks for pending journal changes before marking the index ready. On volumes without a journal, cached results remain available until a change notification or scheduled refresh triggers a rescan

> **Windows service:** MTT's built-in indexing and drive health queries require access to filesystem metadata and physical storage devices. The installer registers a dedicated service with the required privileges. Selecting Everything only changes the engine used by Global Search; indexed folder sizes and Disk Analysis still use the MTT service.

### File Operations

#### Undo last operation

Press `Ctrl+Z` in the file view or choose **Undo last operation** from the command palette. Each window remembers up to 50 operations during the current session. Undo never overwrites existing items or reverses permanent deletions.

| Operation | What Undo does |
|---|---|
| Rename, including batch rename | Restores the original names if they're available |
| Move | Returns items to their original locations on the same drive if those locations are free. Skips merged folders and files that replaced existing items |
| Copy | Sends unchanged copies to the Recycle Bin. Skips merged folders and files that replaced existing items |
| Create folder | Removes the folder only if it's still empty |
| New folder with selection | Moves eligible items back and removes the new folder if it's empty |
| Send to Recycle Bin | Restores items and their tags when Windows reports the corresponding Recycle Bin entries |

For items recycled by the optional **MTT file operation engine**, use **Restore** in the [Recycle Bin](#cleanup-and-the-recycle-bin). The [Automatic File Organizer](#automatic-file-organizer) has its own history for undoing rule-based moves.

#### Working with files

- **Core operations** — Copy, cut, paste, rename, and delete files and folders. Renaming, moving, or deleting a selected symbolic link or junction leaves its target in place
- **Selection controls** — Select all, clear the selection, or invert it with the buttons on the right of the status bar
- **New folder with selection…** — Select items in the same folder and choose this command from the context menu. Enter an unused folder name and click **Create and move**. Press `Ctrl+Z` once to [undo both steps](#undo-last-operation)
- **Batch rename** — Select two or more eligible items and press `F2` or click **Rename**. Choose a method, then review the proposed names and any conflicts before applying changes. You can edit names individually, swap names, or reorder items by dragging or using the arrow keys
  - **Base name and numbering** — Add a numbered prefix or suffix to a shared name. Set the separator, starting number, step, and padding
  - **Find and replace** — Match plain text or a regular expression. Use **Match case** or **Include extension** as needed. Insert captured groups with `$1` or `${name}`
  - **Renumber existing numbers** — Replace the first number in each name, keeping the original padding (for example, `007` becomes `008`). Names without numbers stay unchanged and do not advance the sequence
  - **Standardize dates** — Convert dates in names to `YYYY-MM-DD`. For dates with the year last, choose **Day first** or **Month first**
- **Paste as file** — When the clipboard contains text or an image, press `Ctrl+V` or choose **Paste as file** in a writable folder to create a `.txt` or `.png` file
- **Shelf** — Gather files and folders from different locations during the current session. Press `Ctrl+Shift+S`, choose **Add to shelf** from the context menu or **Add selection to shelf** from the command palette, or drop items on the shelf button in the middle of the status bar
  - Click the button to review names, source folders, and file sizes. Drives, virtual locations, and items inside archives cannot be added
  - Use `Ctrl` or `Shift` to select several entries. The buttons in the shelf header act on the selection, or on all entries if nothing is selected. With the shelf list focused, `Delete` follows the same rule and removes entries without deleting the files
  - Open the destination folder and use the shelf's copy or move button, or drag items to a folder or another app. Right-click the status-bar button for **Copy all here** and **Move all here**
  - After a move, items left at the source stay on the shelf. A copy clears the entries involved only if the whole copy succeeds. If another copy handler takes over, all entries stay on the shelf
- **Move to** — Move a selection from one or more folders to an existing folder without changing the clipboard
- **Copy path** — Press `Ctrl+Shift+C` to copy one path per line, with quotes and backslashes by default. In **Settings > File operations > Copy path**, you can omit quotes, switch to forward slashes, or do both. These options work with either file operation engine
- **Clipboard feedback** — Distinct markers identify copied and cut items. Cut items also have faded icons. Choose the colors or turn off these effects in **Settings > Appearance**
- **Drag and drop** — Drag items between folders to move them, hold `Ctrl` to copy, or hold `Alt` to create shortcuts. Drop onto address bar breadcrumbs, pinned folders, or folder tabs. You can also create shortcuts and separately named copies in the source folder, or drag files to Windows Explorer and other compatible apps
- **Windows Shell context menu** — Right-click an empty area in a folder for **View**, **Sort by**, **Refresh**, **Properties**, and **New > Folder** alongside available Windows document types. Use **Open in CMD** or **Open in Terminal** to start a shell in that location. The Windows shield marks commands that request administrator privileges
- **Restricted access** — Check the resolved folder path and permissions warning before choosing **Grant full control**. MTT disables this action if it cannot verify the destination and checks the folder again after administrator approval. The grant gives your account permanent full control of the folder and any files and subfolders that inherit the permission. Other programs running under your account can use it too. The file manager itself stays unelevated
- **Properties** — Inspect files, folders, drives, or multiple items. Depending on the selection, edit attributes, review permissions and digital signatures, or calculate and copy SHA-256, SHA-384, SHA-512, SHA-1, MD5, or CRC32 hashes. Signature checks run offline without checking certificate revocation. Choose **Windows properties…** for additional Shell tabs
- **Folder listing export** — Save or copy a folder listing or selection as CSV, TSV, TXT, or HTML. Search grouped columns, arrange the export order, preview headers, and choose sorting. Optionally include subfolders, calculate folder sizes, or use a tree layout for recursive TXT exports
- **Archives** — Compress selected files and folders to ZIP or 7Z from the context menu. MTT shows progress and adds a numbered suffix if the requested name is taken. You can cancel compression at any time. MTT cleans up temporary output if creation fails
  - Right-click a ZIP, 7Z, RAR, or TAR archive (including compressed TAR) and choose **Extract All**. Edit the suggested destination or browse for a folder. You can open the folder in a new MTT tab when extraction finishes. MTT preserves existing files by numbering incoming files with the same name. For other formats, **Extract All** uses Windows when available
  - To extract specific files or folders, open a ZIP, 7Z, RAR, or TAR archive in MTT and copy the selection to a folder. MTT matches the full paths inside the archive and preserves the Internet or Restricted Sites zone on destinations that support Windows alternate data streams. If extraction stops, MTT explains why and reports how many completed files it kept
  - Built-in extraction limits include 250,000 output files and 64 GiB per operation, with up to 16 GiB per file (1 GiB for RAR). Reading a solid archive can count toward the processing limits even when you select just one file
- **Cloud Files** — Check sync badges for cloud-only, locally available, syncing, and pinned files. Use Windows actions such as **Always keep on this device** and **Free up space**. MTT reads Google Drive sync status through Windows Shell and follows Google Drive folder shortcuts
- **ISO mounting** — Mount ISO files as virtual drives, detect images mounted before the app starts, and eject them from the sidebar

#### Transfer and deletion settings

- **MTT file operation engine (experimental)** — Enable it in **Settings > File operations**. It is off by default and handles filesystem copies, manual moves, deletions, and emptying the Recycle Bin. Organizer jobs, archive extraction, and other virtual Shell items use their own mechanisms
- **Copy and move conflicts** — Choose whether to replace, skip, keep both, or merge folders as applicable. The MTT engine rechecks source folders and merge destinations after you resolve conflicts. If a folder has been replaced, it stops the affected transfer
- **Verify copies** — With the MTT engine enabled, turn on **Verify copies** to compare each copied file's main data stream byte for byte with the source. For cross-drive moves, verification runs before source removal. This extra read takes time and is off by default
- **File operations window** — Track transfer speed and verification progress. Select **More details** to see active files, elapsed time, and a transfer graph. Results show folders created, skipped or unfinished files, and reasons for individual failures. Deletions show separate counts for items recycled and permanently deleted
  - Pause or resume transfers, minimize the window to keep jobs running, or close it to cancel remaining work. Closing the window leaves completed changes in place
  - Dismiss results individually or configure automatic dismissal for successful transfers and deletions in **Settings > File operations**. Errors and cancellations remain available for review
- **Same-volume folder moves** — The MTT engine can move a single folder to an unused same-volume destination without enumerating its contents first; cross-volume moves and existing destination folders retain normal preparation and conflict handling
- **Windows Shell recycling** — Sending files and folders to the Recycle Bin uses Windows Shell APIs by default. The optional MTT engine retains its themed confirmation, progress, cancellation, and results around the Shell operation
- **Fast same-volume recycling (experimental)** — With the MTT engine enabled, turn on **Fast same-volume recycling** in **Settings > File operations** to move eligible files and folders directly into the Recycle Bin on fixed NTFS drives. This option is off by default. [RustyFiles](https://github.com/gelenmedya/rustyfiles) inspired the approach; MTT implements it independently
  - Use **Restore** in the Recycle Bin. **File Explorer cannot undo direct recycling with `Ctrl+Z`**
  - MTT uses Windows Shell when drive type, policy, available space, path length, or other checks prevent direct recycling. MTT does not purge older items to make room; Windows may do so during fallback
  - A power loss during the move can leave an item in storage without a visible Recycle Bin entry. Use **Check and repair Recycle Bin…** to find it
- **MTT engine safeguards and limits** — `Delete` asks for confirmation unless **Ask before sending items to the Recycle Bin** is disabled. If recycling is unavailable, MTT asks separately before deleting permanently. You can apply that decision to all affected items in the current operation. `Shift+Delete` also requires confirmation
  - Confirmation lists show folder sizes when MTT has already calculated them. Opening a confirmation does not start a folder scan
  - The engine blocks deletion if the selected path includes a reparse point, such as a symbolic link or junction. Copies and moves of selected links go through Windows Shell
  - Transfers do not provide automatic elevation, persistent resume, filesystem snapshots, or crash recovery. See the [engine documentation](crates/mtt-copy-engine/README.md) for details
- **TeraCopy / FastCopy integration** — With the optional MTT engine disabled, eligible manual clipboard and drag-and-drop transfers are handed to Windows Shell when TeraCopy's copy handler is registered. FastCopy also works indirectly through this handoff. Configure only one application as the default copy/move handler: enabling both TeraCopy and FastCopy as defaults can launch both for the same operation. Organizer jobs and archive extraction are not redirected

#### Cleanup and the Recycle Bin

- **Drive cleanup** — Right-click a supported drive and choose **Clean up files…**, or use **Clean up drive…** in the command palette. MTT checks predefined locations for temporary files, caches, error reports, and crash dumps. The scan shows how many items it has examined and how many qualify for review
  - Choose a category and sort by name, size, or date modified. Set **Minimum file age** to **24 hours** or **7 days**, or select **Any age** to include recent items for this cleanup only
  - **Development caches** (npm, pip, and NuGet downloads), **GPU shader cache**, **User error reports**, and **Windows minidumps** start unchecked
  - **Cleanup deletes files permanently by default.** With **Move to Recycle Bin**, you reclaim space only after emptying the bin. Before choosing **Clean selected items**, review the count and size and make sure the selected folders are closed in all tabs and panes. MTT rechecks items before removal and skips items it cannot verify
  - Use **File operations** to track progress, cancel remaining work, or review skipped items and the reasons. For a file in use inside a folder, hover over the names to see the full paths. Windows may also identify programs with the file open
- **Permanent deletion** — Press `Shift+Delete` or hold `Shift` while clicking **Delete** in the context menu or toolbar to bypass the Recycle Bin. Some locations, including network shares, may also delete permanently with `Delete` alone
- **Recycle Bin** — Drag items to the Recycle Bin in Quick Access, or open it to browse, restore, or permanently delete items. Entries load progressively and refresh when Windows reports changes
  - **Restore** returns items to their original locations without overwriting anything. If the destination is missing or occupied, or the item is in use, MTT leaves it in the bin and reports how many items it couldn't restore
  - **Empty Recycle Bin** uses Windows confirmation and progress by default. The optional MTT engine shows confirmation, progress, cancellation, and results in MTT. It removes only the items included in the confirmation. Cancellation stops remaining work and cannot recover deleted items
  - The MTT engine locates selected entries directly and can permanently remove several files at a time. Windows Shell handles items that need administrator approval or belong to another account. Permanent deletion of selected entries and MTT's **Empty Recycle Bin** also remove leftover index records
- **Check and repair Recycle Bin** — Right-click empty space in the Recycle Bin and choose **Check and repair Recycle Bin…**. MTT checks your account's bins on fixed and removable drives, removes stale index records, and reports unreadable folders. The check cannot run while the bin is being emptied
  - Items that still occupy space but no longer appear in the bin are listed by size and date. Their original names and locations are unavailable. Recover them to a folder you choose or confirm permanent deletion
  - MTT rechecks each item before moving or deleting it. Cancel to stop before the next item and see what was completed
  - **Pending deletion** means Windows is waiting for a program to close an item. Close the program or restart Windows to let deletion finish

### Automatic File Organizer
- **Rules** — In **Settings > Organizer**, choose a source folder, file extensions, and a destination. For example, use two rules to move incoming PDFs and ZIP archives into separate folders. Each extension can belong to only one enabled rule
- **Extension presets** — Quickly configure rules for documents, images, videos, audio, archives, and executables, or enter custom extensions
- **Conflict policies** — Resolve destination conflicts manually, skip them, automatically rename the source, or redirect it to a designated conflict folder; existing files are never overwritten
- **Pending conflict management** — Keep collisions pending, safely rename the source, rename the occupied destination after confirmation, or cancel the conflict with file identity checks before every change
- **Operation history** — Track organizer moves and their status with configurable retention, retry eligible operations using the current rule, and safely undo completed moves while file identities remain valid
- **Rule controls and recovery** — Enable or disable individual rules, or use **Enable/disable all rules** to suspend organizer moves across launches while letting an ongoing move finish. Re-enabling preserves individually disabled rules; inspect live monitoring status, create missing folders with confirmation, and recover automatically from watcher failures and event queue overflow
- **Safe folder monitoring** — Existing and newly created matching files are processed only after remaining stable for two seconds; source, destination, and conflict folders are monitored so resolved collisions can be reprocessed automatically
- **Protected moves and rule validation** — Cyclic rules are rejected, source files are checked before moving, and cross-drive copies are verified before their sources are removed
- **Preview and notifications** — Preview how many files match a disabled rule and receive batched details about completed moves, policy-based skips, pending conflicts, and failures

### Performance & Cache
- **Preview controls** — In **Settings > Appearance**, turn file thumbnails and folder previews on or off independently. Turn either one off to see how much disk space its cache uses and choose whether to clear it
- **Thumbnail storage** — MTT caches previews in memory, on disk (SQLite), and as GPU textures. Files and folders visible in either pane take priority when MTT loads thumbnails or makes room in graphics memory
- **Cached folder previews** — MTT displays cached artwork while it checks the source files in the background. When rebuilding a folder preview, it reuses valid video thumbnails
- **Tag views** — MTT loads large tag collections in pages, reuses cached file details, and only requests thumbnails for visible items
- **Large folders** — MTT renders the visible part of the file list and limits how many folder loads, thumbnail requests, and search rescans run at once
- **Folder summaries** — The file list and details panel share folder size calculations. MTT requests indexed sizes in batches and can scan local subfolders in parallel. Previously calculated sizes and item counts stay visible during background updates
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

Choose a renderer in **Settings > Graphics > Graphics Backend** and restart MTT to apply the change. On multi-GPU systems, DirectX 12 and Vulkan prefer the GPU connected to the primary display to avoid copying frames between GPUs. You can choose a separate GPU for [video playback](#video-player).

If **System background** stays opaque, check that Windows transparency effects are on and high contrast is off. Try **DirectX 12** and restart MTT. The [Custom image](#appearance) option draws the background inside the window and works without window transparency.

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
- **First source build** — Cargo needs access to GitHub for the [pinned syntect revision](https://github.com/trishume/syntect/commit/8e5b9a72db01a99037efde3e8852e217947d929d) and its submodules. Run `cargo fetch --locked --target x86_64-pc-windows-msvc` once to cache the Windows dependencies for offline builds. Installed copies include the highlighting data.
- **Microsoft Visual C++ Redistributable 2015-2022 (x64)** — Required by the native runtime dependencies. The official Microsoft installer is available at: https://aka.ms/vs/17/release/vc_redist.x64.exe
- **Administrator permission during installation** — Required to install and start the Global Search and drive telemetry Windows Service (`mtt-search-service.exe`).
- **No additional video codec pack is needed for the primary thumbnail extractor** — It uses the bundled libmpv runtime. Windows fallback support depends on installed providers/codecs. See [Video Thumbnails](#video-thumbnails).

## Security

You can browse and manage files without running MTT as administrator. The installer registers `mtt-search-service.exe` as a separate Windows service with the privileges needed to index volumes and query drive health.

Before granting access to a restricted folder, [review the destination and permissions](#working-with-files). For copies, moves, and deletions, see [transfer safeguards and limits](#transfer-and-deletion-settings) and [cleanup and recovery options](#cleanup-and-the-recycle-bin).

### Search-service security

- **Connection permissions** — Ordinary local processes can connect as clients but cannot create additional server endpoints on the service's communication channel; remote clients are rejected.
- **Client verification** — Search, folder-size, and change-check requests reject clients identified as using an unexpected executable or installation directory. When client identity cannot be inspected, these requests are subject to the caller's filesystem permissions. Index warm-up, service status, drive health, and Disk Analysis requests require verified clients.
- **Permission-scoped results** — Disk Analysis and indexed folder sizes only reveal folders the current user can open. Contents of other folders, such as another account's profile, are withheld: those folders appear by name, their combined size is shown as **Restricted items**, and folder size totals exclude them. Elevated administrators see the complete volume.
- **Bounded connections** — Connection limits, timeouts, and bounded rejection handling prevent clients that stop reading responses from blocking new connections or indefinitely occupying connection slots.
- **Version compatibility** — The service and application use a fixed-width little-endian message format so either component can be upgraded first.

### PDF and SVG rendering

The details panel renders PDF pages in a supervised child process. The full PDF viewer runs in its own process. MTT uses separate helpers for SVG previews, interactive viewing, conversion, and background loading. SVG files can display embedded images, but MTT skips externally linked images. Built-in icons render locally.

Each helper runs with the user's permissions. A Windows Job Object limits it to one process and 1 GiB of committed memory. The render deadline is 15 seconds for PDFs and 10 seconds for SVGs, after reading the size-limited SVG input. On failure MTT discards the helper and can start a fresh one for the next document. Idle helpers exit after five seconds. These limits contain crashes and hangs; the helpers retain the user's file access.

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
| **PDF** | PDFium (pdfium-render) | 162.0.8230.0 (0.9.8) | Native PDF rendering (requires pdfium.dll) |
| **DOCX** | BetterOffice DOCX parse/layout/raster | 0.3.0 | Native OOXML pagination and read-only page rendering |
| **XLSX** | BetterOffice XLSX model/parse/render/raster | 0.3.0 | Native workbook reading and read-only sheet rendering |
| **Database** | SQLite (rusqlite) | 3.54.1 (0.41.1) | Reliable persistence |
| **Images** | image crate | 0.25 | Image processing |
| **Archives** | zip + sevenz-rust2 + tar + flate2/bzip2/xz2/zstd | 9.10.1 / 0.30.0 / 0.4 / 1 / 0.5 / 0.1 / 0.13 | Native extraction and ZIP/7Z creation |
| **RAR** | unrar_sys | 0.5.8 | Streaming extraction with UnRAR 7.01 |
| **Parallelism** | rayon | 1.10 | Parallel processing |
| **IPC** | Named pipes + serde-wincode / wincode | 0.1.2 / 0.6.3 | App ↔ search service communication |
| **Service** | windows-service | 0.7 | Background indexing and on-demand drive telemetry service |
| **i18n** | rust-i18n | 3 | Multi-language support (en, pt-BR, zh-CN, ru, el) |

### Runtime Dependencies
- **libmpv-2.dll** — Bundled runtime used for video playback and primary video thumbnail extraction
- **pdfium.dll** — Required for PDF previews and the PDF viewer
- **Windows video providers/codecs** — Used only by the video thumbnail fallback; not required by the libmpv extraction path

## Privacy

### No tracking or automatic data uploads

MTT does not collect user or machine information for analytics, advertising, or profiling, and does not automatically upload diagnostic reports. File browsing, search indexing, previews, and hardware information are processed on your computer; file metadata and device information used by these features are not sent to the project or the update service.

### Internet access and updates

The update checker retrieves version information and release notes from the official GitHub repository over HTTPS, without account credentials or uploads of files, search terms, diagnostics, or machine identifiers. Opening the release page launches the browser; downloading and running an installer are manual actions outside MTT.

When you start playback, the embedded and standalone players can follow references in media files, including linked MKV chapters and online playlist entries. A remote entry can connect to the server named in the playlist. Automatic libmpv thumbnail generation disables external references. SVG previews, viewing, and conversion skip external images.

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
- **Choose a frame:** play the video in the details panel, pause on the frame
  you want, and click **Regenerate thumbnail**. The button's tooltip changes to
  **Use paused frame as thumbnail**. This replaces the cached thumbnail for
  that file, even if it has an embedded cover. To return to automatic selection,
  click the same button while the video is playing or the player is closed.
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
- `unrar_sys`, which includes UnRAR sources under the upstream UnRAR license.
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
