//! #28577: Cylinder in Warp's style menu over a type layer: listed, committed as live type and
//! shown again with its handles.

use craft::imaging::ui::warp::WarpFields;
use egui_kittest::kittest::{NodeT, Queryable};

use super::super::options_bar::{style_entries, warp_values};
use super::*;

/// A document with a type layer, in Warp mode.
fn warping_type() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"x": 40, "y": 120, "text": "WARP", "size": 72})).unwrap();
    warp_again(&mut app);
    app
}

fn warp_again(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.transform.warp", json!({})).unwrap();
}

fn text(app: &PhotocraftApp) -> photocraft_doc::TextLayer {
    let st = app.session.active().unwrap();
    let LayerContent::Text(t) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("still type") };
    t.clone()
}

/// Whether the open Warp list offers Cylinder, for type on a path or not.
fn cylinder_enabled(path_type: bool) -> bool {
    let app = warping_type();
    let (entries, values) = (style_entries(path_type), warp_values(session_warp(&app)));
    // Tall enough for the open list, a share of the window, to show every style without scrolling.
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(900.0, 2000.0)).build_ui(move |ui| {
        let _ = WarpFields::new(&entries, values.clone()).on_type().show(ui);
    });
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Warp").click();
    h.run_steps(4);
    let cylinder = h.get_by_label("Cylinder");
    let enabled = !cylinder.accesskit_node().is_disabled();
    assert!(h.get_by_label("Custom").accesskit_node().is_disabled(), "Custom stays greyed");
    enabled
}

#[test]
fn the_style_menu_over_type_lists_cylinder() {
    assert!(cylinder_enabled(false), "Cylinder can be picked");
    assert!(!cylinder_enabled(true), "but not for type on a path, which it can't bend");
}

/// A stored cylinder Warp can't show (from a PSD) keeps Warp closed: opened as another style, Enter would drop it.
#[test]
fn a_cylinder_warp_cannot_show_is_left_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"x": 40, "y": 120, "text": "WARP", "size": 72})).unwrap();
    let damaged = photocraft_doc::text::TextWarp { style: "warpCylinder".into(), horizontal: true, ..Default::default() };
    let st = app.session.active_mut().unwrap();
    let id = st.active_layer.unwrap();
    let mut doc = (*st.doc).clone();
    if let Some(LayerContent::Text(t)) = doc.layer_mut(id).map(|l| &mut l.content) {
        t.warp = Some(damaged.clone());
    }
    *st.doc_mut() = std::sync::Arc::new(doc);
    let ctx = app.ctx().clone();
    let _ = crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({}));
    assert!(app.ui.transform.as_ref().is_none_or(|t| t.session.warp().is_none()), "Warp does not open");
    commit(&mut app);
    assert_eq!(text(&app).warp, Some(damaged));
}

#[test]
fn a_cylinder_commits_as_live_type_and_opens_again() {
    let mut app = warping_type();
    let steps = app.session.active().unwrap().history.past_len();
    let b = session_warp(&app).warp.bounds;
    // The box is the text box, which reaches past the capitals' ink on top and below.
    let ink = text(&app).cache.unwrap().content_bounds();
    assert!(b[1] < f64::from(ink.y0) && b[3] > f64::from(ink.y1), "{b:?} around {ink:?}");
    super::super::options_bar::warp_edit(&mut app, craft::imaging::ui::warp::WarpFieldsEdit::Style("cylinder".into()));
    let picked = cylinder_of(&app);
    commit(&mut app);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(text(&app).warp.map(|w| (w.style, w.values.len())), Some(("warpCylinder".to_owned(), 7)));
    assert_eq!(text(&app).text, "WARP");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);

    warp_again(&mut app);
    assert!(session_warp(&app).on_type);
    for (a, b) in cylinder_of(&app).iter().zip(picked) {
        assert!((a - b).abs() < 1e-6, "{:?} vs {picked:?}", cylinder_of(&app));
    }
    // Enter on it untouched is no step; a dragged handle is one, and it is still a cylinder.
    commit(&mut app);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    warp_again(&mut app);
    let mut deeper = cylinder_of(&app);
    deeper[4] += 0.1;
    drag_cylinder(&mut app, 1, deeper);
    commit(&mut app);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 2);
    warp_again(&mut app);
    assert!((cylinder_of(&app)[4] - deeper[4]).abs() < 1e-6);
}

/// The arrow keys move a cylinder over type, and Enter stores it where the canvas showed it.
#[test]
fn a_nudged_cylinder_commits_where_it_was_shown() {
    let mut app = warping_type();
    let steps = app.session.active().unwrap().history.past_len();
    super::super::options_bar::warp_edit(&mut app, craft::imaging::ui::warp::WarpFieldsEdit::Style("cylinder".into()));
    super::super::warp::nudge_warp(&mut app, Vec2::new(12.0, -7.0), 0.0);
    let shown = session_warp(&app).cylinder().unwrap().to_array();
    commit(&mut app);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    warp_again(&mut app);
    for (a, b) in cylinder_of(&app).iter().zip(shown) {
        assert!((a - b).abs() < 1e-6, "{:?} vs {shown:?}", cylinder_of(&app));
    }
}
