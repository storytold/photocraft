//! #30293: Free Transform of a type layer greys the Glyphs panel's font and style lists; the grid stays.

use crate::app::framework::BuildApp;
use crate::{PhotocraftApp, Services};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

type Panel = Harness<'static, Box<PhotocraftApp>>;

/// Whether the Font and the Style list are greyed. The glyph grid must be shown.
fn greyed(h: &Panel) -> [bool; 2] {
    assert!(h.query_by_role_and_label(Role::ListBox, "Glyphs").is_some(), "the grid stays visible");
    ["Font", "Style"].map(|name| h.get_by_role_and_label(Role::ComboBox, name).accesskit_node().is_disabled())
}

/// Opens a transform box on the active layer with the command `id` and returns the panel's redraw version from before it.
fn open_box(h: &mut Panel, id: &str) -> u64 {
    let live = crate::panels::region_versions::panel(h.state(), "glyphs");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "{id} opens a box");
    live
}

#[test]
fn free_transform_of_a_type_layer_greys_the_font_lists_until_it_ends() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#b04020"})).unwrap();
    let pixels = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("type.create", json!({"x": 10, "y": 60, "text": "ab"})).unwrap();
    app.sync_views();
    let mut h: Panel = Harness::builder().with_size(egui::vec2(360.0, 420.0)).with_max_steps(64).build_app(|ui, app| super::body(app, ui), app);
    h.run_steps(4);
    assert_eq!(greyed(&h), [false, false], "no box is open");

    for commit in [true, false] {
        let live = open_box(&mut h, "edit.freeTransform");
        assert_eq!(greyed(&h), [true, true], "the type layer is in Free Transform");
        // The dock replays a panel whose version stands, and opening or cancelling a box runs no command.
        let held = crate::panels::region_versions::panel(h.state(), "glyphs");
        assert_ne!(live, held, "the dock draws the panel again");
        if commit {
            crate::transform_tool::commit(h.state_mut());
        } else {
            crate::transform_tool::cancel(h.state_mut());
        }
        h.run_steps(4);
        assert!(h.state().ui.transform.is_none(), "the box is closed (commit: {commit})");
        assert_eq!(greyed(&h), [false, false], "enabled again (commit: {commit})");
        assert_ne!(held, crate::panels::region_versions::panel(h.state(), "glyphs"), "the dock draws the panel again");
    }

    // Not measured: another kind of transform keeps the lists.
    for other in ["edit.transform.rotate", "edit.transform.warp"] {
        open_box(&mut h, other);
        assert_eq!(greyed(&h), [false, false], "{other}");
        crate::transform_tool::cancel(h.state_mut());
        h.run_steps(4);
    }

    h.state_mut().run("layer.select", json!({"layer": pixels, "mode": "replace"})).unwrap();
    open_box(&mut h, "edit.freeTransform");
    assert_eq!(greyed(&h), [false, false], "a pixel layer's box leaves the lists");
}
