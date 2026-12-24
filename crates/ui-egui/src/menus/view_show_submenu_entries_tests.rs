use serde_json::json;

use super::PhotocraftApp;
use crate::menus::{invoke, menu_rows};

#[test]
fn show_menu_groups_display_overlays_separately_from_extras_options() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let rows: Vec<_> =
        menu_rows(&app).into_iter().filter(|row| row.path == ["View", "Show"]).map(|row| if row.label == "---" { row.label } else { row.command.id }).collect();

    assert_eq!(
        rows,
        [
            "view.show.layerEdges",
            "view.show.selectionEdges",
            "view.show.targetPath",
            "view.show.grid",
            "view.show.guides",
            "view.show.canvasGuides",
            "view.show.artboardGuides",
            "view.show.artboardNames",
            "view.show.count",
            "view.show.smartGuides",
            "view.show.slices",
            "view.show.notes",
            "view.show.patternPreviewTileBounds",
            "---",
            "view.show.mesh",
            "view.show.editPins",
            "---",
            "view.show.all",
            "view.show.none",
            "---",
            "view.show.showExtrasOptions",
        ]
    );
}

#[test]
fn overlays_removed_from_show_remain_available_to_commands() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();

    let defs = crate::shortcut_dispatch::command_rows(&app);
    for (id, label) in [("view.show.pixelGrid", "Pixel Grid"), ("view.show.brushPreview", "Brush Preview")] {
        let def = defs.iter().find(|def| def.command.id == id).unwrap_or_else(|| panic!("{id} should accept a custom shortcut"));
        assert_eq!(def.paths, [vec!["View".to_string(), "Show".to_string(), label.to_string()]]);
        for on in [false, true] {
            invoke(&mut app, &ctx, id, json!({"on": on})).unwrap();
            assert_eq!(crate::view_cmds::checked(&app, id), Some(on));
        }
    }
}
