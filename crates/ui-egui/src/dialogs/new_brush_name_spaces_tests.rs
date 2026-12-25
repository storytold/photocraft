//! #28232: the New Brush dialog stores a name with the spaces typed around it, and the preset commands find it by it.

use photocraft_engine::Session;
use serde_json::json;

use super::brush_preset_dialog;
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::set;

#[test]
fn a_name_keeps_its_outer_spaces_and_addresses_its_preset() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    // The same name without the spaces is another preset, which none of the commands below may touch.
    app.run("brush.presets.save", json!({"name": "pad"})).unwrap();
    let id = brush_preset_dialog::open(&mut app, None);
    set(&mut app, id, "name", json!("   ")).unwrap();
    assert!(super::confirm(&mut app, &ctx, id).is_err(), "only spaces are no name");
    set(&mut app, id, "name", json!("  pad  ")).unwrap();
    super::confirm(&mut app, &ctx, id).unwrap();
    let names = |app: &PhotocraftApp| -> Vec<String> { app.session.tools.presets.iter().map(|p| p.name.clone()).filter(|n| n.contains("pad")).collect() };
    assert_eq!(names(&app), ["pad", "  pad  "]);

    let current = |app: &PhotocraftApp| app.session.tools.current_preset.clone();
    for pick in [("tools.setBrush", "preset"), ("brush.presets.setCurrent", "name")] {
        app.run("tools.setBrush", json!({"preset": "pad"})).unwrap();
        app.run(pick.0, json!({(pick.1): "  pad  "})).unwrap();
        assert_eq!(current(&app).as_deref(), Some("  pad  "), "{pick:?}");
    }
    let updated = app.run("brush.presets.update", json!({"name": "  pad  "})).unwrap();
    assert_eq!(updated["name"], "  pad  ");
    app.run("brush.presets.rename", json!({"name": "  pad  ", "newName": "padded"})).unwrap();
    assert_eq!(names(&app), ["pad", "padded"]);
    app.run("brush.presets.save", json!({"name": "  pad  "})).unwrap();
    app.run("brush.presets.delete", json!({"name": "  pad  "})).unwrap();
    assert_eq!(names(&app), ["pad", "padded"]);
}
