//! Copy throughput by number of parallel copies, for tuning `profile::limits`.
//! Generated data lives only in owned temporary folders that are removed
//! afterwards; output carries sizes, kinds and timings, never paths or names.
//!
//! The generated sources were just written, so they are likely read from the
//! cache: results compare write-side parallelism. "flush" also forces every
//! copied file to disk, so cached writes cannot hide the real cost.
use crate::{bench, copy, profile, Progress};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const FOLDERS: usize = 60;
const LARGE_FILES: u64 = 4;

fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// Deterministic, incompressible-looking bytes.
fn fill(buffer: &mut [u8], seed: &mut u64) {
    for chunk in buffer.chunks_mut(8) {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let bytes = seed.to_le_bytes();
        chunk.copy_from_slice(&bytes[..chunk.len()]);
    }
}

fn generate_small(root: &Path, count: u64) -> io::Result<u64> {
    let mut seed = 1;
    let mut total = 0;
    let mut buffer = vec![0u8; 64 * 1024];
    for index in 0..count {
        let folder = root.join(format!("f{:02}", index as usize % FOLDERS));
        fs::create_dir_all(&folder)?;
        // 1 KiB to 64 KiB.
        let size = 1024 + (seed % (63 * 1024)) as usize;
        fill(&mut buffer[..size], &mut seed);
        fs::write(folder.join(format!("{index:06}.bin")), &buffer[..size])?;
        total += size as u64;
    }
    Ok(total)
}

fn generate_large(root: &Path, total_mb: u64) -> io::Result<u64> {
    fs::create_dir_all(root)?;
    let mut seed = 7;
    let mut chunk = vec![0u8; 1024 * 1024];
    let per_file = (total_mb / LARGE_FILES).max(1);
    for index in 0..LARGE_FILES {
        let mut file = File::create(root.join(format!("large{index}.bin")))?;
        for _ in 0..per_file {
            fill(&mut chunk, &mut seed);
            file.write_all(&chunk)?;
        }
        file.sync_all()?;
    }
    Ok(per_file * LARGE_FILES * 1024 * 1024)
}

fn flush_all(root: &Path) -> io::Result<()> {
    for entry in walk(root)? {
        OpenOptions::new().write(true).open(entry)?.sync_all()?;
    }
    Ok(())
}

fn walk(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            } else {
                files.push(entry.path());
            }
        }
    }
    Ok(files)
}

fn megabytes_per_second(bytes: u64, elapsed: Duration) -> f64 {
    bytes as f64 / (1024.0 * 1024.0) / elapsed.as_secs_f64().max(1e-9)
}

fn run(dataset: &str, source: &Path, destination: &Path, bytes: u64, workers: usize, spread: bool) {
    let output = tempfile::Builder::new()
        .prefix("mtt-copy-bench-out-")
        .tempdir_in(destination)
        .expect("Create owned destination");
    bench::WORKERS.set(Some((workers, workers)));
    bench::SPREAD.set(spread);
    let progress = Progress::default();
    let verify = std::env::var("MTT_COPY_BENCH_VERIFY").as_deref() == Ok("1");
    progress
        .verify
        .store(verify, std::sync::atomic::Ordering::Relaxed);
    let start = Instant::now();
    let summary = copy(&[source.to_path_buf()], output.path(), &progress).expect("Benchmark copy");
    let copied = start.elapsed();
    flush_all(output.path()).expect("Flush copies");
    let flushed = start.elapsed();
    bench::WORKERS.set(None);
    bench::SPREAD.set(true);
    assert_eq!(summary.failures, 0, "Benchmark copy failed");
    assert!(!summary.cancelled);
    println!(
        "dataset={dataset} workers={workers} spread={spread} verify={verify} files={} copy_ms={} copy_mb_s={:.0} flush_ms={} flush_mb_s={:.0}",
        summary.files_copied,
        copied.as_millis(),
        megabytes_per_second(bytes, copied),
        flushed.as_millis(),
        megabytes_per_second(bytes, flushed),
    );
    output.close().expect("Remove owned destination");
}

#[test]
#[ignore = "Generates data under MTT_COPY_BENCH_SOURCE and copies it under MTT_COPY_BENCH_DESTINATION; run explicitly"]
fn parallel_copy_throughput() {
    let source_root = PathBuf::from(
        std::env::var_os("MTT_COPY_BENCH_SOURCE").expect("Set MTT_COPY_BENCH_SOURCE"),
    );
    let destination = PathBuf::from(
        std::env::var_os("MTT_COPY_BENCH_DESTINATION").expect("Set MTT_COPY_BENCH_DESTINATION"),
    );
    let small_count = env_number("MTT_COPY_BENCH_SMALL_FILES", 3000);
    let large_mb = env_number("MTT_COPY_BENCH_LARGE_MB", 1024);
    let worker_counts: Vec<usize> = std::env::var("MTT_COPY_BENCH_WORKERS")
        .unwrap_or_else(|_| "1,2,4,8,16".into())
        .split(',')
        .filter_map(|value| value.trim().parse().ok())
        .collect();

    let data = tempfile::Builder::new()
        .prefix("mtt-copy-bench-data-")
        .tempdir_in(&source_root)
        .expect("Create owned source data");
    let small = data.path().join("small");
    let large = data.path().join("large");
    let small_bytes = generate_small(&small, small_count).expect("Generate small files");
    let large_bytes = generate_large(&large, large_mb).expect("Generate large files");

    let (sources, target, system) =
        profile::windows::devices(&[data.path().to_path_buf()], &destination);
    let policy = profile::choose(&sources, target, system);
    println!(
        "source={:?} destination={:?} same_disk={} system_disk={} default_workers={} default_large_workers={}",
        sources[0].kind,
        target.kind,
        policy.info.shared_device,
        policy.info.system_device,
        policy.info.workers,
        policy.info.large_workers,
    );
    println!("small_files={small_count} small_bytes={small_bytes} large_files={LARGE_FILES} large_bytes={large_bytes}");

    for &workers in &worker_counts {
        for spread in [false, true] {
            run("small", &small, &destination, small_bytes, workers, spread);
        }
    }
    for &workers in &worker_counts {
        run("large", &large, &destination, large_bytes, workers, true);
    }
    data.close().expect("Remove owned source data");
}

fn average_ms(stage: crate::StageTimingSnapshot) -> f64 {
    if stage.count == 0 {
        return 0.0;
    }
    stage.total.as_secs_f64() * 1000.0 / stage.count as f64
}

/// Where one small file's time goes: plain CopyFileEx versus the engine,
/// both on one thread, with the engine's per-stage averages.
#[test]
#[ignore = "Generates data under MTT_COPY_BENCH_SOURCE and copies it under MTT_COPY_BENCH_DESTINATION; run explicitly"]
fn small_file_overhead() {
    let source_root = PathBuf::from(
        std::env::var_os("MTT_COPY_BENCH_SOURCE").expect("Set MTT_COPY_BENCH_SOURCE"),
    );
    let destination = PathBuf::from(
        std::env::var_os("MTT_COPY_BENCH_DESTINATION").expect("Set MTT_COPY_BENCH_DESTINATION"),
    );
    let count = env_number("MTT_COPY_BENCH_SMALL_FILES", 1000);
    let data = tempfile::Builder::new()
        .prefix("mtt-copy-bench-data-")
        .tempdir_in(&source_root)
        .expect("Create owned source data");
    let small = data.path().join("small");
    generate_small(&small, count).expect("Generate small files");

    let plain = tempfile::Builder::new()
        .prefix("mtt-copy-bench-out-")
        .tempdir_in(&destination)
        .expect("Create owned destination");
    let start = Instant::now();
    for file in walk(&small).expect("List sources") {
        let relative = file.strip_prefix(&small).expect("Inside source");
        let target = plain.path().join(relative);
        fs::create_dir_all(target.parent().expect("Has folder")).expect("Create folder");
        fs::copy(&file, &target).expect("Plain copy");
    }
    let plain_ms = start.elapsed().as_secs_f64() * 1000.0 / count as f64;
    plain.close().expect("Remove owned destination");

    let output = tempfile::Builder::new()
        .prefix("mtt-copy-bench-out-")
        .tempdir_in(&destination)
        .expect("Create owned destination");
    let progress = Progress::default();
    progress.telemetry.enable_detailed_timings();
    bench::WORKERS.set(Some((1, 1)));
    let start = Instant::now();
    let summary =
        copy(std::slice::from_ref(&small), output.path(), &progress).expect("Engine copy");
    let engine_ms = start.elapsed().as_secs_f64() * 1000.0 / count as f64;
    bench::WORKERS.set(None);
    assert_eq!(summary.failures, 0);
    let timings = progress.telemetry.timing_snapshot();
    println!(
        "files={count} plain_copyfile_ms_per_file={plain_ms:.2} engine_ms_per_file={engine_ms:.2}"
    );
    println!(
        "engine_stages_avg_ms preparation_total={:.0} setup={:.2} staging={:.2} copy_api={:.2} verify={:.2} publish={:.2}",
        timings.preparation.total.as_secs_f64() * 1000.0,
        average_ms(timings.file_setup),
        average_ms(timings.staging_create),
        average_ms(timings.copy_api),
        average_ms(timings.copy_verify),
        average_ms(timings.copy_publish),
    );
    output.close().expect("Remove owned destination");
    data.close().expect("Remove owned source data");
}

/// Round zero warms up the engine. Check both trees outside the measured
/// interval, using a fresh, empty destination and the default policy each time.
#[test]
#[ignore = "Measures interactive preparation on a synthetic wide directory; run alone in release"]
fn interactive_tree_preparation() -> io::Result<()> {
    const FILES: usize = 2048;
    let root = tempfile::tempdir()?;
    let source = root.path().join("tree");
    fs::create_dir(&source)?;
    let name = |index| format!("{index:04}.bin");
    let contents = |index: usize| (index as u32).to_le_bytes().repeat(256);
    for index in 0..FILES {
        fs::write(source.join(name(index)), contents(index))?;
    }

    for round in 0..=7 {
        let output = tempfile::tempdir_in(root.path())?;
        let progress = Progress::default();
        progress.telemetry.enable_detailed_timings();
        let summary =
            crate::copy_with_conflicts(std::slice::from_ref(&source), output.path(), &progress)?;
        let elapsed = progress.active_elapsed();
        let preparation = progress.telemetry.timing_snapshot().preparation.total;
        let first = progress.telemetry.first_copy_progress_time();
        assert!(!summary.cancelled);
        assert_eq!(summary.failures, 0);
        assert_eq!(summary.files_copied, FILES);
        assert_eq!(progress.work(), (FILES as u64 * 1024, FILES as u64 * 1024));
        let copied = output.path().join("tree");
        for tree in [&source, &copied] {
            assert_eq!(fs::read_dir(tree)?.count(), FILES);
            for index in 0..FILES {
                assert_eq!(fs::read(tree.join(name(index)))?, contents(index));
            }
        }
        println!(
            "round={round} files={FILES} preparation_us={} first_progress_us={:?} total_us={}",
            preparation.as_micros(),
            first.map(|time| time.as_micros()),
            elapsed.as_micros(),
        );
    }
    Ok(())
}
