//! Opt-in tests of the REAL same-executable helper, without launching the GUI.
use mtt_file_manager::{
    domain::thumbnail::is_valid_rgba_buffer,
    infrastructure::mpv_thumbnails::{Error, Extractor, Failure},
};
use std::time::Duration;
use std::{io::Write, os::windows::fs::OpenOptionsExt, path::PathBuf};

fn fixture() -> PathBuf {
    PathBuf::from(
        std::env::var_os("MTT_MPV_TEST_VIDEO")
            .expect("Set MTT_MPV_TEST_VIDEO to a local generic test fixture"),
    )
    .canonicalize()
    .expect("Resolve the test fixture")
}

fn extractor() -> Extractor {
    Extractor::new(PathBuf::from(env!("CARGO_BIN_EXE_mtt-file-manager")))
}

#[test]
#[ignore = "Requires MTT_MPV_TEST_VIDEO and the existing libmpv DLL adjacent to the application executable"]
fn real_helper_reuses_session_and_releases_source_after_every_frame() {
    let path = fixture();
    let mut extractor = extractor();
    for _ in 0..10 {
        let frame = extractor.extract(&path, 256, &|| false).unwrap();
        assert!(is_valid_rgba_buffer(
            frame.width,
            frame.height,
            256,
            frame.rgba.len()
        ));
        let _exclusive = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .expect("Source must be released while the helper remains alive");
    }
}

#[test]
#[ignore = "Requires MTT_MPV_TEST_VIDEO and the existing libmpv runtime"]
fn real_helper_recovers_after_corrupted_media() {
    let path = fixture();
    let mut corrupt = tempfile::Builder::new().suffix(".mp4").tempfile().unwrap();
    corrupt.write_all(&[0; 64]).unwrap();
    corrupt.flush().unwrap();
    let corrupt_path = corrupt.path().canonicalize().unwrap();
    let _path_guard = corrupt.into_temp_path(); // close writer; retain fixture cleanup ownership
    let mut extractor = extractor();
    let error = extractor
        .extract(&corrupt_path, 256, &|| false)
        .unwrap_err();
    assert_eq!(error, Error::Helper(Failure::Decode));
    extractor
        .extract(&path, 256, &|| false)
        .expect("A new helper must decode valid media after a decode failure");
}

#[test]
#[ignore = "Requires MTT_MPV_TEST_VIDEO and the existing libmpv runtime"]
fn independent_helpers_can_decode_the_same_file_concurrently() {
    let path = fixture();
    std::thread::scope(|scope| {
        let tasks: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| extractor().extract(&path, 256, &|| false).unwrap()))
            .collect();
        for task in tasks {
            assert!(!task.join().unwrap().rgba.is_empty());
        }
    });
}

#[test]
#[ignore = "Requires FFmpeg for a synthetic TS fixture and the existing libmpv runtime"]
fn ts_metadata_rejects_text_and_recovers_with_an_unchanged_video() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("file.ts");
    std::fs::write(&script, b"const value: number = 1;").unwrap();
    let video = dir.path().join("clip.TS");
    let status = std::process::Command::new(
        std::env::var_os("MTT_MPV_TEST_FFMPEG").unwrap_or_else(|| "ffmpeg".into()),
    )
    .args([
        "-nostdin",
        "-v",
        "error",
        "-n",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x180:rate=25:duration=4",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=4",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-c:a",
        "aac",
        "-f",
        "mpegts",
    ])
    .arg(&video)
    .status()
    .unwrap();
    assert!(status.success());
    let budget = Duration::from_secs(3);
    let error = extractor()
        .probe_ts(&script, &|| false, budget)
        .unwrap_err();
    assert_eq!(error, Error::Helper(Failure::Decode));
    let error = extractor()
        .probe_ts(&video, &|| false, Duration::ZERO)
        .unwrap_err();
    assert_eq!(error, Error::Timeout);
    let info = extractor().probe_ts(&video, &|| false, budget).unwrap();
    assert_eq!((info.width, info.height), (Some(320), Some(180)));
    assert_eq!(info.video_codec.as_deref(), Some("H.264/AVC"));
    assert_eq!(info.audio_codec.as_deref(), Some("AAC"));
    assert_eq!(info.audio_sample_rate, Some(48000));
    assert!((39_000_000..=41_000_000).contains(&info.duration_100ns.unwrap()));
    // The thumbnail helper must make the same decision even when Windows
    // associates the extension with a text editor.
    let mut thumbnails = extractor();
    assert_eq!(
        thumbnails.extract(&script, 256, &|| false).unwrap_err(),
        Error::Helper(Failure::Decode)
    );
    let frame = thumbnails.extract(&video, 256, &|| false).unwrap();
    assert!(is_valid_rgba_buffer(
        frame.width,
        frame.height,
        256,
        frame.rgba.len()
    ));
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(video)
        .expect("Source must be released when the probe returns");
}

#[test]
#[ignore = "Requires FFmpeg for a synthetic multi-program TS and the existing libmpv runtime"]
fn ts_metadata_skips_radio_and_keeps_audio_from_the_video_program() {
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("programs.ts");
    let status = std::process::Command::new(
        std::env::var_os("MTT_MPV_TEST_FFMPEG").unwrap_or_else(|| "ffmpeg".into()),
    )
    .args([
        "-nostdin",
        "-v",
        "error",
        "-n",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=32000:duration=3",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x180:rate=25:duration=3",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=660:sample_rate=48000:duration=3",
        "-map",
        "0:a",
        "-map",
        "1:v",
        "-map",
        "2:a",
        "-c:a:0",
        "mp2",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-c:a:1",
        "aac",
        "-program",
        "program_num=1:st=0",
        "-program",
        "program_num=2:st=1:st=2",
        "-f",
        "mpegts",
    ])
    .arg(&video)
    .status()
    .unwrap();
    assert!(status.success());
    let info = extractor()
        .probe_ts(&video, &|| false, Duration::from_secs(3))
        .unwrap();
    assert_eq!((info.width, info.height), (Some(320), Some(180)));
    assert_eq!(info.video_codec.as_deref(), Some("H.264/AVC"));
    assert_eq!(info.audio_codec.as_deref(), Some("AAC"));
    assert_eq!(info.audio_sample_rate, Some(48000));
    assert!((29_000_000..=31_000_000).contains(&info.duration_100ns.unwrap()));
}
