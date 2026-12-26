//! #25443, in Lab #28455: the options bar keeps a measured unavailable Adjustment Brush choice visible.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

const OPTIONS: &str = "Adjustment:";
const MESSAGE: &str = "Could not complete your request because the tool has an unavailable adjustment type selected for the current image mode.";

fn click_canvas(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 80.0, y: 80.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 80.0, y: 80.0 }, Modifiers::NONE);
    app.sync_views();
}

/// The Adjustment Brush on a 160 x 160 document with a filled pixel layer active.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 160, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#806040"})).unwrap();
    app.ui.tool = Tool::AdjustmentBrush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.sync_views();
    app
}

fn choice(h: &Harness<'_, Box<PhotocraftApp>>) -> Option<String> {
    h.get_by_role_and_label(Role::ComboBox, OPTIONS).accesskit_node().value()
}

fn pick(h: &mut Harness<'_, Box<PhotocraftApp>>, label: &str) {
    h.get_by_role_and_label(Role::ComboBox, OPTIONS).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, label).click();
    h.run_steps(3);
}

#[test]
fn unavailable_adjustment_stays_visible_refuses_the_click_and_can_be_replaced() {
    const LABEL: &str = "Color and vibrance";
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app());
    pick(&mut h, LABEL);
    assert_eq!(h.state().ui.tool_options.adjustment_brush_kind, "colorVibrance");

    h.state_mut().run("image.mode.grayscale", json!({})).unwrap();
    h.state_mut().sync_views();
    h.run_steps(4);
    assert_eq!(choice(&h).as_deref(), Some(LABEL), "the options bar keeps the unavailable choice");
    h.get_by_role_and_label(Role::ComboBox, OPTIONS).click();
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::ListBoxOption, LABEL).accesskit_node().is_disabled(), "greyed in the list");
    tap(&mut h, Key::Escape, Modifiers::NONE);

    let state = h.state().session.active().unwrap();
    let (layers, history) = (state.doc.walk().len(), state.history.past_len());
    click_canvas(h.state_mut());
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::AlertDialog).count(), 1);
    assert_eq!(h.get_by_role(Role::AlertDialog).get_by_label("OK").accesskit_node().role(), Role::Button);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    assert!(!h.state().dialog_open());

    pick(&mut h, "Curves");
    click_canvas(h.state_mut());
    h.run_steps(4);
    assert!(!h.state().dialog_open());
    let state = h.state().session.active().unwrap();
    assert_eq!((state.doc.walk().len(), state.history.past_len()), (layers + 1, history + 1));
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    assert_eq!(layer.name, "Curves 1");
    assert!(layer.mask.as_ref().unwrap().surface.sample_channel(80, 80, 0) > 0.0);
}

/// Every measured mode change that greys the choice (in Lab #28455): the click opens the alert and changes nothing.
#[test]
fn a_click_with_an_unavailable_adjustment_changes_nothing_in_every_measured_mode() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for (convert, kind) in [
        ("image.mode.bits32", "colorVibrance"),
        ("image.mode.lab", "colorVibrance"),
        ("image.mode.grayscale", "colorVibrance"),
        ("image.mode.grayscale", "grain"),
    ] {
        let mut app = app();
        app.ui.tool_options.adjustment_brush_kind = kind.into();
        app.run(convert, json!({})).unwrap();
        app.sync_views();
        let state = app.session.active().unwrap();
        let (doc, history) = (state.doc.clone(), state.history.past_len());
        let colours = (app.session.tools.foreground, app.session.tools.background);

        click_canvas(&mut app);
        let open = app.framework.dialogs.open_dialogs();
        assert_eq!(open.len(), 1, "{convert}, {kind}");
        assert_eq!(open[0].fields.as_ref().unwrap()["message"], MESSAGE, "{convert}, {kind}");
        let state = app.session.active().unwrap();
        assert!(*state.doc == *doc && state.history.past_len() == history, "{convert}, {kind}: no layer and no step");
        assert_eq!((app.session.tools.foreground, app.session.tools.background), colours, "{convert}, {kind}");
        assert_eq!(super::unavailable_kind(&app), Some(kind), "{convert}: what the options bar shows");
    }
}
