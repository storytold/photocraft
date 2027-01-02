//! #30791: the Measurement Log's buttons: Record Measurements at the left edge, four icon buttons at the right edge,
//! greyed when they have nothing to act on.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};

const RECORD: &str = "Record Measurements";
const SELECT: &str = "Select All";
const DESELECT: &str = "Deselect All";
const EXPORT: &str = "Export selected measurements (CSV)";
const DELETE: &str = "Delete selected measurements";
const ICONS: [&str; 4] = [SELECT, DESELECT, EXPORT, DELETE];
const WIDTH: f32 = 700.0;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The panel over a log with `rows` ruler rows, none selected.
fn panel(rows: usize) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"ruler": ["label", "length"]})).unwrap();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = crate::state::Tool::Ruler;
    let ctx = app.ctx().clone();
    for _ in 0..rows {
        crate::menus::invoke(&mut app, &ctx, "image.analysis.recordMeasurements", json!({})).unwrap();
    }
    app.ui.analysis.log_selected = Default::default();
    let mut h = Harness::builder().with_context(ctx).with_size(vec2(WIDTH, 400.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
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

fn rect(h: &H, name: &str) -> egui::Rect {
    h.get_by_role_and_label(Role::Button, name).rect()
}

/// The icon buttons that take a click.
fn enabled(h: &H) -> Vec<&'static str> {
    ICONS.into_iter().filter(|name| !h.get_by_role_and_label(Role::Button, name).accesskit_node().is_disabled()).collect()
}

fn click(h: &mut H, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_steps(4);
}

fn selected(h: &H) -> usize {
    h.state().ui.analysis.log_selected.items.len()
}

#[test]
fn record_is_at_the_left_edge_and_the_icon_buttons_at_the_right_edge_in_their_order() {
    let h = panel(2);
    let record = rect(&h, RECORD);
    let icons = ICONS.map(|name| rect(&h, name));
    assert!(icons.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "{icons:?}");
    let (left, right, between) = (record.left(), WIDTH - icons[3].right(), icons[0].left() - record.right());
    assert!(left < 24.0 && right < 24.0 && between > 100.0, "left {left}, right {right}, between {between}");
    assert!(icons.iter().all(|icon| icon.y_range().contains(record.center().y)), "one line");
}

#[test]
fn a_button_with_nothing_to_act_on_is_greyed() {
    let h = panel(0);
    assert!(enabled(&h).is_empty(), "an empty log: {:?}", enabled(&h));
    let mut h = panel(2);
    assert_eq!(enabled(&h), [SELECT], "no row is selected");
    click(&mut h, SELECT);
    assert_eq!(selected(&h), 2);
    assert_eq!(enabled(&h), [DESELECT, EXPORT, DELETE], "all rows are selected");
    click(&mut h, DESELECT);
    assert_eq!((selected(&h), enabled(&h)), (0, vec![SELECT]));
    let first = h.state().session.analysis.log[0].id;
    h.state_mut().ui.analysis.log_selected = craft::behavior::Selection::new(vec![first], Some(first), Some(first));
    h.run_steps(4);
    assert_eq!(enabled(&h), ICONS, "one of two rows is selected");
}

#[test]
fn every_button_has_a_tooltip() {
    for (name, tip) in [
        (RECORD, "Record measurements to the Measurement Log"),
        (SELECT, "Select all measurements"),
        (DESELECT, "Deselect all measurements"),
        (EXPORT, "Export selected measurements"),
        (DELETE, DELETE),
    ] {
        let mut h = panel(2);
        let first = h.state().session.analysis.log[0].id;
        h.state_mut().ui.analysis.log_selected = craft::behavior::Selection::new(vec![first], Some(first), Some(first));
        h.run_steps(4);
        let shown = |h: &H| h.query_all_by_label(tip).filter(|node| node.accesskit_node().role() != Role::Button).count();
        assert_eq!(shown(&h), 0, "{name}");
        let at = rect(&h, name).center();
        h.event(egui::Event::PointerMoved(at));
        h.run_steps(90);
        assert!(shown(&h) > 0, "{name} shows its tooltip");
    }
}

/// The names the buttons use are in the icon catalog.
#[test]
fn the_icons_exist() {
    for icon in ["list_checks", "list", "export", "trash"] {
        assert!(craft::ui::primitives::has_icon(&craft::behavior::IconId::new(icon)), "{icon}");
    }
}
