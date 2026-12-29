//! #12580: with the Spot Healing Brush, the options-bar brush chip and a canvas right-click open the compact tip editor
//! (Size, Hardness, Spacing, the angle/roundness widget, Angle, Roundness and the "Size:" pen control) with no preset
//! list, no search field, no gear and no "Tolerance:" select. Each edit reaches the brush as one `tools.setBrush`, the
//! right-click that opens the popup heals nothing, and the Brush and the Background Eraser keep their own pickers.

use crate::app::framework::BuildApp as _;
use egui::accesskit::Role;
use egui::{Event, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::bg_eraser_popup::{PEN_PRESSURE, size_control};
use crate::state::Tool;

/// Where the picker opens: from the options bar's chip, or on the canvas.
#[derive(Clone, Copy, Debug)]
enum Opened {
    Field,
    Canvas,
}

/// An app with `tool` picked, showing the bar's picker field and the canvas, with the picker opened `how`.
fn opened(tool: Tool, how: Opened) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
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
    match how {
        Opened::Field => h.get_all_by_role(Role::ComboBox).next().expect("the closed brush field").click(),
        Opened::Canvas => {
            let c = h.state().last_canvas_rect.center();
            crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
        }
    }
    h.run_steps(4);
    h
}

/// The top edge of the visible control named `label`.
fn top(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> f32 {
    h.query_all_by_label(label).find(|n| !n.accesskit_node().is_hidden()).unwrap_or_else(|| panic!("{label} shows")).rect().min.y
}

fn shows(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> bool {
    h.query_all_by_label(label).any(|n| !n.accesskit_node().is_hidden())
}

/// The number the spin field named `label` shows.
fn number(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> Option<f64> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label)).and_then(|n| n.accesskit_node().numeric_value())
}

/// The command ids journaled since `from`.
fn since(h: &Harness<'static, Box<PhotocraftApp>>, from: usize) -> Vec<String> {
    h.state().session.journal[from..].iter().map(|(id, _)| id.clone()).collect()
}

#[test]
fn the_chip_and_the_right_click_open_the_compact_tip_editor() {
    for how in [Opened::Field, Opened::Canvas] {
        let h = opened(Tool::SpotHealing, how);
        let order = ["Hardness", "Spacing", "Angle", "Roundness", "Size:"];
        for pair in order.windows(2) {
            assert!(top(&h, pair[0]) < top(&h, pair[1]), "{how:?}: {} above {}", pair[0], pair[1]);
        }
        let brush = &h.state().session.tools.brush;
        let spacing = f64::from(brush.spacing) * 100.0;
        assert!(number(&h, "Spacing").is_some_and(|v| (v - spacing).abs() < 0.5), "{how:?}: Spacing shows the brush's spacing");
        assert!(!shows(&h, "Tolerance:"), "{how:?}: no Tolerance select");
        assert!(h.query_by_label("Brush Preset Options").is_none(), "{how:?}: no gear");
        assert!(h.query_by_label("New Brush Preset").is_none(), "{how:?}: no +");
        assert_eq!(h.query_all_by_role(Role::TextInput).filter(|n| !n.accesskit_node().is_hidden()).count(), 0, "{how:?}: no search field");
        assert_eq!(h.query_all_by_role(Role::ListBox).count(), 0, "{how:?}: no preset list");
    }
}

#[test]
fn the_size_pen_control_is_one_brush_edit() {
    for how in [Opened::Field, Opened::Canvas] {
        let mut h = opened(Tool::SpotHealing, how);
        let journal = h.state().session.journal.len();
        h.get_by_label("Size:").click();
        h.run_steps(3);
        for entry in ["Off", "Pen Pressure", "Stylus Wheel"] {
            assert!(shows(&h, entry), "{how:?}: {entry} is offered");
        }
        h.get_by_label("Pen Pressure").click();
        h.run_steps(3);
        assert_eq!(size_control(&h.state().session.tools.brush), PEN_PRESSURE, "{how:?}: Pen Pressure is the brush's size control");
        assert_eq!(since(&h, journal), ["tools.setBrush"], "{how:?}: one brush edit");
        assert!(shows(&h, crate::bg_eraser_popup::PRESSURE_WARNING), "{how:?}: the tablet warning shows beside Pen Pressure");
    }
}

#[test]
fn a_typed_spacing_applies_at_once_as_one_brush_edit() {
    for how in [Opened::Field, Opened::Canvas] {
        let mut h = opened(Tool::SpotHealing, how);
        let journal = h.state().session.journal.len();
        h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some("Spacing")).expect("the Spacing field").click();
        h.run_steps(1);
        h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        h.event(Event::Text("40".into()));
        h.run_steps(1);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert!((h.state().session.tools.brush.spacing - 0.4).abs() < 1e-4, "{how:?}: the typed Spacing applies");
        assert_eq!(since(&h, journal), ["tools.setBrush"], "{how:?}: one brush edit");
    }
}

#[test]
fn the_opening_right_click_heals_nothing() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // A heal stroke commits in the click's own pass, so its journal entry would be there when the click returns.
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.ui.tool = Tool::SpotHealing;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.sync_views();
    let journal = app.session.journal.len();
    crate::canvas::testing::secondary_click(&mut app, [32.0, 32.0], Modifiers::NONE);
    assert!(crate::brush_picker::opened_at(&app).is_some(), "the right-click opens the picker");
    let ids: Vec<&str> = app.session.journal[journal..].iter().map(|(id, _)| id.as_str()).collect();
    assert!(ids.is_empty(), "the right-click runs no command: {ids:?}");
}

#[test]
fn the_background_eraser_and_the_brush_keep_their_pickers() {
    let h = opened(Tool::BackgroundEraser, Opened::Canvas);
    assert!(shows(&h, "Tolerance:"), "the Background Eraser's popup keeps Tolerance");
    let h = opened(Tool::Brush, Opened::Field);
    assert!(!shows(&h, "Spacing"), "the Brush keeps the Brush Preset picker");
    assert!(h.query_by_label("Brush Preset Options").is_some(), "with its gear");
}
