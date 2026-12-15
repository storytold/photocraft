use photocraft_engine::prefs::{Performance, Preferences};
use serde_json::json;

#[test]
fn old_preferences_keep_their_absolute_limit() {
    let p: Performance = serde_json::from_value(json!({"memoryUsageMb": 2048})).unwrap();
    assert_eq!(p.memory_usage_percent, None);
    assert_eq!(p.memory_usage_mb, 2048);
    assert!(!p.memory_usage_auto, "a file saved before Auto keeps its limits as caps");
    assert!(Performance::default().memory_usage_auto);
    assert_eq!(Performance::default().memory_usage_percent, Some(70));
}

/// A file from before Auto keeps its limits as caps even when another of its values is bad and the file is read
/// leniently, starting from a new install's preferences (which have Auto on).
#[test]
fn old_preferences_keep_their_absolute_limit_when_read_leniently() {
    let file = json!({"version": 2, "performance": {"memoryUsageMb": 2048, "memoryUsagePercent": null, "useGpu": "bad"}});
    let (saved, invalid) = photocraft_engine::prefs::parse_prefs_json(&file.to_string()).unwrap();
    assert!(!invalid.is_empty(), "the bad value is reported");
    assert_eq!(saved.prefs.performance.memory_usage_mb, 2048);
    assert!(!saved.prefs.performance.memory_usage_auto, "the old limit stays a cap");
}

/// The same for a `config.toml` from before Auto, which the settings store reads.
#[test]
fn an_old_settings_file_keeps_its_absolute_limit_when_read_leniently() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config.toml"), "schema_version = 2\n[performance]\nmemoryUsageMb = 2048\nuseGpu = \"bad\"\n").unwrap();
    let saved = photocraft_engine::prefs::read_saved(Some(dir.path()));
    assert_eq!(saved.prefs.performance.memory_usage_mb, 2048);
    assert!(!saved.prefs.performance.memory_usage_auto, "the old limit stays a cap");
}

#[test]
fn memory_preferences_validate_and_can_restore_absolute_mode() {
    let mut p = Preferences::default();
    assert!(p.set("performance.memoryUsagePercent", json!(96)).is_err());
    assert!(p.set("performance.memoryUsagePercent", json!(0)).is_err());
    assert!(p.set("performance.gpuMemoryMb", json!(-1)).is_err());
    p.set("performance.memoryUsagePercent", json!(75)).unwrap();
    assert_eq!(p.performance.memory_usage_percent, Some(75));
    p.set("performance.memoryUsagePercent", json!(null)).unwrap();
    assert_eq!(p.performance.memory_usage_percent, None);
    p.set("performance.gpuMemoryMb", json!(512)).unwrap();
    assert_eq!(p.performance.gpu_memory_mb, 512);
    // Main's GPU budget: 0 selects the automatic limit.
    p.set("performance.gpuMemoryMb", json!(0)).unwrap();
    assert_eq!(p.performance.gpu_memory_mb, 0);
}
