//! #11931: the Color Replacement tool's options-bar brush picker and its canvas right-click open the compact brush
//! popup, as in the reference application: Size, Hardness, Spacing, the tip widget, Angle, Roundness and the "Size:"
//! and "Tolerance:" pen selects, with no preset list, search field, gear menu or "+" button. Typed values out of range
//! take the closest value with the range alert.

use crate::app::framework::BuildApp as _;
use egui::accesskit::Role;
use egui::{Event, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::bg_eraser_popup::size_control;
use crate::state::Tool;

/// Where the picker opens: on the canvas by a right-click, or from the options bar's field.
#[derive(Clone, Copy, Debug)]
enum Opened {
    Canvas,
    Field,
}

/// An app with `tool` picked and reset (its measured brush and options), showing the canvas, the bar's picker field
/// and the dialogs.
fn harness(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, crate::tools::tool_reset::RESET, json!({})).unwrap();
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| crate::brush_picker::show_field(ui, app, true));
                crate::canvas::testing::document_area(app, ui);
            });
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// Opens the picker the way `how` says.
fn open(h: &mut Harness<'static, Box<PhotocraftApp>>, how: Opened) {
    match how {
        Opened::Canvas => {
            let c = h.state().last_canvas_rect.center();
            crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
        }
        Opened::Field => {
            h.get_all_by_role(Role::ComboBox).next().expect("the closed brush field").click();
        }
    }
    h.run_steps(4);
}

fn opened(tool: Tool, how: Opened) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(tool);
    open(&mut h, how);
    h
}

/// The top edge of the visible control named `label`.
fn top(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> f32 {
    h.query_all_by_label(label).find(|n| !n.accesskit_node().is_hidden()).unwrap_or_else(|| panic!("{label} shows")).rect().min.y
}

/// The number the spin field named `label` shows.
fn number(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> f64 {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref() == Some(label))
        .and_then(|n| n.accesskit_node().numeric_value())
        .unwrap_or_else(|| panic!("the {label} field"))
}

/// Types `text` into the spin field named `label`, then presses `key` (Enter, or Tab to lose the focus).
fn type_into_then(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str, text: &str, key: egui::Key) {
    let field = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label));
    field.unwrap_or_else(|| panic!("the {label} field")).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(key);
    h.run_steps(3);
}

/// Types `text` into the spin field named `label`, then Enter.
fn type_into_enter(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str, text: &str) {
    type_into_then(h, label, text, egui::Key::Enter);
}

/// Whether the spin field named `label` shows, so the popup is open.
fn shows_field(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> bool {
    h.query_all_by_role(Role::SpinButton).any(|node| node.accesskit_node().label().as_deref() == Some(label))
}

fn alerts(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().framework.dialogs.open_dialogs().len()
}

#[test]
fn enter_applies_the_value_and_closes_both_brush_picker_forms() {
    for (how, tool, label) in [(Opened::Canvas, Tool::Brush, "Size"), (Opened::Field, Tool::ColorReplacement, "Spacing")] {
        let mut h = opened(tool, how);
        type_into_enter(&mut h, label, "40");
        let brush = &h.state().session.tools.brush;
        if tool == Tool::Brush {
            assert_eq!(brush.size, 40.0, "{how:?}: Size commits");
        } else {
            assert!((brush.spacing - 0.4).abs() < 1e-4, "{how:?}: Spacing commits");
        }
        assert!(!shows_field(&h, label), "{how:?}: {label} closes");
        assert_eq!(alerts(&h), 0, "{how:?}: a value in range opens no alert");
    }
}

#[test]
fn both_ways_open_the_compact_popup_in_the_measured_order_with_its_defaults_and_no_presets() {
    for how in [Opened::Canvas, Opened::Field] {
        let h = opened(Tool::ColorReplacement, how);
        let order = ["Hardness", "Spacing", "Angle", "Roundness", "Size:", "Tolerance:"];
        for pair in order.windows(2) {
            assert!(top(&h, pair[0]) < top(&h, pair[1]), "{how:?}: {} above {}", pair[0], pair[1]);
        }
        for (label, want) in [("Size", 13.0), ("Hardness", 100.0), ("Spacing", 25.0), ("Angle", 0.0), ("Roundness", 100.0)] {
            assert_eq!(number(&h, label), want, "{how:?}: {label}");
        }
        let app = h.state();
        assert_eq!(size_control(&app.session.tools.brush), crate::bg_eraser_popup::PEN_PRESSURE, "{how:?}: \"Size:\" is on Pen Pressure");
        assert!(!app.session.tools.brush.pressure_size, "{how:?}: the bar's pressure override stays off");
        assert_eq!(app.ui.tool_options.cr_tolerance_control, crate::bg_eraser_popup::OFF, "{how:?}: \"Tolerance:\" is Off");
        // One triangle: "Size:" is on Pen Pressure and "Tolerance:" is Off.
        let warnings: Vec<_> = h.query_all_by_label(crate::bg_eraser_popup::PRESSURE_WARNING).collect();
        assert_eq!(warnings.len(), 1, "{how:?}: one tablet warning");
        let size_select = top(&h, "Size:");
        assert!((warnings[0].rect().min.y - size_select).abs() < 24.0, "{how:?}: the warning sits next to \"Size:\"");
        assert!(h.query_by_label("Brush Preset Options").is_none(), "{how:?}: no gear");
        assert!(h.query_by_label("New Brush Preset").is_none(), "{how:?}: no +");
        assert!(h.query_by_label("Brush Settings…").is_none(), "{how:?}: no settings button");
        assert_eq!(h.query_all_by_role(Role::TextInput).filter(|n| !n.accesskit_node().is_hidden()).count(), 0, "{how:?}: no search field");
        assert_eq!(h.query_all_by_role(Role::ListBox).count(), 0, "{how:?}: no preset list");
    }
}

/// Reads one field of the brush.
type BrushField = fn(&photocraft_engine::BrushSettings) -> f32;

#[test]
fn enter_on_a_value_out_of_range_takes_the_closest_and_keeps_the_picker_open_under_the_alert() {
    use egui::Key::{Enter, Tab};
    // The last column is the key that commits: Enter, or Tab (focus loss) for one case of each form.
    type Case = (&'static str, &'static str, BrushField, f32, egui::Key);
    let on_canvas: [Case; 2] = [("Spacing", "0", |b| b.spacing, 0.01, Tab), ("Angle", "9999", |b| b.angle, 180.0, Enter)];
    let in_field: [Case; 2] = [("Spacing", "2000", |b| b.spacing, 10.0, Enter), ("Roundness", "500", |b| b.roundness, 1.0, Tab)];
    for (how, cases) in [(Opened::Canvas, on_canvas), (Opened::Field, in_field)] {
        let mut h = harness(Tool::ColorReplacement);
        // A roundness other than the closest value, so taking it shows.
        h.state_mut().run("tools.setBrush", json!({"brush": {"roundness": 0.5}})).unwrap();
        let steps = h.state().session.active().unwrap().history.past_len();
        open(&mut h, how);
        for (label, typed, read, want, key) in cases {
            type_into_then(&mut h, label, typed, key);
            assert!((read(&h.state().session.tools.brush) - want).abs() < 1e-4, "{how:?} {label} {typed} {key:?}: the closest value");
            assert_eq!(alerts(&h), 1, "{how:?} {label} {typed} {key:?}: one range alert");
            assert!(shows_field(&h, label), "{how:?}: {label} stays open under the alert");
            h.get_by_label("OK").click();
            h.run_steps(4);
            assert_eq!(alerts(&h), 0, "{how:?} {label}: OK closes the alert");
        }
        if matches!(how, Opened::Canvas) {
            // Escape closes the canvas popup; opening it and typing into it made no history step.
            h.key_press(egui::Key::Escape);
            h.run_steps(2);
            assert!(h.state().ui.brush_picker.is_none(), "Escape closes the canvas popup");
        }
        assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "{how:?}: no history step");
    }
}

#[test]
fn the_tolerance_control_is_stored_with_the_tool_and_size_with_its_brush() {
    let mut h = opened(Tool::ColorReplacement, Opened::Canvas);
    let eraser_tolerance = h.state().ui.tool_options.bg_tolerance_control.clone();
    h.get_by_label("Tolerance:").click();
    h.run_steps(3);
    h.get_by_label("Stylus Wheel").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.cr_tolerance_control, crate::bg_eraser_popup::STYLUS_WHEEL);
    assert_eq!(h.state().ui.tool_options.bg_tolerance_control, eraser_tolerance, "the Background Eraser keeps its own");
    h.get_by_label("Size:").click();
    h.run_steps(3);
    h.get_by_label("Off").click();
    h.run_steps(3);
    assert_eq!(size_control(&h.state().session.tools.brush), crate::bg_eraser_popup::OFF, "\"Size:\" Off is the brush's");
    // The tool's brush and options travel with it: another tool and back keeps them.
    h.state_mut().ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(h.state_mut());
    h.state_mut().ui.tool = Tool::ColorReplacement;
    crate::paint_mouse::sync_tool_brush(h.state_mut());
    assert_eq!(size_control(&h.state().session.tools.brush), crate::bg_eraser_popup::OFF, "the Color Replacement brush keeps \"Size:\" Off");
    assert_eq!(h.state().ui.tool_options.cr_tolerance_control, crate::bg_eraser_popup::STYLUS_WHEEL);
    // Reset Tool gives the measured defaults back.
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, crate::tools::tool_reset::RESET, json!({})).unwrap();
    assert_eq!(h.state().ui.tool_options.cr_tolerance_control, crate::bg_eraser_popup::OFF);
    assert_eq!(size_control(&h.state().session.tools.brush), crate::bg_eraser_popup::PEN_PRESSURE);
}
