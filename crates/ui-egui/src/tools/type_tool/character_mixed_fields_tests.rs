//! #17900: several type layers with auto leading show (Auto) and a blank family when styles differ.

use craft::text::ui::character::Leading;
use serde_json::json;

use super::character_values;
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200, "background": "white"})).unwrap();
    app
}

fn add_type(app: &mut PhotocraftApp, text: &str, size: f64, bold: bool) -> u64 {
    let style = if bold { "Bold" } else { "Regular" };
    let r = app
        .run(
            "type.create",
            json!({
                "text": text,
                "x": 20, "y": 40,
                "font": "Arial",
                "fontStyle": style,
                "size": size,
            }),
        )
        .unwrap();
    r.get("layer").and_then(|v| v.as_u64()).expect("type layer id")
}

#[test]
fn several_auto_leading_layers_show_auto_and_blank_family() {
    let mut app = app();
    let a = add_type(&mut app, "L", 36.0, false);
    let b = add_type(&mut app, "C", 36.0, true);
    let c = add_type(&mut app, "R", 24.0, false);
    app.run("layer.select", json!({"layers": [a, b, c]})).unwrap();

    let v = character_values(&app);
    assert_eq!(v.leading, Some(Leading::Auto), "all-auto leading stays Auto across sizes");
    assert_eq!(v.family, None, "mixed styles blank the family");
    assert_eq!(v.style, None, "Regular and Bold mix");
    assert_eq!(v.size, None, "36 and 24 mix");
}

#[test]
fn one_layer_keeps_today_display() {
    let mut app = app();
    let id = add_type(&mut app, "Only", 36.0, false);
    app.run("layer.select", json!({"layers": [id]})).unwrap();
    let v = character_values(&app);
    assert_eq!(v.leading, Some(Leading::Auto));
    assert_eq!(v.family.as_deref(), Some("Arial"));
    assert!(v.size.is_some_and(|s| (s - 36.0).abs() < 0.01));
}
