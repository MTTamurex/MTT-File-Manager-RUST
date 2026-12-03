use super::*;

#[test]
fn font_changes_clear_both_width_and_truncation_caches() {
    FONT_WIDTH_CACHE.with(|cache| cache.borrow_mut().put(1, 42.0));
    TRUNCATION_CACHE.with(|cache| cache.borrow_mut().put(1, "Sample…".into()));
    clear_font_metrics_cache();
    FONT_WIDTH_CACHE.with(|cache| assert!(cache.borrow().is_empty()));
    TRUNCATION_CACHE.with(|cache| assert!(cache.borrow().is_empty()));
}

#[test]
fn middle_ellipsis_keeps_both_ends() {
    assert_eq!(super::middle_split(5), (3, 2));
    assert_eq!(super::middle_split(4), (2, 2));
    assert_eq!(super::middle_split(0), (0, 0));
}

#[test]
fn longest_fit_finds_the_largest_count_that_fits() {
    assert_eq!(super::longest_fit(10, |count| count <= 7), 7);
    assert_eq!(super::longest_fit(10, |count| count == 0), 0);
    assert_eq!(super::longest_fit(10, |_| true), 10);
}
