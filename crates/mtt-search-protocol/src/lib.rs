use serde::{Deserialize, Serialize};

mod disk_analysis;
mod drive_health;
mod folder_size_batch;
mod indexing_drives;
pub mod name_query;
mod pipe_access;
mod regex_name_query;
pub mod search_pattern;
pub use disk_analysis::*;
pub use drive_health::*;
pub use folder_size_batch::{fits_folder_size_batch, FolderMeasurement, MAX_FOLDER_SIZE_BATCH};
pub use indexing_drives::*;
pub use pipe_access::PIPE_CLIENT_ACCESS;

/// Named pipe path for IPC between the search service and the file manager app.
pub const PIPE_NAME: &str = r"\\.\pipe\MTTFileManagerSearch";

/// Maximum accepted query text length (bytes). Anything longer is likely
/// malformed or a deliberate abuse attempt, so we reject it early.
pub const MAX_QUERY_TEXT_LEN: usize = 1024;

/// Maximum result items we accept per response. Prevents a compromised or
/// buggy service from flooding the client with millions of entries.
pub const MAX_RESULT_ITEMS: usize = 10_000;

/// Maximum number of paths in a CheckPathsModified request.
pub const MAX_CHECK_PATHS: usize = 64;

/// CheckPathsModified remembers a directory's last change for at least this
/// many seconds; older changes are forgotten. A client must not ask about a
/// longer window, or it would take "forgotten" for "unchanged".
pub const PATH_MODIFICATION_RETENTION_SECS: u32 = 600;

/// Error text for a folder-size request that arrives while the client's
/// access scope of the drive is being built or brought up to date in the
/// background. The folder was not refused: clients retry shortly.
pub const ACCESS_SCOPE_PREPARING: &str = "Access scope preparing";

/// Bounds the lifetime of a worker's verified connection. Both sides count
/// completed queries, including error replies, but not the opening exchange.
pub const MAX_FOLDER_SIZE_REQUESTS: usize = 64;
/// A client whose image cannot be inspected can still use the individual
/// path authorization policy on a fresh, single-request connection.
pub const FOLDER_SIZE_SESSION_UNAVAILABLE: &str = "Folder size session unavailable";

/// Requests sent from the app to the search service.
#[derive(Serialize, Deserialize, Debug)]
pub enum SearchRequest {
    /// Search for files matching the query. `cursor` is `None` for the first
    /// page and the previous response's `next_cursor` for the following ones.
    Query {
        text: String,
        filter: SearchFilter,
        cursor: Option<SearchCursor>,
        limit: u32,
    },
    /// Get the current indexing status.
    GetStatus,
    /// Check if the service is alive.
    Ping,
    /// Ask the service to warm its in-memory index (bring paged-out memory back to RAM).
    WarmIndex,
    /// Ask the service which of the given directory paths have been modified
    /// (via USN journal) within the last `threshold_secs` seconds.
    /// This allows the app to detect external changes without disk I/O.
    CheckPathsModified {
        paths: Vec<String>,
        threshold_secs: u32,
    },
    /// Request the total size of a folder on an NTFS volume.
    /// The service computes the sum in-memory from its MFT-based index
    /// (zero disk I/O). Returns an error for non-NTFS or unindexed volumes.
    FolderSize {
        path: String,
    },
    /// Query a point-in-time hardware health snapshot for a local drive.
    GetDriveHealth {
        drive_letter: char,
        background: bool,
    },
    /// Request a full-volume snapshot for disk usage analysis (NTFS only).
    /// The service copies its in-memory MFT/USN index; no new disk I/O.
    DiskAnalysis {
        drive_letter: char,
    },
    /// Count every match the client may see, in one pass over the index.
    CountMatches {
        text: String,
        filter: SearchFilter,
    },
    /// Regex versions of the existing requests. Appended to preserve the
    /// bincode discriminants and payloads of older requests.
    RegexQuery {
        text: String,
        filter: SearchFilter,
        cursor: Option<SearchCursor>,
        limit: u32,
    },
    CountRegexMatches {
        text: String,
        filter: SearchFilter,
    },
    /// `Query` restricted to the folder `root` and everything below it.
    /// Appended to preserve the bincode discriminants of older requests.
    SubtreeQuery {
        text: String,
        root: String,
        filter: SearchFilter,
        cursor: Option<SearchCursor>,
        limit: u32,
    },
    /// Which drives are indexed.
    /// Appended to preserve the bincode discriminants of older requests.
    GetIndexingDrives,
    /// Replace which drives are indexed. The service stops the indexers of
    /// drives turned off and deletes their saved index.
    SetIndexingDrives {
        selection: IndexingDriveSelection,
    },
    /// Immediate children requested by the list, in display order. Append only:
    /// existing clients and services use the numeric bincode discriminants.
    FolderSizeBatch {
        parent: String,
        names: Vec<String>,
    },
    /// Opt in to sequential FolderSize and FolderSizeBatch exchanges.
    /// Older services reject this before receiving any paths.
    OpenFolderSizeSession,
}

pub const MAX_FILTER_EXTENSIONS: usize = 512;
const MAX_FILTER_EXTENSION_LEN: usize = 32;

/// Conditions a match must also meet, applied by the service before paging
/// so every page and the count only hold matches of the filter.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchFilter {
    /// `Some(true)`: folders only; `Some(false)`: files only.
    pub is_dir: Option<bool>,
    /// Lowercase extensions without the dot; empty accepts any name.
    pub extensions: Vec<String>,
    pub drive: Option<char>,
    /// Size bounds in bytes for files; folders always pass.
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
}

impl SearchFilter {
    fn validate(&self) -> Result<(), String> {
        if self.extensions.len() > MAX_FILTER_EXTENSIONS
            || self
                .extensions
                .iter()
                .any(|extension| extension.len() > MAX_FILTER_EXTENSION_LEN)
        {
            return Err("filter extensions too large".to_string());
        }
        if self.drive.is_some_and(|drive| !drive.is_ascii_alphabetic()) {
            return Err("filter drive letter must be an ASCII letter".to_string());
        }
        Ok(())
    }
}

/// Resume point of a paged search: the scan continues after record
/// `after_frn` of volume `drive`, then with the following drive letters.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchCursor {
    pub drive: char,
    pub after_frn: u64,
}

/// Error text for a search the index could not serve yet (its lock stayed
/// busy). Clients retry it.
pub const SEARCH_INDEX_BUSY: &str = "Search index busy";

/// Error text for a `SubtreeQuery` whose root folder the index cannot serve
/// (volume not indexed or not ready, or folder unknown). Clients fall back to
/// enumerating the folder themselves.
pub const SUBTREE_ROOT_UNAVAILABLE: &str = "Subtree root unavailable";

fn validate_query_text(text: &str) -> Result<(), String> {
    if text.len() > MAX_QUERY_TEXT_LEN {
        return Err(format!(
            "query text too long ({} bytes, max {})",
            text.len(),
            MAX_QUERY_TEXT_LEN
        ));
    }
    Ok(())
}

impl SearchRequest {
    /// Validate deserialized fields to reject obviously malformed requests.
    pub fn validate(&self) -> Result<(), String> {
        if let SearchRequest::Query {
            text,
            filter,
            cursor,
            limit,
        }
        | SearchRequest::RegexQuery {
            text,
            filter,
            cursor,
            limit,
        }
        | SearchRequest::SubtreeQuery {
            text,
            filter,
            cursor,
            limit,
            ..
        } = self
        {
            validate_query_text(text)?;
            filter.validate()?;
            if cursor.is_some_and(|cursor| !cursor.drive.is_ascii_alphabetic()) {
                return Err("cursor drive letter must be an ASCII letter".to_string());
            }
            if *limit > MAX_RESULT_ITEMS as u32 {
                return Err(format!(
                    "limit too large ({}, max {})",
                    limit, MAX_RESULT_ITEMS
                ));
            }
        }
        if let SearchRequest::CountMatches { text, filter }
        | SearchRequest::CountRegexMatches { text, filter } = self
        {
            validate_query_text(text)?;
            filter.validate()?;
        }
        if let SearchRequest::CheckPathsModified { paths, .. } = self {
            if paths.len() > MAX_CHECK_PATHS {
                return Err(format!(
                    "too many paths ({}, max {})",
                    paths.len(),
                    MAX_CHECK_PATHS
                ));
            }
        }
        if let SearchRequest::FolderSize { path: root } | SearchRequest::SubtreeQuery { root, .. } =
            self
        {
            if root.is_empty() {
                return Err("folder path is empty".to_string());
            }
            if root.len() > MAX_QUERY_TEXT_LEN {
                return Err(format!(
                    "folder path too long ({} bytes, max {})",
                    root.len(),
                    MAX_QUERY_TEXT_LEN
                ));
            }
        }
        if let SearchRequest::GetDriveHealth { drive_letter, .. } = self {
            if !drive_letter.is_ascii_alphabetic() {
                return Err("drive letter must be an ASCII letter".to_string());
            }
        }
        if let SearchRequest::DiskAnalysis { drive_letter } = self {
            if !drive_letter.is_ascii_alphabetic() {
                return Err("drive letter must be an ASCII letter".to_string());
            }
        }
        if let SearchRequest::SetIndexingDrives { selection } = self {
            selection.validate()?;
        }
        if let SearchRequest::FolderSizeBatch { parent, names } = self {
            folder_size_batch::validate(parent, names)?;
        }
        Ok(())
    }
}

/// Responses sent from the search service to the app.
#[derive(Serialize, Deserialize, Debug)]
pub enum SearchResponse {
    /// One page of search results. `next_cursor` is `None` once the index is
    /// exhausted. A page may be empty and still carry a cursor when the scan
    /// stopped at its time budget.
    Results {
        items: Vec<SearchResultItem>,
        next_cursor: Option<SearchCursor>,
    },
    /// Index status information.
    Status(IndexStatusInfo),
    /// Response to Ping.
    Pong,
    /// Acknowledge that index warming has started (or is already in progress).
    WarmStarted,
    /// Directories from the request that have been modified within the threshold.
    PathsModified { modified: Vec<String> },
    /// Folder size result computed from the in-memory MFT index.
    FolderSize {
        path: String,
        total_size: u64,
        file_count: u64,
        folder_count: u64,
    },
    /// Error message.
    Error(String),
    /// Point-in-time hardware health information for a physical drive.
    DriveHealth(Box<DriveHealthSnapshot>),
    /// Full-volume snapshot for disk usage analysis (NTFS only).
    DiskAnalysis(Box<DiskAnalysisSnapshot>),
    /// Matches the client may see. `complete` is false when the count stopped
    /// at its time budget, so `total` is only a lower bound.
    MatchCount { total: u32, complete: bool },
    /// Which drives are indexed.
    IndexingDrives(IndexingDrivesState),
    /// One slot per requested name. None requires the individual lookup.
    FolderSizeBatch(Vec<Option<FolderMeasurement>>),
    /// One reply per request, in order. No concurrent requests on one pipe.
    FolderSizeSessionReady,
}

impl SearchResponse {
    /// Validate deserialized response to reject pathologically large payloads.
    pub fn validate(&self) -> Result<(), String> {
        if let SearchResponse::Results { items, .. } = self {
            if items.len() > MAX_RESULT_ITEMS {
                return Err(format!(
                    "too many result items ({}, max {})",
                    items.len(),
                    MAX_RESULT_ITEMS
                ));
            }
        }
        if let SearchResponse::DriveHealth(snapshot) = self {
            snapshot.validate()?;
        }
        if let SearchResponse::DiskAnalysis(snapshot) = self {
            snapshot.validate()?;
        }
        if let SearchResponse::IndexingDrives(state) = self {
            state.validate()?;
        }
        if let SearchResponse::FolderSizeBatch(slots) = self {
            if !(1..=MAX_FOLDER_SIZE_BATCH).contains(&slots.len()) {
                return Err("Invalid folder measurement count".into());
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SearchResultItem {
    pub name: String,
    pub full_path: String,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct IndexStatusInfo {
    pub volumes: Vec<VolumeStatus>,
    pub total_files_indexed: u64,
    pub service_executable_path: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct VolumeStatus {
    pub drive_letter: char,
    /// "scanning", "ready", "error"
    pub state: String,
    /// Number of records currently present in the volume index. This is kept
    /// separate from the progress of the current indexing phase.
    pub files_indexed: u64,
    pub phase: String,
    pub phase_progress: Option<u64>,
    pub phase_total: Option<u64>,
    /// Whether file sizes are still being loaded in the background.
    /// When true, search results are available but FolderSize requests
    /// will return "Sizes not loaded". After a failed load this is false and
    /// FolderSize returns "Sizes unavailable" until a scheduled retry loads
    /// them (clients should back off rather than wait).
    #[serde(default)]
    pub sizes_loading: bool,
    /// Directories whose security has been read / total, while folder access
    /// for this client is still being prepared. `None` when nothing is pending.
    #[serde(default)]
    pub access_scope_progress: Option<(u64, u64)>,
}

/// Encode a message with a 4-byte little-endian length prefix for Named Pipe transport.
pub fn encode_message<T: Serialize>(msg: &T) -> Result<Vec<u8>, String> {
    use bincode::Options;
    let payload = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .serialize(msg)
        .map_err(|e| format!("serialization failed: {}", e))?;
    let len = (payload.len() as u32).to_le_bytes();
    let mut buf = Vec::with_capacity(4 + payload.len());
    buf.extend_from_slice(&len);
    buf.extend_from_slice(&payload);
    Ok(buf)
}

/// Read the length prefix from a buffer and decode the message.
///
/// Uses an explicit byte limit to prevent malicious length-prefix inflation
/// (a small payload declaring multi-GB strings/vecs) from causing OOM panics.
/// The limit is set to the actual buffer size so bincode will reject any
/// internal length that exceeds it.
pub fn decode_message<T: for<'de> Deserialize<'de>>(data: &[u8]) -> Result<T, String> {
    use bincode::Options;
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(data.len() as u64)
        .deserialize(data)
        .map_err(|e| format!("deserialization failed: {}", e))
}

#[cfg(test)]
mod tests;
