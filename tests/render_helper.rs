//! Exercise the installed-style entry point, including stdout framing.
use mtt_file_manager::infrastructure::render_helper::HELPER_FLAG;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::process::{Command, Output, Stdio};

fn packet(id: u64, fields: [u32; 3], data: &[u8]) -> Vec<u8> {
    let mut bytes = b"MTTRND01".to_vec();
    bytes.extend(id.to_le_bytes());
    bytes.extend(fields.into_iter().flat_map(u32::to_le_bytes));
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(data);
    bytes
}

fn run(input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mtt-file-manager"))
        .arg(HELPER_FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn no_paths_on_command_line_or_legacy_input() {
    let output = Command::new(env!("CARGO_BIN_EXE_mtt-file-manager"))
        .args([HELPER_FLAG, "file.pdf"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(87));
    for input in [b"file.pdf".to_vec(), packet(2, [3, 0, 1], b"data")] {
        let result = run(&input);
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn svg_helper_keeps_transparency_across_requests() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1"><rect width="1" height="1" fill="red"/></svg>"#;
    let mut input = packet(1, [2, 0, 2048], svg);
    input.extend(packet(2, [2, 0, 2048], svg));
    let result = run(&input);
    assert!(result.status.success());
    let pixels = [255, 0, 0, 255, 0, 0, 0, 0];
    let mut expected = packet(1, [2, 1, 0], &pixels);
    expected.extend(packet(2, [2, 1, 0], &pixels));
    assert_eq!(result.stdout, expected);
}

#[test]
#[ignore = "requires PDFium next to the application"]
fn pdf_helper_renders_the_requested_page_from_a_unicode_path() {
    use lopdf::{dictionary, Document, Object, Stream};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample [é] 例.pdf");
    let mut doc = Document::with_version("1.6");
    let root = doc.new_object_id();
    let pages = ["1 0 0", "0 0 1"].map(|color| {
        let content = doc.add_object(Stream::new(
            dictionary! {},
            format!("{color} rg 0 0 96 64 re f\n").into_bytes(),
        ));
        Object::Reference(doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => root, "Contents" => content,
        }))
    });
    doc.objects.insert(
        root,
        dictionary! {
            "Type" => "Pages", "Count" => 2, "Kids" => pages.to_vec(),
            "MediaBox" => vec![0.into(), 0.into(), 96.into(), 64.into()],
            "Resources" => dictionary! {},
        }
        .into(),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
    doc.trailer.set("Root", catalog);
    doc.save(&path).unwrap();
    let data: Vec<_> = path
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    let result = run(&packet(1, [1, 1, 96], &data));
    assert!(result.status.success());
    let expected = packet(1, [96, 64, 2], &[0, 0, 255, 255].repeat(96 * 64));
    assert_eq!(result.stdout.len(), expected.len());
    assert_eq!(result.stdout[..32], expected[..32]);
    assert_eq!(result.stdout[32..36], [0, 0, 255, 255]);
    let invalid = run(&packet(1, [1, 2, 96], &data));
    assert_eq!(invalid.status.code(), Some(1));
    assert!(invalid.stdout.is_empty());
}
