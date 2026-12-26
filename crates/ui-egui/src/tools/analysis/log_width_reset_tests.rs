//! #30817: the Measurement Log forgets the column widths the user dragged when its panel is closed and opened again. Its
//! rows and their selection stay, and the widths stay while the panel is only brought to the front.

use egui::accesskit::Role;
use egui::{Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};

const PANEL: &str = "measurementLog";
const RECORD: &str = "image.analysis.recordMeasurements";
type H = Harness<'static, Box<PhotocraftApp>>;

/// An app with the panel open and a log of two rows.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"ruler": ["label", "source", "length"]})).unwrap();
    let ctx = app.ctx().clone();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = crate::state::Tool::Ruler;
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    crate::panel_docking::show_panel(&mut app, PANEL, Some(true)).unwrap();
    app
}

fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                log_panel::body(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, AppTheme::pro());
    h.run_steps(4);
    h
}

fn header(h: &H, name: &str) -> egui::Rect {
    h.query_all_by_role(Role::ColumnHeader)
        .find(|n| n.accesskit_node().label().as_deref() == Some(name))
        .map(|n| n.rect())
        .unwrap_or_else(|| panic!("no {name} header"))
}

fn label_width(h: &H) -> f32 {
    header(h, "Label").width()
}

/// Drags the right edge of the Label header 60 points to the right.
fn widen_label(h: &mut H) {
    let edge = header(h, "Label");
    let from = Pos2::new(edge.max.x, edge.center().y);
    h.hover_at(from);
    h.run_steps(2);
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(from + vec2(30.0, 0.0));
    h.run_steps(2);
    h.hover_at(from + vec2(60.0, 0.0));
    h.run_steps(2);
    h.drop_at(from + vec2(60.0, 0.0));
    h.run_steps(4);
}

fn close(h: &mut H) {
    crate::panel_docking::show_panel(h.state_mut(), PANEL, Some(false)).unwrap();
    h.run_steps(2);
}

fn open(h: &mut H) {
    crate::panel_docking::show_panel(h.state_mut(), PANEL, Some(true)).unwrap();
    h.run_steps(4);
}

#[test]
fn closing_and_reopening_the_panel_brings_back_the_default_widths() {
    let mut h = panel(app());
    let default = label_width(&h);
    widen_label(&mut h);
    let wide = label_width(&h);
    assert!(wide > default + 40.0, "the drag widened the column: {default} -> {wide}");
    close(&mut h);
    open(&mut h);
    assert!((label_width(&h) - default).abs() < 1.0, "default width again: {default}, now {}", label_width(&h));
}

/// Not measured: today's behaviour. Bringing the open panel to the front is not closing it.
#[test]
fn bringing_the_open_panel_to_the_front_keeps_the_widths() {
    let mut h = panel(app());
    widen_label(&mut h);
    let wide = label_width(&h);
    open(&mut h);
    assert!((label_width(&h) - wide).abs() < 1.0, "kept: {wide}, now {}", label_width(&h));
}

#[test]
fn the_reset_leaves_the_rows_and_their_selection_alone() {
    let mut h = panel(app());
    let ids: Vec<u64> = h.state().session.analysis.log.iter().map(|r| r.id).collect();
    h.state_mut().ui.analysis.log_selected = craft::behavior::Selection::new(vec![ids[0]], Some(ids[0]), Some(ids[0]));
    widen_label(&mut h);
    close(&mut h);
    open(&mut h);
    let after: Vec<u64> = h.state().session.analysis.log.iter().map(|r| r.id).collect();
    assert_eq!(after, ids);
    assert_eq!(h.state().ui.analysis.log_selected.items, vec![ids[0]]);
}

/// Closing another panel does not reset the log's widths.
#[test]
fn closing_another_panel_keeps_the_widths() {
    let mut h = panel(app());
    widen_label(&mut h);
    let wide = label_width(&h);
    crate::panel_docking::show_panel(h.state_mut(), "layers", Some(false)).unwrap();
    h.run_steps(2);
    assert!((label_width(&h) - wide).abs() < 1.0);
}
