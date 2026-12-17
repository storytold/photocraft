//! A test app's setup opens a real scratch file. On a slow runner the folder answers after the
//! production 2 s wait; with the longer setup wait, spilling must not be paused.

use std::path::Path;
use std::time::{Duration, Instant};

use photocraft_raster::spill;

fn slow(dir: &Path) {
    if dir.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("photocraft-slowsetup")) {
        std::thread::sleep(Duration::from_secs(3));
    }
}

#[test]
fn setup_wait_lets_a_slow_folder_answer_without_pausing_spilling() {
    let _scratch = crate::lock(&crate::SCRATCH);
    let dir = std::env::temp_dir().join(format!("photocraft-slowsetup-{}", std::process::id()));
    spill::set_query_hook_for_tests(Some(slow));
    spill::use_test_setup_wait(true);
    let result = spill::configure(Some(&dir), 1 << 20);
    let paused = spill::paused();
    spill::use_test_setup_wait(false);
    spill::set_query_hook_for_tests(None);
    let _ = spill::configure(None, 0);
    let start = Instant::now();
    while spill::query_threads_for_tests() > 0 && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(result.is_ok(), "{result:?}");
    assert!(!paused, "a folder that answers in 3 s paused spilling during test setup");
}
