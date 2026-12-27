//! #28455: Color and vibrance stays chosen for the Adjustment Brush after a change to Lab, where it
//! is greyed, and a click says so instead of painting another adjustment.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

const OPTIONS: &str = "Adjustment:";
const LABEL: &str = "Color and vibrance";

fn click_canvas(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 80.0, y: 80.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 80.0, y: 80.0 }, Modifiers::NONE);
    app.sync_views();
}

#[test]
fn the_choice_stays_in_lab_and_a_click_changes_nothing() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 160, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#806040"})).unwrap();
    app.ui.tool = Tool::AdjustmentBrush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.ui.tool_options.adjustment_brush_kind = "colorVibrance".into();
    app.run("image.mode.lab", json!({})).unwrap();
    app.sync_views();
    let mut h = app_harness(app);
    h.run_steps(4);

    assert_eq!(h.get_by_role_and_label(Role::ComboBox, OPTIONS).accesskit_node().value().as_deref(), Some(LABEL));
    h.get_by_role_and_label(Role::ComboBox, OPTIONS).click();
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::ListBoxOption, LABEL).accesskit_node().is_disabled(), "greyed in the list");
    tap(&mut h, Key::Escape, Modifiers::NONE);

    let st = h.state().session.active().unwrap();
    let (doc, steps, colors) = (st.doc.clone(), st.history.past_len(), [h.state().session.tools.foreground, h.state().session.tools.background]);
    click_canvas(h.state_mut());
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::AlertDialog).count(), 1);
    let app = h.state();
    let st = app.session.active().unwrap();
    assert!(st.doc == doc && st.history.past_len() == steps, "no layer and no step");
    assert_eq!([app.session.tools.foreground, app.session.tools.background], colors);

    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.state_mut().ui.tool_options.adjustment_brush_kind = "light".into();
    let layers = h.state().session.active().unwrap().doc.layers.len();
    click_canvas(h.state_mut());
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), layers + 1, "an enabled entry paints");
}
