//! File > New and scripted creation share one newest-first Recent list (#31071).

use photocraft_engine::Session;
use serde_json::json;

#[test]
fn successful_creations_record_their_settings_once_and_keep_the_last_units() {
    let mut s = Session::new();
    let prior = json!({"width": 8, "height": 9, "unit": "mm", "resolutionUnit": "cm"});
    s.execute("document.recent.add", json!({"settings": prior})).unwrap();
    let params = json!({"width": 640.3, "height": 480, "resolution": 150, "mode": "grayscale", "depth": 16, "background": "transparent"});
    s.execute("file.new", params).unwrap();
    let recent = s.execute("document.recent.list", json!({})).unwrap();
    let entries = recent["recent"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1]["width"], 8);
    assert_eq!(
        entries[0],
        json!({"width": 640, "height": 480, "resolution": 150.0, "mode": "gray", "depth": 16, "background": "transparent",
            "unit": "mm", "resolutionUnit": "cm"})
    );
    assert!(s.execute("file.new", json!({"width": 0})).is_err());
    assert_eq!(s.execute("document.recent.list", json!({})).unwrap(), recent);
}

#[test]
fn repeated_creations_keep_separate_cards_up_to_twenty() {
    let mut s = Session::new();
    for _ in 0..21 {
        s.execute("file.new", json!({"width": 8, "height": 9, "mode": "bitmap"})).unwrap();
    }
    let recent = s.execute("document.recent.list", json!({})).unwrap();
    let entries = recent["recent"].as_array().unwrap();
    assert_eq!(entries.len(), 20);
    assert!(entries.iter().all(|card| card["depth"] == 1 && card["unit"] == "px"));
}

#[test]
fn display_units_given_to_file_new_are_recorded_and_checked() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 8, "height": 9, "unit": "mm", "resolutionUnit": "cm"})).unwrap();
    // A later creation without units inherits the newest card's, and one with its own overrides only that field.
    s.execute("file.new", json!({"width": 6, "height": 7})).unwrap();
    s.execute("file.new", json!({"width": 4, "height": 5, "unit": "pt"})).unwrap();
    let recent = s.execute("document.recent.list", json!({})).unwrap();
    let units: Vec<_> = recent["recent"].as_array().unwrap().iter().map(|c| (c["unit"].clone(), c["resolutionUnit"].clone())).collect();
    assert_eq!(units, [(json!("pt"), json!("cm")), (json!("mm"), json!("cm")), (json!("mm"), json!("cm"))]);
    for bad in [json!({"unit": "furlong"}), json!({"unit": 3}), json!({"resolutionUnit": "mm"})] {
        assert!(s.execute("file.new", bad).is_err());
    }
    assert_eq!(s.execute("document.recent.list", json!({})).unwrap(), recent, "a refused creation leaves Recent alone");
}
