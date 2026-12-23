use serde_json::{Value, json};

use super::SavedPrefsExt;

const SECTION: &str = "guidesGridAndSlices";

fn measured_defaults() -> Value {
    json!({
        "guideColor": "#4affff",
        "guideStyle": "lines",
        "artboardGuideColor": "#4a84ff",
        "artboardGuideStyle": "lines",
        "showInactiveArtboardGuides": false,
        "inactiveArtboardGuideColor": "#4a84ff",
        "inactiveArtboardGuideStyle": "dashedLines",
        "smartGuideColor": "#ff4aff",
        "gridColor": "#828282",
        "gridStyle": "lines",
        "gridlineEvery": 2.0,
        "gridUnit": "cm",
        "subdivisions": 4,
        "sliceColor": "#4a84ff",
        "showSliceNumbers": true,
        "pathOptionsColor": "default",
        "pathOptionsWidth": 1.0,
        "controlColor": "default",
        "hoverLineColor": "#4a84ff",
        "hoverLineWidth": 1.0,
        "hoverPanelColor": "#4a84ff"
    })
}

#[test]
fn fresh_guides_grid_and_slices_use_the_measured_defaults() {
    let mut s = crate::session();
    assert_eq!(s.execute("prefs.get", json!({"path": SECTION})).unwrap(), measured_defaults());

    let grid = &s.prefs().guides_grid_and_slices;
    for extent in [800.0, 600.0] {
        let major = grid.major_px(72.0, extent, 72.0);
        // Compare document pixel columns, keeping fractional spacing for the following lines.
        assert_eq!([major, major * 2.0].map(f64::floor), [56.0, 113.0]);
        let minor = major / f64::from(grid.subdivisions);
        assert_eq!([minor, minor * 2.0, minor * 3.0].map(f64::floor), [14.0, 28.0, 42.0]);
    }
}

#[test]
fn saved_guide_choices_survive_loading_until_the_section_is_reset() {
    let saved = json!({
        "gridColor": "#8c8c8c",
        "gridlineEvery": 1.0,
        "gridUnit": "inches",
        "subdivisions": 6,
        "smartGuideColor": "#ff00ff",
        "sliceColor": "#38b5ff",
        "showSliceNumbers": false
    });
    let mut s = crate::session();
    s.load_prefs_json(&json!({"guidesGridAndSlices": saved}).to_string()).unwrap();
    let loaded = s.execute("prefs.get", json!({"path": SECTION})).unwrap();
    for (key, value) in saved.as_object().unwrap() {
        assert_eq!(&loaded[key], value, "stored {key}");
    }

    s.execute("prefs.set", json!({"path": "tools.showTooltips", "value": false})).unwrap();
    s.execute("prefs.reset", json!({"path": SECTION})).unwrap();
    assert_eq!(s.execute("prefs.get", json!({"path": SECTION})).unwrap(), measured_defaults());
    assert_eq!(s.execute("prefs.get", json!({"path": "tools.showTooltips"})).unwrap(), json!(false));
}
