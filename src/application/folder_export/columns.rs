//! Column grouping and export-order edits. `Options::columns` is the only
//! record of which columns are exported and in what order: enabled columns are
//! written in vector order, disabled ones are ignored.
use super::*;

/// Semantic group of a column in the column picker. It never affects the report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColumnGroup {
    General,
    Paths,
    Dates,
    Image,
    Video,
    Audio,
    Media,
    Document,
    Email,
    TagsAttributes,
    Other,
}

impl ColumnGroup {
    pub const ALL: [Self; 11] = [
        Self::General,
        Self::Paths,
        Self::Dates,
        Self::Image,
        Self::Video,
        Self::Audio,
        Self::Media,
        Self::Document,
        Self::Email,
        Self::TagsAttributes,
        Self::Other,
    ];

    /// `canonical` is the Windows property name of a property column.
    pub fn classify(field: Field, canonical: Option<&str>) -> Self {
        match field {
            Field::RelativePath => Self::Paths,
            Field::Column(ColumnId::Name | ColumnId::Type | ColumnId::Size | ColumnId::Status) => {
                Self::General
            }
            Field::Column(ColumnId::Date) => Self::Dates,
            Field::Column(ColumnId::Media(_)) => Self::Media,
            Field::Column(ColumnId::Tags) => Self::TagsAttributes,
            Field::Column(ColumnId::Location | ColumnId::OriginalLocation) => Self::Paths,
            Field::Column(ColumnId::TotalSpace | ColumnId::FreeSpace) => Self::General,
            Field::Column(ColumnId::Property(_)) => canonical.map_or(Self::Other, Self::property),
        }
    }

    fn property(name: &str) -> Self {
        let Some(name) = name.strip_prefix("System.") else {
            return Self::Other;
        };
        let namespace = |prefix: &str| name.starts_with(prefix);
        if namespace("Image.") || namespace("Photo.") {
            Self::Image
        } else if namespace("Video.") {
            Self::Video
        } else if namespace("Audio.") || namespace("Music.") {
            Self::Audio
        } else if namespace("Media.") {
            Self::Media
        } else if namespace("Message.") || namespace("Contact.") {
            Self::Email
        } else if namespace("Document.") {
            Self::Document
        } else if namespace("Date") || namespace("ItemDate") {
            Self::Dates
        } else if name.contains("Path") || name.contains("Folder") {
            Self::Paths
        } else if matches!(
            name,
            "Keywords" | "Rating" | "FileAttributes" | "Category" | "Kind" | "KindText"
        ) {
            Self::TagsAttributes
        } else if matches!(
            name,
            "ItemNameDisplay" | "FileName" | "FileExtension" | "ItemTypeText" | "Size"
        ) {
            Self::General
        } else {
            Self::Other
        }
    }
}

/// A column that can never be removed from the report.
pub(crate) fn is_required(field: Field) -> bool {
    field == Field::Column(ColumnId::Name)
}

impl Options {
    /// Indices into `columns` of the exported columns, in export order.
    pub fn exported_indices(&self) -> Vec<usize> {
        (0..self.columns.len())
            .filter(|&index| self.columns[index].enabled)
            .collect()
    }

    /// Enabling appends the column to the end of the export order; disabling
    /// keeps the relative order of the others.
    pub fn set_column_enabled(&mut self, index: usize, enabled: bool) {
        let Some(column) = self.columns.get_mut(index) else {
            return;
        };
        if column.enabled == enabled || (!enabled && is_required(column.field)) {
            return;
        }
        column.enabled = enabled;
        if enabled {
            let column = self.columns.remove(index);
            self.columns.push(column);
        }
    }

    /// Moves the exported column at `from` (an export position) so it is
    /// written before the column now at export position `slot`, or last when
    /// `slot` equals the number of exported columns. Returns whether the order changed.
    pub fn move_exported(&mut self, from: usize, slot: usize) -> bool {
        let exported = self.exported_indices();
        if from >= exported.len() || slot > exported.len() || slot == from || slot == from + 1 {
            return false;
        }
        let column = self.columns.remove(exported[from]);
        // Positions after the removed column shift down by one.
        let target = if slot == exported.len() {
            exported[slot - 1]
        } else {
            exported[slot]
        };
        let target = if target > exported[from] {
            target - 1
        } else {
            target
        };
        let insert_at = if slot == exported.len() {
            target + 1
        } else {
            target
        };
        self.columns.insert(insert_at, column);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        date_format::DateFormat,
        file_entry::{FoldersPosition, SortMode},
    };

    fn column(id: ColumnId, enabled: bool) -> ExportColumn {
        ExportColumn {
            field: Field::Column(id),
            label: format!("{id:?}"),
            enabled,
            group: ColumnGroup::General,
        }
    }

    fn options(columns: Vec<ExportColumn>) -> Options {
        Options {
            root: "folder".into(),
            selection: None,
            recursive: false,
            contents: Contents::Both,
            format: Format::Csv,
            csv_separator: CsvSeparator::Comma,
            calculate_sizes: false,
            folder_sizes: Default::default(),
            tree: true,
            columns,
            sort: SortMode::Name,
            descending: false,
            folders: FoldersPosition::First,
            date_format: DateFormat::YearMonthDay,
            tags: Default::default(),
            tag_names: Default::default(),
        }
    }

    fn exported(options: &Options) -> Vec<Field> {
        options
            .exported_indices()
            .into_iter()
            .map(|index| options.columns[index].field)
            .collect()
    }

    fn sample() -> Options {
        options(vec![
            column(ColumnId::Name, true),
            column(ColumnId::Status, false),
            column(ColumnId::Type, true),
            column(ColumnId::Size, true),
            column(ColumnId::Tags, false),
            column(ColumnId::Date, true),
        ])
    }

    const NAME: Field = Field::Column(ColumnId::Name);
    const TYPE: Field = Field::Column(ColumnId::Type);
    const SIZE: Field = Field::Column(ColumnId::Size);
    const DATE: Field = Field::Column(ColumnId::Date);
    const TAGS: Field = Field::Column(ColumnId::Tags);

    #[test]
    fn enabling_appends_and_disabling_keeps_relative_order() {
        let mut options = sample();
        options.set_column_enabled(4, true);
        assert_eq!(exported(&options), [NAME, TYPE, SIZE, DATE, TAGS]);
        let size = options
            .columns
            .iter()
            .position(|c| c.field == SIZE)
            .unwrap();
        options.set_column_enabled(size, false);
        assert_eq!(exported(&options), [NAME, TYPE, DATE, TAGS]);
    }

    #[test]
    fn name_cannot_be_disabled() {
        let mut options = sample();
        options.set_column_enabled(0, false);
        assert_eq!(exported(&options), [NAME, TYPE, SIZE, DATE]);
    }

    #[test]
    fn moving_reorders_only_exported_columns() {
        let mut options = sample();
        assert!(options.move_exported(0, 4));
        assert_eq!(exported(&options), [TYPE, SIZE, DATE, NAME]);
        assert!(options.move_exported(3, 0));
        assert_eq!(exported(&options), [NAME, TYPE, SIZE, DATE]);
        assert!(options.move_exported(2, 1));
        assert_eq!(exported(&options), [NAME, SIZE, TYPE, DATE]);
        assert!(options.move_exported(1, 3));
        assert_eq!(exported(&options), [NAME, TYPE, SIZE, DATE]);
        assert!(!options.move_exported(1, 1));
        assert!(!options.move_exported(1, 2));
        assert!(!options.move_exported(9, 0));
        assert_eq!(options.columns.len(), 6);
    }

    #[test]
    fn properties_are_grouped_by_their_namespace() {
        let property = Field::Column(ColumnId::Property(
            crate::domain::list_columns::PropertyId { fmtid: 1, pid: 2 },
        ));
        for (name, group) in [
            ("System.Video.FrameRate", ColumnGroup::Video),
            ("System.Audio.Format", ColumnGroup::Audio),
            ("System.Music.Artist", ColumnGroup::Audio),
            ("System.Image.Dimensions", ColumnGroup::Image),
            ("System.Photo.DateTaken", ColumnGroup::Image),
            ("System.Media.Duration", ColumnGroup::Media),
            ("System.Message.FromAddress", ColumnGroup::Email),
            ("System.DateCreated", ColumnGroup::Dates),
            ("System.ItemFolderPathDisplay", ColumnGroup::Paths),
            ("System.Keywords", ColumnGroup::TagsAttributes),
            ("System.Document.PageCount", ColumnGroup::Document),
            ("System.Comment", ColumnGroup::Other),
        ] {
            assert_eq!(ColumnGroup::classify(property, Some(name)), group, "{name}");
        }
        assert_eq!(ColumnGroup::classify(property, None), ColumnGroup::Other);
        assert_eq!(
            ColumnGroup::classify(Field::RelativePath, None),
            ColumnGroup::Paths
        );
    }
}
