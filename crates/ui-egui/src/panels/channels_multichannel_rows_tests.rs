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
fn targeting_one_ink_highlights_only_that_ink_and_hides_the_others() {
    // An alpha channel behind the inks: targeting it highlights that row alone; targeting an ink
    // highlights that ink alone, and the other inks' eyes go off.
    let mut app = app_with("rgb");
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    app.run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    let shown = states(&app);
    assert_eq!(shown.iter().filter(|s| s.targeted).map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Alpha 1"]);

    app.run("channel.target", json!({"channel": "Magenta"})).unwrap();
    let shown = states(&app);
    let highlighted: Vec<_> = shown.iter().filter(|s| s.targeted).map(|s| s.name.as_str()).collect();
    assert_eq!(highlighted, ["Magenta"], "only the targeted ink is highlighted");
    let visible: Vec<_> = shown.iter().filter(|s| s.visible).map(|s| s.name.as_str()).collect();
    assert_eq!(visible, ["Magenta"], "only the targeted ink is visible");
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

#[test]
fn entering_quick_mask_does_not_highlight_the_inks() {
    // Quick Mask moves the target to the composite while every ink was targeted: the Quick Mask row is the target, not the inks.
    let mut app = app_with("rgb");
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let highlighted: Vec<_> = states(&app).into_iter().filter(|s| s.targeted).map(|s| s.name).collect();
    assert_eq!(highlighted, ["Quick Mask"]);
}
