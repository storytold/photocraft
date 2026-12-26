//! #31484: a local character attribute marks the paragraph style in use as overridden and offers Clear Override.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::app::framework::BuildApp;
use crate::{PhotocraftApp, Services};

type PanelHarness = Harness<'static, Box<PhotocraftApp>>;

fn run(h: &mut PanelHarness, id: &str, params: Value) {
    h.state_mut().run(id, params).unwrap();
    h.run_steps(4);
}

/// Whether the row of `style` is spoken as overridden, and whether the Clear Override button is enabled.
fn overridden(h: &PanelHarness, style: &str) -> (bool, bool) {
    let marked = h.query_by_label(&format!("{style}, overridden")).is_some();
    assert_ne!(marked, h.query_by_label(style).is_some(), "{style} has one row");
    (marked, !h.get_by_role_and_label(Role::Button, "Clear Override").accesskit_node().is_disabled())
}

#[test]
fn a_local_character_attribute_overrides_the_paragraph_style() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"x": 20, "y": 80, "text": "Hello", "size": 48})).unwrap()["layer"].clone();
    let new = |app: &mut PhotocraftApp, kind: &str, name: &str, size: u32| {
        app.run(&format!("type.{kind}.new"), json!({"name": name, "attrs": {"size": size}, "fromSelection": false})).unwrap()["id"].clone()
    };
    let head = new(&mut app, "paragraphStyle", "Head", 24);
    let loud = new(&mut app, "characterStyle", "Loud", 30);
    app.sync_views();
    let mut h = Harness::builder()
        .with_size(egui::vec2(400.0, 500.0))
        .with_max_steps(64)
        .build_app(|ui, app: &mut PhotocraftApp| crate::type_panels_ui::styles::panel(app, ui, true), app);
    h.run_steps(4);
    assert_eq!(overridden(&h, "Basic Paragraph"), (true, true), "a local size on the base style");

    h.get_by_role_and_label(Role::Button, "Clear Override").click();
    h.run_steps(4);
    assert_eq!(overridden(&h, "Basic Paragraph"), (false, false), "Clear Override removed it");

    run(&mut h, "type.paragraphStyle.apply", json!({"id": head, "layer": layer}));
    run(&mut h, "type.characterStyle.apply", json!({"id": loud, "layer": layer}));
    assert_eq!(overridden(&h, "Head"), (false, false), "what a character style sets is not local");

    run(&mut h, "type.setStyle", json!({"layer": layer, "color": "#ff0000"}));
    assert_eq!(overridden(&h, "Head"), (true, true), "a local colour on a named style");

    // Clear Override clears selected characters, and a bare caret selects none.
    let ctx = crate::canvas::testing::ctx(h.state());
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    let edit = h.state_mut().ui.text_edit.as_mut().expect("the edit starts");
    (edit.anchor, edit.caret) = (2, 2);
    h.run_steps(4);
    assert_eq!(overridden(&h, "Head"), (false, false), "a bare caret");
    h.state_mut().ui.text_edit.as_mut().unwrap().anchor = 0;
    h.run_steps(4);
    assert_eq!(overridden(&h, "Head"), (true, true), "selected characters");
}

#[test]
fn a_run_over_two_paragraph_styles_is_compared_with_each_of_them() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let layer = s.execute("type.create", json!({"x": 20, "y": 80, "text": "One\nTwo", "size": 24})).unwrap()["layer"].clone();
    let head = json!({"name": "Head", "attrs": {"size": 24}, "fromSelection": false});
    let head = s.execute("type.paragraphStyle.new", head).unwrap()["id"].clone();
    s.execute("type.paragraphStyle.apply", json!({"id": head, "layer": layer, "range": [4, 7]})).unwrap();
    let mut local =
        |range: [u32; 2]| s.execute("type.paragraphStyle.list", json!({"layer": layer, "range": range})).unwrap()["current"]["characterOverride"].clone();
    assert_eq!(local([0, 3]), true, "24 pt is local on the base style");
    assert_eq!(local([4, 7]), false, "24 pt is what Head sets");
}

#[test]
fn a_caret_at_a_paragraph_start_is_not_owned_by_the_paragraph_before() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let layer = s.execute("type.create", json!({"x": 20, "y": 80, "text": "One\nTwo\nEnd", "size": 24})).unwrap()["layer"].clone();
    let head = json!({"name": "Head", "attrs": {"size": 24}, "fromSelection": false});
    let head = s.execute("type.paragraphStyle.new", head).unwrap()["id"].clone();
    for range in [[0, 3], [8, 11]] {
        s.execute("type.paragraphStyle.apply", json!({"id": head, "layer": layer, "range": range})).unwrap();
    }
    let mut local =
        |caret: u32| s.execute("type.paragraphStyle.list", json!({"layer": layer, "range": [caret, caret]})).unwrap()["current"]["characterOverride"].clone();
    assert_eq!(local(4), true, "24 pt is local in the middle paragraph");
    assert_eq!(local(8), false, "the caret is in the last paragraph, whose style sets 24 pt");
    assert_eq!(local(9), false, "inside the last paragraph");
    assert_eq!(local(11), false, "the end of the text");
}
