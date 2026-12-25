//! Run with the staged DLL and a separate working directory. Both copies are
//! trusted test data; the module path tells us which one was actually used.
use super::*;
use crate::pdf_viewer::renderer;
use lopdf::{
    dictionary, Document, EncryptionState, EncryptionVersion, Object, Permissions, Stream,
};
use std::ffi::OsString;
use std::fs;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::time::Duration;
use windows::core::w;
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};

fn document(path: &Path, count: u32, protected: bool) {
    let mut doc = Document::with_version("1.6");
    let root = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let content = doc.add_object(Stream::new(
        dictionary! {},
        b"BT /F1 18 Tf 20 100 Td (Sample text) Tj ET".to_vec(),
    ));
    let kids: Vec<_> = (0..count)
        .map(|_| {
            Object::Reference(doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => root, "Contents" => content,
            }))
        })
        .collect();
    doc.objects.insert(
        root,
        dictionary! {
            "Type" => "Pages", "Kids" => kids, "Count" => count,
            "MediaBox" => vec![0.into(), 0.into(), 300.into(), 200.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        }
        .into(),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
    doc.trailer.set("Root", catalog);
    if protected {
        doc.trailer
            .set("ID", vec![Object::string_literal("test-document-id"); 2]);
        let state = EncryptionState::try_from(EncryptionVersion::V2 {
            document: &doc,
            owner_password: "owner",
            user_password: "sample",
            key_length: 128,
            permissions: Permissions::all(),
        })
        .unwrap();
        doc.encrypt(&state).unwrap();
    }
    doc.save(path).unwrap();
}

fn check_runtime() {
    let exe = std::env::current_exe().unwrap();
    let expected = exe.with_file_name("pdfium.dll").canonicalize().unwrap();
    for _ in 0..2 {
        let _runtime = renderer::pdfium().unwrap();
        let mut buffer = vec![0u16; 32768];
        // SAFETY: the runtime owns a live module for both queries.
        let len = unsafe {
            let module = GetModuleHandleW(w!("pdfium.dll")).unwrap();
            GetModuleFileNameW(Some(module), &mut buffer)
        } as usize;
        assert!(len != 0 && len < buffer.len());
        let loaded = PathBuf::from(OsString::from_wide(&buffer[..len]));
        assert_eq!(loaded.canonicalize().unwrap(), expected);
    }
}

fn check_documents() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("file.pdf");
    assert!(unsafe { GetModuleHandleW(w!("pdfium.dll")) }.is_err());
    fs::write(&path, b"invalid document").unwrap();
    assert!(renderer::render_preview_page(&path, 0, 300).is_err());
    document(&path, 1024, false);
    let preview = renderer::render_preview_page(&path, 1023, 300).unwrap();
    assert_eq!(
        (preview.width, preview.height, preview.page_count),
        (300, 200, 1024)
    );
    let (pixels, remainder) = preview.pixels.as_chunks::<4>();
    assert!(remainder.is_empty());
    assert!(pixels.iter().any(|pixel| pixel[0] < 100));
    let first = renderer::render_preview_page(&path, 0, 300).unwrap();
    assert_eq!(first.pixels, preview.pixels);
    assert!(renderer::render_preview_page(&path, 1024, 300).is_err());

    document(&path, 2, true);
    assert!(renderer::render_preview_page(&path, 0, 300).is_err());
    assert!(unsafe { GetModuleHandleW(w!("pdfium.dll")) }.is_err());
    // Only the standalone viewer's code should load the DLL in this process.
    check_runtime();
    let timeout = Duration::from_secs(15);
    let open = |password| RenderWorker::spawn(path.clone(), password, egui::Context::default());
    for password in [None, Some("incorrect".to_owned())] {
        let worker = open(password);
        assert!(matches!(
            worker.event_rx.recv_timeout(timeout),
            Ok(WorkerEvent::Failed(PdfOpenError::PasswordRequired))
        ));
    }
    let worker = open(Some("sample".to_owned()));
    assert!(matches!(
        worker.event_rx.recv_timeout(timeout),
        Ok(WorkerEvent::Opened { page_count: 2, .. })
    ));
    for scale in [1, 2] {
        let mut request = super::tests::request(0, scale as u64, 0);
        request.width = 300 * scale;
        request.height = 200 * scale;
        assert!(worker.request(request));
        let page = worker.rx.recv_timeout(timeout).unwrap();
        assert_eq!(page.error, None);
        assert_eq!((page.width, page.height), (300 * scale, 200 * scale));
        assert_eq!(page.pixels.len(), (page.width * page.height * 4) as usize);
    }
    worker.request_search(SearchRequest {
        query: "sample".into(),
        generation: 1,
    });
    let result = worker.search_res_rx.recv_timeout(timeout).unwrap();
    assert_eq!(
        result
            .matches
            .iter()
            .map(|m| m.page_idx)
            .collect::<Vec<_>>(),
        [0, 1]
    );
    drop(worker);
    // Wait for the worker to release Pdfium's process-wide lock and the PDF.
    drop(renderer::pdfium().unwrap());
}

#[test]
#[ignore = "requires the staged PDFium runtime"]
fn installed_pdfium_handles_preview_zoom_password_and_search() {
    const CHILD: &str = "MTT_TEST_PDFIUM_CHILD";
    if std::env::var_os(CHILD).is_some() {
        check_documents();
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let exe = temp.path().join("test.exe");
    let cwd = temp.path().join("folder");
    fs::create_dir(&cwd).unwrap();
    let staged = Path::new(env!("OUT_DIR")).ancestors().nth(3).unwrap();
    let original = std::env::current_exe().unwrap();
    if fs::hard_link(&original, &exe).is_err() {
        fs::copy(original, &exe).unwrap();
    }
    for dir in [temp.path(), &cwd] {
        fs::copy(staged.join("pdfium.dll"), dir.join("pdfium.dll")).unwrap();
    }
    let module = module_path!().split_once("::").unwrap().1;
    let test = format!("{module}::installed_pdfium_handles_preview_zoom_password_and_search");
    let output = std::process::Command::new(exe)
        .env(CHILD, "1")
        .current_dir(cwd)
        .args(["--ignored", "--exact", &test, "--nocapture"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "Pdfium test child: {:?}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
}
