//! #28395: the shape tools' stroke width, Radius, Weight and W/H read the region's decimal mark only. Text they cannot
//! read (the other mark, a percentage, letters) keeps the number it begins with, or the old value when it begins with
//! none, and the "Invalid numeric entry ... Restored last valid value." alert opens once with the field's own range.
//!
//! Each case names its region, whatever the machine's own is.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LiveShape};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const COMMA: &str = "de-DE";
const DOT: &str = "en-US";

/// A field of the bar: its tool, its label, its range as the alert words it, and what reads its value.
#[derive(Clone, Copy)]
struct FieldCase {
    tool: Tool,
    label: &'static str,
    range: [&'static str; 2],
    value: fn(&PhotocraftApp) -> f64,
}

const STROKE_WIDTH: FieldCase =
    FieldCase { tool: Tool::Rectangle, label: "Stroke width", range: ["0", "288"], value: |app| f64::from(app.ui.tool_options.stroke_width) };
const RADIUS: FieldCase =
    FieldCase { tool: Tool::Rectangle, label: "Radius", range: ["0", "150000"], value: |app| f64::from(app.ui.tool_options.corner_radius) };
const WEIGHT: FieldCase = FieldCase { tool: Tool::Line, label: "Weight", range: ["0", "1000"], value: |app| f64::from(app.ui.tool_options.line_weight) };
const W: FieldCase = FieldCase { tool: Tool::Line, label: "W", range: ["1", "300000"], value: |app| line_size(app).0 };
const H_FIELD: FieldCase = FieldCase { tool: Tool::Line, label: "H", range: ["1", "300000"], value: |app| line_size(app).1 };

/// The live line's length and weight.
fn line_size(app: &PhotocraftApp) -> (f64, f64) {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    let Some(LiveShape::Line { from, to, weight }) = &shape.live else { panic!("a live line") };
    ((to[0] - from[0]).hypot(to[1] - from[1]), *weight)
}

/// The options bar of `field`'s tool in `region`: stroke width, Radius and Weight at 10, and for W and H a live line of
/// 200 by 20 px.
fn bar(region: &str, field: FieldCase) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    if matches!(field.label, "W" | "H") {
        app.run("shape.create", json!({"kind": "line", "from": [50, 300], "to": [250, 300], "weight": 20})).unwrap();
    }
    let o = &mut app.ui.tool_options;
    (o.stroke_width, o.corner_radius, o.line_weight) = (10.0, 10.0, 10.0);
    app.sync_views();
    app.ui.tool = field.tool;
    app.framework.use_number_region(region);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_size(vec2(2400.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Types `text` key by key over the whole text of `field` and commits it with `commit`.
fn enter(h: &mut H, field: FieldCase, text: &str, commit: Key) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == field.label))
        .unwrap_or_else(|| panic!("the {} field", field.label))
        .click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    for c in text.chars() {
        h.event(egui::Event::Text(c.into()));
        h.run_steps(1);
    }
    h.key_press(commit);
    h.run_steps(4);
}

/// The messages of the open dialogs.
fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// Commits `text` and checks the value kept, and that the invalid-entry alert opened once with the field's range or, for
/// text the field reads, that no alert did.
fn check(region: &str, field: FieldCase, text: &str, kept: f64, invalid: bool) {
    for commit in [Key::Enter, Key::Tab] {
        let what = format!("{region} {} {text:?} {commit:?}", field.label);
        let mut h = bar(region, field);
        enter(&mut h, field, text, commit);
        let value = (field.value)(h.state());
        assert!((value - kept).abs() < 1e-4, "{what}: kept {value}, want {kept}");
        let shown = messages(&h);
        if !invalid {
            assert!(shown.is_empty(), "{what}: no alert, {shown:?}");
            continue;
        }
        assert_eq!(shown.len(), 1, "{what}: one alert, {shown:?}");
        assert!(shown[0].starts_with("Invalid numeric entry.") && shown[0].ends_with("Restored last valid value."), "{what}: {shown:?}");
        let digits: String = shown[0].chars().filter(|c| c.is_ascii_digit() || c.is_whitespace()).collect();
        assert_eq!(digits.split_whitespace().collect::<Vec<_>>(), field.range, "{what}: the field's range, {shown:?}");
        let open = crate::dialogs::alerts::alerts(h.state());
        crate::dialogs::testing::confirm(h.state_mut(), open[0]).unwrap();
        h.run_steps(4);
        assert!(messages(&h).is_empty(), "{what}: OK closes the alert for good");
        assert!(((field.value)(h.state()) - kept).abs() < 1e-4, "{what}: OK keeps the value");
    }
}

#[test]
fn text_a_shape_field_cannot_read_keeps_its_leading_number_with_the_invalid_entry_alert() {
    for (region, field, text, kept) in [
        (COMMA, STROKE_WIDTH, "12.5", 12.0),
        (COMMA, STROKE_WIDTH, "abc", 10.0),
        (COMMA, RADIUS, "2.5", 2.0),
        (COMMA, RADIUS, "abc", 10.0),
        (COMMA, WEIGHT, "2.5", 2.0),
        (COMMA, WEIGHT, "abc", 10.0),
        (COMMA, W, "100.5", 100.0),
        (COMMA, W, "50%", 50.0),
        (COMMA, W, "abc", 200.0),
        (COMMA, H_FIELD, "12.5", 12.0),
        (DOT, STROKE_WIDTH, "2,5", 2.0),
        (DOT, RADIUS, "2,5", 2.0),
        (DOT, WEIGHT, "2,5", 2.0),
        (DOT, W, "100,5", 100.0),
    ] {
        check(region, field, text, kept, true);
    }
}

#[test]
fn the_other_decimal_mark_is_never_a_thousands_mark_in_a_shape_field() {
    for field in [STROKE_WIDTH, RADIUS, WEIGHT, W, H_FIELD] {
        check(COMMA, field, "1.000", 1.0, true);
        check(DOT, field, "1,000", 1.0, true);
    }
}

#[test]
fn a_shape_field_reads_the_region_s_own_mark_and_other_units_without_an_alert() {
    for field in [STROKE_WIDTH, RADIUS, WEIGHT, W, H_FIELD] {
        check(COMMA, field, "12,5", 12.5, false);
        check(DOT, field, "12.5", 12.5, false);
    }
    // 1 in is 72 px in this 72 px/in document, not the 1 the text begins with.
    check(DOT, W, "1 in", 72.0, false);
}
