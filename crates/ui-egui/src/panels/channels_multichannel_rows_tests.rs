//! #19850, the Channels panel half: after Image › Mode › Multichannel every ink row has its eye
//! on and is highlighted, as the colour rows are while the composite is targeted in RGB. Spot
//! channels in RGB, CMYK and Lab documents keep a single highlighted row.

use serde_json::json;

use super::{Row, rows};
use crate::PhotocraftApp;

fn app_with(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "mode": mode})).unwrap();
    app.run("layer.new.layer", json!({"name": "Halves"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app
}

struct RowState {
    name: String,
    visible: bool,
    targeted: bool,
}

fn states(app: &PhotocraftApp) -> Vec<RowState> {
    rows(app).into_iter().map(|row| RowState { name: row.name, visible: row.visible, targeted: row.targeted }).collect()
}

#[test]
fn every_ink_row_is_visible_and_highlighted_after_the_conversion() {
    for (mode, inks) in [("rgb", ["Cyan", "Magenta", "Yellow"].as_slice()), ("cmyk", ["Cyan", "Magenta", "Yellow", "Black"].as_slice())] {
        let app = app_with(mode);
        let shown = states(&app);
        assert_eq!(shown.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), inks, "{mode}: the ink rows, and no composite row");
        for s in &shown {
            assert!(s.visible, "{mode}: {}'s eye is on", s.name);
            assert!(s.targeted, "{mode}: {} is highlighted", s.name);
        }
    }
}

#[test]
fn another_targeted_row_leaves_the_ink_rows_unhighlighted() {
    // An alpha channel behind the inks: targeting it highlights that row alone. Targeting an ink
    // highlights that ink's row alone too; back on the composite, every ink row is highlighted.
    let mut app = app_with("rgb");
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    app.run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    let shown = states(&app);
    assert_eq!(shown.iter().filter(|s| s.targeted).map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Alpha 1"]);

    app.run("channel.target", json!({"channel": "Magenta"})).unwrap();
    let shown = states(&app);
    assert_eq!(shown.iter().filter(|s| s.targeted).map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Magenta"], "only the targeted ink row");

    app.run("channel.target", json!({"channel": "RGB"})).unwrap();
    let shown = states(&app);
    let highlighted: Vec<_> = shown.iter().filter(|s| s.targeted).map(|s| s.name.as_str()).collect();
    assert_eq!(highlighted, ["Cyan", "Magenta", "Yellow"], "back on the composite, every ink row is highlighted");
}

#[test]
fn spot_channels_in_other_documents_keep_a_single_highlighted_row() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "mode": "rgb"})).unwrap();
    app.run("channel.newSpot", json!({"name": "PANTONE 123", "color": "#c8102e"})).unwrap();
    app.run("channel.target", json!({"channel": "PANTONE 123"})).unwrap();
    let highlighted: Vec<_> = rows(&app).into_iter().filter(|row| row.targeted).map(|row| row.key).collect();
    assert_eq!(highlighted, [Row::Alpha(0)], "only the targeted spot row");
    assert_eq!(rows(&app)[0].key, Row::Composite, "the composite row is listed");
}
