use super::*;

#[test]
fn detailed_timing_collection_is_opt_in() {
    let progress = crate::Progress::default();
    let telemetry = &progress.telemetry;

    let stages = [
        TimingStage::FileSetup,
        TimingStage::FileAncestorPinning,
        TimingStage::MoveSetup,
        TimingStage::MoveAncestorPinning,
    ];
    for stage in stages {
        assert!(telemetry.measure(&progress, stage).is_none());
    }
    assert_eq!(telemetry.timing_snapshot().file_setup.count, 0);

    telemetry.enable_detailed_timings();
    progress.pause();
    for stage in stages {
        drop(telemetry.measure(&progress, stage));
    }
    telemetry.disable_detailed_timings();
    for stage in stages {
        assert!(telemetry.measure(&progress, stage).is_none());
    }

    // A completed attempt can legitimately have zero active microseconds.
    let attempt = StageTimingSnapshot {
        count: 1,
        ..StageTimingSnapshot::default()
    };
    let timings = telemetry.timing_snapshot();
    assert_eq!(timings.file_setup, attempt);
    assert_eq!(timings.move_setup, attempt);
    assert_eq!(telemetry.file_ancestor_pinning(), attempt);
    assert_eq!(telemetry.move_ancestor_pinning(), attempt);
}

#[test]
fn inventory_and_fallback_metrics_are_opt_in_and_aggregated() {
    let telemetry = Telemetry::default();
    telemetry.record_examined_directory();
    telemetry.record_examined_file(5);
    telemetry.record_cross_volume_file_fallback();
    telemetry.record_first_copy_progress(Duration::from_millis(10));
    assert_eq!(telemetry.inventory_snapshot(), InventorySnapshot::default());
    assert_eq!(telemetry.cross_volume_file_fallbacks(), 0);
    assert_eq!(telemetry.first_copy_progress_time(), None);

    telemetry.enable_detailed_timings();
    telemetry.record_examined_directory();
    telemetry.record_examined_file(5);
    telemetry.record_examined_file(7);
    telemetry.record_cross_volume_file_fallback();
    telemetry.record_cross_volume_file_fallback();
    telemetry.record_first_copy_progress(Duration::from_millis(10));
    telemetry.record_first_copy_progress(Duration::from_millis(20));

    assert_eq!(
        telemetry.inventory_snapshot(),
        InventorySnapshot {
            directories: 1,
            files: 2,
            file_bytes: 12,
        }
    );
    assert_eq!(telemetry.cross_volume_file_fallbacks(), 2);
    assert_eq!(
        telemetry.first_copy_progress_time(),
        Some(Duration::from_millis(10))
    );
}

#[test]
fn ancestor_pinning_accumulates_separately_from_setup_and_other_transfers() {
    let telemetry = Telemetry::default();
    telemetry.enable_detailed_timings();
    telemetry.record_timing(TimingStage::FileAncestorPinning, Duration::from_millis(12));
    telemetry.record_timing(TimingStage::MoveAncestorPinning, Duration::from_millis(3));
    telemetry.record_timing(TimingStage::FileAncestorPinning, Duration::from_millis(5));

    assert_eq!(
        telemetry.file_ancestor_pinning(),
        StageTimingSnapshot {
            count: 2,
            total: Duration::from_millis(17),
            max: Duration::from_millis(12),
        }
    );
    assert_eq!(
        telemetry.move_ancestor_pinning(),
        StageTimingSnapshot {
            count: 1,
            total: Duration::from_millis(3),
            max: Duration::from_millis(3),
        }
    );
    assert_eq!(telemetry.timing_snapshot(), TimingSnapshot::default());
}
