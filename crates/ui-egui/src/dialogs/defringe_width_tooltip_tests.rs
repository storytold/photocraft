//! #30577: hovering the Defringe dialog's Width field shows its range, "Minimum: 1, Maximum: 200", without a
//! unit, as in the reference application. Other dialogs' rows get no new tooltip.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const DEFRINGE: &str = "layer.matting.defringe";
const RANGE: &str = "Minimum: 1, Maximum: 200";

/// A document with a pixel layer and the dialog of `command` open over it.
fn dialog(command: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_max_steps(64)
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn tooltips(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label().map(|l| l.to_string())).collect()
}

fn hover(h: &mut H, at: egui::Pos2) {
    h.hover_at(at);
    // Let the real tooltip delay pass on the harness clock.
    h.run_steps(45);
}

#[test]
fn hovering_the_width_field_shows_its_range() {
    let mut h = dialog(DEFRINGE);
    assert!(tooltips(&h).is_empty(), "no tooltip before the hover");
    let field = h.get_by_role_and_label(Role::SpinButton, "Width").rect().center();
    hover(&mut h, field);
    assert_eq!(tooltips(&h), vec![RANGE.to_owned()], "hovering the Width field shows {RANGE:?}, in the accessibility tree too");
}

#[test]
fn other_dialogs_rows_get_no_new_tooltip() {
    for (command, row) in [("layer.matting.colorDecontaminate", "Amount"), ("filter.blur.gaussianBlur", "Radius")] {
        let mut h = dialog(command);
        let field = h.get_by_role_and_label(Role::SpinButton, row).rect().center();
        hover(&mut h, field);
        assert!(tooltips(&h).is_empty(), "{command}: {row} shows no tooltip, got {:?}", tooltips(&h));
    }
}

/// Not measured in the reference: tooltips on the label and on the slider. They stay as they are (none).
/// The Defringe dialog's slider is inline, so there is no button that opens one.
#[test]
fn the_label_and_the_slider_keep_showing_no_tooltip() {
    let mut h = dialog(DEFRINGE);
    let label = h.get_by_role_and_label(Role::Label, "Width").rect();
    let track = h.get_by_role(Role::Slider).rect();
    let knob = egui::pos2(track.left() + track.height() / 2.0, track.center().y);
    for (what, at) in [("label", egui::pos2(label.left() + 10.0, label.center().y)), ("slider knob", knob), ("slider track", track.center())] {
        h.hover_at(egui::pos2(5.0, 5.0));
        h.run_steps(10);
        hover(&mut h, at);
        assert!(tooltips(&h).is_empty(), "the {what} shows no tooltip, got {:?}", tooltips(&h));
    }
}
