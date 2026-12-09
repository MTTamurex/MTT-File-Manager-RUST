//! Details tab: the Windows property system fields Explorer lists for the file
//! type ("FullDetails"), with the text fields and the star rating the file's
//! handler can write.
use super::super::column_properties::{PropertyReader, PropertyValue};
use super::rating;
use super::wide;
use crate::domain::list_columns::PropertyId;
use std::path::Path;
use windows::core::{Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{PROPERTYKEY, S_OK};
use windows::Win32::System::Com::StructuredStorage::{
    InitPropVariantFromStringAsVector, PROPVARIANT,
};
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};
use windows::Win32::System::Variant::{VT_LPWSTR, VT_UI4, VT_VECTOR};
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};

/// System.PropList.FullDetails
const FULL_DETAILS: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xc9944a21_a406_48fe_8225_aec7e24c211b),
    pid: 2,
};

/// Used when the file type declares no list of its own.
const FALLBACK_LIST: &str = "prop:System.PropGroup.Description;System.Title;System.Subject;\
System.Keywords;System.Comment;System.PropGroup.Origin;System.Author;System.DateCreated;\
System.DateModified;System.PropGroup.FileSystem;System.ItemNameDisplay;System.ItemTypeText;\
System.ItemFolderPathDisplay;System.Size;System.DateAccessed;System.FileAttributes;\
System.FileOwner;System.ComputerName";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailField {
    pub id: PropertyId,
    pub label: String,
    pub value: String,
    pub editable: bool,
    pub kind: FieldKind,
}

/// How a field is shown and edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    /// Several values separated by `;` (tags, authors).
    List,
    /// The rating, whose value is a star count from "0" to "5".
    Stars,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailRow {
    Group(String),
    Field(DetailField),
}

fn key(id: PropertyId) -> PROPERTYKEY {
    PROPERTYKEY {
        fmtid: GUID::from_u128(id.fmtid),
        pid: id.pid,
    }
}

/// SAFETY: `value` must be a CoTaskMem string or null.
unsafe fn take(value: PWSTR) -> String {
    let text = unsafe { value.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(value.as_ptr().cast())) };
    text
}

/// A line of the description list, before its value is read.
enum Listed {
    Group(String),
    Field {
        id: PropertyId,
        key: PROPERTYKEY,
        label: String,
        kind: FieldKind,
        /// Text that is not computed from the file, or the rating: what
        /// Explorer lets users change, when the handler can write it.
        changeable: bool,
    },
}

/// Requires COM on the calling thread.
pub fn read(path: &Path) -> Result<Vec<DetailRow>, String> {
    // SAFETY: COM is initialized by the caller.
    let listed = unsafe { list(path)? };
    // Every value is read, and the read-only store released, before the
    // read-write store opens: a handler may hold the file exclusively for
    // writing, and the read-only store opens the file only when first asked.
    let values: Vec<String> = {
        let reader = PropertyReader::open(path).map_err(|error| format!("{error:?}"))?;
        listed
            .iter()
            .map(|line| match line {
                Listed::Field { id, kind, .. } => match reader.read(*id) {
                    Some(value) => shown(&value, *id, *kind),
                    // An unrated item has no stars.
                    None if *kind == FieldKind::Stars => "0".into(),
                    None => String::new(),
                },
                Listed::Group(_) => String::new(),
            })
            .collect()
    };
    let writable = writable_lines(path, &listed);
    let rows = listed
        .into_iter()
        .zip(values)
        .zip(writable)
        .filter_map(|((line, value), writable)| match line {
            Listed::Group(label) => Some(DetailRow::Group(label)),
            Listed::Field {
                id, label, kind, ..
            } => (has_value(&value, kind) || writable).then_some(DetailRow::Field(DetailField {
                id,
                label,
                value,
                editable: writable,
                kind,
            })),
        })
        .collect();
    Ok(drop_empty_groups(rows))
}

/// The properties Explorer lists for this type of file, in its order.
/// SAFETY: COM must be initialized.
unsafe fn list(path: &Path) -> Result<Vec<Listed>, String> {
    let name = wide::path(path);
    // SAFETY: strings are freed by `take`.
    unsafe {
        let list_text =
            SHCreateItemFromParsingName::<_, _, IShellItem2>(PCWSTR(name.as_ptr()), None)
                .and_then(|item| item.GetString(&FULL_DETAILS))
                .map(|text| take(text))
                .ok()
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| FALLBACK_LIST.to_string());
        let list_text = wide::text(&list_text);
        let mut raw = std::ptr::null_mut();
        PSGetPropertyDescriptionListFromString(
            PCWSTR(list_text.as_ptr()),
            &IPropertyDescriptionList::IID,
            &mut raw,
        )
        .map_err(|error| error.message())?;
        let list = IPropertyDescriptionList::from_raw(raw);
        Ok((0..list.GetCount().unwrap_or(0))
            .filter_map(|index| list.GetAt::<IPropertyDescription>(index).ok())
            .filter_map(|description| describe(&description))
            .collect())
    }
}

/// SAFETY: COM must be initialized.
unsafe fn describe(description: &IPropertyDescription) -> Option<Listed> {
    let canonical = unsafe { take(description.GetCanonicalName().ok()?) };
    let label = unsafe { take(description.GetDisplayName().ok()?) };
    if label.is_empty() {
        return None;
    }
    if canonical.starts_with("System.PropGroup.") {
        return Some(Listed::Group(label));
    }
    let mut key = PROPERTYKEY::default();
    unsafe { description.GetPropertyKey(&mut key).ok()? };
    let id = PropertyId {
        fmtid: key.fmtid.to_u128(),
        pid: key.pid,
    };
    let variant = unsafe { description.GetPropertyType().ok()? };
    let innate = unsafe { description.GetTypeFlags(PDTF_ISINNATE) }
        .is_ok_and(|flags| flags.0 & PDTF_ISINNATE.0 != 0);
    let kind = if id == rating::RATING {
        FieldKind::Stars
    } else if variant == (VT_VECTOR.0 | VT_LPWSTR.0) {
        FieldKind::List
    } else {
        FieldKind::Text
    };
    let text = variant == VT_LPWSTR.0 || kind == FieldKind::List;
    Some(Listed::Field {
        id,
        key,
        label,
        kind,
        changeable: kind == FieldKind::Stars || (text && !innate),
    })
}

/// Which listed fields the file's handler can write, asked of a read-write
/// store that is released before returning.
fn writable_lines(path: &Path, listed: &[Listed]) -> Vec<bool> {
    let store = writable_store(path);
    listed
        .iter()
        .map(|line| match (line, &store) {
            (
                Listed::Field {
                    key,
                    changeable: true,
                    ..
                },
                Some(store),
            ) => {
                // SAFETY: a live store; the raw call keeps S_FALSE ("not
                // writable") apart from S_OK.
                unsafe {
                    (Interface::vtable(store).IsPropertyWritable)(Interface::as_raw(store), key)
                        == S_OK
                }
            }
            _ => false,
        })
        .collect()
}

fn drop_empty_groups(rows: Vec<DetailRow>) -> Vec<DetailRow> {
    let mut kept: Vec<DetailRow> = Vec::with_capacity(rows.len());
    for row in rows {
        if matches!(row, DetailRow::Group(_)) && matches!(kept.last(), Some(DetailRow::Group(_))) {
            kept.pop();
        }
        kept.push(row);
    }
    if matches!(kept.last(), Some(DetailRow::Group(_))) {
        kept.pop();
    }
    kept
}

/// Opened only to ask which properties can be written.
fn writable_store(path: &Path) -> Option<IPropertyStoreCapabilities> {
    if path.is_dir() || PropertyReader::check_safe(path).is_err() {
        return None;
    }
    let name = wide::path(path);
    // SAFETY: COM initialized by the caller.
    unsafe {
        let store: IPropertyStore =
            SHGetPropertyStoreFromParsingName(PCWSTR(name.as_ptr()), None, GPS_READWRITE).ok()?;
        store.cast().ok()
    }
}

/// Rows without a value are shown only when they can be filled in.
fn has_value(value: &str, kind: FieldKind) -> bool {
    match kind {
        FieldKind::Stars => value != "0",
        FieldKind::Text | FieldKind::List => !value.is_empty(),
    }
}

/// A value as the tab shows it; for the rating, its star count ("0" when the
/// stored value is not a number).
fn shown(value: &PropertyValue, id: PropertyId, kind: FieldKind) -> String {
    match kind {
        FieldKind::Stars => value.as_u32().map_or(0, rating::stars).to_string(),
        FieldKind::Text | FieldKind::List => value.display_value(id).text(),
    }
}

/// Writes fields: `;` separates the values of list fields, and a rating is
/// given as its star count, "0" clearing it.
/// Requires COM on the calling thread.
pub fn write(path: &Path, changes: &[(PropertyId, FieldKind, String)]) -> Result<(), String> {
    if changes.is_empty() {
        return Ok(());
    }
    let name = wide::path(path);
    // SAFETY: COM initialized by the caller; each PROPVARIANT is cleared after SetValue.
    unsafe {
        let store: IPropertyStore =
            SHGetPropertyStoreFromParsingName(PCWSTR(name.as_ptr()), None, GPS_READWRITE)
                .map_err(|error| error.message())?;
        for (id, kind, text) in changes {
            let mut value = match kind {
                FieldKind::List => {
                    let text = wide::text(text);
                    InitPropVariantFromStringAsVector(PCWSTR(text.as_ptr()))
                        .map_err(|error| error.message())?
                }
                FieldKind::Text => string_variant(text)?,
                FieldKind::Stars => rating_variant(text.parse().unwrap_or(0)),
            };
            let property_key = key(*id);
            let _ = PSCoerceToCanonicalValue(&property_key, &mut value);
            let result = store.SetValue(&property_key, &value);
            let _ = windows::Win32::System::Com::StructuredStorage::PropVariantClear(&mut value);
            result.map_err(|error| error.message())?;
        }
        store.Commit().map_err(|error| error.message())
    }
}

/// A VT_UI4 rating, or an empty value that removes it for no stars.
fn rating_variant(stars: u8) -> PROPVARIANT {
    let mut value = PROPVARIANT::default();
    if let Some(stored) = rating::stored(stars) {
        // SAFETY: setting the type tag together with its matching member.
        unsafe {
            let inner = &mut *value.Anonymous.Anonymous;
            inner.vt = VT_UI4;
            inner.Anonymous.ulVal = stored;
        }
    }
    value
}

/// A VT_LPWSTR value; PropVariantClear frees the string.
fn string_variant(text: &str) -> Result<PROPVARIANT, String> {
    let units = wide::text(text);
    // SAFETY: the allocation holds every unit including the terminator.
    unsafe {
        let memory = CoTaskMemAlloc(units.len() * 2).cast::<u16>();
        if memory.is_null() {
            return Err("out of memory".into());
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), memory, units.len());
        let mut value = PROPVARIANT::default();
        let inner = &mut *value.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = PWSTR(memory);
        Ok(value)
    }
}

#[cfg(test)]
#[path = "details_tests.rs"]
mod tests;
