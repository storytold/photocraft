//! #12547: the Remove tool's options bar has a plain Size field (1-5000 whole pixels, a one-slider popup, the range
//! alert) and the Pressure for size toggle on its own brush, instead of the brush preset field and the Brush Settings
//! toggle. Spot Healing keeps the preset field.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const PRESSURE: &str = "Always use pressure for size";

fn bar(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn size_field<'a>(h: &'a H) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Size")).expect("the Size field")
}

fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

fn type_size(h: &mut H, text: &str) {
    size_field(h).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn has_brush_preset_field(h: &H) -> bool {
    h.query_all_by_role(Role::Group).any(|n| n.accesskit_node().label().is_some_and(|l| l == "Brush Preset"))
}

#[test]
fn the_remove_bar_has_a_size_field_instead_of_the_brush_preset_field() {
    let h = bar(Tool::Remove);
    assert!(!has_brush_preset_field(&h), "no brush preset field");
    assert!(h.query_by_label("Toggle the Brush Settings panel").is_none(), "no Brush Settings toggle");
    let size = size_field(&h);
    assert_eq!(size.accesskit_node().description().as_deref(), Some("Set the brush size"));
    let brushed = h.get_by_label("Add to brushed area").rect();
    assert!(brushed.right() <= size.rect().left(), "Size follows the Add/Subtract pair");
    let pressure = h.get_by_label(PRESSURE).rect();
    assert!(size.rect().right() <= pressure.left(), "Pressure for size follows Size");
    // The other brush-like tools keep the preset field.
    assert!(has_brush_preset_field(&bar(Tool::SpotHealing)), "Spot Healing keeps the brush preset field");
}

#[test]
fn a_size_past_1_to_5000_takes_the_closest_value_with_the_alert() {
    for (typed, kept) in [("0", 1.0), ("9999", 5000.0)] {
        let mut h = bar(Tool::Remove);
        type_size(&mut h, typed);
        assert_eq!(h.state().session.tools.brush.size, kept, "{typed}");
        assert_eq!(alerts(&h), ["An integer between 1 and 5000 is required. Closest value inserted.".to_string()], "{typed}");
    }
    let mut h = bar(Tool::Remove);
    type_size(&mut h, "120");
    assert_eq!(h.state().session.tools.brush.size, 120.0);
    assert!(alerts(&h).is_empty());
}

#[test]
fn the_size_arrow_opens_one_slider() {
    let mut h = bar(Tool::Remove);
    let field = size_field(&h).rect();
    let arrow = h
        .query_all_by_role(Role::Button)
        .filter(|n| n.accesskit_node().label().is_some_and(|l| l == "Slider"))
        .find(|n| field.contains(n.rect().center()))
        .expect("the Size field's arrow")
        .rect();
    h.hover_at(arrow.center());
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: arrow.center(), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: arrow.center(), button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    h.run_steps(3);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 1, "one size slider");
}

#[test]
fn pressure_for_size_is_off_until_turned_on_and_reset_tool_turns_it_off() {
    let mut h = bar(Tool::Remove);
    // Its tooltip reads as its name, "Always use pressure for size", which the tree does not repeat as a description.
    let toggle = h.get_by_label(PRESSURE);
    assert!(!h.state().session.tools.brush.pressure_size, "off by default");
    toggle.click();
    h.run_steps(3);
    assert!(h.state().session.tools.brush.pressure_size, "the click turned it on");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "tool.reset", json!({})).unwrap();
    h.run_steps(3);
    assert!(!h.state().session.tools.brush.pressure_size, "Reset Tool turns it off");
}

/// An app started from saved preferences, as a relaunch reads them.
fn relaunched(mut prefs: serde_json::Value) -> Box<PhotocraftApp> {
    use craft::settings::{Location, OpenOptions, Settings, SettingsFiles, SettingsStore};
    const DIR: &str = "/memory/remove-size-field";
    prefs["schema_version"] = json!(<photocraft_engine::prefs::SavedPrefs as Settings>::SCHEMA_VERSION);
    let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
    files.write(&std::path::Path::new(DIR).join("config.toml"), &toml::to_string(&prefs).unwrap()).unwrap();
    let options = OpenOptions::new(Location::Dir(DIR.into())).files(files);
    let services = crate::Services { settings: Some(SettingsStore::<photocraft_engine::prefs::SavedPrefs>::open_with(options)), ..Default::default() };
    PhotocraftApp::new(photocraft_engine::Session::new(), services)
}

/// A Remove brush an older build saved while the bar had the brush preset field: Size on Pen Pressure.
fn old_remove_brush(pressure_size: bool) -> serde_json::Value {
    json!({"size": 37, "pressureSize": pressure_size, "shapeDynamics": {"enabled": true, "size": {"control": "penPressure"}}})
}

#[test]
fn a_remembered_remove_brush_drops_its_pen_pressure_size_control_and_keeps_the_toggle() {
    use crate::bg_eraser_popup::{OFF, size_control};
    for pressure_size in [false, true] {
        // Remembered for Remove while another tool owns the session brush: Remove's brush comes back on selection.
        let brushes = json!({"Remove": old_remove_brush(pressure_size)});
        let mut app = relaunched(json!({"selectedTool": "Healing", "toolBrushes": {"owner": "Healing", "brushes": brushes}}));
        app.ui.tool = Tool::Remove;
        crate::paint_mouse::sync_tool_brush(&mut app);
        let b = &app.session.tools.brush;
        assert_eq!(size_control(b), OFF, "the toggle is Remove's only size control");
        assert_eq!((b.size, b.pressure_size), (37.0, pressure_size), "the saved size and toggle stay");

        // Remove owns the session brush at launch: the remembered last brush is Remove's.
        let app = relaunched(
            json!({"selectedTool": "Remove", "lastBrush": {"brush": old_remove_brush(pressure_size)}, "toolBrushes": {"owner": "Remove", "brushes": {}}}),
        );
        assert_eq!(app.ui.brush_tool, Tool::Remove);
        let b = &app.session.tools.brush;
        assert_eq!(size_control(b), OFF, "the toggle is Remove's only size control");
        assert_eq!((b.size, b.pressure_size), (37.0, pressure_size), "the saved size and toggle stay");
    }
}

#[test]
fn other_tools_keep_a_remembered_pen_pressure_size_control() {
    let brushes = json!({"Healing": old_remove_brush(false)});
    let mut app =
        relaunched(json!({"selectedTool": "Remove", "lastBrush": {"brush": old_remove_brush(false)}, "toolBrushes": {"owner": "Eraser", "brushes": brushes}}));
    app.ui.tool = Tool::Healing;
    crate::paint_mouse::sync_tool_brush(&mut app);
    assert_eq!(crate::bg_eraser_popup::size_control(&app.session.tools.brush), crate::bg_eraser_popup::PEN_PRESSURE);
}
