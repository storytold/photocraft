//! #30208: Last Filter is greyed on a locked pixel layer, and Render's Flame, Picture Frame and Tree
//! on a group, as measured. The other filters on a locked layer: `locked_layer_filter_enable_tests`.

use serde_json::json;

use crate::PhotocraftApp;
use crate::menus::is_enabled;

/// A 40 × 40 document with a filled pixel layer, blurred once so Last Filter has a filter to repeat.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 40, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    app
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn last_filter_is_greyed_on_locked_pixels_and_its_key_changes_nothing() {
    let mut app = app();
    assert!(is_enabled(&app, "filter.lastFilter"), "live on an unlocked pixel layer");
    for which in ["pixels", "all"] {
        app.run("layer.lockLayers", json!({which: true})).unwrap();
        assert!(!is_enabled(&app, "filter.lastFilter"), "greyed with the {which} lock");
        let before = steps(&app);
        let ctx = app.ctx().clone();
        crate::shortcut_dispatch::dispatch(&mut app, &ctx, "filter.lastFilter");
        assert_eq!(steps(&app), before, "the key adds no history state with the {which} lock");
        app.run("layer.lockLayers", json!({which: false})).unwrap();
    }
}

#[test]
fn render_s_drawings_are_greyed_on_a_group_but_still_draw_on_a_new_layer() {
    let mut app = app();
    app.run("layer.new.groupFromLayers", json!({"name": "G"})).unwrap();
    let group = app.session.active().unwrap().active_layer.unwrap();
    for item in crate::menu_catalog::CATALOG.iter().filter(|c| c.0 == ["Filter", "Render"] && c.3 != "---") {
        assert!(!is_enabled(&app, item.3), "{} is greyed on a group", item.3);
    }
    for id in ["filter.render.flame", "filter.render.pictureFrame", "filter.render.tree"] {
        for params in [json!({"newLayer": true}), json!({})] {
            assert!(!is_enabled(&app, id), "{id} is greyed on a group");
            let drawn = app.run(id, params).unwrap();
            assert_eq!(drawn["newLayer"], true, "{id} drew on a new layer");
            assert!(is_enabled(&app, id), "{id} is live on the pixel layer it made");
            app.run("layer.select", json!({"layer": group.0})).unwrap();
        }
    }
}
