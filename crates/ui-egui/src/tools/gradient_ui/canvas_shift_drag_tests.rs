//! #17500: a Shift-drag that starts on a control of a live gradient adds a new Gradient Fill layer above, along the drag
//! from the press to the pointer and not snapped to 45°, as one "New Gradient Fill Layer" state, and leaves the original
//! layer as it was. One that comes back to its press records nothing, and Shift on empty canvas redraws the gradient.
//! Measured in the reference application at 100 % zoom. Which controls take the drag is craft-libs' `gradient_overlay`.

use egui::Modifiers;
use serde_json::json;

use super::canvas_testing::{assert_line, document, drag, drag_via, get, label, layers, states};
use photocraft_engine::gradient_fill_cmds as cmds;

#[test]
fn a_shift_drag_from_a_control_adds_a_fill_layer_along_it_and_one_on_empty_canvas_redraws() {
    let (mut app, layer) = document("linear", [100.0, 300.0], [700.0, 300.0], json!([[0, "#000000"], [1, "#ffffff"]]));
    let (original, before, count) = (get(&mut app), layers(&app), states(&app));

    drag_via(&mut app, [700.0, 300.0], [650.0, 350.0], [700.0, 300.0], Modifiers::SHIFT);
    assert_eq!(layers(&app), before, "back at its press: no layer added");
    assert_eq!(get(&mut app), original, "back at its press: the gradient is as it was");
    assert_eq!(states(&app), count, "back at its press: no History state");

    drag(&mut app, [300.0, 450.0], [390.0, 530.0], Modifiers::SHIFT);
    assert_eq!(layers(&app), before, "on empty canvas: no layer added");
    assert_eq!(label(&app).as_deref(), Some("Redraw gradient"));
    let g = get(&mut app);
    let run = |i: usize| g["to"][i].as_f64().unwrap() - g["from"][i].as_f64().unwrap();
    for (i, want) in [300.0, 450.0].into_iter().enumerate() {
        let at = g["from"][i].as_f64().unwrap();
        assert!((at - want).abs() < 0.6, "on empty canvas: the line starts at the press: {g}");
    }
    assert!(run(0) > 1.0 && (run(0) - run(1)).abs() < 0.5, "on empty canvas: the end snaps to 45°: {g}");
    app.run("edit.undo", json!({})).unwrap();

    // Off the end handle's centre, so a line that starts at the handle and not at the press fails.
    drag(&mut app, [704.0, 297.0], [613.0, 391.0], Modifiers::SHIFT);
    let after = layers(&app);
    let added = app.session.active().unwrap().active_layer.expect("the new layer is active");
    let index = |id| after.iter().position(|l| *l == id).unwrap();
    assert_eq!(after.len(), before.len() + 1, "one layer added");
    assert!(!before.contains(&added) && index(added) > index(layer), "the new layer is active, above the original");
    assert_line(&get(&mut app), [704.0, 297.0], [613.0, 391.0], "the new gradient, not snapped");
    assert_eq!(app.run(cmds::GET, json!({"layer": layer.0})).unwrap(), original, "the original layer is unchanged");
    assert_eq!(states(&app), count + 1, "one History state");
    assert_eq!(label(&app).as_deref(), Some("New Gradient Fill Layer"));
}
