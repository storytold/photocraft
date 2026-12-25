//! The distance labels of the Move tool's ⌘-hover write their numbers as the system's region does (#28935).

use craft::behavior::kurbo::Point;
use egui::{Modifiers, Shape, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::{PhotocraftApp, Tool};
use crate::app::framework::BuildApp as _;

fn collect(shape: &Shape, texts: &mut Vec<String>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, texts)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|shape| collect(&shape.shape, texts)),
        Shape::Text(text) => texts.push(text.galley.text().to_owned()),
        _ => {}
    }
}

/// The texts painted with the pointer over layer A and ⌘ held, B (selected) 280 px below A, in the number region
/// `region` with the rulers in `unit`.
fn painted(region: &str, unit: &str) -> Vec<String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.framework.use_number_region(region);
    app.run("file.new", json!({"width": 1000, "height": 800, "resolution": 72, "background": "white"})).unwrap();
    for (name, x, y, width, height) in [("A", 100, 100, 200, 160), ("B", 225, 540, 150, 120)] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": unit})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.view.extras = true;
    app.ui.view.show.smart_guides = true;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 0.5;
    v.center = [500.0, 400.0];
    v.clear_pending();
    h.run_steps(4);
    crate::canvas::testing::shown(h.state_mut());
    let at = crate::canvas::testing::view(h.state()).unwrap().to_screen(Point::new(200.0, 180.0));
    h.event(egui::Event::ModifiersChanged(Modifiers::COMMAND));
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(3);
    let mut texts = Vec::new();
    for shape in &h.output().shapes {
        collect(&shape.shape, &mut texts);
    }
    texts
}

#[test]
fn distance_labels_use_the_regions_decimal_sign() {
    for (region, unit, label) in [("de-DE", "cm", "9,88 cm"), ("en-US", "cm", "9.88 cm"), ("de-DE", "pixels", "280 px")] {
        let texts = painted(region, unit);
        assert!(texts.iter().any(|text| text == label), "{region}, {unit}: {texts:?}");
    }
}

#[test]
fn an_exact_half_rounds_away_from_zero_as_the_other_ruler_readouts_do() {
    use std::sync::Arc;

    use craft::i18n::Format;
    use craft::ui::runtime::env::{Env, PointSize, Units, Words};
    use photocraft_engine::prefs::{Unit, UnitsAndRulers};

    let words = Env::of_root(&egui::Context::default()).words();
    let units = Units::new(Arc::new(Format::from_tag("de-DE")), words, Arc::new(Words::english()), PointSize::PostScript);
    let prefs = UnitsAndRulers { rulers: Unit::Points, ..Default::default() };
    // 5 px at 288 ppi are 1.25 pt.
    assert_eq!(crate::prefs::ruler_length(&units, &prefs, 5.0, 288.0, 1000.0), "1,3 pt");
}
