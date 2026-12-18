//! Synthetic index and real unique pipe; never opens the installed IPC endpoint.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use mtt_search_protocol::{decode_message, encode_message, SearchRequest, SearchResponse};
use windows::core::PCWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};

use crate::file_index::{IndexState, VolumeIndex};
use crate::indexing_progress::IndexingProgress;
use crate::ipc_authorization::{
    inspect_file_manager_client, with_restricting_sid, ClientIdentityError,
};
use crate::security_policy::IpcSecurityPolicy;
use crate::usn_journal::DiscoveredVolume;
use crate::volume_indices::{self, SharedVolumeIndices, VolumeIndexHandle};
use crate::volume_lifecycle::VolumeLifecycle;

use super::super::super::connection_lifecycle::ConnectionOutcome;
use super::super::super::handler::{self, WarmIndexState};
use super::super::create_pipe_named;
use super::fixture::{unique_name, Connection};
use super::lifecycle_worker::LifecycleWorker;
use super::restricted_token::{assert_no_thread_token, without_admin_rights};

// Only the cache-residency test needs to prevent unrelated synthetic indices
// from evicting its two scopes between requests. Other fixtures run in parallel.
pub(super) static SCOPE_CACHE: parking_lot::RwLock<()> = parking_lot::RwLock::new(());

pub(super) struct EndpointFixture {
    pub root: tempfile::TempDir,
    pub index: VolumeIndexHandle,
    pub hidden_frn: u64,
    handler_ns: Arc<AtomicU64>,
    indices: SharedVolumeIndices,
    progress: Arc<IndexingProgress>,
    lifecycle: Arc<VolumeLifecycle>,
}

impl EndpointFixture {
    pub fn new() -> Self {
        Self::with_children(&[])
    }

    pub fn with_children(names: &[String]) -> Self {
        let root = tempfile::Builder::new()
            .prefix("mtt-endpoint-")
            .tempdir()
            .unwrap();
        std::fs::create_dir(root.path().join("restricted")).unwrap();
        std::fs::write(root.path().join("public.bin"), [0; 11]).unwrap();
        std::fs::write(root.path().join("blocked.bin"), [0; 37]).unwrap();
        std::fs::write(root.path().join("restricted").join("hidden.bin"), [0; 53]).unwrap();
        let root_path = root.path().to_str().unwrap();
        assert!(root_path.as_bytes()[0].is_ascii_alphabetic());
        assert_eq!(
            &root_path[1..3],
            ":\\",
            "fixture requires a drive-rooted temporary path"
        );
        let drive_letter = root_path.chars().next().unwrap().to_ascii_uppercase();
        let mut index = VolumeIndex::empty(drive_letter);
        index.volume_id = "synthetic-endpoint-volume".into();
        index.state = IndexState::Ready;
        index.sizes_loaded = true;

        // Only the fixture's directories need real identities for FolderSize's
        // live validation. Ancestors are names in memory, never scanned or edited.
        let (root_frn, serial) = directory_identity(root.path());
        index.volume_serial = serial;
        let (restricted_frn, _) = directory_identity(&root.path().join("restricted"));
        let mut children = Vec::new();
        let mut max_frn = root_frn.max(restricted_frn).max(5);
        for name in names {
            let path = root.path().join(name);
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("file.bin"), [0; 17]).unwrap();
            let (frn, _) = directory_identity(&path);
            max_frn = max_frn.max(frn);
            children.push((frn, name));
        }
        let first_file_frn = max_frn + 1;
        let hidden_frn = first_file_frn + 2;
        let mut parent = 5;
        let first_ancestor = first_file_frn + 3 + children.len() as u64;
        for (next, name) in (first_ancestor..).zip(root_path[3..].split('\\')) {
            assert!(index.insert_record(next, name, parent, true, false));
            parent = next;
        }
        let root_record = *index.records.get(&parent).unwrap();
        index.records.remove(&parent);
        index.records.insert(root_frn, root_record);
        assert!(index.insert_record(restricted_frn, "restricted", root_frn, true, false));
        for (file, (frn, name)) in (first_file_frn + 3..).zip(children) {
            assert!(index.insert_record(frn, name, root_frn, true, false));
            assert!(index.insert_record(file, "file.bin", frn, false, false));
            index.records.get_mut(&file).unwrap().size = 17;
        }
        for (frn, name, parent, size) in [
            (first_file_frn, "public.bin", root_frn, 11),
            (first_file_frn + 1, "blocked.bin", root_frn, 37),
            (hidden_frn, "hidden.bin", restricted_frn, 53),
        ] {
            assert!(index.insert_record(frn, name, parent, false, false));
            let record = index.records.get_mut(&frn).unwrap();
            record.size = size;
            record.allocated_size = size;
        }
        index.rebuild_children();
        index.dir_modified_at = HashMap::new();
        let volume = DiscoveredVolume {
            drive_letter,
            volume_id: index.volume_id.clone(),
            volume_serial: index.volume_serial,
            label: String::new(),
            file_system: "NTFS".into(),
            usn_supported: true,
        };
        let indices = volume_indices::new_shared();
        let index = volume_indices::upsert(&indices, index);
        let progress = Arc::new(IndexingProgress::new());
        let (wake, _receiver) = mpsc::channel();
        let lifecycle = VolumeLifecycle::new(
            Arc::new(AtomicBool::new(false)),
            Arc::clone(&indices),
            Arc::clone(&progress),
            wake,
        );
        // Registers synthetic runtime identity only; does not spawn an indexer.
        lifecycle.reconcile_discovered_volumes(&[volume]);
        Self {
            root,
            index,
            hidden_frn,
            handler_ns: Arc::new(AtomicU64::new(0)),
            indices,
            progress,
            lifecycle,
        }
    }

    pub fn path(&self, relative: &str) -> String {
        self.root.path().join(relative).to_str().unwrap().to_owned()
    }

    /// Exclude the fixture's pipe creation, test token and worker setup.
    pub fn handler_time(&self) -> Duration {
        Duration::from_nanos(self.handler_ns.load(std::sync::atomic::Ordering::Relaxed))
    }

    pub fn request(&self, request: SearchRequest) -> SearchResponse {
        self.request_inner(request, None, false)
    }

    // Only the identity result is simulated. Framing, impersonation, ACL checks,
    // index operations, response delivery and cleanup remain production code.
    pub fn request_with_identity(
        &self,
        request: SearchRequest,
        identity: Result<(), ClientIdentityError>,
    ) -> SearchResponse {
        self.request_inner(request, Some(identity), false)
    }

    /// A folder-size request answered once the client's access scope is
    /// ready. The first request of a session starts building it in the
    /// background and is answered `ACCESS_SCOPE_PREPARING`; the app retries.
    pub fn folder_size_when_ready(
        &self,
        relative: &str,
        identity: Result<(), ClientIdentityError>,
    ) -> SearchResponse {
        self.when_ready(
            || SearchRequest::FolderSize {
                path: self.path(relative),
            },
            identity,
        )
    }

    pub fn when_ready(
        &self,
        request: impl Fn() -> SearchRequest,
        identity: Result<(), ClientIdentityError>,
    ) -> SearchResponse {
        let _shared = SCOPE_CACHE.read();
        self.wait_for_scope(request, identity)
    }

    pub(super) fn wait_for_scope(
        &self,
        request: impl Fn() -> SearchRequest,
        identity: Result<(), ClientIdentityError>,
    ) -> SearchResponse {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            match self.request_with_identity(request(), identity.clone()) {
                SearchResponse::Error(error)
                    if error == mtt_search_protocol::ACCESS_SCOPE_PREPARING
                        && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                response => return response,
            }
        }
    }

    pub fn request_with_unavailable_identity(&self, request: SearchRequest) -> SearchResponse {
        self.request_with_identity(
            request,
            Err(ClientIdentityError::Unavailable(
                "synthetic image-inspection failure".into(),
            )),
        )
    }

    // No injected identity result: both process queries really fail under the
    // restricting contexts while the pipe retains normal Impersonation SQOS.
    pub fn request_with_restricted_contexts(&self, request: SearchRequest) -> SearchResponse {
        self.request_inner(request, None, true)
    }

    fn request_inner(
        &self,
        request: SearchRequest,
        simulated_identity: Option<Result<(), ClientIdentityError>>,
        restricted_contexts: bool,
    ) -> SearchResponse {
        let (mut connection, task) = self.start(
            request,
            simulated_identity.map(|result| move || result.clone()),
            restricted_contexts,
        );
        let response = receive(&mut connection);
        assert_eq!(task.wait(), ConnectionOutcome::Finished);
        response
    }

    pub(super) fn start(
        &self,
        request: SearchRequest,
        simulated_identity: Option<
            impl FnMut() -> Result<(), ClientIdentityError> + Send + 'static,
        >,
        restricted_contexts: bool,
    ) -> (Connection, LifecycleWorker) {
        assert!(!restricted_contexts || simulated_identity.is_none());
        let mut connection = if restricted_contexts {
            super::unavailable_client::connection()
        } else {
            let name = unique_name();
            assert_ne!(name, mtt_search_protocol::PIPE_NAME);
            let raw = create_pipe_named(&name, true).unwrap();
            let server = unsafe { OwnedHandle::from_raw_handle(raw.0) };
            let client = without_admin_rights(|| {
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .access_mode(mtt_search_protocol::PIPE_CLIENT_ACCESS)
                    // Static client context, impersonation allowed as in the app.
                    .custom_flags(0x00100000 | 0x00020000)
                    .open(&name)
                    .expect("open unique endpoint test pipe")
            });
            Connection::from_parts(server, client)
        };
        let write_request = || {
            connection
                .client
                .write_all(&encode_message(&request).unwrap())
                .unwrap();
        };
        if restricted_contexts {
            with_restricting_sid(write_request);
        } else {
            without_admin_rights(write_request);
        }
        let indices = Arc::clone(&self.indices);
        let progress = Arc::clone(&self.progress);
        let lifecycle = Arc::clone(&self.lifecycle);
        let handler_ns = Arc::clone(&self.handler_ns);
        let task = LifecycleWorker::start(
            connection.clone_server(),
            Duration::from_secs(2),
            move |pipe, events| {
                let error = inspect_file_manager_client(pipe)
                    .expect_err("test client must not be trusted MTT");
                assert!(
                    matches!(error, ClientIdentityError::Rejected(_)),
                    "must reject a known foreign image, not fail to inspect its process"
                );
                if restricted_contexts {
                    super::unavailable_client::assert_queries_denied_and_snapshot_rejects(pipe);
                }
                let warming = Arc::new(AtomicBool::new(false));
                let epoch = Arc::new(AtomicU64::new(0));
                let warming = WarmIndexState {
                    is_warming: &warming,
                    last_warm_epoch_secs: &epoch,
                };
                let policy = IpcSecurityPolicy {
                    redact_status_metrics: false,
                };
                let start = std::time::Instant::now();
                match simulated_identity {
                    None => {
                        let handle = || {
                            handler::handle_client(
                                pipe, &indices, &progress, warming, &policy, &lifecycle, events,
                            )
                        };
                        if restricted_contexts {
                            with_restricting_sid(handle);
                        } else {
                            handle();
                        }
                    }
                    Some(mut identity) => handler::handle_client_with_verifier(
                        pipe,
                        &indices,
                        &progress,
                        warming,
                        &policy,
                        &lifecycle,
                        events,
                        |_| {
                            assert_no_thread_token();
                            identity()
                        },
                    ),
                }
                handler_ns.fetch_add(
                    start.elapsed().as_nanos() as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
                assert_no_thread_token();
            },
        );
        (connection, task)
    }
}

pub(super) fn receive(connection: &mut Connection) -> SearchResponse {
    let mut prefix = [0; 4];
    connection.client.read_exact(&mut prefix).unwrap();
    let length = u32::from_le_bytes(prefix) as usize;
    assert!((1..=65536).contains(&length));
    let mut payload = vec![0; length];
    connection.client.read_exact(&mut payload).unwrap();
    decode_message(&payload).unwrap()
}

fn directory_identity(path: &Path) -> (u64, u32) {
    let wide: Vec<u16> = path
        .to_str()
        .unwrap()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            0x80, // FILE_READ_ATTRIBUTES; not directory listing.
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .unwrap();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let result = unsafe { GetFileInformationByHandle(handle, &mut info) };
    unsafe {
        let _ = CloseHandle(handle);
    }
    result.unwrap();
    let frn =
        (((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64) & 0x0000_FFFF_FFFF_FFFF;
    (frn, info.dwVolumeSerialNumber)
}
