//! Details tab: the Windows property system fields Explorer lists for the file
//! type ("FullDetails"), with text fields the file's handler can write.
use super::super::column_properties::PropertyReader;
use super::wide;
use crate::domain::list_columns::PropertyId;
use std::path::Path;
use windows::core::{Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{PROPERTYKEY, S_OK};
use windows::Win32::System::Com::StructuredStorage::{
    InitPropVariantFromStringAsVector, PROPVARIANT,
};
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};
use windows::Win32::System::Variant::{VT_LPWSTR, VT_VECTOR};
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
    /// Several values separated by `;` (tags, authors).
    pub multi_value: bool,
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

/// Requires COM on the calling thread.
pub fn read(path: &Path) -> Result<Vec<DetailRow>, String> {
    let reader = PropertyReader::open(path).map_err(|error| format!("{error:?}"))?;
    let writable = writable_store(path);
    let name = wide::path(path);
    // SAFETY: COM is initialized by the caller; strings are freed by `take`.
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
        let mut rows = Vec::new();
        for index in 0..list.GetCount().unwrap_or(0) {
            let Ok(description) = list.GetAt::<IPropertyDescription>(index) else {
                continue;
            };
            if let Some(row) = row(&description, &reader, writable.as_ref()) {
                rows.push(row);
            }
        }
        Ok(drop_empty_groups(rows))
    }
}

/// SAFETY: COM must be initialized.
unsafe fn row(
    description: &IPropertyDescription,
    reader: &PropertyReader,
    writable: Option<&IPropertyStoreCapabilities>,
) -> Option<DetailRow> {
    let canonical = unsafe { take(description.GetCanonicalName().ok()?) };
    let label = unsafe { take(description.GetDisplayName().ok()?) };
    if canonical.starts_with("System.PropGroup.") {
        return (!label.is_empty()).then_some(DetailRow::Group(label));
    }
    let mut property_key = PROPERTYKEY::default();
    unsafe { description.GetPropertyKey(&mut property_key).ok()? };
    let id = PropertyId {
        fmtid: property_key.fmtid.to_u128(),
        pid: property_key.pid,
    };
    let kind = unsafe { description.GetPropertyType().ok()? };
    let multi_value = kind == (VT_VECTOR.0 | VT_LPWSTR.0);
    let is_text = kind == VT_LPWSTR.0 || multi_value;
    let innate = unsafe { description.GetTypeFlags(PDTF_ISINNATE) }
        .is_ok_and(|flags| flags.0 & PDTF_ISINNATE.0 != 0);
    let editable = is_text
        && !innate
        && writable.is_some_and(|store| unsafe {
            (Interface::vtable(store).IsPropertyWritable)(Interface::as_raw(store), &property_key)
                == S_OK
        });
    let value = reader
        .read(id)
        .map(|value| value.display_value(id).text())
        .unwrap_or_default();
    if label.is_empty() || (value.is_empty() && !editable) {
        return None;
    }
    Some(DetailRow::Field(DetailField {
        id,
        label,
        value,
        editable,
        multi_value,
    }))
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

/// Asked which properties can be written; held while the rows are read.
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

/// Writes text fields; `;` separates the values of multi-value fields.
/// Requires COM on the calling thread.
pub fn write(path: &Path, changes: &[(PropertyId, bool, String)]) -> Result<(), String> {
    if changes.is_empty() {
        return Ok(());
    }
    let name = wide::path(path);
    // SAFETY: COM initialized by the caller; each PROPVARIANT is cleared after SetValue.
    unsafe {
        let store: IPropertyStore =
            SHGetPropertyStoreFromParsingName(PCWSTR(name.as_ptr()), None, GPS_READWRITE)
                .map_err(|error| error.message())?;
        for (id, multi_value, text) in changes {
            let mut value = if *multi_value {
                let text = wide::text(text);
                InitPropVariantFromStringAsVector(PCWSTR(text.as_ptr()))
                    .map_err(|error| error.message())?
            } else {
                string_variant(text)?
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
