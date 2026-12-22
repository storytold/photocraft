//! #27848: the status bar's Document Profile for Lab and Bitmap documents without an embedded profile.

use serde_json::json;

use super::chrome_ui::status_values;
use crate::PhotocraftApp;

#[test]
fn document_profile_names_untagged_lab_and_bitmap_documents() {
    for (mode, depth, expected) in [
        ("lab", 8, "Lab Color (8bpc)"),
        ("lab", 16, "Lab Color (16bpc)"),
        ("bitmap", 1, "Untagged Bitmap"),
        ("rgb", 8, "Untagged RGB (8bpc)"),
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 40, "height": 30, "mode": mode, "depth": depth, "profile": "none"})).unwrap();
        assert!(app.session.active().is_some_and(|state| state.doc.icc_profile.is_none()), "{mode} opens untagged");
        assert_eq!(status_values(&app).document_profile.as_deref(), Some(expected), "{mode} at {depth} bits");
    }
}
