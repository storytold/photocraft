//! #11931: the Color Replacement tool's options-bar brush picker and its canvas right-click open the compact brush
//! popup, as in the reference application: Size, Hardness, Spacing, the tip widget, Angle, Roundness and the "Size:"
//! and "Tolerance:" pen selects, with no preset list, search field, gear menu or "+" button. Typed values out of range
//! take the closest value with the range alert; the Brush tool keeps its preset picker.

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

/// Types `text` into the spin field named `label`, then Tab.
fn type_into(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str, text: &str) {
    type_into_then(h, label, text, egui::Key::Tab);
}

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

fn alerts(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().framework.dialogs.open_dialogs().len()
}

#[test]
fn enter_applies_the_value_and_closes_both_brush_picker_forms() {
    for how in [Opened::Canvas, Opened::Field] {
        for (tool, label) in [(Tool::Brush, "Size"), (Tool::ColorReplacement, "Spacing")] {
            let mut h = opened(tool, how);
            type_into_then(&mut h, label, "40", egui::Key::Enter);
            let brush = &h.state().session.tools.brush;
            if tool == Tool::Brush {
                assert_eq!(brush.size, 40.0, "{how:?}: Size commits");
            } else {
                assert!((brush.spacing - 0.4).abs() < 1e-4, "{how:?}: Spacing commits");
            }
            let picker_open = h.query_all_by_role(Role::SpinButton).any(|node| node.accesskit_node().label().as_deref() == Some(label));
            assert!(!picker_open, "{how:?}: {label} closes");
        }
    }
}

#[test]
fn enter_on_a_value_out_of_range_keeps_the_picker_open_under_the_alert() {
    for how in [Opened::Canvas, Opened::Field] {
        for (label, typed) in [("Spacing", "2000"), ("Angle", "9999"), ("Roundness", "500")] {
            let mut h = opened(Tool::ColorReplacement, how);
            type_into_then(&mut h, label, typed, egui::Key::Enter);
            assert_eq!(alerts(&h), 1, "{how:?} {label}: one range alert");
            let picker_open = h.query_all_by_role(Role::SpinButton).any(|node| node.accesskit_node().label().as_deref() == Some(label));
            assert!(picker_open, "{how:?}: {label} stays open under the alert");
        }
    }
}

#[test]
fn both_ways_open_the_compact_popup_in_the_measured_order_with_its_defaults() {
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
    }
}

#[test]
fn the_compact_popup_has_no_presets_search_gear_or_plus() {
    for how in [Opened::Canvas, Opened::Field] {
        let h = opened(Tool::ColorReplacement, how);
        assert!(h.query_all_by_label("Spacing").next().is_some(), "{how:?}: the popup is open");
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
fn values_typed_out_of_range_take_the_closest_with_the_alert() {
    let cases: [(&str, &str, BrushField, f32); 4] = [
        ("Size", "9999", |b| b.size, 5000.0),
        ("Hardness", "150", |b| b.hardness, 1.0),
        ("Spacing", "0", |b| b.spacing, 0.01),
        ("Spacing", "2000", |b| b.spacing, 10.0),
    ];
    for how in [Opened::Canvas, Opened::Field] {
        for (label, typed, read, want) in cases {
            let mut h = opened(Tool::ColorReplacement, how);
            type_into(&mut h, label, typed);
            assert!((read(&h.state().session.tools.brush) - want).abs() < 1e-4, "{how:?} {label} {typed}: the closest value");
            assert_eq!(alerts(&h), 1, "{how:?} {label} {typed}: one range alert");
        }
    }
}

#[test]
fn a_spacing_in_range_opens_no_alert() {
    let mut h = opened(Tool::ColorReplacement, Opened::Canvas);
    type_into(&mut h, "Spacing", "40");
    assert!((h.state().session.tools.brush.spacing - 0.4).abs() < 1e-4);
    assert_eq!(alerts(&h), 0);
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

#[test]
fn the_angle_field_is_the_brushs_angle() {
    let mut h = harness(Tool::ColorReplacement);
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 35}})).unwrap();
    h.run_steps(2);
    open(&mut h, Opened::Canvas);
    assert_eq!(number(&h, "Angle"), 35.0, "the popup shows the brush's angle");
    type_into(&mut h, "Angle", "-20");
    assert_eq!(h.state().session.tools.brush.angle, -20.0, "the popup edits the brush's angle");
    type_into(&mut h, "Roundness", "40");
    assert!((h.state().session.tools.brush.roundness - 0.4).abs() < 1e-4, "and its roundness");
}

#[test]
fn escape_closes_the_canvas_popup_and_opening_it_paints_nothing() {
    let mut h = harness(Tool::ColorReplacement);
    let history = h.state().session.active().unwrap().history.past_len();
    open(&mut h, Opened::Canvas);
    assert!(h.state().ui.brush_picker.is_some());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().ui.brush_picker.is_none(), "Escape closes it");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history, "no stroke and no edit");
}

const TIP_WIDGET: &str = "Tip angle and roundness";

/// Drags the popup's tip widget from its arrow (angle 0 points right) to the upper left: 135 degrees.
fn turn_tip_widget(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let c = h.get_by_label(TIP_WIDGET).rect().center();
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let (from, to) = (c + vec2(28.0, 0.0), c + vec2(-20.0, -20.0));
    for event in [Event::PointerMoved(from), button(from, true), Event::PointerMoved(c + vec2(10.0, -25.0)), Event::PointerMoved(to), button(to, false)] {
        h.event(event);
        h.run_steps(1);
    }
    h.run_steps(2);
}

/// Drags the popup's top roundness dot (at angle 0 the dots sit on the vertical axis, 85 % of the widget's radius from
/// its centre) to `along` of that radius from the centre: the roundness then is about `along`.
fn drag_roundness_dot(h: &mut Harness<'static, Box<PhotocraftApp>>, along: f32) {
    let widget = h.get_by_label(TIP_WIDGET).rect();
    let c = widget.center();
    let radius = widget.height() * 0.5 * 0.85;
    let (from, to) = (c - vec2(0.0, radius), c - vec2(0.0, radius * along));
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    for event in [
        Event::PointerMoved(from),
        button(from, true),
        Event::PointerMoved(c - vec2(0.0, radius * (1.0 + along) * 0.5)),
        Event::PointerMoved(to),
        button(to, false),
    ] {
        h.event(event);
        h.run_steps(1);
    }
    h.run_steps(2);
}

/// #29149: one tip widget, after Spacing and before Angle. The popups that were not measured and the full picker keep
/// it in the head, beside Size and Hardness.
#[test]
fn the_tip_widget_sits_between_spacing_and_angle() {
    for how in [Opened::Canvas, Opened::Field] {
        let h = opened(Tool::ColorReplacement, how);
        let widget = h.get_by_label(TIP_WIDGET).rect();
        assert!(top(&h, "Spacing") < widget.min.y, "{how:?}: below Spacing");
        assert!(widget.max.y <= top(&h, "Angle"), "{how:?}: above Angle");
        for tool in [Tool::BackgroundEraser, Tool::QuickSelection, Tool::Healing, Tool::SpotHealing] {
            let h = opened(tool, how);
            assert!(h.get_by_label(TIP_WIDGET).rect().min.y < top(&h, "Spacing"), "{how:?} {tool:?}: in the head");
        }
        let h = opened(Tool::Brush, how);
        assert!(h.get_by_label(TIP_WIDGET).rect().min.y < top(&h, "Hardness"), "{how:?}: in the full picker's head");
    }
}

#[test]
fn dragging_the_tip_widget_turns_the_brush_in_one_command() {
    for how in [Opened::Canvas, Opened::Field] {
        let mut h = opened(Tool::ColorReplacement, how);
        let journal = h.state().session.journal.len();
        turn_tip_widget(&mut h);
        assert_eq!(h.state().session.tools.brush.angle, 135.0, "{how:?}");
        assert_eq!(number(&h, "Angle"), 135.0, "{how:?}: the field follows");
        let commands: Vec<_> = h.state().session.journal[journal..].iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(commands, ["tools.setBrush"], "{how:?}: one command for the drag");
    }
}

/// A drag on a roundness dot of the moved widget sets the brush's roundness and the Roundness field, leaves the angle,
/// is one command, and Escape takes the roundness back to the value the popup opened with.
#[test]
fn dragging_a_roundness_dot_of_the_tip_widget_sets_the_roundness_and_escape_takes_it_back() {
    for how in [Opened::Canvas, Opened::Field] {
        let mut h = opened(Tool::ColorReplacement, how);
        let journal = h.state().session.journal.len();
        drag_roundness_dot(&mut h, 0.4);
        let brush = &h.state().session.tools.brush;
        assert!((brush.roundness - 0.4).abs() < 0.08, "{how:?}: the roundness follows the dot: {}", brush.roundness);
        assert_eq!(brush.angle, 0.0, "{how:?}: the angle stays");
        assert!((number(&h, "Roundness") - f64::from(brush.roundness) * 100.0).abs() < 1.0, "{how:?}: the field follows");
        let commands: Vec<_> = h.state().session.journal[journal..].iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(commands, ["tools.setBrush"], "{how:?}: one command for the drag");

        let journal = h.state().session.journal.len();
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_label(TIP_WIDGET).is_none(), "{how:?}: Escape closes the popup");
        let brush = &h.state().session.tools.brush;
        assert_eq!((brush.angle, brush.roundness), (0.0, 1.0), "{how:?}: as it opened");
        assert_eq!(h.state().session.journal.len(), journal + 1, "{how:?}: one command");
    }
}

/// Escape takes back what the tip widget set, with the size, in one command; a typed angle stays, as before.
#[test]
fn escape_takes_back_the_tip_widgets_angle_but_not_a_typed_one() {
    for how in [Opened::Canvas, Opened::Field] {
        let mut h = opened(Tool::ColorReplacement, how);
        type_into(&mut h, "Size", "60");
        turn_tip_widget(&mut h);
        let journal = h.state().session.journal.len();
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_label(TIP_WIDGET).is_none(), "{how:?}: Escape closes the popup");
        let brush = &h.state().session.tools.brush;
        assert_eq!((brush.size, brush.angle, brush.roundness), (13.0, 0.0, 1.0), "{how:?}: as it opened");
        assert_eq!(h.state().session.journal.len(), journal + 1, "{how:?}: one command");
        // The next opening starts from the brush as it is then.
        open(&mut h, how);
        type_into(&mut h, "Angle", "35");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!(h.state().session.tools.brush.angle, 35.0, "{how:?}: a typed angle stays");
        open(&mut h, how);
        turn_tip_widget(&mut h);
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!(h.state().session.tools.brush.angle, 35.0, "{how:?}: back to the angle of this opening");
    }
}

/// A roundness typed before the tip widget turned the angle is not the widget's: Escape keeps it.
#[test]
fn escape_keeps_a_typed_roundness_when_the_tip_widget_only_turned_the_angle() {
    for how in [Opened::Canvas, Opened::Field] {
        let mut h = opened(Tool::ColorReplacement, how);
        type_into(&mut h, "Roundness", "40");
        turn_tip_widget(&mut h);
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        let brush = &h.state().session.tools.brush;
        assert_eq!(brush.angle, 0.0, "{how:?}: the widget's angle is taken back");
        assert!((brush.roundness - 0.4).abs() < 1e-4, "{how:?}: the typed roundness stays");
    }
}

/// The popup opens with the focus on the tip widget, not in the Size field, so one Escape closes it.
#[test]
fn one_escape_closes_the_untouched_popup() {
    for how in [Opened::Canvas, Opened::Field] {
        let mut h = opened(Tool::ColorReplacement, how);
        assert!(h.get_by_label(TIP_WIDGET).is_focused(), "{how:?}: the tip widget has the focus");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_label(TIP_WIDGET).is_none(), "{how:?}: closed");
    }
}

/// The names of the controls that `presses` Tabs reach from the opening focus.
fn tab_stops(h: &mut Harness<'static, Box<PhotocraftApp>>, presses: usize) -> Vec<String> {
    let mut stops = Vec::new();
    for _ in 0..presses {
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
        let focused = h.root().children_recursive().find(|node| node.is_focused()).expect("a control has the focus");
        stops.push(focused.accesskit_node().label().unwrap_or_default());
    }
    stops
}

/// Tab goes from the tip widget to Size and on through the rows, as in the popup that has the widget in its head.
#[test]
fn tab_goes_through_the_popup_as_with_the_tip_widget_in_the_head() {
    for how in [Opened::Canvas, Opened::Field] {
        let stops = tab_stops(&mut opened(Tool::ColorReplacement, how), 12);
        assert_eq!(stops[0], "Size", "{how:?}: the first Tab");
        for name in ["Angle", "Roundness", "Tolerance:", TIP_WIDGET] {
            assert!(stops.iter().any(|stop| stop == name), "{how:?}: Tab reaches {name} in {stops:?}");
        }
        assert_eq!(stops, tab_stops(&mut opened(Tool::BackgroundEraser, how), 12), "{how:?}");
    }
}

#[test]
fn the_brush_tool_keeps_its_preset_picker() {
    for how in [Opened::Canvas, Opened::Field] {
        let h = opened(Tool::Brush, how);
        assert!(h.query_by_label("Brush Preset Options").is_some(), "{how:?}: the gear");
        assert!(h.query_by_label("Tolerance:").is_none(), "{how:?}: no compact rows");
        assert!(h.query_by_label("Roundness").is_none(), "{how:?}");
    }
}
