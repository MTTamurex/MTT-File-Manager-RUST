/// Icons drawn from the selected pack in place of shell icons and glyphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum IconId {
    // Files.
    File,
    FileArchive,
    FileAudio,
    FileCode,
    FileDiskImage,
    FileDocument,
    FileExecutable,
    FileFont,
    FileImage,
    FilePdf,
    FilePresentation,
    FileShortcut,
    FileSpreadsheet,
    FileText,
    FileVideo,
    // Drives and places.
    Folder,
    Drive,
    DriveNetwork,
    DriveOptical,
    DriveRemovable,
    Computer,
    RecycleBin,
    Network,
    Cloud,
    Desktop,
    Documents,
    Downloads,
    Music,
    Pictures,
    Videos,
    // Glyph replacements.
    Close,
    Eject,
    Group,
    Image,
    Pin,
    Rename,
    Sync,
    Tag,
}

impl IconId {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 38] = [
        Self::File,
        Self::FileArchive,
        Self::FileAudio,
        Self::FileCode,
        Self::FileDiskImage,
        Self::FileDocument,
        Self::FileExecutable,
        Self::FileFont,
        Self::FileImage,
        Self::FilePdf,
        Self::FilePresentation,
        Self::FileShortcut,
        Self::FileSpreadsheet,
        Self::FileText,
        Self::FileVideo,
        Self::Folder,
        Self::Drive,
        Self::DriveNetwork,
        Self::DriveOptical,
        Self::DriveRemovable,
        Self::Computer,
        Self::RecycleBin,
        Self::Network,
        Self::Cloud,
        Self::Desktop,
        Self::Documents,
        Self::Downloads,
        Self::Music,
        Self::Pictures,
        Self::Videos,
        Self::Close,
        Self::Eject,
        Self::Group,
        Self::Image,
        Self::Pin,
        Self::Rename,
        Self::Sync,
        Self::Tag,
    ];

    /// Drives and other places, which follow the pack even when list items use
    /// Windows icons.
    pub(crate) fn is_place(self) -> bool {
        matches!(
            self,
            Self::Drive
                | Self::DriveNetwork
                | Self::DriveOptical
                | Self::DriveRemovable
                | Self::Computer
                | Self::RecycleBin
                | Self::Network
                | Self::Cloud
        )
    }

    /// Name of the SVG in the embedded pack tables.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::FileArchive => "file_archive",
            Self::FileAudio => "file_audio",
            Self::FileCode => "file_code",
            Self::FileDiskImage => "file_disk_image",
            Self::FileDocument => "file_document",
            Self::FileExecutable => "file_executable",
            Self::FileFont => "file_font",
            Self::FileImage => "file_image",
            Self::FilePdf => "file_pdf",
            Self::FilePresentation => "file_presentation",
            Self::FileShortcut => "file_shortcut",
            Self::FileSpreadsheet => "file_spreadsheet",
            Self::FileText => "file_text",
            Self::FileVideo => "file_video",
            Self::Folder => "folder",
            Self::Drive => "drive",
            Self::DriveNetwork => "drive_network",
            Self::DriveOptical => "drive_optical",
            Self::DriveRemovable => "drive_removable",
            Self::Computer => "computer",
            Self::RecycleBin => "recycle_bin",
            Self::Network => "network",
            Self::Cloud => "cloud",
            Self::Desktop => "desktop",
            Self::Documents => "documents",
            Self::Downloads => "downloads",
            Self::Music => "music",
            Self::Pictures => "pictures",
            Self::Videos => "videos",
            Self::Close => "close",
            Self::Eject => "eject",
            Self::Group => "group",
            Self::Image => "image",
            Self::Pin => "pin",
            Self::Rename => "rename",
            Self::Sync => "sync",
            Self::Tag => "tag",
        }
    }
}
