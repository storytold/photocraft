//! #27599: X and Y of the Clone Source panel are always there, hold whole pixels up to 300000 either way and take a
//! length with its unit, which the field then keeps showing.

use egui::accesskit::Role;
use egui::{Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::panels::preset_panels::clone_offset_readout;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const X: &str = "Clone Source X Offset";
const Y: &str = "Clone Source Y Offset";

/// The Clone Source panel over a 200 x 64 px document at `ppi`, with the Clone Stamp and, if given, a source.
fn panel(ppi: f64, source: Option<[f64; 2]>) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 64, "resolution": ppi})).unwrap();
    app.ui.tool = Tool::CloneStamp;
    crate::paint_mouse::sync_tool_brush(&mut app);
    if let Some(at) = source {
        app.run("cloneSource.set", json!({"source": at})).unwrap();
    }
    let mut h = Harness::builder().with_size(vec2(400.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::panels::preset_panels::clone_source_panel(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn field<'a>(h: &'a H, name: &str) -> Node<'a> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(name)).unwrap_or_else(|| panic!("no field {name}"))
}

/// `text` typed over field `name`, then `Enter`.
fn type_in(h: &mut H, name: &str, text: &str) {
    field(h, name).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

/// Whether field `name` shows `number` in `unit`.
fn shows(h: &H, name: &str, number: f64, unit: &str) -> bool {
    let node = field(h, name);
    let node = node.accesskit_node();
    node.numeric_value().is_some_and(|v| (v - number).abs() < 1e-6) && node.value().is_some_and(|text| text.ends_with(unit))
}

/// The offset the slot stores, in document pixels.
fn stored(h: &H) -> [f64; 2] {
    clone_offset_readout(h.state()).expect("the slot has a source")
}

#[test]
fn a_slot_without_a_source_shows_zero_pixels_and_stores_nothing() {
    let mut h = panel(72.0, None);
    assert!(shows(&h, X, 0.0, "px") && shows(&h, Y, 0.0, "px"));
    let before = h.state().session.presets().clone.clone();
    for typed in ["25", "1 cm"] {
        type_in(&mut h, X, typed);
        assert_eq!(h.state().session.presets().clone, before, "{typed}");
        assert!(shows(&h, X, 0.0, "px"), "{typed}");
    }
}

#[test]
fn offsets_reach_300000_pixels_either_way() {
    let mut h = panel(72.0, Some([20.0, 16.0]));
    for (typed, kept) in [("99999999", 300_000.0), ("-99999999", -300_000.0), ("-123456", -123_456.0)] {
        type_in(&mut h, X, typed);
        assert_eq!(stored(&h)[0], kept, "{typed} in X");
        type_in(&mut h, Y, typed);
        assert_eq!(stored(&h), [kept, kept], "{typed} in Y");
    }
}

#[test]
fn a_typed_fraction_of_a_pixel_becomes_a_whole_pixel() {
    let mut h = panel(72.0, Some([20.0, 16.0]));
    for (name, i) in [(X, 0), (Y, 1)] {
        for (typed, kept) in [("12.6", 13.0), ("-12.6 px", -13.0)] {
            type_in(&mut h, name, typed);
            assert_eq!(stored(&h)[i], kept, "{typed} in {name}");
            assert!(shows(&h, name, kept, "px"), "{typed} in {name}");
        }
    }
}

#[test]
fn a_typed_centimetre_stays_the_unit_until_pixels_are_typed() {
    // 100 px in a centimetre.
    let mut h = panel(254.0, Some([20.0, 16.0]));
    for (typed, shown, unit, pixels) in [("1 cm", 1.0, "cm", 100.0), ("7", 7.0, "cm", 700.0), ("50 px", 50.0, "px", 50.0), ("12", 12.0, "px", 12.0)] {
        type_in(&mut h, X, typed);
        assert!(shows(&h, X, shown, unit), "{typed} shows {:?}", field(&h, X).accesskit_node().value());
        assert!((stored(&h)[0] - pixels).abs() < 1e-6, "{typed}: {:?}", stored(&h));
    }
}

/// Not measured: whether the stroke rounds such an offset. It keeps the typed length.
#[test]
fn a_length_that_is_not_a_whole_pixel_is_kept() {
    let mut h = panel(72.0, Some([20.0, 16.0]));
    type_in(&mut h, Y, "1 cm");
    assert!((stored(&h)[1] - 72.0 / 2.54).abs() < 1e-6, "{:?}", stored(&h));
    assert!(shows(&h, Y, 1.0, "cm"));
}

#[test]
fn the_next_stroke_samples_a_typed_centimetre_away() {
    let mut h = panel(254.0, None);
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 116, "y": 12, "width": 8, "height": 8})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("tools.setBrush", json!({"size": 4, "hardness": 1, "opacity": 1, "flow": 1})).unwrap();
    app.run("cloneSource.set", json!({"source": [20, 16]})).unwrap();
    h.run_steps(2);
    type_in(&mut h, X, "1 cm");
    let app = h.state_mut();
    tool_event(app, ToolEvent::Down { x: 20.0, y: 16.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 20.0, y: 16.0 }, Modifiers::NONE);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let st = app.session.active().unwrap();
    let pixel = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(20, 16);
    assert_eq!(pixel, [1.0, 0.0, 0.0, 1.0], "the red square starts 96 px to the right");
}

#[test]
fn text_that_is_no_number_keeps_the_offset() {
    let mut h = panel(72.0, Some([20.0, 16.0]));
    type_in(&mut h, X, "-14");
    type_in(&mut h, X, "abc");
    assert_eq!(stored(&h)[0], -14.0);
}

#[test]
fn each_slot_keeps_its_own_unit() {
    let mut h = panel(254.0, Some([20.0, 16.0]));
    type_in(&mut h, X, "1 cm");
    let app = h.state_mut();
    app.run("cloneSource.select", json!({"index": 1})).unwrap();
    app.run("cloneSource.set", json!({"source": [20, 16]})).unwrap();
    h.run_steps(4);
    type_in(&mut h, X, "50 px");
    assert!(shows(&h, X, 50.0, "px"));
    h.state_mut().run("cloneSource.select", json!({"index": 0})).unwrap();
    h.run_steps(4);
    assert!(shows(&h, X, 1.0, "cm"), "{:?}", field(&h, X).accesskit_node().value());
}
