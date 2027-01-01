//! Reset Tool keeps each Brush pressure override independently, even across a tool switch (#25429).

use serde_json::json;

#[test]
fn the_pressure_buttons_survive_a_brush_reset_and_switch_but_not_reset_all() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "tools.select.brush", json!({})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "tool.resetAll", json!({"confirmed":true})).unwrap();
    let default_size = app.run("brush.get", json!({})).unwrap()["size"].clone();
    for (size, opacity) in [(true, false), (false, true), (true, true), (false, false)] {
        app.run("tools.setBrush", json!({"brush":{"size":57, "pressureSize":size, "pressureOpacity":opacity}})).unwrap();
        for command in ["tool.reset", "tools.select.eraser", "tools.select.brush"] {
            crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
        }
        let brush = app.run("brush.get", json!({})).unwrap();
        assert_eq!(brush["size"], default_size);
        assert_eq!(brush["pressureSize"], size);
        assert_eq!(brush["pressureOpacity"], opacity);
        crate::menus::invoke(&mut app, &ctx, "tool.resetAll", json!({"confirmed":true})).unwrap();
        let cleared = app.run("brush.get", json!({})).unwrap();
        assert_eq!(cleared["pressureSize"], false);
        assert_eq!(cleared["pressureOpacity"], false);
    }
}
