//! #29234: the Fill Path dialog has Edit › Fill's Preserve Transparency below Opacity: off at first, then as confirmed
//! last (#29250), greyed off on the Background and greyed on with Lock Transparent Pixels. OK passes it to `path.fill`.

use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::tests::{choose_open, dialog_open};
use crate::PhotocraftApp;
use crate::state::Tool;

const LABEL: &str = "Preserve Transparency";

/// A 100 x 100 document with a square Work Path from (20, 20) to (80, 80), the Background active.
fn on_background() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    let square = json!({"closed": true, "knots": [[20, 20], [80, 20], [80, 80], [20, 80]]});
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [square]}})).unwrap();
    app.ui.tool = Tool::Pen;
    app
}

/// [`on_background`] with a layer above it that is red on its left half and empty on the right.
fn on_layer() -> Box<PhotocraftApp> {
    let mut app = on_background();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app
}

/// The canvas menu's Fill Path… dialog, drawn as the window shows it.
fn dialog(mut app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    choose_open(&mut app, "path.fill");
    assert!(dialog_open(&app), "Fill Path… opened its dialog");
    let ctx = app.ctx().clone();
    let draw = |ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui);
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn click(h: &mut Harness<'_, Box<PhotocraftApp>>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

/// Whether the checkbox is enabled and whether it is ticked.
fn checkbox(h: &Harness<'_, Box<PhotocraftApp>>) -> (bool, bool) {
    let node = h.get_by_label(LABEL);
    let node = node.accesskit_node();
    (!node.is_disabled(), node.toggled() == Some(Toggled::True))
}

/// The params of the last command run, `path.fill`.
fn fill_params(app: &PhotocraftApp) -> Value {
    let (id, params) = app.session.journal.last().cloned().unwrap();
    assert_eq!(id, "path.fill");
    params
}

/// The active layer's alpha at (30, 50), on the red half, and at (70, 50), on the empty one.
fn alphas(app: &PhotocraftApp) -> [f32; 2] {
    let st = app.session.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    [30, 70].map(|x| pixels.rgba(x, 50)[3])
}

#[test]
fn the_box_starts_off_and_a_tick_keeps_the_empty_area_empty() {
    let mut h = dialog(on_layer());
    assert_eq!(checkbox(&h), (true, false));
    click(&mut h, LABEL);
    assert_eq!(checkbox(&h), (true, true));
    click(&mut h, "OK");
    assert_eq!(fill_params(h.state())["preserveTransparency"], json!(true));
    assert_eq!(alphas(h.state()), [1.0, 0.0]);
}

/// Clicks OK, opens the dialog again and returns its checkbox.
fn reopened(h: &mut Harness<'_, Box<PhotocraftApp>>) -> (bool, bool) {
    click(h, "OK");
    choose_open(h.state_mut(), "path.fill");
    h.run_steps(4);
    checkbox(h)
}

#[test]
fn without_a_tick_the_whole_path_is_filled() {
    let mut h = dialog(on_layer());
    click(&mut h, "OK");
    assert_eq!(fill_params(h.state())["preserveTransparency"], json!(false));
    assert_eq!(alphas(h.state()), [1.0, 1.0]);
}

#[test]
fn a_confirmed_tick_is_remembered_and_a_forced_state_is_not() {
    let mut h = dialog(on_layer());
    let lock = |h: &mut Harness<'_, Box<PhotocraftApp>>, on: bool| h.state_mut().run("layer.setProps", json!({"locks": {"transparency": on}})).unwrap();
    assert_eq!(reopened(&mut h), (true, false), "confirmed without a tick");
    click(&mut h, LABEL);
    assert_eq!(reopened(&mut h), (true, true), "confirmed with a tick");
    click(&mut h, LABEL);
    assert_eq!(reopened(&mut h), (true, false), "confirmed without one again");
    click(&mut h, "Cancel");

    lock(&mut h, true);
    choose_open(h.state_mut(), "path.fill");
    h.run_steps(4);
    assert_eq!(reopened(&mut h), (false, true), "forced on");
    click(&mut h, "Cancel");
    lock(&mut h, false);
    choose_open(h.state_mut(), "path.fill");
    h.run_steps(4);
    assert_eq!(checkbox(&h), (true, false), "the choice from before the lock");
}

#[test]
fn the_background_greys_the_box_off() {
    let mut h = dialog(on_background());
    assert_eq!(checkbox(&h), (false, false));
    click(&mut h, "OK");
    assert_eq!(fill_params(h.state())["preserveTransparency"], json!(false));
}

#[test]
fn lock_transparent_pixels_greys_the_box_on() {
    let mut app = on_layer();
    app.run("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    let mut h = dialog(app);
    assert_eq!(checkbox(&h), (false, true));
    click(&mut h, "OK");
    assert_eq!(fill_params(h.state())["preserveTransparency"], json!(true));
    assert_eq!(alphas(h.state()), [1.0, 0.0]);
}

/// The dialog fills the layer's pixels while its mask is active, so the layer's own state decides the box.
#[test]
fn an_active_mask_leaves_the_box_to_the_layer() {
    let mut app = on_layer();
    app.run("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target.layerMask", json!({})).unwrap();
    assert_eq!(checkbox(&dialog(app)), (false, true));
}
