use std::sync::Arc;

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{ActivateOn, LayerSelect, LayersEvent};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use craft::settings::testing::MemoryFiles;
use egui::{Key, accesskit::Role, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use super::{apply_layers_events, tests::session};
use crate::PhotocraftApp;

const ENTER: &str = "Enter Select and Mask";
const PROPERTIES: &str = "View Mask Properties";
const PREF: &str = "tools.doubleClickLayerMaskLaunchesSelectAndMask";
const ANSWERED: &str = "tools.layerMaskDoubleClickAnswered";
const WORKSPACE: &str = "select.selectAndMask";

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn harness(files: &Arc<MemoryFiles>) -> (AppHarness, LayerId) {
    let (session, layer, _) = session();
    let files = Arc::clone(files);
    let mut h = Harness::builder().with_size(vec2(1280.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::testing::services_over(&files));
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app
    });
    h.run_steps(4);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    (h, LayerId(layer))
}

fn double_click(h: &mut AppHarness, layer: LayerId, part: LayerPart) {
    let ctx = h.ctx.clone();
    let select = LayersEvent::Select(LayerSelect::new(SelectionChange::Set(vec![layer]), Some(part)));
    let activate = LayersEvent::activate(LayerRowKey::Layer(layer), ActivateOn::Thumbnail(part));
    for event in [select, activate] {
        apply_layers_events(h.state_mut(), &ctx, vec![event]);
    }
    h.run_steps(4);
}

fn workspace(h: &AppHarness) -> bool {
    crate::distort_ui::workspace_fields(h.state(), WORKSPACE).is_some()
}

#[test]
fn choosing_properties_is_remembered_when_the_setting_is_reenabled_after_restart() {
    let files = Arc::new(MemoryFiles::new());
    let (mut h, layer) = harness(&files);
    double_click(&mut h, layer, LayerPart::LayerMask);
    assert!(!workspace(&h), "the first double-click waits for the answer");
    assert!(h.query_by_role_and_label(Role::Button, ENTER).is_some());
    assert_eq!(h.state_mut().run("prefs.get", json!({"path": ANSWERED})).unwrap(), false);
    h.get_by_role_and_label(Role::Button, PROPERTIES).click();
    h.run_steps(4);
    assert!(!workspace(&h));
    assert!(h.state().ui.mask_target);
    assert!(crate::panel_docking::is_front(h.state(), "properties"));
    assert!(!h.state().session.prefs().tools.double_click_layer_mask_launches_select_and_mask);
    drop(h);

    let (mut h, layer) = harness(&files);
    assert!(!h.state().session.prefs().tools.double_click_layer_mask_launches_select_and_mask);
    h.state_mut().run("prefs.resetWarningDialogs", json!({})).unwrap();
    assert_eq!(h.state_mut().run("prefs.get", json!({"path": ANSWERED})).unwrap(), true);
    h.state_mut().run("prefs.set", json!({"path": PREF, "value": true})).unwrap();
    double_click(&mut h, layer, LayerPart::LayerMask);
    assert!(workspace(&h), "the stored answer prevents another question");
}

#[test]
fn escape_dismisses_the_question_and_enter_opens_the_workspace() {
    let files = Arc::new(MemoryFiles::new());
    let (mut h, layer) = harness(&files);
    let history = h.state().session.active().unwrap().history.past_len();
    double_click(&mut h, layer, LayerPart::LayerMask);
    assert!(h.query_by_role_and_label(Role::Button, ENTER).is_some());
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Button, ENTER).is_none());
    assert!(!workspace(&h));
    double_click(&mut h, layer, LayerPart::LayerMask);
    assert!(h.query_by_role_and_label(Role::Button, ENTER).is_some(), "dismissal leaves the question unanswered");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(workspace(&h));
    assert!(h.state().session.prefs().tools.double_click_layer_mask_launches_select_and_mask);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
    drop(h);

    // Enter leaves the preference at its default. The answer still has to persist
    // even though only the answered flag changed.
    let (mut h, layer) = harness(&files);
    double_click(&mut h, layer, LayerPart::LayerMask);
    assert!(workspace(&h), "an explicit Enter choice survives restart");
    assert!(h.query_by_role_and_label(Role::Button, ENTER).is_none());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn automation_can_choose_either_layer_mask_action() {
    use crate::control::{ControlRequest, Reply, handle};

    for (choice, opens_workspace) in [(Some("alternate"), false), (Some("proceed"), true), (None, true)] {
        let (mut h, layer) = harness(&Arc::new(MemoryFiles::new()));
        double_click(&mut h, layer, LayerPart::LayerMask);
        let ctx = h.ctx.clone();

        let (invalid, _) = ControlRequest::new("ui.dialog.confirm", json!({"dialog": "top", "choice": "cancel"}));
        assert!(matches!(handle(h.state_mut(), &ctx, &invalid), Reply::Done(reply) if reply["ok"] == false));
        assert_eq!(h.state_mut().run("prefs.get", json!({"path": ANSWERED})).unwrap(), false);

        let mut params = json!({"dialog": "top"});
        if let Some(choice) = choice {
            params["choice"] = json!(choice);
        }
        let (request, _) = ControlRequest::new("ui.dialog.confirm", params);
        let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("expected an immediate prompt answer") };
        assert_eq!(reply["ok"], true, "automation refused {choice:?}: {reply}");
        h.run_steps(4);

        assert_eq!(workspace(&h), opens_workspace);
        if !opens_workspace {
            assert!(crate::panel_docking::is_front(h.state(), "properties"));
        }
        assert_eq!(h.state_mut().run("prefs.get", json!({"path": PREF})).unwrap(), opens_workspace);
        assert_eq!(h.state_mut().run("prefs.get", json!({"path": ANSWERED})).unwrap(), true);
    }
}

#[test]
fn a_vector_mask_or_disabled_setting_leaves_the_question_for_a_later_pixel_mask() {
    let (mut h, layer) = harness(&Arc::new(MemoryFiles::new()));
    double_click(&mut h, layer, LayerPart::VectorMask);
    assert!(h.state().ui.vector_mask_target);
    assert!(h.query_by_role_and_label(Role::Button, ENTER).is_none());
    h.state_mut().run("prefs.set", json!({"path": PREF, "value": false})).unwrap();
    double_click(&mut h, layer, LayerPart::LayerMask);
    assert!(h.state().ui.mask_target);
    assert!(crate::panel_docking::is_front(h.state(), "properties"));
    assert!(!workspace(&h));
    assert!(h.query_by_role_and_label(Role::Button, ENTER).is_none());
    h.state_mut().run("prefs.set", json!({"path": PREF, "value": true})).unwrap();
    double_click(&mut h, layer, LayerPart::LayerMask);
    assert!(h.query_by_role_and_label(Role::Button, ENTER).is_some());
}

#[test]
fn an_answer_does_not_open_the_workspace_for_a_retargeted_channel() {
    let (mut h, layer) = harness(&Arc::new(MemoryFiles::new()));
    double_click(&mut h, layer, LayerPart::LayerMask);
    assert!(h.query_by_role_and_label(Role::Button, ENTER).is_some());
    h.state_mut().run("channel.target.composite", json!({})).unwrap();
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(!workspace(&h));
    double_click(&mut h, layer, LayerPart::LayerMask);
    assert!(h.query_by_role_and_label(Role::Button, ENTER).is_some(), "the question is still unanswered");
}
