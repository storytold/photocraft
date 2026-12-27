//! #12107: with the Healing Brush, the options-bar brush chip and a canvas right-click open the compact tip editor
//! (Size, Hardness, Spacing, the angle/roundness widget, Angle, Roundness and the "Size:" pen control) with no preset
//! list, no search field, no gear and no "Tolerance:" select. The Brush keeps its preset picker.

use crate::app::framework::BuildApp as _;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::bg_eraser_popup::{OFF, size_control};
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

#[test]
fn the_chip_and_the_right_click_open_the_compact_tip_editor() {
    for how in [Opened::Field, Opened::Canvas] {
        let h = opened(Tool::Healing, how);
        let order = ["Hardness", "Spacing", "Angle", "Roundness", "Size:"];
        for pair in order.windows(2) {
            assert!(top(&h, pair[0]) < top(&h, pair[1]), "{how:?}: {} above {}", pair[0], pair[1]);
        }
        // The Healing Brush's default Shape Dynamics are kept, so "Size:" reads Off and shows no tablet warning.
        assert_eq!(size_control(&h.state().session.tools.brush), OFF, "{how:?}: \"Size:\" reads the brush's size control");
        assert!(!shows(&h, crate::bg_eraser_popup::PRESSURE_WARNING), "{how:?}: no warning while Off");
        assert!(!shows(&h, "Tolerance:"), "{how:?}: no Tolerance select");
        assert!(h.query_by_label("Brush Preset Options").is_none(), "{how:?}: no gear");
        assert_eq!(h.query_all_by_role(Role::TextInput).filter(|n| !n.accesskit_node().is_hidden()).count(), 0, "{how:?}: no search field");
        assert_eq!(h.query_all_by_role(Role::ListBox).count(), 0, "{how:?}: no preset list");
    }
}

#[test]
fn the_brush_keeps_the_preset_picker() {
    let h = opened(Tool::Brush, Opened::Field);
    assert!(!shows(&h, "Spacing"), "the Brush keeps the Brush Preset picker");
    assert!(h.query_by_label("Brush Preset Options").is_some(), "with its gear");
}
