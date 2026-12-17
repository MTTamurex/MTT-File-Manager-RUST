use super::*;
use crate::domain::organizer_rule::OrganizerConflictPolicy;

/// Runs frames until no repaint is pending, as an idle UI would.
fn settle(ctx: &eframe::egui::Context) {
    for _ in 0..4 {
        let _ = ctx.run_ui(Default::default(), |_| {});
    }
    assert!(!ctx.has_requested_repaint());
}

#[test]
fn file_events_reach_the_organizer_without_waking_the_ui() {
    let root = tempfile::tempdir().expect("create test directory");
    let source = root.path().join("source");
    let destination = root.path().join("destination");
    std::fs::create_dir(&source).expect("create source directory");
    std::fs::create_dir(&destination).expect("create destination directory");
    let rule = OrganizerRule::from_persisted_with_policy(
        1,
        source.clone(),
        destination,
        vec!["txt".to_string()],
        true,
        OrganizerConflictPolicy::Ask,
    )
    .expect("create organizer rule");
    let rules = [rule];
    let (watch_sender, watch_events) = std::sync::mpsc::sync_channel(64);
    let mut runtime = WatcherRuntime::new(watch_sender, Arc::new(AtomicBool::new(false)));
    let (event_sender, organizer_events) = std::sync::mpsc::channel();
    let mut reported = HashMap::new();
    let ctx = eframe::egui::Context::default();
    settle(&ctx);

    // A new rule status is shown in the settings, so it wakes the UI.
    reconcile_watcher(
        &rules,
        &HashSet::new(),
        &mut runtime,
        &ctx,
        &event_sender,
        &mut reported,
    );
    assert!(matches!(
        organizer_events.try_recv(),
        Ok(OrganizerEvent::Status {
            status: OrganizerRuleStatus::Active,
            ..
        })
    ));
    assert!(ctx.has_requested_repaint());
    settle(&ctx);

    std::fs::write(source.join("file.txt"), b"content").expect("write source file");
    watch_events
        .recv_timeout(Duration::from_secs(5))
        .expect("watch event")
        .expect("watch event without error");
    // Let the watcher finish the callbacks for the rest of the burst.
    std::thread::sleep(Duration::from_millis(200));
    assert!(!ctx.has_requested_repaint());

    // An unchanged status leaves the UI asleep too.
    reconcile_watcher(
        &rules,
        &HashSet::new(),
        &mut runtime,
        &ctx,
        &event_sender,
        &mut reported,
    );
    assert!(organizer_events.try_recv().is_err());
    assert!(!ctx.has_requested_repaint());
}
