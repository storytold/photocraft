//! #18436: with Use Legacy Channel Shortcuts on, the Channels panel's key column shows the legacy keys of the
//! document's mode; with it off the panel numbers the rows itself.

use serde_json::json;

use super::{legacy_shortcut_labels, rows};
use crate::PhotocraftApp;

/// The key each row shows, as the text after the modifier (`~`, `1`, …), for a `mode` document with one alpha channel.
fn keys(mode: &str, on: bool) -> Option<Vec<(String, Option<String>)>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 20, "height": 10, "mode": mode})).unwrap();
    app.run("channel.new", json!({})).unwrap();
    app.session.prefs.edit(|p| p.use_legacy_channel_shortcuts = on);
    let rows = rows(&app);
    let labels = legacy_shortcut_labels(&app, &rows)?;
    let key = |label: Option<String>| label.and_then(|text| text.chars().last()).map(String::from);
    Some(rows.into_iter().zip(labels).map(|(row, label)| (row.name, key(label))).collect())
}

/// A mode's rows: each name with the key it shows.
type Column = &'static [(&'static str, Option<&'static str>)];

fn shown(pairs: Column) -> Vec<(String, Option<String>)> {
    pairs.iter().map(|(name, key)| (name.to_string(), key.map(String::from))).collect()
}

#[test]
fn the_key_column_shows_the_legacy_keys_of_each_mode() {
    let cases: [(&str, Column); 4] = [
        ("rgb", &[("RGB", Some("~")), ("Red", Some("1")), ("Green", Some("2")), ("Blue", Some("3")), ("Alpha 1", Some("4"))]),
        ("cmyk", &[("CMYK", Some("~")), ("Cyan", Some("1")), ("Magenta", Some("2")), ("Yellow", Some("3")), ("Black", Some("4")), ("Alpha 1", Some("5"))]),
        ("lab", &[("Lab", Some("~")), ("Lightness", Some("1")), ("a", Some("2")), ("b", Some("3")), ("Alpha 1", Some("4"))]),
        ("grayscale", &[("Gray", Some("1")), ("Alpha 1", Some("2"))]),
    ];
    for (mode, want) in cases {
        assert_eq!(keys(mode, true), Some(shown(want)), "{mode}");
    }
}

#[test]
fn with_the_box_off_the_panel_numbers_the_rows_itself() {
    for mode in ["rgb", "cmyk", "lab", "grayscale"] {
        assert_eq!(keys(mode, false), None, "{mode}");
    }
}

/// #18436: a channel load by key that leaves nothing more than half selected warns once the step is recorded; one
/// that selects fully doesn't.
#[test]
fn a_load_by_key_with_nothing_over_half_selected_warns() {
    for (fill, warns) in [(0.0, true), (1.0, false)] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
        app.run("channel.new", json!({})).unwrap();
        app.session
            .edit("Fixture", |doc, _| {
                doc.channels[0].surface.fill_rect(photocraft_geom::Rect::new(0, 0, 20, 10), &[fill]);
                Ok(())
            })
            .unwrap();
        // ⌥⌘4 with the box on: Alpha 1 of an RGB document.
        app.run("channel.load.slot6", json!({})).unwrap();
        let ctx = crate::canvas::testing::ctx(&app);
        while app.session.has_jobs() {
            crate::jobs_ui::tick(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Load Selection"), "fill {fill}");
        assert_eq!(!crate::dialogs::alerts::alerts(&app).is_empty(), warns, "fill {fill}");
    }
}
