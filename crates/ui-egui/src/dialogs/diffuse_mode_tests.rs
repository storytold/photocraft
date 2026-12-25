//! #29472: Filter › Stylize › Diffuse shows Mode as four radio buttons.

use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

type H = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "filter.stylize.diffuse";
const MODES: [&str; 4] = ["Normal", "Darken Only", "Lighten Only", "Anisotropic"];

fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 64, "height": 32, "background": "white"})).unwrap();
        app
    });
    h.run_steps(3);
    h
}

fn open(h: &mut H) -> DialogId {
    crate::dialogs::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    id
}

fn selected(h: &H) -> Vec<&'static str> {
    MODES.into_iter().filter(|mode| h.get_by_role_and_label(Role::RadioButton, mode).accesskit_node().toggled() == Some(Toggled::True)).collect()
}

fn mode(h: &H, id: DialogId) -> Option<String> {
    fields(h.state(), id).text("mode").map(str::to_owned)
}

fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(3);
}

/// The mode the live preview of the open dialog was asked for by the frames run so far. It only reads: asking here
/// for a preview would hide a dialog that never asks for one. A request that produced no image does not count.
fn previewed_mode(h: &H) -> Option<String> {
    h.state().filter_preview.as_ref().filter(|preview| preview.result.is_some()).and_then(|preview| preview.key.params["mode"].as_str().map(str::to_owned))
}

#[test]
fn mode_is_a_radio_group_remembered_after_ok_only() {
    let mut h = harness();
    let id = open(&mut h);
    let tops: Vec<f32> = MODES.iter().map(|mode| h.get_by_role_and_label(Role::RadioButton, mode).rect().top()).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "one below the other, in order: {tops:?}");
    h.get_by_role_and_label(Role::RadioGroup, "Mode");
    assert_eq!(selected(&h), ["Normal"]);

    click(&mut h, Role::RadioButton, "Anisotropic");
    assert_eq!(mode(&h, id).as_deref(), Some("anisotropic"));
    assert_eq!(previewed_mode(&h).as_deref(), Some("anisotropic"), "a click updates the preview");
    click(&mut h, Role::Button, "OK");

    let id = open(&mut h);
    assert_eq!(selected(&h), ["Anisotropic"], "remembered after OK");
    click(&mut h, Role::RadioButton, "Darken Only");
    assert_eq!(mode(&h, id).as_deref(), Some("darkenOnly"));
    set(h.state_mut(), id, "mode", json!("lightenOnly")).unwrap();
    h.run_steps(3);
    assert_eq!(selected(&h), ["Lighten Only"], "a value set from outside selects its button");

    // Keyboard alone: focus a button, then Space selects it; an arrow key moves the focus to the next one.
    h.get_by_role_and_label(Role::RadioButton, "Normal").focus();
    h.run_steps(2);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(selected(&h), ["Darken Only"], "arrow and Space choose a mode");
    assert_eq!(mode(&h, id).as_deref(), Some("darkenOnly"));
    assert_eq!(previewed_mode(&h).as_deref(), Some("darkenOnly"), "a key choice updates the preview");
    click(&mut h, Role::Button, "Cancel");

    open(&mut h);
    assert_eq!(selected(&h), ["Anisotropic"], "not remembered after Cancel");
}

#[test]
fn a_smart_filter_opens_with_its_own_mode() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#bf8040"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(COMMAND, json!({"mode": "lightenOnly", "seed": 5})).unwrap();
    let state = app.session.active().unwrap();
    let layer = state.active_layer.unwrap();
    let photocraft_doc::LayerContent::Smart(smart) = state.doc.layer(layer).unwrap().content.clone() else { panic!("not a smart object") };
    let ctx = app.ctx().clone();
    crate::smart_ui::open_editor(app, &ctx, layer.0, &smart, 0);
    h.run_steps(4);
    assert_eq!(selected(&h), ["Lighten Only"]);
}
