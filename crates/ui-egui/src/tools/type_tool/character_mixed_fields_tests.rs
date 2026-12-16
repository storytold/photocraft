//! The Character panel over several type layers (#17900): layers that all use auto leading read "(Auto)" in the
//! leading field whatever their sizes, and layers whose styles differ leave the family field blank, as measured in the
//! reference application. One layer, and the cases the issue did not measure, keep today's display.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    app
}

/// An Inter type layer in `style` at `size` points, with the default (auto) leading.
fn type_layer(app: &mut PhotocraftApp, y: u32, style: &str, size: f32) -> LayerId {
    let made = app.run("type.create", json!({"text": "Hello", "font": "Inter", "fontStyle": style, "size": size, "x": 40, "y": y})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

fn select(app: &mut PhotocraftApp, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        app.run("layer.select", json!({"layer": id.0, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
}

/// The issue's document: L (Regular 36 pt), C (Bold 36 pt) and R (Regular 24 pt), all with auto leading.
fn three_layers() -> (Box<PhotocraftApp>, [LayerId; 3]) {
    let mut app = new_app();
    let ids = [type_layer(&mut app, 80, "Regular", 36.0), type_layer(&mut app, 200, "Bold", 36.0), type_layer(&mut app, 320, "Regular", 24.0)];
    (app, ids)
}

fn harness(app: Box<PhotocraftApp>) -> H {
    // Wait for the font scan: while it runs the panels repaint every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 1400.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::super::panel::character_panel(app, ui, false);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// What the family field reads.
fn family(h: &H) -> String {
    h.get_by_role_and_label(Role::ComboBox, "Font family").value().unwrap_or_default()
}

/// What the style field reads.
fn style(h: &H) -> String {
    h.get_by_role_and_label(Role::ComboBox, "Style").value().unwrap_or_default()
}

/// What the leading field reads, and the number it holds.
fn leading(h: &H) -> (String, Option<f64>) {
    let node = h.get_by_role_and_label(Role::SpinButton, "Leading");
    let node = node.accesskit_node();
    (node.value().map(|v| v.to_string()).unwrap_or_default(), node.numeric_value())
}

/// What the size field reads, and the number it holds.
fn size(h: &H) -> (String, Option<f64>) {
    let node = h.get_by_role_and_label(Role::SpinButton, "Font size");
    let node = node.accesskit_node();
    (node.value().map(|v| v.to_string()).unwrap_or_default(), node.numeric_value())
}

#[test]
fn several_auto_leading_layers_of_different_sizes_read_auto_leading() {
    let (mut app, ids) = three_layers();
    select(&mut app, &ids);
    let h = harness(app);
    let (shown, number) = leading(&h);
    assert!(shown.contains("Auto"), "every selected layer uses auto leading: the field reads (Auto), not {shown:?}");
    assert!(!shown.contains("Mixed") && number.is_none(), "the leading is not mixed and has no one number: {shown:?} {number:?}");
    let (shown, number) = size(&h);
    assert!(number.is_none() && !shown.contains("36") && !shown.contains("24"), "the sizes still differ: {shown:?} {number:?}");
}

#[test]
fn several_layers_whose_styles_differ_leave_the_family_blank() {
    let (mut app, ids) = three_layers();
    select(&mut app, &ids);
    let h = harness(app);
    assert!(family(&h).is_empty(), "the layers' styles differ: the family field is blank, not {:?}", family(&h));
    assert!(!style(&h).contains("Regular") && !style(&h).contains("Bold"), "the style field stays blank: {:?}", style(&h));

    // Control: the same three layers, one at a time, name their family. Layer ids count up across apps, so each fresh
    // document is asked for its own layer at the same position.
    for i in 0..ids.len() {
        let (mut app, fresh) = three_layers();
        select(&mut app, &[fresh[i]]);
        let h = harness(app);
        assert_eq!(family(&h), "Inter", "layer {i} alone shows its family");
    }
}

#[test]
fn one_layer_and_the_unmeasured_cases_keep_todays_display() {
    // One layer whose runs use two styles: its family still shows, the style is blank, and auto leading at its one size
    // shows a number rather than a name.
    let mut app = new_app();
    let id = type_layer(&mut app, 80, "Regular", 36.0);
    app.run("type.setStyle", json!({"layer": id.0, "range": [0, 2], "fontStyle": "Bold"})).unwrap();
    select(&mut app, &[id]);
    let h = harness(app);
    assert_eq!(family(&h), "Inter", "one layer keeps its family although its styles differ");
    assert!(!style(&h).contains("Regular") && !style(&h).contains("Bold"), "its styles differ: {:?}", style(&h));
    let (shown, number) = leading(&h);
    assert!(number.is_some() && !shown.contains("Auto"), "auto leading at one size reads as a number: {shown:?} {number:?}");

    // Several layers in one style at different sizes: the family still shows.
    let mut app = new_app();
    let ids = [type_layer(&mut app, 80, "Regular", 36.0), type_layer(&mut app, 200, "Regular", 24.0)];
    select(&mut app, &ids);
    assert_eq!(family(&harness(app)), "Inter", "the layers share a style: the family shows");

    // A mix of auto and fixed leading (not measured) stays mixed, not Auto.
    let (mut app, ids) = three_layers();
    app.run("type.setStyle", json!({"layer": ids[1].0, "leading": 50})).unwrap();
    select(&mut app, &ids);
    let (shown, number) = leading(&harness(app));
    assert!(
        number.is_none() && shown.parse::<f64>().is_err() && !shown.contains("Auto"),
        "auto and fixed leading together are mixed, with no number and no Auto: {shown:?} {number:?}"
    );
}
