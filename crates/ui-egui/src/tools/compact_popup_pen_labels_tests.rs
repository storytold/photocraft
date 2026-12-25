//! #27164: the pen dropdowns of the compact brush popup draw their labels, "Size:" and "Tolerance:", so a user can tell
//! the two apart. Quick Selection and the healing brushes have the "Size:" one alone.

use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

use super::{OFF, PEN_PRESSURE, PRESSURE_WARNING, STYLUS_WHEEL, size_control};
use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The compact popup of `tool`, just reset, opened over the canvas of a new document.
fn popup(tool: Tool) -> H {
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
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let center = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [center.x, center.y]);
    h.run_steps(4);
    h
}

/// Where the text `text` is drawn as a label.
fn drawn(h: &H, text: &str) -> Vec<Rect> {
    h.query_all(by().include_labels())
        .filter(|n| {
            let node = n.accesskit_node();
            node.role() == Role::Label && !node.is_hidden() && (node.label().as_deref() == Some(text) || node.value().as_deref() == Some(text))
        })
        .map(|n| n.rect())
        .collect()
}

fn dropdowns(h: &H, name: &str) -> Vec<Rect> {
    h.query_all_by_role_and_label(Role::ComboBox, name).map(|n| n.rect()).collect()
}

/// The label `text` stands left of its dropdown, on the same line.
fn assert_labelled(h: &H, text: &str, tool: Tool) {
    let (labels, boxes) = (drawn(h, text), dropdowns(h, text));
    let ([label], [select]) = (labels.as_slice(), boxes.as_slice()) else {
        panic!("{tool:?}: one drawn {text:?} label and one dropdown of that name, got {labels:?} and {boxes:?}")
    };
    assert!(label.width() > 0.0 && label.max.x <= select.min.x, "{tool:?} {text}: {label:?} is left of {select:?}");
    assert!(select.y_range().contains(label.center().y), "{tool:?} {text}: {label:?} is on the line of {select:?}");
}

#[test]
fn the_pen_dropdowns_show_their_size_and_tolerance_labels() {
    for tool in [Tool::ColorReplacement, Tool::BackgroundEraser] {
        let h = popup(tool);
        assert_labelled(&h, "Size:", tool);
        assert_labelled(&h, "Tolerance:", tool);
    }
}

#[test]
fn the_tools_without_a_tolerance_dropdown_show_the_size_label_alone() {
    for tool in [Tool::QuickSelection, Tool::Healing, Tool::SpotHealing] {
        let h = popup(tool);
        assert_labelled(&h, "Size:", tool);
        assert!(drawn(&h, "Tolerance:").is_empty() && dropdowns(&h, "Tolerance:").is_empty(), "{tool:?}");
    }
}

#[test]
fn the_labels_change_no_default_and_a_pick_still_lands_in_its_own_setting() {
    let mut h = popup(Tool::ColorReplacement);
    assert_eq!(size_control(&h.state().session.tools.brush), PEN_PRESSURE);
    assert_eq!(h.state().ui.tool_options.cr_tolerance_control, OFF);

    h.get_by_role_and_label(Role::ComboBox, "Tolerance:").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, "Stylus Wheel").click();
    h.run_steps(4);
    assert_eq!(h.state().ui.tool_options.cr_tolerance_control, STYLUS_WHEEL);
    assert_eq!(size_control(&h.state().session.tools.brush), PEN_PRESSURE, "the Size: dropdown is left alone");
}

#[test]
fn the_tablet_warning_stays_beside_its_dropdown() {
    let h = popup(Tool::ColorReplacement);
    let select = dropdowns(&h, "Size:")[0];
    let warnings: Vec<Rect> = h.query_all_by_label(PRESSURE_WARNING).map(|n| n.rect()).collect();
    let [warning] = warnings.as_slice() else { panic!("one warning, beside Size:, got {warnings:?}") };
    assert!(select.y_range().contains(warning.center().y), "{warning:?} is on the line of {select:?}");
    let gap = warning.min.x - select.max.x;
    assert!((0.0..24.0).contains(&gap), "the warning follows the dropdown: {select:?} then {warning:?}");
}
