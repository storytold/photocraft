//! Layer › New Adjustment Layer lists the reference application's entries in its four groups,
//! and Color and vibrance… makes the Vibrance layer under that name (#17622).

use serde_json::json;

use crate::PhotocraftApp;
use crate::menus::menu_rows;

const SUBMENU: [&str; 2] = ["Layer", "New Adjustment Layer"];

/// An app with a 60 x 40 white document, so the entries that exist are enabled.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    app.sync_views();
    app
}

/// The submenu as the menu bar builds it: `(label, command id, enabled)`, `---` for a separator.
fn entries(app: &PhotocraftApp) -> Vec<(String, String, bool)> {
    menu_rows(app).into_iter().filter(|r| r.path == SUBMENU).map(|r| (r.label.clone(), r.command.id.clone(), r.enabled)).collect()
}

fn undo_label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

fn active_name(app: &PhotocraftApp) -> String {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().name.clone()
}

#[test]
fn the_submenu_has_the_four_measured_groups_with_the_missing_kinds_greyed() {
    let app = app();
    let rows = entries(&app);
    let mut groups: Vec<Vec<&str>> = vec![Vec::new()];
    for (label, ..) in &rows {
        if label == "---" {
            groups.push(Vec::new());
        } else if let Some(last) = groups.last_mut() {
            last.push(label.as_str());
        }
    }
    // Brightness/Contrast… holds Light…'s place until PhotoCraft has a Light kind. Hue Curves… is
    // PhotoCraft's own (#6241), placed right after Hue/Saturation….
    let expected: Vec<Vec<&str>> = vec![
        vec!["Brightness/Contrast…", "Color and vibrance…", "Clarity and dehaze…", "Grain…"],
        vec!["Levels…", "Curves…", "Exposure…"],
        vec!["Hue/Saturation…", "Hue Curves…", "Color Balance…", "Black & White…", "Photo Filter…", "Channel Mixer…", "Color Lookup…", "Selective Color…"],
        vec!["Invert…", "Posterize…", "Threshold…", "Gradient Map…"],
    ];
    assert_eq!(groups, expected);
    assert!(!rows.iter().any(|(label, ..)| label == "Vibrance…"), "Vibrance… is now Color and vibrance…: {rows:?}");

    for (label, id, enabled) in rows.iter().filter(|(label, ..)| label != "---") {
        let missing = matches!(label.as_str(), "Clarity and dehaze…" | "Grain…");
        assert_eq!(*enabled, !missing, "{label} ({id}) is greyed only while its kind does not exist");
        assert_eq!(photocraft_engine::commands::find(id).is_some(), !missing, "{label} ({id})");
    }
}

#[test]
fn color_and_vibrance_makes_a_vibrance_layer_under_the_new_name() {
    let mut app = app();
    let rows = entries(&app);
    let (_, id, _) = rows.iter().find(|(label, ..)| label == "Color and vibrance…").expect("Color and vibrance… is listed");
    assert_eq!(id, "layer.newAdjustmentLayer.vibrance");

    for n in 1..=2 {
        app.run(id, json!({})).unwrap();
        assert_eq!(active_name(&app), format!("Color and vibrance {n}"));
        assert_eq!(undo_label(&app).as_deref(), Some("New Color and vibrance Layer"));
    }
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::Vibrance { .. })), "still the Vibrance kind");
}

/// Neighbours: the other kinds keep their names, Brightness/Contrast still has its command, and
/// Image › Adjustments › Vibrance… keeps its history name (not measured, so unchanged).
#[test]
fn other_kinds_and_image_adjustments_keep_their_names() {
    let mut app = app();
    app.run("layer.newAdjustmentLayer.brightnessContrast", json!({})).unwrap();
    assert_eq!(active_name(&app), "Brightness/Contrast 1");
    assert_eq!(undo_label(&app).as_deref(), Some("New Brightness/Contrast Layer"));
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    assert_eq!(active_name(&app), "Levels 1");

    let mut app = self::app();
    app.run("image.adjustments.vibrance", json!({"vibrance": 20})).unwrap();
    assert_eq!(undo_label(&app).as_deref(), Some("Vibrance"));
    app.run("image.adjustments.brightnessContrast", json!({"brightness": 10})).unwrap();
    assert_eq!(undo_label(&app).as_deref(), Some("Brightness/Contrast"));
}
