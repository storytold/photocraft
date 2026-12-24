//! #28492: the Crop tool's Fill entry Content-Aware Fill needs exactly one selected layer. Several selected layers, of
//! any kinds and in any order, or no selected layer grey it, `ui.set {cropFill: "contentAware"}` is refused with the
//! reason, and a Fill already on it goes back to the default entry and stays there.

use craft::behavior::geometry::CropBox;
use craft::behavior::kurbo::Rect;
use craft::draw::ui::crop::CropFill;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const ENTRY: &str = "Content-Aware Fill";

/// The Crop tool's options bar over a document with a Background, the pixel layers "A" and "B", the smart objects
/// "Smart 1" and "Smart 2" and the type layer "Type".
fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 120, "height": 90, "background": "white"})).unwrap();
    for name in ["A", "B", "Smart 1", "Smart 2"] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        if name.starts_with("Smart") {
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
    }
    app.run("type.create", json!({"x": 4, "y": 20, "text": "Type", "size": 12})).unwrap();
    app.ui.tool = Tool::Crop;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1800.0, 400.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(move |ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Selects exactly `names`, in that order (the last one becomes the active layer); none clears the selection.
fn select(h: &mut H, names: &[&str]) {
    h.state_mut().run("select.deselectLayers", json!({})).unwrap();
    for (i, name) in names.iter().enumerate() {
        add(h, name, if i == 0 { "replace" } else { "add" });
    }
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), names.len(), "{names:?}");
    h.run_steps(3);
}

fn add(h: &mut H, name: &str, mode: &str) {
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layers.iter().find(|l| l.name == name).map(|l| l.id.0).unwrap_or_else(|| panic!("no layer {name}"));
    h.state_mut().run("layer.select", json!({"layer": layer, "mode": mode})).unwrap();
    h.run_steps(3);
}

fn fill(h: &H) -> CropFill {
    h.state().ui.tool_options.crop.fill
}

/// Whether the opened Fill select offers the entry as pickable.
fn offered(h: &mut H) -> bool {
    h.get_by_role_and_label(Role::ComboBox, "Fill").click();
    h.run_steps(3);
    let enabled = !h.get_by_label(ENTRY).accesskit_node().is_disabled();
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    enabled
}

/// The reply to `ui.set {cropFill: "contentAware"}`.
fn set_content_aware(h: &mut H) -> Value {
    let ctx = h.ctx.clone();
    let (req, _rx) = ControlRequest::new("ui.set", json!({"cropFill": "contentAware"}));
    let Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &req) else { panic!("ui.set: expected an immediate reply") };
    h.run_steps(3);
    reply
}

#[test]
fn several_or_no_selected_layers_grey_the_entry() {
    let mut h = bar();
    let selections: [&[&str]; 9] = [
        &["A", "B"],
        &["Background", "A"],
        &["A", "Background"],
        &["A", "Smart 1"],
        &["Smart 1", "A"],
        &["Smart 1", "Smart 2"],
        &["Type", "A"],
        &["Background", "A", "B"],
        &[],
    ];
    for names in selections {
        select(&mut h, names);
        assert!(!offered(&mut h), "{names:?}: greyed");
        let reply = set_content_aware(&mut h);
        assert_eq!(reply["ok"], json!(false), "{names:?}: {reply}");
        assert!(reply["error"].as_str().is_some_and(|e| e.contains(ENTRY)), "{names:?}: the refusal names the entry: {reply}");
        assert_eq!(fill(&h), CropFill::Background, "{names:?}: unchanged");
    }
    // One of the same pixel layers alone still takes it.
    select(&mut h, &["A"]);
    assert!(offered(&mut h), "one pixel layer");
    assert_eq!(set_content_aware(&mut h)["ok"], json!(true));
    assert_eq!(fill(&h), CropFill::ContentAware);
}

#[test]
fn a_second_layer_or_a_cleared_selection_resets_the_chosen_fill_for_good() {
    let mut h = bar();
    type Change = (&'static str, fn(&mut H));
    let changes: [Change; 2] = [
        ("a second pixel layer added", |h| add(h, "B", "add")),
        ("the layer selection cleared", |h| {
            h.state_mut().run("select.deselectLayers", json!({})).unwrap();
        }),
    ];
    for (case, change) in changes {
        select(&mut h, &["A"]);
        assert_eq!(set_content_aware(&mut h)["ok"], json!(true), "{case}");
        change(&mut h);
        assert_eq!(fill(&h), CropFill::Background, "{case}");
        select(&mut h, &["A"]);
        assert_eq!(fill(&h), CropFill::Background, "{case}: stays after one pixel layer is selected again");
    }
}

/// The `[x, y, width, height]` of layer `name`'s pixels, as `document.inspect` reports them.
fn bounds(h: &mut H, name: &str) -> Value {
    let doc = h.state_mut().run("document.inspect", json!({})).unwrap();
    let layers = doc["layers"].as_array().unwrap();
    layers.iter().find(|l| l["name"] == name).unwrap_or_else(|| panic!("no layer {name}"))["bounds"].clone()
}

/// A frame grown past the right edge with two layers selected and Fill on its default is a plain crop: both layers stay
/// where they are in the image, also when the frame starts inside the canvas and so moves the origin.
#[test]
fn a_crop_with_two_layers_selected_is_plain_and_keeps_both() {
    for left in [0, 5] {
        let mut h = bar();
        select(&mut h, &["A", "B"]);
        for name in ["A", "B"] {
            assert_eq!(bounds(&mut h, name), json!([10, 10, 40, 30]), "{name} before");
        }
        let app = h.state_mut();
        let selected = app.session.active().unwrap().selected_layers().to_vec();
        app.canvas_tools.crop.tool.crop_to(CropBox::new(Rect::new(f64::from(left), 0.0, 170.0, 90.0), 0.0));
        assert!(crate::crop_ui::apply(app));
        let st = app.session.active().unwrap();
        assert_eq!((st.doc.size.width, st.doc.size.height), (170 - left, 90));
        assert_eq!(st.history.undo_label(), Some("Crop"));
        assert_eq!(st.selected_layers(), selected, "both stay selected");
        for name in ["A", "B"] {
            assert_eq!(bounds(&mut h, name), json!([10 - left, 10, 40, 30]), "{name}, frame from {left}");
        }
    }
}
