//! #33047: Pencil clicks and drags near a guide paint on the guide while View > Snap pulls to guides.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{click, move_to, press, release};
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;

/// The painted columns of row `y`.
fn columns(app: &PhotocraftApp, y: i32) -> Vec<i32> {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    (0..200).filter(|x| layer.surface().is_some_and(|s| s.rgba(*x, y)[3] > 0.0)).collect()
}

#[test]
fn pencil_points_near_a_guide_paint_on_it_only_with_snap_on() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 100})).unwrap();
    app.ui.tool = Tool::Pencil;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 1.0, "smoothing": {"amount": 0.0}}})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();

    click(&mut app, [94.5, 10.5], NONE);
    click(&mut app, [106.5, 20.5], NONE);
    assert_eq!((columns(&app, 10), columns(&app, 20)), (vec![100], vec![100]), "clicks on either side paint on the guide");
    click(&mut app, [80.5, 30.5], NONE);
    assert_eq!(columns(&app, 30), [80], "a click out of reach stays");

    press(&mut app, [94.5, 40.5], NONE);
    move_to(&mut app, [94.5, 50.5], NONE);
    move_to(&mut app, [100.0, 55.5], NONE);
    release(&mut app, [94.5, 60.5], NONE);
    assert!((40..=60).all(|y| columns(&app, y) == [100]), "a drag beside the guide paints one line on it");

    press(&mut app, [70.5, 80.5], NONE);
    for x in [90.5, 95.5, 104.5, 112.5] {
        move_to(&mut app, [x, 80.5], NONE);
    }
    release(&mut app, [130.5, 80.5], NONE);
    assert_eq!(columns(&app, 80), (70..=130).collect::<Vec<_>>(), "a stroke across the guide has no gap");

    app.set_snap(false);
    click(&mut app, [94.5, 100.5], NONE);
    assert_eq!(columns(&app, 100), [94], "Snap off pulls nothing");
}
