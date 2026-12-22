use super::{Category, Command, CommandSpec, SettingsIcon, ShortcutAction};

pub(super) const CATEGORY: Category = Category {
    key: "command_palette.files",
    commands: &[
        spec!(PreviewSelected, "preview_selected", Eye, PreviewSelected),
        spec!(Copy, "copy", Copy, Copy),
        spec!(Cut, "cut", Cut, Cut),
        spec!(Paste, "paste", Clipboard, Paste),
        spec!(Undo, "undo", RotateLeft, Undo),
        spec!(CreateFolder, "create_folder", FolderNew, CreateFolder),
        spec!(Rename, "rename", Rename, Rename),
        spec!(Delete, "delete", Delete, Delete),
        spec!(
            DeletePermanently,
            "delete_permanently",
            Delete,
            DeletePermanently
        ),
        spec!(Properties, "properties", Sliders, Properties),
        spec!(CopyPath, "copy_path", Copy),
        spec!(MoveTo, "move_to", Transfer),
        spec!(AddToShelf, "add_to_shelf", Layers, AddToShelf),
        spec!(CompressZip, "compress_zip", Archive),
        spec!(OpenWith, "open_with", Application),
        spec!(OpenItemLocation, "open_item_location", Folder),
        spec!(CreateShortcut, "create_shortcut", ExternalLink),
        spec!(
            RestoreFromRecycleBin,
            "restore_from_recycle_bin",
            RecycleBin
        ),
        spec!(EmptyRecycleBin, "empty_recycle_bin", RecycleBin),
        spec!(RepairRecycleBin, "repair_recycle_bin", RecycleBin),
        spec!(FileHash, "file_hash", ShieldCheck),
        spec!(FolderSize, "folder_size", Database),
    ],
};
