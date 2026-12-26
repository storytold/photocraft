//! #28231: OK or Enter in the New Brush dialog without a name says that one is needed and keeps the dialog open.

use craft::ui::dialog::{HostedAlert, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use super::brush_preset_dialog;
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set};

#[test]
fn ok_or_enter_without_a_name_alerts_and_keeps_the_dialog() {
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 700.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default())
    });
    let id = brush_preset_dialog::open(h.state_mut(), None);
    h.run_steps(4);
    set(h.state_mut(), id, "captureSize", json!(true)).unwrap();
    let before = h.state().session.tools.presets.len();
    for (typed, enter) in [("", false), ("   ", true)] {
        set(h.state_mut(), id, "name", json!(typed)).unwrap();
        h.run_steps(2);
        if enter {
            h.key_press(egui::Key::Enter);
        } else {
            h.get_by_label("OK").click();
        }
        h.run_steps(4);
        let app = h.state_mut();
        let alert = app.framework.dialogs.get::<HostedAlert>().unwrap_or_else(|| panic!("{typed:?}: an alert is open")).id();
        app.framework.dialogs.close_by_id(alert);
        h.run_steps(4);
        assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some(), "{typed:?}: the dialog stays open");
        let kept = fields(h.state(), id);
        assert_eq!((kept.text("name"), kept.bool("captureSize")), (Some(typed), Some(true)), "the values are kept");
        assert_eq!(h.state().session.tools.presets.len(), before, "{typed:?}: no preset");
    }
}
