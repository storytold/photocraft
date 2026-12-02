//! #17537: Indexed Color Classic gradient Mode list reads Threshold; only Threshold and Dissolve stay enabled.

use photocraft_doc::BlendMode;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;
use super::mode_entries;

fn app(indexed: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    if indexed {
        app.run("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    }
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = true;
    app
}

fn labels(app: &PhotocraftApp) -> Vec<(Option<BlendMode>, String, bool)> {
    mode_entries(app)
        .iter()
        .filter_map(|e| e.value().copied().map(|v| (v, e.label().as_str().to_string(), e.is_enabled())))
        .collect()
}

#[test]
fn indexed_classic_gradient_names_normal_threshold_and_greys_the_rest() {
    let app = app(true);
    let rows = labels(&app);
    let normal = rows.iter().find(|(v, _, _)| *v == Some(BlendMode::Normal)).expect("Normal/Threshold row");
    assert_eq!(normal.1, "Threshold");
    assert!(normal.2, "Threshold stays enabled");
    let dissolve = rows.iter().find(|(v, _, _)| *v == Some(BlendMode::Dissolve)).expect("Dissolve");
    assert!(dissolve.2, "Dissolve stays enabled");
    for (v, name, on) in &rows {
        if matches!(v, Some(BlendMode::Normal) | Some(BlendMode::Dissolve)) {
            continue;
        }
        assert!(!on, "{name:?} ({v:?}) should be greyed in Indexed Color");
    }
}

#[test]
fn rgb_classic_gradient_keeps_normal_label_and_enabled_modes() {
    let app = app(false);
    let rows = labels(&app);
    let normal = rows.iter().find(|(v, _, _)| *v == Some(BlendMode::Normal)).expect("Normal");
    assert_eq!(normal.1, "Normal");
    assert!(normal.2);
    let multiply = rows.iter().find(|(v, _, _)| *v == Some(BlendMode::Multiply)).expect("Multiply");
    assert!(multiply.2, "RGB keeps Multiply enabled");
}
