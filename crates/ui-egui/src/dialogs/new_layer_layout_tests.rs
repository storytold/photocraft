//! #17371: the New Layer dialog's layout, labels, neutral-colour swatch and Tab order, as measured in the reference
//! application.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::BlendMode;
use serde_json::json;

use super::testing::{set, top};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The New Layer dialog over a new document, in a window `height` points tall.
fn dialog(height: f32) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, super::COMMAND, json!({})).unwrap();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1280.0, height))
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn rect(h: &H, role: Role, label: &str) -> egui::Rect {
    h.get_by_role_and_label(role, label).rect()
}

/// The name of the swatch after Fill with neutral color.
fn swatch_name(h: &H) -> String {
    h.query_all_by_role(Role::Image)
        .filter_map(|n| n.accesskit_node().label())
        .find(|name| name.starts_with("Neutral color"))
        .expect("the neutral-colour swatch")
        .to_string()
}

fn same_row(a: egui::Rect, b: egui::Rect) -> bool {
    (a.center().y - b.center().y).abs() < 1.0
}

#[test]
fn rows_follow_the_reference_and_ok_and_cancel_stand_in_a_column_on_the_right() {
    let h = dialog(800.0);
    let name = rect(&h, Role::TextInput, "Name");
    let color = rect(&h, Role::ComboBox, "Color");
    let clip = rect(&h, Role::CheckBox, "Use previous layer to create clipping mask");
    let mode = rect(&h, Role::ComboBox, "Mode");
    let opacity = rect(&h, Role::SpinButton, "Opacity");
    let fill = rect(&h, Role::CheckBox, "Fill with neutral color");
    let swatch = h.query_all_by_role(Role::Image).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Neutral color"))).unwrap().rect();
    let ok = rect(&h, Role::Button, "OK");
    let cancel = rect(&h, Role::Button, "Cancel");

    assert!(same_row(name, color) && name.right() <= color.left(), "Color {color:?} stands right of Name {name:?}");
    assert!(color.bottom() <= clip.top(), "the clipping check box is on the second row");
    assert!(clip.bottom() <= mode.top() && same_row(mode, opacity) && mode.right() <= opacity.left(), "Mode, then Opacity, on the third row");
    assert!(mode.bottom() <= fill.top(), "Fill with neutral color is on the fourth row");
    assert!(same_row(fill, swatch) && fill.right() <= swatch.left(), "the swatch follows the check box");

    let body_right = [name, color, clip, mode, opacity, fill, swatch].iter().map(|r| r.right()).fold(f32::MIN, f32::max);
    assert!(ok.left() >= body_right && cancel.left() >= body_right, "OK and Cancel stand right of every row");
    assert!((ok.left() - cancel.left()).abs() < 1.0 && ok.bottom() <= cancel.top(), "OK over Cancel in one column");
    assert!(ok.top() <= name.bottom(), "the column starts at the top of the rows");
}

#[test]
fn labels_read_as_in_the_reference_and_the_neutral_label_never_changes() {
    let mut h = dialog(800.0);
    h.get_by_role_and_label(Role::CheckBox, "Use previous layer to create clipping mask");
    let id = top(h.state());
    for mode in [BlendMode::Normal, BlendMode::Multiply, BlendMode::Screen, BlendMode::Overlay, BlendMode::Hue] {
        set(h.state_mut(), id, "mode", json!(mode.key())).unwrap();
        h.run_steps(3);
        h.get_by_role_and_label(Role::CheckBox, "Fill with neutral color");
    }
    h.get_by_role_and_label(Role::ComboBox, "Color").click();
    h.run_steps(4);
    let first = h.query_all_by_role(Role::ListBoxOption).next().and_then(|n| n.accesskit_node().label());
    assert_eq!(first.as_deref(), Some("None"), "the Color list starts with None");
}

#[test]
fn the_swatch_shows_the_modes_neutral_color_and_is_crossed_without_one() {
    let mut h = dialog(800.0);
    let id = top(h.state());
    let white = ["Darken", "Multiply", "Color Burn", "Linear Burn", "Darker Color", "Divide"];
    let black = ["Lighten", "Screen", "Color Dodge", "Linear Dodge (Add)", "Lighter Color", "Difference", "Exclusion", "Subtract"];
    let gray = ["Overlay", "Soft Light", "Hard Light", "Vivid Light", "Linear Light", "Pin Light"];
    for mode in BlendMode::LAYER_MODES {
        set(h.state_mut(), id, "mode", json!(mode.key())).unwrap();
        h.run_steps(3);
        let label = mode.label();
        let expected = if white.contains(&label) {
            "white"
        } else if black.contains(&label) {
            "black"
        } else if gray.contains(&label) {
            "50% gray"
        } else {
            "none"
        };
        assert_eq!(swatch_name(&h), format!("Neutral color: {expected}"), "{label}");
        let fill = h.get_by_role_and_label(Role::CheckBox, "Fill with neutral color");
        assert_eq!(fill.accesskit_node().is_disabled(), expected == "none", "{label}: the check box is greyed exactly without a swatch colour");
    }
}

#[test]
fn automation_cannot_write_the_read_only_swatch() {
    let mut h = dialog(800.0);
    let id = top(h.state());
    let err = set(h.state_mut(), id, "neutralColor", json!("white")).expect_err("the swatch keeps no value");
    assert!(err.contains("read-only"), "{err}");
}

#[test]
fn the_mode_list_separates_its_six_groups() {
    let mut h = dialog(1600.0);
    // The tall window shows the list down to its last group.
    h.get_by_role_and_label(Role::ComboBox, "Mode").click();
    h.run_steps(4);
    let list = h.get_by_role_and_label(Role::ListBox, "Mode");
    let mut groups: Vec<Vec<String>> = vec![Vec::new()];
    for n in list.children_recursive() {
        let a = n.accesskit_node();
        match a.role() {
            Role::ListBoxOption => groups.last_mut().unwrap().extend(a.label()),
            Role::ListItem if a.label().is_none() => groups.push(Vec::new()),
            _ => {}
        }
    }
    // An empty group would be a leading or doubled separator, so none is dropped here.
    let firsts: Vec<_> = groups.iter().map(|g| g.first().map_or("(empty group)", String::as_str)).collect();
    assert_eq!(firsts, ["Normal", "Darken", "Lighten", "Overlay", "Difference", "Hue"], "{groups:?}");
}

#[test]
fn tab_visits_the_controls_in_the_reference_order() {
    let mut h = dialog(800.0);
    assert!(h.get_by_role_and_label(Role::TextInput, "Name").is_focused(), "the dialog opens on Name");
    let mut stops = Vec::new();
    let mut wrapped = false;
    for _ in 0..10 {
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
        let focused = h.root().children_recursive().find(|n| n.is_focused()).expect("a control has the focus");
        let a = focused.accesskit_node();
        let stop = a.label().unwrap_or_default().to_string();
        if a.role() == Role::TextInput && stop == "Name" {
            wrapped = true;
            break;
        }
        stops.push(stop);
    }
    // The window's own close button in the title band, which every dialog has, is the one stop besides the reference's.
    let body: Vec<_> = stops.iter().map(String::as_str).filter(|s| *s != "Close").collect();
    assert_eq!(body, ["Color", "Use previous layer to create clipping mask", "Mode", "Opacity", "OK", "Cancel"], "Tab stops: {stops:?}");
    assert!(stops.iter().skip_while(|s| *s != "Cancel").skip(1).all(|s| s == "Close"), "Name follows Cancel: {stops:?}");
    assert!(wrapped, "Tab returns to Name: {stops:?}");
}
