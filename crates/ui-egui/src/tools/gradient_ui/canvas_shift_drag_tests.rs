//! #17500: a Shift-drag that starts on a live gradient's start or end handle, its line or a colour stop does not snap
//! the handle to 45°: it adds a new Gradient Fill layer above, along the drag from the press to the pointer, as one
//! "New Gradient Fill Layer" state, and leaves the original layer as it was. A Shift-drag that changes nothing records
//! nothing, and Shift on empty canvas keeps today's behaviour. Measured in the reference application's test document at
//! 100 % zoom: 800 × 600, the line from (100, 300) to (700, 300); the end dragged with Shift to (613, 391).

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{frame, move_to, press, release, window};
use crate::state::Tool;
use photocraft_doc::LayerId;
use photocraft_engine::gradient_fill_cmds as cmds;

/// The reference's document at 100 % zoom with its Gradient Fill layer drawn from (100, 300) to (700, 300), and a
/// third colour stop at 50 %.
fn reference_document() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    window(&mut app, egui::vec2(1600.0, 1100.0));
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("view.actualPixels", json!({})).unwrap();
    app.ui.tool = Tool::Gradient;
    press(&mut app, [100.0, 300.0], Modifiers::NONE);
    release(&mut app, [700.0, 300.0], Modifiers::NONE);
    let layer = app.session.active().unwrap().active_layer.expect("the fill layer is active");
    let black = [0.0, 0.0, 0.0, 1.0];
    app.run(cmds::SET, json!({"layer": layer.0, "stops": [[0.0, black], [0.5, black], [1.0, [1.0, 1.0, 1.0, 1.0]]]})).unwrap();
    past_double_click(&mut app);
    (app, layer)
}

fn get(app: &mut PhotocraftApp, layer: LayerId) -> Value {
    app.run(cmds::GET, json!({"layer": layer.0})).unwrap()
}

fn layers(app: &PhotocraftApp) -> Vec<LayerId> {
    app.session.active().unwrap().doc.layers.iter().map(|l| l.id).collect()
}

fn states(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

fn past_double_click(app: &mut PhotocraftApp) {
    for _ in 0..60 {
        frame(app);
    }
}

/// A drag from `from` to `to` with Shift held throughout, through a point on the way.
fn shift_drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    press(app, from, Modifiers::SHIFT);
    move_to(app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], Modifiers::SHIFT);
    move_to(app, to, Modifiers::SHIFT);
    release(app, to, Modifiers::SHIFT);
    past_double_click(app);
}

fn point(v: &Value) -> [f64; 2] {
    [v[0].as_f64().unwrap(), v[1].as_f64().unwrap()]
}

#[test]
fn a_shift_drag_from_a_handle_the_line_or_a_stop_adds_a_new_fill_layer_along_the_drag() {
    // The end, the start, the line clear of the stops and midpoints (35 %) and the stop at 50 %.
    for from in [[700.0, 300.0], [100.0, 300.0], [310.0, 300.0], [400.0, 300.0]] {
        let (mut app, layer) = reference_document();
        let (original, before, count) = (get(&mut app, layer), layers(&app), states(&app));
        let to = [from[0] - 87.0, from[1] + 91.0];
        shift_drag(&mut app, from, to);
        let after = layers(&app);
        assert_eq!(after.len(), before.len() + 1, "from {from:?}: one layer added");
        let added = app.session.active().unwrap().active_layer.expect("the new layer is active");
        assert!(!before.contains(&added), "from {from:?}: the new layer is the active one");
        let index = |id: LayerId| after.iter().position(|l| *l == id).unwrap();
        assert!(index(added) > index(layer), "from {from:?}: the new layer is above the original");
        assert_eq!(get(&mut app, layer), original, "from {from:?}: the original layer is unchanged");
        let new = get(&mut app, added);
        for (key, expected) in [("from", from), ("to", to)] {
            let at = point(&new[key]);
            assert!((at[0] - expected[0]).abs() < 0.5 && (at[1] - expected[1]).abs() < 0.5, "from {from:?}: {key} {at:?}, not snapped");
        }
        assert_eq!(states(&app), count + 1, "from {from:?}: one History state");
        assert_eq!(label(&app).as_deref(), Some("New Gradient Fill Layer"), "from {from:?}");
    }
}

#[test]
fn a_shift_drag_that_changes_nothing_records_nothing() {
    let (mut app, layer) = reference_document();
    let (original, before, count) = (get(&mut app, layer), layers(&app), states(&app));
    // A Shift-click on the line, and a Shift-drag from the end that comes back to its press point.
    press(&mut app, [310.0, 300.0], Modifiers::SHIFT);
    release(&mut app, [310.0, 300.0], Modifiers::SHIFT);
    past_double_click(&mut app);
    press(&mut app, [700.0, 300.0], Modifiers::SHIFT);
    move_to(&mut app, [650.0, 350.0], Modifiers::SHIFT);
    move_to(&mut app, [700.0, 300.0], Modifiers::SHIFT);
    release(&mut app, [700.0, 300.0], Modifiers::SHIFT);
    past_double_click(&mut app);
    assert_eq!(layers(&app), before, "no layer added");
    assert_eq!(get(&mut app, layer), original, "the gradient is as it was");
    assert_eq!(states(&app), count, "no History state");
}

#[test]
fn a_shift_drag_on_empty_canvas_still_redraws_the_gradient_snapped_to_45_degrees() {
    let (mut app, layer) = reference_document();
    let before = layers(&app);
    shift_drag(&mut app, [300.0, 450.0], [390.0, 530.0]);
    assert_eq!(layers(&app), before, "no layer added");
    let g = get(&mut app, layer);
    let (from, to) = (point(&g["from"]), point(&g["to"]));
    assert!((from[0] - 300.0).abs() < 0.5 && (from[1] - 450.0).abs() < 0.5, "the line starts at the press: {from:?}");
    assert!(((to[0] - from[0]).abs() - (to[1] - from[1]).abs()).abs() < 0.5, "the end snaps to 45°: {from:?} {to:?}");
    assert_eq!(label(&app).as_deref(), Some("Redraw gradient"));
}
