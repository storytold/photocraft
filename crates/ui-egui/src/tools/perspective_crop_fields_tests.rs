//! The engine's resolution limit for Perspective Crop: up to 29999.999 ppi commits, more is refused.

use serde_json::json;

#[test]
fn the_crop_accepts_up_to_29999_999_ppi() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 20, "height": 15})).unwrap();
    let mut crop = |resolution: f64| {
        let corners = [[1.0, 1.0], [19.0, 1.0], [19.0, 14.0], [1.0, 14.0]];
        session.execute("image.perspectiveCrop", json!({"corners": corners, "resolution": resolution})).map_err(|e| e.to_string())
    };
    let err = crop(30_000.0).unwrap_err();
    assert!(err.contains("29999.999"), "{err}");
    assert!(crop(29_999.999).is_ok());
}
