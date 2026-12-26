//! #28400: a unit typed into the Line tool's Weight, W or H is understood and stays in the field. `1 cm` in the
//! Weight shows 1 cm and the next bare number is in centimetres; `1 in` in W makes the line 72 px long at 72 ppi.

use craft::ui::runtime::env::UnitKind;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

/// The Line tool's options bar over an 800 x 600 document of `ppi`; `drawn` drags a line 200 px long and 10 px thick.
/// The line is drawn before the bar shows: `tool_event` runs frames of its own in an 800 x 600 window, which cuts the bar.
fn bar(ppi: u32, drawn: bool) -> Bar {
    bar_with(ppi, drawn, |_| {})
}

/// [`bar`] with `set` run before the line is drawn.
fn bar_with(ppi: u32, drawn: bool, set: impl FnOnce(&mut PhotocraftApp)) -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": ppi})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Line;
    app.ui.tool_options.line_weight = 10.0;
    set(&mut app);
    if drawn {
        draw_line(&mut app);
    }
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 600.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn draw_line(app: &mut PhotocraftApp) {
    let none = egui::Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: 300.0, y: 300.0, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: 400.0, y: 300.0, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: 500.0, y: 300.0, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Up { x: 500.0, y: 300.0 }, none);
}

fn field<'h>(h: &'h Bar, label: &str) -> egui_kittest::Node<'h> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
}

/// The text the field shows.
fn shown(h: &Bar, label: &str) -> String {
    field(h, label).value().unwrap_or_default()
}

/// Types `text` over the field's text and commits it with Enter.
fn type_into(h: &mut Bar, label: &str, text: &str) {
    field(h, label).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

/// The live line's length and thickness in pixels.
fn line_size(h: &Bar) -> (f64, f64) {
    let st = h.state().session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    photocraft_engine::vector_cmds::line_frame_size(shape.live.as_ref().expect("a live line")).expect("a line's size")
}

fn steps(h: &Bar) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn the_weight_keeps_a_typed_unit_and_reads_the_next_bare_number_in_it() {
    let mut h = bar(72, false);
    type_into(&mut h, "Weight", "1 cm");
    assert_eq!(shown(&h, "Weight"), "1 cm");
    let weight = |h: &Bar| f64::from(h.state().ui.tool_options.line_weight);
    assert!(near(weight(&h), 28.3465), "1 cm at 72 ppi: {}", weight(&h));

    type_into(&mut h, "Weight", "2.5");
    assert_eq!(shown(&h, "Weight"), "2.5 cm");
    assert!(near(weight(&h), 70.8661), "2.5 cm at 72 ppi: {}", weight(&h));
    assert_eq!(shown(&h, "Stroke width"), format!("{} px", h.state().ui.tool_options.stroke_width), "the stroke width keeps its own unit");
}

#[test]
fn w_and_h_take_a_typed_unit_each_for_itself() {
    let mut h = bar(72, true);
    let before = steps(&h);
    type_into(&mut h, "W", "1 in");
    let (w, thick) = line_size(&h);
    assert!(near(w, 72.0) && near(thick, 10.0), "1 in is 72 px at 72 ppi: {w} x {thick}");
    assert_eq!(steps(&h), before + 1, "one step");
    assert_eq!(shown(&h, "W"), "1 in");
    assert_eq!(shown(&h, "H"), "10 px", "H keeps its own unit");

    type_into(&mut h, "H", "1 cm");
    let (w, thick) = line_size(&h);
    assert!(near(w, 72.0) && near(thick, 28.3465), "1 cm is 28.35 px at 72 ppi: {w} x {thick}");
    assert_eq!((shown(&h, "W").as_str(), shown(&h, "H").as_str()), ("1 in", "1 cm"));

    // A bare number is in the field's unit, and pixels bring it back.
    type_into(&mut h, "W", "2");
    assert!(near(line_size(&h).0, 144.0), "2 in: {}", line_size(&h).0);
    type_into(&mut h, "W", "100 px");
    assert!(near(line_size(&h).0, 100.0), "100 px: {}", line_size(&h).0);
    assert_eq!(shown(&h, "W"), "100 px");
}

#[test]
fn w_converts_at_the_document_s_resolution() {
    let mut h = bar(300, true);
    type_into(&mut h, "W", "1 in");
    assert!(near(line_size(&h).0, 300.0), "1 in at 300 ppi: {}", line_size(&h).0);
    assert_eq!(shown(&h, "W"), "1 in");
}

/// A length outside the bar's units menus converts, and the field keeps the unit it had.
#[test]
fn feet_convert_but_the_field_stays_in_its_unit() {
    let mut h = bar(72, true);
    type_into(&mut h, "W", "1 ft");
    assert!(near(line_size(&h).0, 864.0), "1 ft at 72 ppi: {}", line_size(&h).0);
    assert_eq!(shown(&h, "W"), "864 px");
}

/// An arrowhead line refuses a size under its minimum: neither the line nor the field's unit changes.
#[test]
fn a_refused_size_keeps_the_field_s_unit() {
    let mut h = bar_with(72, true, |app| app.ui.tool_options.arrow_start = true);
    let before = line_size(&h);
    type_into(&mut h, "W", "0.001 in");
    assert!(h.state().ui.status_error, "the size is refused");
    assert_eq!(line_size(&h), before);
    assert!(shown(&h, "W").ends_with(" px"), "{}", shown(&h, "W"));
}

/// 200 px show as a rounded number of inches; Enter over it unchanged is no resize.
#[test]
fn enter_on_an_unchanged_rounded_length_leaves_the_line() {
    let mut h = bar(72, true);
    super::LineField::W.keep(&h.ctx.clone(), UnitKind::Inches);
    h.run_steps(2);
    assert!(shown(&h, "W").ends_with(" in"), "{}", shown(&h, "W"));
    let before = (line_size(&h), steps(&h));
    field(&h, "W").click();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!((line_size(&h), steps(&h)), before);
}

#[test]
fn w_and_h_stay_at_0_px_with_no_line() {
    let mut h = bar(72, false);
    let before = steps(&h);
    for label in ["W", "H"] {
        type_into(&mut h, label, "1 in");
        assert_eq!(shown(&h, label), "0 px");
    }
    assert_eq!(steps(&h), before, "nothing to resize");
}

/// With another layer active W reads 0 px, and an active line shows the field's unit again.
#[test]
fn w_reads_0_px_again_once_the_line_is_not_active() {
    let mut h = bar(72, true);
    let st = h.state().session.active().unwrap();
    let (background, line) = (st.doc.layers.iter().next().unwrap().id.0, st.active_layer.unwrap().0);
    assert_ne!(background, line, "the line is a layer of its own");
    type_into(&mut h, "W", "1 in");
    h.state_mut().run("layer.select", json!({"layer": background})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h, "W"), "0 px");
    h.state_mut().run("layer.select", json!({"layer": line})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h, "W"), "1 in");
}

/// Whether a range alert titled `title` is open.
fn alert_titled(h: &Bar, title: &str) -> bool {
    h.query_all_by_role(Role::AlertDialog).chain(h.query_all_by_role(Role::Dialog)).any(|n| n.accesskit_node().label().as_deref() == Some(title))
}

/// Past its range the Weight takes the end and its alert is titled "Weight", also while it shows centimetres.
#[test]
fn a_weight_past_its_range_in_another_unit_is_still_named_weight() {
    let mut h = bar(72, false);
    type_into(&mut h, "Weight", "1 cm");
    type_into(&mut h, "Weight", "100");
    assert_eq!(h.state().ui.tool_options.line_weight, 1000.0, "100 cm is held to 1000 px");
    assert!(alert_titled(&h, "Weight"), "the range alert is titled Weight");
}

#[test]
fn a_radius_past_its_range_in_another_unit_is_still_named_radius() {
    let mut h = bar(72, false);
    h.state_mut().ui.tool = Tool::Rectangle;
    h.run_steps(2);
    h.state_mut().ui.tool_options.shape_radius_unit = UnitKind::Centimetres;
    h.run_steps(4);
    type_into(&mut h, "Radius", "900000");
    assert!(alert_titled(&h, "Radius"), "the range alert is titled Radius");
}
