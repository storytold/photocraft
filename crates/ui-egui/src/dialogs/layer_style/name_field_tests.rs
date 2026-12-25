//! #14852: the Layer Style dialog's Name field holds the active layer's name on every page; OK renames the layer, as the
//! one History state Name Change when nothing else changed; Enter in the field is OK; Cancel and Escape keep the old
//! name; and `ui.dialog.set` drives the field as `name`.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::tests::{HostedLayerStyle, app_with_layer, draft, edit, harness};
use super::{BLENDING, STYLES_PAGE, open};
use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};

/// The layer's name when the dialog opens.
const LAYER: &str = "Top";

/// The name typed over it.
const RENAMED: &str = "Top 2";

/// An app whose active layer is an empty pixel layer named [`LAYER`].
fn app() -> Box<PhotocraftApp> {
    let mut app = app_with_layer(32);
    app.run("layer.renameLayer", json!({"name": LAYER})).unwrap();
    app
}

/// The active layer.
fn active(app: &PhotocraftApp) -> &photocraft_doc::Layer {
    let state = app.session.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap()
}

/// The labels of the History states.
fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries().to_vec()
}

/// The text the dialog's Name field shows; `None` when no Name field is drawn.
fn shown_name(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<String> {
    h.query_all_by_role(Role::TextInput)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with("Name")))
        .and_then(|n| n.accesskit_node().value().map(|value| value.to_string()))
}

/// Replaces the Name field's text with `text` by keyboard, leaving the focus in the field.
fn retype(h: &mut Harness<'static, Box<PhotocraftApp>>, text: &str) {
    h.query_all_by_role(Role::TextInput)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with("Name")))
        .expect("the Name field")
        .click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(2);
}

/// A control request answered at once.
fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _rx) = ControlRequest::new(method, params);
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("{method} must answer immediately") };
    reply
}

#[test]
fn the_name_field_holds_the_layers_name_on_every_page() {
    let mut app = app();
    app.run("layer.layerStyle.dropShadow", json!({"size": 5})).unwrap();
    for select in [None, Some(STYLES_PAGE), Some(BLENDING), Some("dropShadow"), Some("stroke")] {
        let id = open(&mut app, select).unwrap();
        assert_eq!(draft(&app, id).name.as_deref(), Some(LAYER), "{select:?}: the field holds the layer's name");
        crate::dialogs::testing::cancel(&mut app, id).unwrap();
    }

    let mut h = harness(app);
    let id = open(h.state_mut(), Some(STYLES_PAGE)).unwrap();
    h.run_steps(4);
    assert_eq!(shown_name(&h).as_deref(), Some(LAYER), "the dialog draws the Name field with the layer's name");
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
}

#[test]
fn a_new_name_alone_and_ok_renames_the_layer_as_one_name_change() {
    let mut app = app();
    let before = history(&app);
    let id = open(&mut app, Some(BLENDING)).unwrap();
    edit(&mut app, id, |draft| draft.name = Some(RENAMED.into()));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    assert_eq!(active(&app).name, RENAMED, "OK renames the layer");
    let after = history(&app);
    assert_eq!(&after[..before.len()], before.as_slice());
    assert_eq!(&after[before.len()..], ["Name Change"], "a rename alone is one Name Change state");

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(active(&app).name, LAYER, "one Undo puts the old name back");
}

#[test]
fn a_new_name_with_a_style_edit_renames_the_layer_and_applies_the_style() {
    let mut app = app();
    let id = open(&mut app, Some(BLENDING)).unwrap();
    edit(&mut app, id, |draft| {
        draft.style.blending.opacity = 60.0;
        draft.name = Some(RENAMED.into());
    });
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    assert_eq!(active(&app).name, RENAMED, "OK renames the layer");
    assert!(active(&app).opacity < 1.0, "and applies the style edit");
}

/// Not measured in the reference application: an empty Name field keeps the layer's name, and OK does what it did
/// before the field existed.
#[test]
fn an_empty_or_unchanged_name_keeps_the_layers_name() {
    for text in ["", LAYER] {
        let mut app = app();
        let before = history(&app);
        let id = open(&mut app, Some(BLENDING)).unwrap();
        edit(&mut app, id, |draft| draft.name = Some(text.into()));
        crate::dialogs::testing::confirm(&mut app, id).unwrap();

        assert_eq!(active(&app).name, LAYER, "{text:?}");
        let after = history(&app);
        assert!(!after[before.len()..].iter().any(|label| label == "Name Change"), "{text:?}: no Name Change in {after:?}");
    }
}

/// #28440: a name of only spaces is a name, as in the Layers panel's rename field.
#[test]
fn a_name_of_only_spaces_and_ok_renames_the_layer() {
    let mut h = harness(app());
    let before = history(h.state());
    let id = open(h.state_mut(), Some(BLENDING)).unwrap();
    h.run_steps(4);
    retype(&mut h, "   ");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_none(), "Enter closes the dialog");
    assert_eq!(active(h.state()).name, "   ", "the name is stored as typed");
    assert_eq!(&history(h.state())[before.len()..], ["Name Change"]);
}

#[test]
fn enter_in_the_name_field_is_ok() {
    let mut h = harness(app());
    let before = history(h.state());
    let id = open(h.state_mut(), Some(BLENDING)).unwrap();
    h.run_steps(4);
    retype(&mut h, RENAMED);
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_some(), "typing keeps the dialog open");
    assert_eq!(active(h.state()).name, LAYER, "typing alone renames nothing");

    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_none(), "Enter closes the dialog");
    assert_eq!(active(h.state()).name, RENAMED, "Enter is OK");
    assert_eq!(&history(h.state())[before.len()..], ["Name Change"]);
}

#[test]
fn cancel_and_escape_keep_the_old_name() {
    let mut h = harness(app());
    let before = history(h.state());
    for escape in [false, true] {
        let id = open(h.state_mut(), Some(STYLES_PAGE)).unwrap();
        h.run_steps(4);
        retype(&mut h, RENAMED);
        if escape {
            h.key_press(egui::Key::Escape);
            h.run_steps(4);
        } else {
            crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
            h.run_steps(2);
        }
        assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_none(), "escape {escape}: the dialog closes");
        assert_eq!(active(h.state()).name, LAYER, "escape {escape}: the layer keeps its name");
        assert_eq!(history(h.state()), before, "escape {escape}: no History state");
    }
}

#[test]
fn ui_dialog_set_drives_the_name_field() {
    let mut app = app();
    let id = open(&mut app, Some(BLENDING)).unwrap();
    let dialog = id.value().to_string();
    let reply = call(&mut app, "ui.dialog.set", json!({"dialog": dialog, "field": "name", "value": RENAMED}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(draft(&app, id).name.as_deref(), Some(RENAMED));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(active(&app).name, RENAMED, "OK renames the layer to the name set");
}

/// A layer with an effect, opened on that effect's page: the page's show passes leave the style as it was, so a rename
/// alone is still the one Name Change state.
#[test]
fn a_rename_alone_on_an_effect_page_is_one_name_change() {
    let mut app = app();
    app.run("layer.layerStyle.dropShadow", json!({"size": 5})).unwrap();
    let mut h = harness(app);
    let before = history(h.state());
    let id = open(h.state_mut(), Some("dropShadow")).unwrap();
    h.run_steps(4);
    retype(&mut h, RENAMED);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_none(), "Enter closes the dialog");
    assert_eq!(active(h.state()).name, RENAMED, "Enter is OK");
    assert_eq!(&history(h.state())[before.len()..], ["Name Change"]);
}

/// Review of #26241: Use Global Light turned off and back on leaves the draft's own angle (`localAngle`), which the
/// applied effect does not store. The style is still the layer's, so a rename alone is still the one Name Change state.
#[test]
fn a_rename_alone_after_toggling_use_global_light_is_one_name_change() {
    let mut app = app();
    app.run("layer.layerStyle.dropShadow", json!({"size": 5})).unwrap();
    let mut h = harness(app);
    let before = history(h.state());
    let id = open(h.state_mut(), Some("dropShadow")).unwrap();
    h.run_steps(4);
    for _ in 0..2 {
        h.get_by_role_and_label(Role::CheckBox, "Use Global Light").click();
        h.run_steps(3);
    }
    retype(&mut h, RENAMED);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_none(), "Enter closes the dialog");
    assert_eq!(active(h.state()).name, RENAMED, "Enter is OK");
    assert_eq!(&history(h.state())[before.len()..], ["Name Change"]);
}

/// Review of #26241: a layer renamed while the dialog is open (a direct engine command) keeps that name when OK leaves
/// the Name field as it opened.
#[test]
fn an_untouched_name_field_keeps_a_rename_made_while_the_dialog_was_open() {
    const ELSEWHERE: &str = "Renamed elsewhere";
    let mut app = app();
    let id = open(&mut app, Some(BLENDING)).unwrap();
    app.run("layer.renameLayer", json!({"name": ELSEWHERE})).unwrap();
    let before = history(&app);
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    assert_eq!(active(&app).name, ELSEWHERE, "OK does not put the opening name back");
    let after = history(&app);
    assert!(!after[before.len()..].iter().any(|label| label == "Name Change"), "no Name Change in {after:?}");
}
