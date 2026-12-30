use super::*;

#[test]
fn matroska_requires_a_complete_unambiguous_video_track() {
    let mut bytes = vec![
        0x1a, 0x45, 0xdf, 0xa3, 0x80, // EBML
        0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, // Segment
        0x16, 0x54, 0xae, 0x6b, 0x94, // Tracks
        0xae, 0x83, 0x83, 0x81, 0x02, // Audio
    ];
    let video = [
        0xae, 0x8d, 0x83, 0x81, 0x01, 0xe0, 0x88, 0xb0, 0x82, 0x07, 0x80, 0xba, 0x82, 0x04, 0x38,
    ];
    bytes.extend(video);
    assert_eq!(matroska(&bytes), Some([1920, 1080]));
    for end in 0..bytes.len() {
        assert_eq!(matroska(&bytes[..end]), None);
    }
    bytes[21] += video.len() as u8;
    bytes.extend(video);
    assert_eq!(matroska(&bytes), None);
}

fn atom(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let len = (body.len() as u32 + 8).to_be_bytes();
    [len.as_slice(), id, body].concat()
}

#[test]
fn mp4_skips_the_payload_and_rejects_invalid_or_ambiguous_samples() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mp4");
    let mut sample = [0; 78];
    sample[24..28].copy_from_slice(&[0x04, 0x38, 0x07, 0x80]);
    let mut descriptions = vec![0, 0, 0, 0, 0, 0, 0, 1];
    descriptions.extend(atom(b"avc1", &sample));
    let info = atom(b"minf", &atom(b"stbl", &atom(b"stsd", &descriptions)));
    let audio = atom(b"trak", &atom(b"mdia", &atom(b"hdlr", b"00000000soun")));
    let mut media = atom(b"hdlr", b"00000000vide");
    media.extend(info);
    let video = atom(b"trak", &atom(b"mdia", &media));
    let mut movie = audio;
    movie.extend(&video);
    let check = |movie: &[u8]| {
        let mut data = atom(b"mdat", &[0; 40_000]);
        data.extend(atom(b"moov", movie));
        std::fs::write(&path, data).unwrap();
        read(&path)
    };
    assert_eq!(check(&movie), Some([1080, 1920]));
    assert_eq!(check(&movie[..movie.len() - 1]), None);
    movie.extend(&video);
    assert_eq!(check(&movie), None);
    assert_eq!(check(&[0, 0, 0, 4, b't', b'r', b'a', b'k']), None);
}

#[test]
#[ignore = "requires MTT_FFMPEG_PATH pointing to a trusted FFmpeg executable"]
fn video_headers_match_synthetic_encodings() {
    let ffmpeg = std::path::PathBuf::from(std::env::var_os("MTT_FFMPEG_PATH").unwrap());
    assert!(ffmpeg.is_absolute());
    let dir = tempfile::tempdir().unwrap();
    for ext in ["avi", "mp4", "mov", "mkv", "webm"] {
        let path = dir.path().join(format!("clip.{ext}"));
        let status = std::process::Command::new(&ffmpeg)
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=25",
                "-frames:v",
                "20",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success(), "{ext}");
        assert_eq!(read(&path), Some([320, 180]), "{ext}");
    }
}
