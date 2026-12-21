//! #20037: with a Free Transform box open on a type layer, Properties' Transform section shows the idle values until the
//! box changes. From the first change it shows the changed box's bounds (a running drag does not move them) with the
//! fields greyed, and Cancel brings the idle values back, enabled. Pixel layers keep their own behaviour.

use craft::behavior::geometry::BoxState;
use craft::behavior::{EditEvent, GestureId, Mixed};
use craft::draw::ui::transform::TransformEdit;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// An 800 x 600 document whose active layer is point text (`text`) or a filled pixel layer, with Properties shown.
fn harness(text: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    if text {
        app.run("type.create", json!({"text": "Hello", "x": 300, "y": 300, "size": 48})).unwrap();
    } else {
        app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
        app.run("edit.fill", json!({"color": "#2050c0"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
    }
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn open_box(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "the box is open");
}

/// The Transform field `label`: its value in px and whether it takes input.
fn field(h: &H, label: &str) -> (f64, bool) {
    let node =
        h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l == label)).unwrap_or_else(|| panic!("no field {label}"));
    let n = node.accesskit_node();
    (n.numeric_value().unwrap_or_else(|| panic!("{label} shows no value")), !n.is_disabled())
}

fn fields(h: &H) -> [(f64, bool); 4] {
    ["Width", "Height", "X position", "Y position"].map(|l| field(h, l))
}

fn scale_box(h: &mut H, by: f64) {
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(by, by));
    h.run_steps(4);
}

#[test]
fn a_changed_type_box_greys_the_fields_and_shows_its_bounds_until_cancel() {
    let mut h = harness(true);
    let idle = fields(&h);
    assert!(idle.iter().all(|f| f.1), "the fields start enabled: {idle:?}");

    open_box(&mut h);
    assert_eq!(fields(&h), idle, "an unchanged box keeps the idle values, enabled");

    scale_box(&mut h, 1.5);
    let changed = fields(&h);
    assert!(changed.iter().all(|f| !f.1), "after a change every field is greyed: {changed:?}");
    assert!(changed[0].0 > idle[0].0 && changed[1].0 > idle[1].0, "W and H show the larger box: {changed:?} vs {idle:?}");

    // A drag that has begun and moved but not ended leaves the shown values where they were.
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    let before: BoxState = *t.session.state();
    let id = GestureId::new(9_001);
    t.session.apply(TransformEdit::Box(EditEvent::begin(id, Mixed::Same(before), "Scale".into(), None)), 0.0);
    t.session.apply(TransformEdit::Box(EditEvent::update(id, before.scaled_about_pivot(2.0, 2.0))), 0.0);
    h.run_steps(4);
    assert_eq!(fields(&h), changed, "a running drag does not move the values");

    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "Cancel closes the box");
    assert_eq!(fields(&h), idle, "after Cancel the idle values come back, enabled");
}

#[test]
fn a_changed_pixel_layer_box_leaves_the_fields_enabled() {
    let mut h = harness(false);
    open_box(&mut h);
    scale_box(&mut h, 1.5);
    let now = fields(&h);
    assert!(now.iter().all(|f| f.1), "a pixel layer's fields stay enabled: {now:?}");
}

/// The panel's memoized body runs again when a drag on the box ends: the drag changes the box without a command or a
/// new document revision. A running drag leaves the version as it was.
#[test]
fn the_properties_version_follows_a_finished_drag_on_the_type_box() {
    // The version holds the font families too: wait for the font scan and hold off tests that serve families while
    // the versions are compared.
    let _ = photocraft_text::shared();
    let _catalog = crate::served_fonts::steady_catalog();
    let mut h = harness(true);
    open_box(&mut h);
    let version = |h: &H| crate::panels::region_versions::panel(h.state(), "properties");
    let open = version(&h);
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    let before: BoxState = *t.session.state();
    let after = before.scaled_about_pivot(1.5, 1.5);
    let id = GestureId::new(9_002);
    t.session.apply(TransformEdit::Box(EditEvent::begin(id, Mixed::Same(before), "Scale".into(), None)), 0.0);
    t.session.apply(TransformEdit::Box(EditEvent::update(id, after)), 0.0);
    h.run_steps(4);
    assert_eq!(version(&h), open, "a running drag keeps the version");
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    t.session.apply(TransformEdit::Box(EditEvent::commit(id, Mixed::Same(before), after)), 0.0);
    h.run_steps(4);
    assert_ne!(version(&h), open, "the finished drag changes what the Transform section shows");
}
