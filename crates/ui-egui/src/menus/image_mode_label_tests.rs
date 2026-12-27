//! #30419: an Image › Mode entry shows "…" exactly when choosing it opens a dialog in the current document.

use super::*;
use serde_json::json;

fn app(mode: &str, depth: u32) -> Box<crate::PhotocraftApp> {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth})).unwrap();
    app
}

/// The labels of every Image › Mode row, by command id.
fn labels(app: &crate::PhotocraftApp) -> Vec<(String, String)> {
    menu_rows(app)
        .into_iter()
        .filter(|r| r.command.id.starts_with("image.mode."))
        .map(|r| (r.command.id.rsplit('.').next().unwrap_or_default().to_string(), r.label))
        .collect()
}

/// The ids of the Image › Mode rows that read with an ellipsis.
fn dotted(app: &crate::PhotocraftApp) -> Vec<String> {
    labels(app).into_iter().filter(|(_, label)| label.ends_with('…')).map(|(id, _)| id).collect()
}

#[test]
fn rgb_8_has_it_on_indexed_color_and_color_table_only() {
    assert_eq!(dotted(&app("rgb", 8)), ["indexedColor", "colorTable"]);
}

#[test]
fn flat_grayscale_8_has_it_on_bitmap_duotone_and_color_table_but_not_indexed_color() {
    // Indexed Color still opens its dialog from a flat Grayscale 8 document at this head, so it keeps the ellipsis
    // too; the change that converts it at once should drop it from this list.
    assert_eq!(dotted(&app("gray", 8)), ["bitmap", "duotone", "indexedColor", "colorTable"]);
}

#[test]
fn layered_grayscale_8_still_opens_the_indexed_dialog_so_it_keeps_the_ellipsis() {
    let mut app = app("gray", 8);
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(dotted(&app), ["bitmap", "duotone", "indexedColor", "colorTable"]);
}

#[test]
fn duotone_has_it_on_bitmap_duotone_and_color_table() {
    let mut app = app("gray", 8);
    app.run("image.mode.duotone", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.mode, photocraft_doc::ColorMode::Duotone);
    assert_eq!(dotted(&app), ["bitmap", "duotone", "colorTable"]);
}

#[test]
fn states_that_were_not_measured_and_the_32_bit_entries_keep_their_plain_labels() {
    for (mode, depth) in [("rgb", 16), ("rgb", 32), ("gray", 16), ("gray", 32)] {
        assert_eq!(dotted(&app(mode, depth)), ["colorTable"], "{mode} {depth}");
    }
}

#[test]
fn the_label_is_plain_with_no_document_and_history_names_stay_without_it() {
    let empty = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert_eq!(dotted(&empty), ["colorTable"]);
    // The step an ellipsis entry records is named without it.
    let mut app = app("gray", 8);
    app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    assert_eq!(app.session.active().unwrap().history.current_label(), "Bitmap");
}
