//! Synthetic cover pixels through the real same-executable helper.
use mtt_file_manager::infrastructure::mpv_thumbnails::Extractor;
use std::{os::windows::fs::OpenOptionsExt, path::PathBuf, process::Command};

#[test]
#[ignore = "Requires FFmpeg, MTT_MPV_TEST_DIR, and the existing DLL beside the application executable"]
fn real_helper_prefers_embedded_jpeg_cover_and_releases_source() {
    let directory = tempfile::Builder::new()
        .prefix("helper-cover-")
        .tempdir_in(std::env::var_os("MTT_MPV_TEST_DIR").expect("Set MTT_MPV_TEST_DIR"))
        .unwrap();
    let ffmpeg = std::env::var_os("MTT_MPV_TEST_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    let mut extractor = Extractor::new(PathBuf::from(env!("CARGO_BIN_EXE_mtt-file-manager")));
    for codec in ["mjpeg", "libwebp", "png", "mjpeg"] {
        let fixtures = tempfile::Builder::new()
            .prefix("case-")
            .tempdir_in(directory.path())
            .unwrap();
        let image = fixtures.path().join("image.jpg");
        let status = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-n",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:size=200x300",
                "-frames:v",
                "1",
                "-c:v",
                codec,
            ])
            .arg(&image)
            .status()
            .unwrap();
        assert!(status.success());
        for name in ["cover.jpg", "cover.jpeg"] {
            let video = fixtures.path().join(format!("{name}.mkv"));
            let status = Command::new(&ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-n",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=blue:size=320x180:rate=24:duration=2",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-attach",
                ])
                .arg(&image)
                .args([
                    "-metadata:s:t:0",
                    "mimetype=image/jpeg",
                    "-metadata:s:t:0",
                    &format!("filename={name}"),
                ])
                .arg(&video)
                .status()
                .unwrap();
            assert!(status.success());
            let video = video.canonicalize().unwrap();
            for attempt in 1..=3 {
                let start = std::time::Instant::now();
                let frame = extractor
                    .extract(&video, 256, &|| false)
                    .unwrap_or_else(|e| {
                        panic!("Synthetic cover: {codec}, {name}, capture {attempt}: {e:?}")
                    });
                assert_eq!(
                    (frame.width, frame.height),
                    (171, 256),
                    "Synthetic cover: {codec}, {name}, capture {attempt} took {:?}",
                    start.elapsed()
                );
                assert_eq!(frame.rgba.len(), (frame.width * frame.height * 4) as usize);
                for pixel in frame.rgba.as_chunks::<4>().0 {
                    assert!(pixel[0] > 200 && pixel[2] < 30 && pixel[3] == 255);
                }
                let _exclusive = std::fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(&video)
                    .unwrap();
            }
        }
    }
}
