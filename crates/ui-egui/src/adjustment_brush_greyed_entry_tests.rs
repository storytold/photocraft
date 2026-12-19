//! #25443: the options bar keeps a measured unavailable Adjustment Brush choice visible.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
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

#[test]
fn unavailable_adjustment_stays_visible_refuses_the_click_and_can_be_replaced() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for (convert, label) in [("image.mode.bits32", "Color and vibrance"), ("image.mode.grayscale", "Color and vibrance"), ("image.mode.grayscale", "Grain")] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 160, "height": 160, "background": "white"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#806040"})).unwrap();
        app.ui.tool = Tool::AdjustmentBrush;
        crate::paint_mouse::sync_tool_brush(&mut app);
        app.sync_views();
        let mut h = app_harness(app);

        if label == "Grain" {
            // Main lists Grain but does not create Grain layers yet. Supply the stored choice.
            h.state_mut().ui.tool_options.adjustment_brush_kind = "grain".into();
        } else {
            h.get_by_role_and_label(Role::ComboBox, OPTIONS).click();
            h.run_steps(3);
            h.get_by_role_and_label(Role::ListBoxOption, label).click();
            h.run_steps(3);
            assert_eq!(h.state().ui.tool_options.adjustment_brush_kind, "colorVibrance");
        }

        h.state_mut().run(convert, json!({})).unwrap();
        h.state_mut().sync_views();
        h.run_steps(4);
        let choice = h.get_by_role_and_label(Role::ComboBox, OPTIONS).accesskit_node().value();
        assert_eq!(choice.as_deref(), Some(label), "{convert}: the options bar keeps the unavailable choice");

        let state = h.state().session.active().unwrap();
        let layer_id = state.active_layer.unwrap();
        let pixels = state.doc.layer(layer_id).unwrap().surface().unwrap().clone();
        let (layers, history) = (state.doc.walk().len(), state.history.past_len());

        click_canvas(h.state_mut());
        h.run_steps(4);
        assert_eq!(h.query_all_by_role(Role::AlertDialog).count(), 1);
        let dialog = h.get_by_role(Role::AlertDialog);
        assert_eq!(dialog.get_by_label("OK").accesskit_node().role(), Role::Button);
        let fields = h.state().framework.dialogs.open_dialogs();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].fields.as_ref().unwrap()["message"], MESSAGE);
        let state = h.state().session.active().unwrap();
        assert_eq!((state.doc.walk().len(), state.history.past_len()), (layers, history));
        assert_eq!(state.active_layer, Some(layer_id));
        assert!(state.doc.layer(layer_id).unwrap().surface() == Some(&pixels));

        tap(&mut h, Key::Enter, Modifiers::NONE);
        assert!(!h.state().dialog_open());
        h.get_by_role_and_label(Role::ComboBox, OPTIONS).click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::ListBoxOption, "Curves").click();
        h.run_steps(3);
        click_canvas(h.state_mut());
        h.run_steps(4);
        assert!(!h.state().dialog_open());
        let state = h.state().session.active().unwrap();
        assert_eq!((state.doc.walk().len(), state.history.past_len()), (layers + 1, history + 1));
        let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
        assert_eq!(layer.name, "Curves 1");
        assert!(layer.mask.as_ref().unwrap().surface.sample_channel(80, 80, 0) > 0.0);
    }
}
