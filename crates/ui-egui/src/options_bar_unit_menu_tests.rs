//! #16812: a right click on an options-bar length field opens a units menu. Crop W and H list Pixels, Inches,
//! Centimeters, Millimeters, Points, Picas and Columns (the Units preferences' column size), the shape stroke width
//! and Radius the same without Columns; the field's unit is checked. A pick converts the value and keeps the length,
//! for that field alone; a length typed in another unit switches the field to it. Fields without units keep the text
//! edit menu.

use craft::draw::ui::crop::{CropLength, CropRatio};
use craft::ui::runtime::env::UnitKind;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of a 300 ppi document with `tool`, after `prepare` set its options.
fn bar(tool: Tool, prepare: impl FnOnce(&mut PhotocraftApp)) -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 300})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    prepare(&mut app);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The bar's number fields, left to right.
fn spins(h: &Bar) -> Vec<egui_kittest::Node<'_>> {
    let mut spins: Vec<_> = h.query_all_by_role(Role::SpinButton).collect();
    spins.sort_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x));
    spins
}

/// The field named `label`, with or without its caption's colon.
fn field<'a>(h: &'a Bar, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
}

fn shown(node: &egui_kittest::Node<'_>) -> f64 {
    node.accesskit_node().numeric_value().expect("the field's value")
}

/// The open menu's rows, top to bottom: name and whether it is checked.
fn menu_rows(h: &Bar) -> Vec<(String, bool)> {
    let mut rows: Vec<_> = [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio].into_iter().flat_map(|role| h.query_all_by_role(role)).collect();
    rows.sort_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y));
    rows.iter()
        .map(|row| {
            let node = row.accesskit_node();
            (node.label().unwrap_or_default(), node.toggled() == Some(egui::accesskit::Toggled::True))
        })
        .collect()
}

/// Picks the menu row whose name starts with `prefix` (Centimeters / Centimetres).
fn pick(h: &mut Bar, prefix: &str) {
    let rows = menu_rows(h);
    let name = rows.iter().map(|(name, _)| name.clone()).find(|name| name.starts_with(prefix));
    let name = name.unwrap_or_else(|| panic!("{prefix}… is in the menu: {rows:?}"));
    h.get_by_label(&name).click();
    h.run_steps(4);
}

/// Types `text` over the field the bar shows at `index` (left to right) and commits it with Enter.
fn type_at(h: &mut Bar, index: usize, text: &str) {
    spins(h)[index].click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

fn type_into(h: &mut Bar, label: &str, text: &str) {
    let index = spins(h).iter().position(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label));
    type_at(h, index.unwrap_or_else(|| panic!("the {label} field")), text);
}

#[test]
fn crop_w_and_h_list_seven_units_and_a_pick_converts_that_field_alone() {
    let mut h = bar(Tool::Crop, |app| {
        let crop = &mut app.ui.tool_options.crop;
        crop.ratio = CropRatio::Size;
        crop.size.width = Some(CropLength::new(4.0, UnitKind::Inches));
        crop.size.height = Some(CropLength::new(6.0, UnitKind::Inches));
    });
    spins(&h)[0].click_secondary();
    h.run_steps(3);
    let rows = menu_rows(&h);
    let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names.len(), 7, "six lengths and Columns: {names:?}");
    assert_eq!((names.first().copied(), names.last().copied()), (Some("Pixels"), Some("Columns")), "{names:?}");
    let checked: Vec<&str> = rows.iter().filter(|(_, checked)| *checked).map(|(name, _)| name.as_str()).collect();
    assert_eq!(checked, ["Inches"], "W's own unit is checked");

    pick(&mut h, "Centimet");
    let size = h.state().ui.tool_options.crop.size.clone();
    let width = size.width.expect("W keeps a length");
    assert_eq!(width.unit, UnitKind::Centimetres, "W takes the picked unit");
    assert!((width.value - 10.16).abs() < 1e-9, "4 in is 10.16 cm: {width:?}");
    assert_eq!(size.height, Some(CropLength::new(6.0, UnitKind::Inches)), "H keeps its own unit");

    // Columns use the Units preferences' column size.
    type_at(&mut h, 1, "2 col");
    assert_eq!(h.state().ui.tool_options.crop.size.height, Some(CropLength::new(2.0, UnitKind::Columns)), "H takes 2 Columns");
}

#[test]
fn shape_stroke_width_and_radius_list_six_units_and_keep_their_length() {
    let mut h = bar(Tool::Rectangle, |app| {
        app.ui.tool_options.corner_radius = 300.0;
        app.ui.tool_options.stroke_width = 6.0;
    });
    field(&h, "Radius").click_secondary();
    h.run_steps(3);
    let rows = menu_rows(&h);
    let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names.len(), 6, "six lengths, no Columns: {names:?}");
    assert_eq!((names.first().copied(), names.last().copied()), (Some("Pixels"), Some("Picas")), "{names:?}");
    let checked: Vec<&str> = rows.iter().filter(|(_, checked)| *checked).map(|(name, _)| name.as_str()).collect();
    assert_eq!(checked, ["Pixels"], "the Radius shows pixels");

    pick(&mut h, "Centimet");
    let o = h.state().ui.tool_options.clone();
    assert_eq!((o.shape_radius_unit, o.shape_stroke_width_unit), (UnitKind::Centimetres, UnitKind::Pixels), "the Radius alone");
    assert_eq!(o.corner_radius, 300.0, "the radius keeps its length");
    assert!((shown(&field(&h, "Radius")) - 2.54).abs() < 1e-6, "300 px at 300 ppi shows as 2.54 cm");

    // A typed unit becomes the field's; the stored length is the typed one.
    type_into(&mut h, "Stroke width", "1 cm");
    let o = h.state().ui.tool_options.clone();
    assert_eq!(o.shape_stroke_width_unit, UnitKind::Centimetres, "the stroke width shows centimetres");
    assert!((f64::from(o.stroke_width) - 300.0 / 2.54).abs() < 1e-3, "1 cm at 300 ppi: {}", o.stroke_width);
    assert!((shown(&field(&h, "Stroke width")) - 1.0).abs() < 1e-6, "the width shows 1 cm");
    type_into(&mut h, "Radius", "100 px");
    let o = h.state().ui.tool_options.clone();
    assert_eq!((o.corner_radius, o.shape_radius_unit), (100.0, UnitKind::Pixels), "100 px in a cm field");
}

#[test]
fn fields_without_units_keep_the_text_edit_menu() {
    for (tool, label) in [(Tool::RectMarquee, "Feather"), (Tool::Brush, "Opacity")] {
        let mut h = bar(tool, |_| {});
        field(&h, label).click_secondary();
        h.run_steps(3);
        let names: Vec<String> = menu_rows(&h).into_iter().map(|(name, _)| name).collect();
        // Feather's right click is the text edit menu; Opacity's opens nothing of its own.
        assert!(label != "Feather" || !names.is_empty(), "{label}: a right click opens the edit menu");
        assert!(!names.iter().any(|name| name == "Pixels" || name == "Inches"), "{label}: no units menu: {names:?}");
    }
}
