//! #30835: with View > Show > Slices on, the auto slices around a stored slice show with other tools too.

use super::slice_auto_slice_overlay_tests::{Marks, marks};
use super::*;

/// A 400 x 300 document with a layer-based slice over a painted layer, seen with the Move tool and Show > Slices on.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 80, "y": 80, "width": 120, "height": 80})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#2050c0"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    app.session.prefs.edit(|prefs| prefs.guides_grid_and_slices.slice_color = "#ff00ff".into());
    app.ui.extras.rulers = false;
    app.ui.view.extras = true;
    app.sync_views();
    let view = &mut app.ui.views[0];
    view.zoom = 1.0;
    view.center = [200.0, 150.0];
    view.clear_pending();
    show(&mut app, "view.show.slices", true);
    app.ui.tool = Tool::Move;
    app
}

fn show(app: &mut PhotocraftApp, command: &str, on: bool) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, command, json!({"on": on})).unwrap();
}

fn sorted(mut marks: Marks) -> Vec<String> {
    marks.numbers.sort();
    marks.numbers
}

#[test]
fn the_move_tool_shows_the_auto_slices_with_slice_selects_numbers() {
    let mut app = app();
    let passive = marks(&mut app);
    assert!(passive.dashes > 0, "the auto slices' lines");
    let passive = sorted(passive);
    app.ui.tool = Tool::SliceSelect;
    let selecting = sorted(marks(&mut app));
    assert!(passive.len() > 1, "{passive:?}");
    assert_eq!(passive, selecting);
}

#[test]
fn show_slices_and_extras_off_hide_them_all() {
    for command in ["view.show.slices", "view.extras"] {
        let mut app = app();
        show(&mut app, command, false);
        let hidden = marks(&mut app);
        assert!(hidden.numbers.is_empty() && hidden.dashes == 0 && hidden.dots == 0, "{command}");
    }
}

/// Hide Auto Slices with another tool was not measured: it counts there as it does with the slice tools.
#[test]
fn hide_auto_slices_leaves_the_stored_slice() {
    let mut app = app();
    app.ui.slices.hide_auto = true;
    let hidden = marks(&mut app);
    assert_eq!((hidden.numbers.len(), hidden.dashes), (1, 0));
}
