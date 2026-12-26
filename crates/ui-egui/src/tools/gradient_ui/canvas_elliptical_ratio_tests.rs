//! #18676: a live Radial or Diamond gradient has a handle on its outline, 90° counter-clockwise from the end point, that
//! squashes it into an ellipse. Each drag records one Change elliptical ratio state, also one that leaves the ratio as
//! it was, and deselects the selected stop. The ratio's range and the styles without a handle are craft-libs'
//! `gradient_overlay` trials.

use craft::color_ui::ui::gradient::StopRef;
use egui::Modifiers;
use serde_json::json;

use super::canvas_testing::{assert_line, click, document, drag, get, label, number, states};
use super::selected_stop;
use photocraft_engine::gradient_fill_cmds as cmds;

#[test]
fn a_ratio_handle_drag_sets_the_ratio_in_one_state_and_deselects_the_stop() {
    let (mut app, layer) = document("radial", [400.0, 300.0], [600.0, 300.0], json!([[0, "#000000"], [1, "#ffffff"]]));
    let (circle, count) = (get(&mut app), states(&app));
    // Outward the gradient stays a circle, and the drag still records its state.
    drag(&mut app, [400.0, 100.0], [400.0, 40.0], Modifiers::NONE);
    assert_eq!(number(&get(&mut app), "aspectRatio"), 1.0, "past the radius the gradient stays a circle");
    assert_eq!(states(&app), count + 1, "the outward drag records one state");
    assert_eq!(label(&app).as_deref(), Some("Change elliptical ratio"));

    // A click on the end selects its stop. The reference's drag to (400, 149) gives 200 / 151.
    click(&mut app, [600.0, 300.0]);
    assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(1)), "the end's stop is selected");
    drag(&mut app, [400.0, 100.0], [400.0, 149.0], Modifiers::NONE);
    let after = get(&mut app);
    assert!((number(&after, "aspectRatio") - 200.0 / 151.0).abs() < 0.002, "{after}");
    for kept in ["from", "to", "stops"] {
        assert_eq!(after[kept], circle[kept], "`{kept}` stays");
    }
    assert_eq!(states(&app), count + 2, "the inward drag records one state");
    assert_eq!(label(&app).as_deref(), Some("Change elliptical ratio"));
    assert_eq!(selected_stop(&app, layer), None, "the ratio drag deselects the stop");
    app.run("history.undo", json!({})).unwrap();
    assert_eq!(get(&mut app), circle, "undo restores the circle");
    app.run("history.redo", json!({})).unwrap();

    // A Diamond has the handle too, where the ratio it already has puts it.
    app.run(cmds::SET, json!({"style": "diamond"})).unwrap();
    drag(&mut app, [400.0, 149.0], [400.0, 200.0], Modifiers::NONE);
    assert!((number(&get(&mut app), "aspectRatio") - 2.0).abs() < 0.002, "the handle at half the radius makes ratio 2");

    // A Reflected gradient has the end handle on the end point and no ratio handle, though the ratio is still 2.
    app.run(cmds::SET, json!({"style": "reflected"})).unwrap();
    let (reflected, count) = (get(&mut app), states(&app));
    drag(&mut app, [600.0, 300.0], [620.0, 250.0], Modifiers::NONE);
    assert_line(&get(&mut app), [400.0, 300.0], [620.0, 250.0], "the end handle of a Reflected gradient");
    assert_eq!(label(&app).as_deref(), Some("Move endpoint"));
    app.run("history.undo", json!({})).unwrap();
    assert_eq!(get(&mut app), reflected, "undo restores the line");
    drag(&mut app, [400.0, 200.0], [400.0, 160.0], Modifiers::NONE);
    assert_ne!(label(&app).as_deref(), Some("Change elliptical ratio"), "a Reflected gradient has no ratio handle");
    assert_eq!(number(&get(&mut app), "aspectRatio"), number(&reflected, "aspectRatio"), "the ratio stays");
    assert!(states(&app) <= count + 1, "at most the one redraw state");
}
