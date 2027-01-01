use super::*;

#[test]
fn gallery_distinguishes_mpeg1_pixels_from_mpeg2_display_aspects() {
    let mut data = b"\0\0\x01\xb3\x2d\x01\xe0\x13\xff\xff\xe0\x18\0\0\x01\xb8".to_vec();
    assert_eq!(mpeg_display_size(&data), Some([720, 480]));
    data[7] = 0x33;
    assert_eq!(mpeg_display_size(&data), None);
    data[15] = 0xb5;
    data.extend([0x14, 0x8a, 0, 1, 0, 0]);
    assert_eq!(mpeg_display_size(&data), Some([16, 9]));
    for end in 0..data.len() {
        assert_eq!(mpeg_display_size(&data[..end]), None);
    }
    data[7] = 0x23;
    assert_eq!(mpeg_display_size(&data), Some([4, 3]));
    data[11] |= 2;
    assert_eq!(mpeg_display_size(&data), None);
}

#[test]
fn gallery_uses_the_display_aspect_of_an_anamorphic_avi() {
    let mut avi_bytes = vec![0; 88];
    avi_bytes[..4].copy_from_slice(b"RIFF");
    avi_bytes[8..16].copy_from_slice(b"AVI LIST");
    avi_bytes[20..28].copy_from_slice(b"hdrlavih");
    avi_bytes[28..32].copy_from_slice(&56u32.to_le_bytes());
    avi_bytes[56..60].copy_from_slice(&1u32.to_le_bytes());
    avi_bytes[64..68].copy_from_slice(&720u32.to_le_bytes());
    avi_bytes[68..72].copy_from_slice(&480u32.to_le_bytes());
    let mut stream = b"strlstrh\x04\0\0\0vids".to_vec();
    stream.extend(b"vprp\x18\0\0\0");
    stream.extend([0; 20]);
    stream.extend([9, 0, 16, 0]);
    avi_bytes.extend(b"LIST");
    avi_bytes.extend((stream.len() as u32).to_le_bytes());
    avi_bytes.extend(stream);
    let header_len = (avi_bytes.len() - 20) as u32;
    avi_bytes[16..20].copy_from_slice(&header_len.to_le_bytes());
    assert_eq!(avi(&avi_bytes, Size::Encoded), Some([720, 480]));
    assert_eq!(avi(&avi_bytes, Size::Display), Some([16, 9]));
    avi_bytes.truncate(avi_bytes.len() - 4);
    assert_eq!(avi(&avi_bytes, Size::Display), None);
}

#[test]
fn gallery_uses_an_embedded_portrait_cover_instead_of_the_landscape_track() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mkv");
    let mut bytes = vec![
        0x1a, 0x45, 0xdf, 0xa3, 0x80, 0x18, 0x53, 0x80, 0x67, 0xff, // Unknown segment length
        0x16, 0x54, 0xae, 0x6b, 0x8f, 0xae, 0x8d, 0x83, 0x81, 0x01, 0xe0, 0x88, 0xb0, 0x82, 0x07,
        0x80, 0xba, 0x82, 0x04, 0x38,
    ];
    fn element(id: &[u8], data: &[u8]) -> Vec<u8> {
        let size = (0x4000 | data.len() as u16).to_be_bytes();
        [id, &size, data].concat()
    }
    let mut cover = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut cover)
        .encode_image(&image::RgbImage::new(30, 40))
        .unwrap();
    let mut file = element(&[0x46, 0x6e], b"cover.jpg");
    file.extend(element(&[0x46, 0x5c], &cover));
    let attachment = element(&[0x61, 0xa7], &file);
    bytes.extend(element(&[0x19, 0x41, 0xa4, 0x69], &attachment));
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(read(&path, Size::Encoded), Some([1920, 1080]));
    assert_eq!(read(&path, Size::Display), Some([30, 40]));
}

#[test]
fn matroska_display_dimensions_are_independent_of_the_encoded_pixels() {
    let bytes = [
        0x1a, 0x45, 0xdf, 0xa3, 0x80, 0x18, 0x53, 0x80, 0x67, 0xff, 0x16, 0x54, 0xae, 0x6b, 0x97,
        0xae, 0x95, 0x83, 0x81, 1, 0xe0, 0x90, 0xb0, 0x82, 0x02, 0xd0, 0xba, 0x82, 0x01,
        0xe0, // 720 x 480
        0x54, 0xb0, 0x81, 16, 0x54, 0xba, 0x81, 9, // 16:9
    ];
    assert_eq!(matroska(&bytes, Size::Encoded), Some([720, 480]));
    assert_eq!(matroska(&bytes, Size::Display), Some([16, 9]));
}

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
    assert_eq!(matroska(&bytes, Size::Encoded), Some([1920, 1080]));
    assert_eq!(matroska(&bytes, Size::Display), Some([1920, 1080]));
    for end in 0..bytes.len() {
        assert_eq!(matroska(&bytes[..end], Size::Encoded), None);
    }
    bytes[21] += video.len() as u8;
    bytes.extend(video);
    assert_eq!(matroska(&bytes, Size::Encoded), None);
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
        read(&path, Size::Encoded)
    };
    assert_eq!(check(&movie), Some([1080, 1920]));
    assert_eq!(check(&movie[..movie.len() - 1]), None);
    movie.extend(&video);
    assert_eq!(check(&movie), None);
    assert_eq!(check(&[0, 0, 0, 4, b't', b'r', b'a', b'k']), None);
}

#[test]
fn gallery_respects_track_rotation_without_changing_video_properties() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mp4");
    let mut sample = [0; 78];
    sample[24..28].copy_from_slice(&[0x07, 0x80, 0x04, 0x38]);
    let mut descriptions = vec![0, 0, 0, 0, 0, 0, 0, 1];
    descriptions.extend(atom(b"avc1", &sample));
    let mut media = atom(b"hdlr", b"00000000vide");
    media.extend(atom(b"minf", &atom(b"stbl", &atom(b"stsd", &descriptions))));
    for (version, offset) in [(0, 40), (1, 52)] {
        let mut header = vec![0; offset];
        header[0] = version;
        for word in [
            0_i32,
            -65536,
            0,
            65536,
            0,
            0,
            0,
            0,
            1 << 30,
            1920 << 16,
            1080 << 16,
        ] {
            header.extend(word.to_be_bytes());
        }
        let mut track = atom(b"tkhd", &header);
        track.extend(atom(b"mdia", &media));
        std::fs::write(&path, atom(b"moov", &atom(b"trak", &track))).unwrap();
        assert_eq!(read(&path, Size::Encoded), Some([1920, 1080]));
        assert_eq!(read(&path, Size::Display), Some([1080, 1920]));
    }
}

#[test]
#[ignore = "requires MTT_FFMPEG_PATH pointing to a trusted FFmpeg executable"]
fn video_headers_match_synthetic_encodings() {
    let ffmpeg = std::path::PathBuf::from(std::env::var_os("MTT_FFMPEG_PATH").unwrap());
    assert!(ffmpeg.is_absolute());
    let dir = tempfile::tempdir().unwrap();
    for ext in ["avi", "mp4", "mov", "mkv", "webm", "mpg"] {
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
        if ext != "mpg" {
            assert_eq!(read(&path, Size::Encoded), Some([320, 180]), "{ext}");
        }
        assert_eq!(read(&path, Size::Display), Some([320, 180]), "{ext}");
    }
}
