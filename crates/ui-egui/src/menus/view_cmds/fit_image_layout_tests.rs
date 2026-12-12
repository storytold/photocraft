//! #13851: the Fit Image dialog as the reference application lays it out: Width, Height and Don't Enlarge in a framed
//! "Constrain Within" group with "pixels" after each size, and OK and Cancel stacked right of the group.

use egui::Rect;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const FIT_IMAGE: &str = "file.automate.fitImage";

fn dialog() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, FIT_IMAGE, json!({})).unwrap();
    h.run_steps(4);
    h
}

/// The number field of the row labelled `label`.
fn field(h: &H, label: &str) -> Rect {
    h.query_all_by_role(Role::SpinButton)
        .chain(h.query_all_by_role(Role::TextInput))
        .find(|n| n.accesskit_node().label().as_deref() == Some(label))
        .unwrap_or_else(|| panic!("the {label} field"))
        .rect()
}

fn enlarge(h: &H) -> Rect {
    h.get_by_role_and_label(Role::CheckBox, "Don't Enlarge").rect()
}

/// The framed group named after its title.
fn group(h: &H) -> Rect {
    h.query_all_by_role(Role::Group).find(|n| n.accesskit_node().label().as_deref() == Some("Constrain Within")).expect("a Constrain Within group").rect()
}

/// Where each painted text of exactly `text` is (its galley's rect on screen).
fn texts(h: &H, text: &str) -> Vec<Rect> {
    fn walk(shape: &egui::Shape, text: &str, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => out.push(t.galley.rect.translate(t.pos.to_vec2())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, text, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|c| walk(&c.shape, text, &mut out));
    out
}

#[test]
fn the_sizes_and_dont_enlarge_stand_in_the_constrain_within_group_with_pixels() {
    let h = dialog();
    let (width, height, enlarge) = (field(&h, "Width"), field(&h, "Height"), enlarge(&h));
    assert!(width.bottom() <= height.top() && height.bottom() <= enlarge.top(), "Width, Height, then Don't Enlarge");
    let frame = group(&h);
    for (name, at) in [("Width", width), ("Height", height), ("Don't Enlarge", enlarge)] {
        assert!(frame.contains_rect(at), "{name} {at:?} inside the group {frame:?}");
    }
    let pixels = texts(&h, "pixels");
    for (name, at) in [("Width", width), ("Height", height)] {
        assert!(
            pixels.iter().any(|p| (p.center().y - at.center().y).abs() < at.height() / 2.0 && p.left() >= at.center().x),
            "pixels after the {name} field: {pixels:?}, field {at:?}"
        );
    }
}

#[test]
fn ok_and_cancel_are_stacked_right_of_the_group() {
    let h = dialog();
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    let frame = group(&h);
    assert!(ok.left() >= frame.right() && cancel.left() >= frame.right(), "the buttons stand right of the group");
    assert!(ok.bottom() <= cancel.top(), "OK stands over Cancel");
    assert!(ok.top() <= field(&h, "Width").bottom(), "beside the group, not under it");
}
