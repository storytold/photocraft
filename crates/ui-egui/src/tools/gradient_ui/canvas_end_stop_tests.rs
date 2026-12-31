//! #17499: a click on an end of a live gradient selects the colour stop there; Delete or Backspace then deletes the
//! Gradient Fill layer as one "Delete Layer" state, which undo brings back. With a middle stop selected it removes only
//! that stop. Measured in the reference application at 100 % zoom.

use craft::color_ui::ui::gradient::StopRef;
use egui::{Key, Modifiers};
use serde_json::json;

use super::canvas_testing::{click, document, label, layers, locations, states};
use super::selected_stop;
use crate::canvas::testing::key;

/// #30489: Lock All keeps the layer, and the key says nothing.
#[test]
fn delete_with_an_end_stop_selected_is_quiet_on_a_lock_all_layer() {
    let (mut app, layer) = document("linear", [100.0, 300.0], [700.0, 300.0], json!([[0, "#000000"], [0.5, "#000000"], [1, "#ffffff"]]));
    app.run("layer.setProps", json!({"layer": layer.0, "locked": true})).unwrap();
    click(&mut app, [100.0, 300.0]);
    assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(0)));
    let before = states(&app);
    key(&mut app, Key::Delete, Modifiers::NONE);
    assert!(layers(&app).contains(&layer));
    assert_eq!((states(&app), app.ui.status_error), (before, false));
}

#[test]
fn delete_removes_a_selected_middle_stop_but_the_layer_with_an_end_stop_selected() {
    let (mut app, layer) = document("linear", [100.0, 300.0], [700.0, 300.0], json!([[0, "#000000"], [0.5, "#000000"], [1, "#ffffff"]]));
    click(&mut app, [400.0, 300.0]);
    assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(1)));
    key(&mut app, Key::Delete, Modifiers::NONE);
    assert_eq!(locations(&mut app), [0.0, 1.0], "the middle stop is removed, the layer stays");
    assert_eq!(label(&app).as_deref(), Some("Delete color stop"));

    let (before, count) = (layers(&app), states(&app));
    click(&mut app, [700.0, 300.0]);
    assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(1)), "a click on the end selects the stop there");
    assert_eq!(states(&app), count, "the click records nothing");
    key(&mut app, Key::Backspace, Modifiers::NONE);
    assert!(!layers(&app).contains(&layer), "Backspace with the end's stop selected deletes the layer");
    assert_eq!(states(&app), count + 1, "one History state");
    assert_eq!(label(&app).as_deref(), Some("Delete Layer"));
    app.run("history.undo", json!({})).unwrap();
    assert_eq!(layers(&app), before, "undo brings the layer back");
}
