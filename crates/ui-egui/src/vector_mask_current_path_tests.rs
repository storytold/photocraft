//! Layer › Vector Mask › Current Path takes the path selected in the Paths panel (#30657).

use serde_json::{Value, json};

use crate::PhotocraftApp;

const ID: &str = "layer.vectorMask.currentPath";

fn triangle(x: i32) -> Value {
    json!({"subpaths": [{"knots": [[x, 10], [x + 8, 10], [x, 18]]}]})
}

/// A pixel layer, a Work Path and two saved paths, one of them called like a layer's own path; none is selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("path.set", json!({"path": triangle(0)})).unwrap();
    app.run("path.set", json!({"name": "P1", "path": triangle(20)})).unwrap();
    app.run("path.set", json!({"name": "layer", "saved": true, "path": triangle(40)})).unwrap();
    app
}

fn greyed(app: &PhotocraftApp) -> bool {
    !crate::menus::menu_rows(app).iter().find(|row| row.command.id == ID && row.path == ["Layer", "Vector Mask"]).unwrap().enabled
}

/// The x of the first anchor of the active layer's vector mask.
fn mask_x(app: &PhotocraftApp) -> f64 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().vector_mask.as_ref().unwrap().path.subpaths[0].knots[0].anchor.x
}

#[test]
fn the_menu_masks_with_the_selected_path_and_a_script_with_the_work_path() {
    for (selected, saved, x) in [("P1", false, 20.0), ("work", false, 0.0), ("layer", true, 40.0)] {
        let mut app = app();
        assert!(greyed(&app), "no path selected");
        let facts = crate::menus::facts::key(&app);
        app.ui.selected_path = Some("layer".into());
        assert!(greyed(&app), "a layer's own path");
        app.ui.selected_path = Some(selected.into());
        app.ui.selected_path_saved = saved;
        assert!(!greyed(&app), "{selected}");
        assert_ne!(crate::menus::facts::key(&app), facts, "{selected}: the drawn menu follows the pick");
        let paths = |app: &PhotocraftApp| {
            let doc = &app.session.active().unwrap().doc;
            (doc.work_path.clone(), doc.paths.clone())
        };
        let before = paths(&app);
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, ID, json!({})).unwrap();
        assert_eq!(mask_x(&app), x, "{selected}");
        assert!(paths(&app) == before, "{selected}: the source paths stay");
    }
    let mut app = app();
    app.ui.selected_path = Some("P1".into());
    app.run(ID, json!({})).unwrap();
    assert_eq!(mask_x(&app), 0.0, "a script without a name reads the Work Path");
}

/// The Work Path the Pen is drawing isn't selected in the panel yet, but it is the current path.
#[test]
fn a_path_being_drawn_with_the_pen_counts() {
    use crate::canvas::testing::click;
    let mut app = app();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Pen;
    app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Path;
    assert!(greyed(&app));
    for at in [[5.0, 5.0], [30.0, 5.0], [30.0, 30.0]] {
        click(&mut app, at, egui::Modifiers::NONE);
    }
    assert!(app.ui.pen.is_some() && app.ui.selected_path.is_none(), "still drawing");
    assert!(!greyed(&app));
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, ID, json!({})).unwrap();
    assert_eq!(mask_x(&app), 5.0);
}
