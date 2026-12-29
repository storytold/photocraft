//! A Vibrance layer's Reset in the Properties bottom row: first the settings the panel found, then 0 (#28971).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;

const RESET: &str = "Reset to defaults";
/// The button's name while its click returns to the settings the panel found.
const RESET_OPENED: &str = "Reset to opened settings";

/// The Properties panel of a Vibrance layer that already has the settings `opening` when the panel first shows it.
fn properties(opening: serde_json::Value) -> (Harness<'static, Box<PhotocraftApp>>, LayerId) {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 16, "height": 8})).unwrap();
    session.execute("layer.newAdjustmentLayer.vibrance", json!({})).unwrap();
    let id = session.active().unwrap().active_layer.unwrap();
    let mut params = opening;
    params["layer"] = json!(id.0);
    session.execute("layer.setAdjustment", params).unwrap();
    show(session, id)
}

/// The Properties panel showing the active layer `id` of `session`.
fn show(session: photocraft_engine::Session, id: LayerId) -> (Harness<'static, Box<PhotocraftApp>>, LayerId) {
    let app = PhotocraftApp::new(session, Default::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(320.0, 900.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                app.frame += 1;
                crate::i18n::with_language(crate::i18n::Lang::EN, || crate::panels::properties::panel(app, ui));
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id)
}

fn adjustment(h: &Harness<'_, Box<PhotocraftApp>>, id: LayerId) -> Adjustment {
    match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Adjustment(a) => a.clone(),
        other => panic!("not an adjustment layer: {}", other.kind_name()),
    }
}

fn steps(h: &Harness<'_, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn disabled(h: &Harness<'_, Box<PhotocraftApp>>) -> bool {
    h.get_by_role_and_label(Role::Button, RESET).accesskit_node().is_disabled()
}

fn reset(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    h.get_by_role_and_label(Role::Button, RESET).click();
    h.run_steps(4);
}

/// An edit in the run of Properties edits, as the panel's controls commit it.
fn edit(h: &mut Harness<'_, Box<PhotocraftApp>>, id: LayerId, mut params: serde_json::Value) {
    let key = crate::adjust_editors::layer_key(h.state(), id, "vibrance");
    params["layer"] = json!(id.0);
    params["coalesce"] = json!(key);
    h.state_mut().run("layer.setAdjustment", params).unwrap();
    h.run_steps(4);
}

const DEFAULTS: Adjustment = Adjustment::Vibrance { vibrance: 0.0, saturation: 0.0, temperature: 0.0, tint: 0.0, use_legacy: false };

#[test]
fn reset_returns_to_the_found_settings_before_the_defaults() {
    let (mut h, id) = properties(json!({"vibrance": 30, "saturation": -10, "useLegacy": true}));
    let found = adjustment(&h, id);
    assert!(!disabled(&h), "live on opening: values are set");
    edit(&mut h, id, json!({"vibrance": 55, "tint": 15, "useLegacy": false}));
    let edited = steps(&h);

    assert!(h.query_by_role_and_label(Role::Button, RESET).is_none(), "the name says what the click does");
    h.get_by_role_and_label(Role::Button, RESET_OPENED).click();
    h.run_steps(4);
    assert_eq!(adjustment(&h, id), found, "first Reset: the settings the panel found");
    assert_eq!(steps(&h), edited, "within the edit's history step");
    assert!(!disabled(&h));

    reset(&mut h);
    assert_eq!(adjustment(&h, id), DEFAULTS, "second Reset: the defaults");
    assert_eq!(steps(&h), edited + 1, "a history step of its own");
    assert!(disabled(&h), "all four values are 0");
    assert!(h.query_by_role_and_label(Role::Button, RESET_OPENED).is_none(), "a dimmed Reset offers nothing to return to");
}

#[test]
fn reset_of_an_unchanged_layer_goes_to_the_defaults() {
    let (mut h, id) = properties(json!({"temperature": 20}));
    let before = steps(&h);
    reset(&mut h);
    assert_eq!(adjustment(&h, id), DEFAULTS);
    assert_eq!(steps(&h), before + 1);
}

#[test]
fn reset_of_a_replaced_adjustment_goes_to_its_own_defaults() {
    let (mut h, id) = properties(json!({"vibrance": 30}));
    h.state_mut().run("layer.replaceAdjustment", json!({"layer": id.0, "kind": "brightnessContrast"})).unwrap();
    h.run_steps(4);
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "brightness": 40})).unwrap();
    h.run_steps(4);
    assert!(matches!(adjustment(&h, id), Adjustment::BrightnessContrast { brightness, .. } if brightness == 40.0));
    reset(&mut h);
    assert!(matches!(adjustment(&h, id), Adjustment::BrightnessContrast { brightness, .. } if brightness == 0.0), "not the Vibrance the panel found");
}

#[test]
fn reset_of_a_layer_opened_with_a_nan_value_goes_to_the_defaults() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 16, "height": 8})).unwrap();
    session.execute("layer.newAdjustmentLayer.vibrance", json!({})).unwrap();
    let id = session.active().unwrap().active_layer.unwrap();
    // A damaged file can hold NaN; the command cannot be given one, so it is put in the document.
    let doc = std::sync::Arc::make_mut(session.active_mut().unwrap().doc_mut());
    doc.layer_mut(id).unwrap().content =
        LayerContent::Adjustment(Adjustment::Vibrance { vibrance: f32::NAN, saturation: 20.0, temperature: 0.0, tint: 0.0, use_legacy: false });
    let (mut h, id) = show(session, id);
    assert!(!disabled(&h), "a value that is not 0 enables Reset");
    assert!(h.query_by_role_and_label(Role::Button, RESET_OPENED).is_none(), "there are no finite opened settings to return to");
    reset(&mut h);
    assert_eq!(adjustment(&h, id), DEFAULTS, "one click clears the bad value");
}

#[test]
fn reset_goes_to_the_defaults_when_the_found_values_were_all_zero() {
    let (mut h, id) = properties(json!({"useLegacy": true}));
    assert!(disabled(&h), "Use Legacy alone leaves nothing to reset");
    edit(&mut h, id, json!({"saturation": 25}));
    let edited = steps(&h);
    reset(&mut h);
    assert_eq!(adjustment(&h, id), DEFAULTS);
    assert_eq!(steps(&h), edited + 1);
}
