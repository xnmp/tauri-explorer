//! A panic the shell contains (a codec failing on untrusted input) is
//! that picture's failure, not a crash: the hook writes no report for it.
//! Every other panic, on any thread, still writes one. Its own test
//! binary, since the hook is process-wide.

use explorer_gpui::model::crash;

/// The reports published in `dir` (each also leaves its name's claim).
fn reports(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |d| {
        d.flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "txt"))
            .count()
    })
}

#[test]
fn a_contained_panic_writes_no_report_and_any_other_does() {
    let dir = tempfile::tempdir().unwrap();
    crash::install_panic_hook(dir.path().to_path_buf());

    assert_eq!(crash::contained(|| 7), Some(7));
    assert_eq!(crash::contained(|| -> u8 { panic!("a codec bug") }), None);
    let nested = crash::contained(|| crash::contained(|| -> u8 { panic!("inner") }));
    assert_eq!(nested, Some(None));
    assert_eq!(reports(dir.path()), 0, "contained panics write nothing");

    // The scope ends with the call: a later panic on this thread reports.
    let caught = std::panic::catch_unwind(|| panic!("a shell bug"));
    assert!(caught.is_err());
    assert_eq!(reports(dir.path()), 1);
    // A contained call does not cover other threads.
    crash::contained(|| {
        let other = std::thread::spawn(|| panic!("another thread's bug")).join();
        assert!(other.is_err());
    });
    assert_eq!(reports(dir.path()), 2);
}
