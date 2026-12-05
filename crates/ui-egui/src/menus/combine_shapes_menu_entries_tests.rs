//! Layer › Combine Shapes: four combine entries only; Merge Shape Components lives in Path Operations (#18284).

use super::*;

/// The Layer › Combine Shapes entries as the menu bar shows them, `---` for a separator.
fn combine_shapes_entries() -> Vec<(String, String)> {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    menu_rows(&app)
        .into_iter()
        .filter(|r| r.path == ["Layer", "Combine Shapes"])
        .map(|r| if r.label == "---" { ("---".to_string(), "---".to_string()) } else { (r.command.id.clone(), r.label.clone()) })
        .collect()
}

#[test]
fn combine_shapes_menu_has_only_the_four_combine_entries() {
    let got = combine_shapes_entries();
    let expected: &[(&str, &str)] = &[
        ("layer.combineShapes.unite", "Unite Shapes"),
        ("layer.combineShapes.subtractFrontShape", "Subtract Front Shape"),
        ("layer.combineShapes.intersectShapeAreas", "Unite Shapes at Overlap"),
        ("layer.combineShapes.excludeOverlappingShapes", "Subtract Shapes at Overlap"),
    ];
    let pairs: Vec<(&str, &str)> = got.iter().map(|(id, label)| (id.as_str(), label.as_str())).collect();
    assert_eq!(pairs, expected);
    assert!(
        crate::menu_catalog::CATALOG.iter().filter(|(path, _, _, _)| *path == ["Layer", "Combine Shapes"]).all(|(_, _, shortcut, _)| shortcut.is_none()),
        "no Combine Shapes catalogue entry carries a shortcut"
    );
    assert!(
        !got.iter().any(|(id, label)| id == "layer.combineShapes.mergeShapeComponents" || label == "Merge Shape Components"),
        "Merge Shape Components stays out of Layer › Combine Shapes: {got:?}"
    );
}

#[test]
fn merge_shape_components_command_stays_registered() {
    assert!(
        photocraft_engine::commands::find("layer.combineShapes.mergeShapeComponents").is_some(),
        "the command stays registered for CLI, automation and Path Operations"
    );
}
