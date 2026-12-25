use super::*;
use std::process::Command;

const MODE: &str = "MTT_RENDER_TEST_PEER";

pub(super) fn configure_peer(command: &mut Command, mode: &str) {
    let module = module_path!().split_once("::").unwrap().1;
    command
        .args(["--exact", "--ignored", "--nocapture"])
        .arg(format!("{module}::test_peer"))
        .env(MODE, mode);
}

#[test]
#[ignore = "private child process for the render tests"]
fn test_peer() {
    match std::env::var(MODE).as_deref() {
        Ok("render") => {
            let result = serve(&mut io::stdin().lock(), &mut io::stderr().lock());
            std::process::exit(i32::from(result.is_err()));
        }
        Ok("blocked") => std::thread::park(),
        Ok(mode @ ("exit" | "one-frame")) => {
            // Exit only after the parent has assigned the job and sent the input.
            let request = protocol::read_request(&mut io::stdin().lock(), 1)
                .unwrap()
                .unwrap();
            if mode == "one-frame" {
                let operation = request.operation;
                let frame = render(request).unwrap();
                protocol::write_frame(&mut io::stderr().lock(), 1, operation, frame).unwrap();
            }
            std::process::exit(1);
        }
        _ => {}
    }
}

fn packet(fields: [u32; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = b"MTTRND01".to_vec();
    bytes.extend(1u64.to_le_bytes());
    bytes.extend(fields.into_iter().flat_map(u32::to_le_bytes));
    bytes.extend_from_slice(data);
    bytes
}

#[test]
fn rejects_invalid_inputs_before_reading_content() {
    for fields in [
        [0, 0, 128, 1],
        [1, 0, 128, 3],
        [1, u16::MAX as u32, 128, 2],
        [1, 0, 1201, 2],
        [1, 0, 128, 65536],
        [2, 1, 128, 1],
        [2, 0, 2049, 1],
        [2, 0, 128, (4 << 20) + 1],
        [3, 0, 4097, 1],
        [3, 0, 128, (50 << 20) + 1],
        [3, 0, 128, 0],
    ] {
        let message = packet(fields, &[]);
        assert!(matches!(protocol::read_request(&mut &message[..], 1),
            Err(e) if e.kind() == io::ErrorKind::InvalidData));
    }
}

#[test]
fn rejects_mismatched_dimensions_page_count_length_and_sequence() {
    let pdf = Operation::Pdf {
        page: 1,
        width: 128,
    };
    for fields in [
        [1, 1, 1, 4],
        [1, 1, 65536, 4],
        [129, 1, 2, 516],
        [1, 257, 2, 1028],
        [0, 1, 2, 0],
        [1, 1, 2, u32::MAX],
        [u32::MAX, u32::MAX, 2, 4],
    ] {
        let message = packet(fields, &[]);
        assert_eq!(
            protocol::read_frame(&mut &message[..], 1, pdf)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }
    let svg = Operation::Svg {
        panel: true,
        side: 1,
    };
    let mut bytes = packet([1, 1, 2, 4], &[1, 2, 3, 4]);
    assert!(protocol::read_frame(&mut &bytes[..], 1, svg).is_err());
    assert!(protocol::read_frame(&mut &bytes[..], 2, pdf).is_err());
    for i in 0..bytes.len() {
        assert!(protocol::read_frame(&mut &bytes[..i], 1, pdf).is_err());
    }
    let frame = protocol::read_frame(&mut &bytes[..], 1, pdf).unwrap();
    assert_eq!(frame.rgba, [1, 2, 3, 4]);
    bytes[7] = b'0';
    assert!(protocol::read_frame(&mut &bytes[..], 1, pdf).is_err());
}
