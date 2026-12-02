//! #14264: actual accepted Convert to Profile form, its question and all three answers.
use craft::ui::dialog::{DialogId, StackDialog as _, StandardPrompt};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_doc::{Adjustment, Layer, LayerContent};
use serde_json::json;

use super::{alerts, convert_profile_adjustment_alert::ConvertProfileAdjustments};
use crate::PhotocraftApp;

fn fixture(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "depth": depth, "background": "#c81e1e"})).unwrap();
    app.run("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("placed pixels", |doc, active| {
            let bounds = doc.bounds();
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(bounds, &[0.2, 0.3, 0.8, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session
        .edit("fixture", |doc, active| {
            let hue = Layer::new("Hue/Saturation", LayerContent::Adjustment(Adjustment::default_hue_saturation()));
            *active = Some(hue.id);
            doc.layers.push(hue);
            Ok(())
        })
        .unwrap();
    app
}

fn form(app: &mut PhotocraftApp, profile: &str, flatten: bool) -> DialogId {
    crate::filter_dialog::open(app, "edit.convertToProfile").unwrap();
    let id = app.framework.dialogs.get::<HostedParamDialog>().unwrap().id();
    let ctx = app.ctx().clone();
    for (key, value) in [("profile", json!(profile)), ("flatten", json!(flatten))] {
        app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    }
    id
}

fn confirm(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<ConvertProfileAdjustments>(app)
}

fn answer(app: &mut PhotocraftApp, choice: &str) {
    let id = question(app).expect("the adjustment question");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    confirm(app, id);
}

fn has_hue(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.walk().iter().any(|(_, _, layer)| matches!(layer.content, LayerContent::Adjustment(Adjustment::HueSaturation { .. })))
}

#[test]
fn ok_on_the_form_waits_for_the_adjustment_answer_before_converting() {
    let mut app = fixture(8);
    let before = app.session.active().unwrap().doc.clone();
    let id = form(&mut app, "sgray", false);
    let fields = app.framework.dialogs.get::<HostedParamDialog>().unwrap().json_fields().unwrap();
    assert!(fields.get("adjustmentLayers").is_none(), "the answer is not a remembered form option");
    confirm(&mut app, id);
    assert!(question(&app).is_some());
    assert_eq!(*app.session.active().unwrap().doc, *before);
    assert!(app.framework.dialogs.get::<HostedParamDialog>().is_none());
    assert!(app.framework.dialogs.get::<StandardPrompt>().is_some());
}

#[test]
fn ok_discards_hue_retains_smart_and_is_one_undo_step() {
    let mut app = fixture(8);
    let before = app.session.active().unwrap().doc.clone();
    let steps = app.session.active().unwrap().history.past_len();
    let id = form(&mut app, "sgray", false);
    confirm(&mut app, id);
    answer(&mut app, "proceed");
    assert!(!has_hue(&app));
    assert!(app.session.active().unwrap().doc.layers.iter().any(|layer| matches!(layer.content, LayerContent::Smart(_))));
    assert_eq!(app.session.active().unwrap().doc.mode, photocraft_color::ColorMode::Grayscale);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(*app.session.active().unwrap().doc, *before);
}

#[test]
fn cancel_and_escape_leave_document_history_and_preferences_untouched() {
    for escape in [false, true] {
        let mut app = fixture(8);
        let before = app.session.active().unwrap().doc.clone();
        let prefs = serde_json::to_value(app.session.prefs()).unwrap();
        let steps = app.session.active().unwrap().history.past_len();
        let id = form(&mut app, "sgray", false);
        confirm(&mut app, id);
        if escape {
            let ctx = app.ctx().clone();
            let id = question(&app).unwrap();
            crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
        } else {
            answer(&mut app, "cancel");
        }
        assert!(question(&app).is_none());
        assert_eq!(*app.session.active().unwrap().doc, *before);
        assert_eq!(app.session.active().unwrap().history.past_len(), steps);
        assert_eq!(serde_json::to_value(app.session.prefs()).unwrap(), prefs);
        assert!(app.filter_preview.is_none());
    }
}

#[test]
fn flatten_answer_uses_explicit_existing_flatten_command() {
    let mut app = fixture(8);
    let before = app.session.active().unwrap().doc.clone();
    let id = form(&mut app, "sgray", false);
    confirm(&mut app, id);
    answer(&mut app, "alternate");
    assert!(question(&app).is_none());
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.mode, photocraft_color::ColorMode::Grayscale);
    assert_eq!(doc.layers.len(), 1);
    assert!(doc.background().is_some());
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(*app.session.active().unwrap().doc, *before);
}

#[test]
fn prechecked_flatten_and_rgb_destination_do_not_ask() {
    for (profile, flatten) in [("sgray", true), ("adobe-rgb-compat", false)] {
        let mut app = fixture(8);
        let id = form(&mut app, profile, flatten);
        confirm(&mut app, id);
        assert!(question(&app).is_none());
        assert_eq!(has_hue(&app), !flatten);
    }
}

#[test]
fn rgb16_and_rgb32_remain_on_the_existing_non_alert_path() {
    for depth in [16, 32] {
        let mut app = fixture(depth);
        let id = form(&mut app, "sgray", false);
        confirm(&mut app, id);
        assert!(question(&app).is_none());
        assert!(has_hue(&app));
    }
}

#[test]
fn an_answer_keeps_its_requesting_document_when_another_tab_is_active() {
    let mut app = fixture(8);
    let original = app.session.active().unwrap().doc.id;
    let id = form(&mut app, "sgray", false);
    confirm(&mut app, id);
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    let other = app.session.active().unwrap().doc.id;
    answer(&mut app, "proceed");
    assert_eq!(app.session.active().unwrap().doc.id, original);
    assert_eq!(app.session.documents().iter().find(|st| st.doc.id == other).unwrap().doc.mode, photocraft_color::ColorMode::Rgb);
    assert_eq!(app.session.documents().iter().find(|st| st.doc.id == original).unwrap().doc.mode, photocraft_color::ColorMode::Grayscale);
}

#[test]
fn the_warning_shows_three_standard_actions_with_original_wording() {
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = fixture(8);
    let id = form(&mut app, "sgray", false);
    confirm(&mut app, id);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "OK");
    h.get_by_role_and_label(Role::Button, "Cancel");
    h.get_by_role_and_label(Role::Button, "Flatten");
    h.get_by_label_contains("Color Balance, Vibrance and Black & White adjustment layers");
}

#[test]
fn cancel_abandons_a_paused_action_without_running_its_tail() {
    use craft::automation::actions::{Action, ActionStep};
    use photocraft_engine::actions_cmds::ActionsExt;
    let mut app = fixture(8);
    let mut action = Action::new(
        "Gray conversion",
        vec![
            ActionStep::from(("edit.convertToProfile".into(), json!({"profile": "sgray"}))),
            ActionStep::from(("layer.new.layer".into(), json!({"name": "Must not run"}))),
        ],
    );
    action.dialogs.insert(0);
    app.session.actions_mut().list.push(action).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let report = crate::actions::play(&mut app, &json!({"action": "Gray conversion"})).unwrap();
    assert!(report["paused"].is_object());
    let id = app.framework.dialogs.get::<HostedParamDialog>().unwrap().id();
    confirm(&mut app, id);
    assert!(crate::actions::token_of(&app, id).is_some(), "waiting at the question");
    answer(&mut app, "cancel");
    assert!(crate::actions::token_of(&app, id).is_none());
    assert_eq!(*app.session.active().unwrap().doc, *before);
}

#[test]
fn other_adjustment_kinds_keep_the_existing_non_alert_path() {
    let mut app = fixture(8);
    app.session
        .edit("other adjustment", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().content = LayerContent::Adjustment(Adjustment::identity_levels());
            Ok(())
        })
        .unwrap();
    let id = form(&mut app, "sgray", false);
    confirm(&mut app, id);
    assert!(question(&app).is_none());
    assert!(app.session.active().unwrap().doc.layers.iter().any(|layer| matches!(layer.content, LayerContent::Adjustment(Adjustment::Levels { .. }))));
}

const ADDED_GRAY_DISCARD_KINDS: [&str; 3] = ["colorBalance", "vibrance", "blackWhite"];

/// Replace Hue/Saturation with a real command-created new kind, nested beside retained Levels.
fn added_kind_fixture(kind: &str, depth: u32) -> (Box<PhotocraftApp>, photocraft_doc::LayerId) {
    let mut app = fixture(depth);
    app.session
        .edit("remove Hue fixture", |doc, active| {
            doc.remove(active.unwrap()).unwrap();
            *active = doc.layers.last().map(|layer| layer.id);
            Ok(())
        })
        .unwrap();
    app.run(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("nest added kind", |doc, _| {
            let layer = doc.remove(id).unwrap();
            doc.layers.push(Layer::group(
                "Outer",
                vec![Layer::group("Inner", vec![Layer::new("Keep Levels", LayerContent::Adjustment(Adjustment::identity_levels())), layer])],
            ));
            Ok(())
        })
        .unwrap();
    assert!(!has_hue(&app), "Hue/Saturation must not mask the new kind's warning");
    (app, id)
}

#[test]
fn added_kinds_alone_open_the_confirmation_and_ok_discards_nested_layers_once() {
    for kind in ADDED_GRAY_DISCARD_KINDS {
        let (mut app, id) = added_kind_fixture(kind, 8);
        let before = app.session.active().unwrap().doc.clone();
        let history = app.session.active().unwrap().history.past_len();
        let dialog = form(&mut app, "gray-gamma-2.2", false);
        confirm(&mut app, dialog);
        assert!(question(&app).is_some(), "{kind}");
        assert_eq!(*app.session.active().unwrap().doc, *before, "confirmation precedes conversion");
        answer(&mut app, "proceed");
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.mode, photocraft_color::ColorMode::Grayscale);
        assert!(st.doc.layer(id).is_none(), "{kind}");
        assert!(st.doc.walk().iter().any(|(_, _, layer)| layer.name == "Keep Levels"));
        assert!(st.doc.layers.iter().any(|layer| matches!(layer.content, LayerContent::Smart(_))));
        assert_eq!(st.history.past_len(), history + 1);
        assert_eq!(st.history.undo_label(), Some("Convert to Profile"));
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(*app.session.active().unwrap().doc, *before);
    }
}

#[test]
fn cancelling_an_added_kind_question_keeps_the_document_and_history() {
    for kind in ADDED_GRAY_DISCARD_KINDS {
        let (mut app, _) = added_kind_fixture(kind, 8);
        let before = app.session.active().unwrap().doc.clone();
        let history = app.session.active().unwrap().history.past_len();
        let dialog = form(&mut app, "gray-gamma-2.2", false);
        confirm(&mut app, dialog);
        assert!(question(&app).is_some(), "{kind}");
        answer(&mut app, "cancel");
        assert_eq!(*app.session.active().unwrap().doc, *before);
        assert_eq!(app.session.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn added_kinds_keep_unmeasured_ui_depth_and_destination_paths() {
    for kind in ADDED_GRAY_DISCARD_KINDS {
        for (depth, destination) in [(16, "sgray"), (32, "sgray"), (8, "adobe-rgb-compat"), (8, "coated-cmyk"), (8, "lab-d50")] {
            let (mut app, id) = added_kind_fixture(kind, depth);
            let dialog = form(&mut app, destination, false);
            confirm(&mut app, dialog);
            assert!(question(&app).is_none(), "{kind} {depth} {destination}");
            assert!(app.session.active().unwrap().doc.layer(id).is_some(), "{kind} {depth} {destination}");
        }
    }
}

#[test]
fn added_kinds_with_flatten_prechecked_keep_the_existing_single_background_path() {
    for kind in ADDED_GRAY_DISCARD_KINDS {
        let (mut app, _) = added_kind_fixture(kind, 8);
        let dialog = form(&mut app, "gray-gamma-2.2", true);
        confirm(&mut app, dialog);
        assert!(question(&app).is_none(), "{kind}");
        let doc = &app.session.active().unwrap().doc;
        assert_eq!(doc.mode, photocraft_color::ColorMode::Grayscale);
        assert_eq!(doc.layers.len(), 1);
        assert!(doc.background().is_some());
    }
}
