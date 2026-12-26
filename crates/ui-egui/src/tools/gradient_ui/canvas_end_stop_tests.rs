//! #17499: a click on the start of a live gradient selects its 0 % colour stop, on the end its 100 % stop, on the
//! canvas and in Properties; Delete or Backspace then deletes the Gradient Fill layer as one "Delete Layer" state, which
//! undo brings back. Delete with a middle stop selected still removes that stop, and a drag of an end still moves it.
//! Measured in the reference application's test document at 100 % zoom: 800 × 600, the line from (100, 300) to
//! (700, 300).

use egui::{Key, Modifiers};
use serde_json::{Value, json};

use super::selected_stop;
use crate::PhotocraftApp;
use crate::canvas::testing::{frame, key, move_to, press, release, window};
use crate::state::Tool;
use craft::color_ui::ui::gradient::StopRef;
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

fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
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

fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    press(app, at, Modifiers::NONE);
    release(app, at, Modifiers::NONE);
    past_double_click(app);
}

#[test]
fn a_click_on_an_end_selects_its_stop_and_delete_then_deletes_the_layer() {
    for (end, stop, pressed) in [([100.0, 300.0], 0, Key::Delete), ([700.0, 300.0], 2, Key::Backspace)] {
        let (mut app, layer) = reference_document();
        let (before, count) = (layers(&app), states(&app));
        click(&mut app, end);
        assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(stop)), "a click on {end:?} selects the stop there");
        assert_eq!(states(&app), count, "the click records nothing");
        key(&mut app, pressed, Modifiers::NONE);
        assert!(!layers(&app).contains(&layer), "{pressed:?} with the end's stop selected deletes the layer");
        assert_eq!(states(&app), count + 1, "{pressed:?}: one History state");
        assert_eq!(label(&app).as_deref(), Some("Delete Layer"));
        app.run("history.undo", json!({})).unwrap();
        assert_eq!(layers(&app), before, "undo brings the layer back");
    }
}

/// #30489: Lock All keeps the layer, and the key says nothing.
#[test]
fn delete_with_an_end_stop_selected_is_quiet_on_a_lock_all_layer() {
    let (mut app, layer) = reference_document();
    app.run("layer.setProps", json!({"layer": layer.0, "locked": true})).unwrap();
    click(&mut app, [100.0, 300.0]);
    assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(0)));
    let before = states(&app);
    key(&mut app, Key::Delete, Modifiers::NONE);
    assert!(layers(&app).contains(&layer));
    assert_eq!((states(&app), app.ui.status_error), (before, false));
}

#[test]
fn delete_with_a_middle_stop_selected_removes_only_that_stop() {
    let (mut app, layer) = reference_document();
    click(&mut app, [400.0, 300.0]);
    assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(1)));
    key(&mut app, Key::Delete, Modifiers::NONE);
    assert!(layers(&app).contains(&layer), "the layer stays");
    assert_eq!(get(&mut app)["stops"].as_array().unwrap().len(), 2, "the middle stop is removed");
    assert_eq!(label(&app).as_deref(), Some("Delete color stop"));
}

#[test]
fn a_drag_of_an_end_still_moves_the_end_point() {
    let (mut app, layer) = reference_document();
    let before = get(&mut app);
    press(&mut app, [700.0, 300.0], Modifiers::NONE);
    move_to(&mut app, [680.0, 340.0], Modifiers::NONE);
    move_to(&mut app, [660.0, 380.0], Modifiers::NONE);
    release(&mut app, [660.0, 380.0], Modifiers::NONE);
    let after = get(&mut app);
    assert_ne!(after["to"], before["to"], "the end moved");
    assert_eq!(after["from"], before["from"], "the start stayed");
    assert_eq!(after["stops"], before["stops"], "no stop moved");
    assert!(layers(&app).contains(&layer));
    assert_eq!(label(&app).as_deref(), Some("Move endpoint"));
}
