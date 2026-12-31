//! #29381: without the GUI a `.raw` file without a header fails at once, and the error says that
//! its width and height are needed and that `file.openAs` with `"as": "raw"` reads it.

use photocraft_automation::{Headless, files};
use serde_json::json;

fn hint(message: &str) {
    assert!(message.contains("ramp16.raw") && message.contains("width and height"), "{message}");
    assert!(message.contains("file.openAs") && message.contains("\"as\": \"raw\""), "{message}");
}

#[test]
fn opening_a_headerless_raw_names_file_open_as() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ramp16.raw");
    let ramp: Vec<u8> = (0..16u8).map(|i| i * 16).collect();
    std::fs::write(&path, &ramp).unwrap();

    hint(&files::open(&path).err().expect("no document").to_string());
    hint(&files::open_bytes_with_options("ramp16.raw", &ramp, &Default::default()).err().expect("no document").to_string());

    let mut headless = Headless::trusted_local();
    let error = headless.handle("doc.open", json!({"path": path.to_str().unwrap()})).unwrap_err();
    hint(&error.to_string());
    assert!(headless.session.documents().is_empty());
}
