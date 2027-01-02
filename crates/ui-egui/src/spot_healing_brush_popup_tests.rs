//! #12580: with the Spot Healing Brush, a canvas right-click opens the compact tip editor and heals nothing, and an edit
//! in it reaches the brush as one `tools.setBrush`. The rows are the Color Replacement tool's
//! (`color_replacement_popup_tests`) without the "Tolerance:" select (`compact_popup_pen_labels_tests`).

use crate::app::framework::BuildApp as _;
use egui::accesskit::Role;
use egui::{Event, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::bg_eraser_popup::{PEN_PRESSURE, size_control};
use crate::state::Tool;

/// An app with `tool` picked, showing the bar's picker field and the canvas, with the picker opened on the canvas.
fn opened_on_canvas(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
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
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
    h.run_steps(4);
    h
}

fn shows(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> bool {
    h.query_all_by_label(label).any(|n| !n.accesskit_node().is_hidden())
}

/// The command ids journaled since `from`.
fn since(h: &Harness<'static, Box<PhotocraftApp>>, from: usize) -> Vec<String> {
    h.state().session.journal[from..].iter().map(|(id, _)| id.clone()).collect()
}

#[test]
fn the_size_pen_control_and_a_typed_spacing_are_one_brush_edit_each() {
    let mut h = opened_on_canvas(Tool::SpotHealing);
    let journal = h.state().session.journal.len();
    h.get_by_label("Size:").click();
    h.run_steps(3);
    for entry in ["Off", "Pen Pressure", "Stylus Wheel"] {
        assert!(shows(&h, entry), "{entry} is offered");
    }
    h.get_by_label("Pen Pressure").click();
    h.run_steps(3);
    assert_eq!(size_control(&h.state().session.tools.brush), PEN_PRESSURE, "Pen Pressure is the brush's size control");
    assert_eq!(since(&h, journal), ["tools.setBrush"], "one brush edit");
    assert!(shows(&h, crate::bg_eraser_popup::PRESSURE_WARNING), "the tablet warning shows beside Pen Pressure");

    let journal = h.state().session.journal.len();
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some("Spacing")).expect("the Spacing field").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    for digit in ["4", "0"] {
        h.event(Event::Text(digit.into()));
        h.run_steps(1);
    }
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!((h.state().session.tools.brush.spacing - 0.4).abs() < 1e-4, "the typed Spacing applies");
    assert_eq!(since(&h, journal), ["tools.setBrush"], "one brush edit");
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
