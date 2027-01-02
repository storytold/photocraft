//! #13271: with Select: All Layers a Path Selection click on a shape layer locked with Lock All is a click on empty
//! canvas, as in the reference application: every layer is deselected and no History step is added. Unlocked shapes and
//! shapes with only Lock Position are still picked, and Select: Active Layers keeps picking a locked selected shape.

use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// A rectangle shape at 100,100–300,200 and one at 400,100–600,200, each locked with `locks`
/// (`null` for none), and a pixel layer "Red" above them, active, with the Path Selection tool.
fn setup(left: serde_json::Value, right: serde_json::Value) -> (Box<PhotocraftApp>, LayerId, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let shape = |app: &mut PhotocraftApp, x: i32, locks: serde_json::Value| {
        app.run("shape.create", json!({"kind": "rect", "rect": [x, 100, 200, 100], "fill": "#2050c0"})).unwrap();
        if !locks.is_null() {
            app.run("layer.lockLayers", locks).unwrap();
        }
        app.session.active().unwrap().active_layer.unwrap()
    };
    let a = shape(&mut app, 100, left);
    let b = shape(&mut app, 400, right);
    let red = LayerId(app.run("layer.new.layer", json!({"name": "Red"})).unwrap()["layer"].as_u64().unwrap());
    app.ui.tool = Tool::PathSelection;
    (app, a, b, red)
}

fn click(app: &mut PhotocraftApp, x: f64, y: f64) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x, y }, Modifiers::NONE);
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn selected(app: &PhotocraftApp) -> Vec<LayerId> {
    app.session.active().unwrap().selected_layers().to_vec()
}

#[test]
fn a_click_on_a_lock_all_shape_deselects_the_layers_like_empty_canvas() {
    let (mut app, locked, _, red) = setup(json!({"all": true}), json!(null));
    // Inside the shape, and on its outline while another layer is selected: the outline of a selected shape is the
    // sides of its scale box, which take the press with this tool also on a locked layer.
    for (active, x) in [(red, 200.0), (locked, 200.0), (red, 100.0)] {
        app.run("layer.select", json!({"layer": active.0})).unwrap();
        let before = steps(&app);
        click(&mut app, x, 150.0);
        assert!(selected(&app).is_empty(), "x {x}, {active:?} active: the click deselects every layer: {:?}", selected(&app));
        assert_eq!(steps(&app), before, "x {x}: no History step");
    }
}

#[test]
fn active_layers_still_picks_a_selected_lock_all_shape() {
    let (mut app, locked, _, red) = setup(json!({"all": true}), json!(null));
    app.ui.tool_options.path_select_all_layers = false;
    app.run("layer.select", json!({"layers": [locked.0, red.0]})).unwrap();
    click(&mut app, 200.0, 150.0);
    assert_eq!(active(&app), locked);
    assert_eq!(selected(&app).len(), 2);
}

#[test]
fn unlocked_and_position_locked_shapes_are_still_picked() {
    let (mut app, open, _, _) = setup(json!(null), json!(null));
    click(&mut app, 200.0, 150.0);
    assert_eq!(active(&app), open);

    let (mut app, _, position, _) = setup(json!({"all": true}), json!({"position": true}));
    click(&mut app, 500.0, 150.0);
    assert_eq!(active(&app), position, "Lock Position alone keeps the pick");
}
