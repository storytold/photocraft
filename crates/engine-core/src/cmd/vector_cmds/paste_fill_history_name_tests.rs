//! #27738: Paste Fill on a shape layer adds one History step named "Set Shape Layer Fill", as the reference application
//! names it. The menu entry and command keep "Paste Fill" (`path.style.pasteFill`), the pasted fill is unchanged and one
//! undo restores the old fill. Paste Complete Stroke keeps its name.

use serde_json::json;

use super::*;

/// 800 x 600 px, RGB 8 bit, with a black Shape 1 and a blue Shape 2 (active), each one filled rectangle.
fn session() -> (Session, u64, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "mode": "rgb", "depth": 8})).unwrap();
    let mut create =
        |rect: [i32; 4], fill: &str| s.execute("shape.create", json!({"kind": "rect", "rect": rect, "fill": fill})).unwrap()["layer"].as_u64().unwrap();
    let black = create([100, 100, 200, 150], "#000000");
    let blue = create([400, 300, 200, 150], "#0000ff");
    (s, black, blue)
}

fn fill(s: &Session, id: u64) -> Option<photocraft_doc::Fill> {
    let LayerContent::Shape(sh) = &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("expected a shape layer") };
    sh.fill.clone()
}

fn history(s: &Session) -> (usize, Option<String>) {
    let history = &s.active().unwrap().history;
    (history.past_len(), history.undo_label().map(String::from))
}

#[test]
fn paste_fill_is_one_step_named_set_shape_layer_fill() {
    let (mut s, black, blue) = session();
    s.execute("path.style.copyFill", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": black})).unwrap();
    let before = fill(&s, black);
    let (steps, _) = history(&s);
    s.execute("path.style.pasteFill", json!({})).unwrap();
    assert_eq!(history(&s), (steps + 1, Some("Set Shape Layer Fill".to_owned())));
    assert_eq!(fill(&s, black), fill(&s, blue), "Shape 1 takes Shape 2's blue fill");
    assert!(s.undo());
    assert_eq!(fill(&s, black), before, "one undo restores the old fill");
}

#[test]
fn the_menu_keeps_paste_fill_and_paste_complete_stroke_keeps_its_name() {
    let spec = super::specs().into_iter().find(|c| c.id == "path.style.pasteFill").expect("path.style.pasteFill");
    assert_eq!(spec.label, "Paste Fill");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 160})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000", "stroke": {"width": 3, "color": "#0000ff"}})).unwrap();
    s.execute("path.style.copyStroke", json!({})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [80, 80, 40, 40], "fill": "#00ff00"})).unwrap();
    s.execute("path.style.pasteStroke", json!({})).unwrap();
    assert_eq!(history(&s).1.as_deref(), Some("Paste Complete Stroke"));
}
