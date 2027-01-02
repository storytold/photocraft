//! #14207: Edit › Auto-Blend Layers opens the reference application's dialog: a Blend Method group with the radios
//! Panorama and Stack Images, each with a picture under it, then the boxes Seamless Tones and Colors and Content-Aware
//! Fill Transparent Areas, OK and Cancel on the right. Switching the method greys nothing and keeps both boxes, a
//! picture takes no press, Halo Control and Depth Map are not shown (the command keeps them), the dialog reopens with
//! the last OK'd values and Cancel stores nothing, Enter runs OK and Escape cancels.

use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

const COMMAND: &str = "edit.autoBlendLayers";
const SEAMLESS: &str = "Seamless Tones and Colors";
const FILL: &str = "Content-Aware Fill Transparent Areas";

type H = Harness<'static, Box<PhotocraftApp>>;

/// Layer `id` filled with grey and a few blocks over the rectangle at (x, y), 160 x 120 px.
fn paint(app: &mut PhotocraftApp, id: LayerId, x: i32, y: i32, shade: f32) {
    app.session
        .edit("paint", |doc, _| {
            let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            surf.fill_rect(photocraft_geom::Rect::new(x, y, x + 160, y + 120), &[shade, shade, shade, 1.0]);
            for k in 0..6 {
                let (bx, by) = (x + 10 + 24 * k, y + 20 + 12 * (k % 3));
                surf.fill_rect(photocraft_geom::Rect::new(bx, by, bx + 14, by + 10), &[0.9, 0.2 * k as f32, 0.3, 1.0]);
            }
            Ok(())
        })
        .unwrap();
}

/// A 240 x 140 document with two overlapping pixel layers, both selected: Auto-Blend can run on it.
fn two_layers(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 240, "height": 140, "background": "transparent"})).unwrap();
    let mut ids = Vec::new();
    for (name, x, shade) in [("A", 10, 0.5), ("B", 70, 0.4)] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        let id = app.session.active().unwrap().active_layer.unwrap();
        paint(app, id, x, 10, shade);
        ids.push(id);
    }
    app.run("layer.select", json!({"layer": ids[0].0})).unwrap();
    app.run("layer.select", json!({"layer": ids[1].0, "mode": "add"})).unwrap();
}

/// The app's dialogs over the two-layer document, without the rest of the window, before the dialog opens.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    two_layers(&mut app);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1600.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(3);
    h
}

/// Opens the dialog through the menu and draws a few frames.
fn open(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    id
}

fn dialog() -> (H, DialogId) {
    let mut h = harness();
    let id = open(&mut h);
    (h, id)
}

fn checked(h: &H, role: Role, label: &str) -> bool {
    h.get_by_role_and_label(role, label).accesskit_node().toggled() == Some(Toggled::True)
}

fn disabled(h: &H, role: Role, label: &str) -> bool {
    h.get_by_role_and_label(role, label).accesskit_node().is_disabled()
}

/// The params OK would send.
fn sent(h: &H, id: DialogId) -> Value {
    crate::filter_dialog::command_params(COMMAND, fields(h.state(), id))
}

fn click(h: &mut H, label: &str, role: Role) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(3);
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn switching_the_method_greys_nothing_and_keeps_both_boxes() {
    let (mut h, id) = dialog();
    click(&mut h, SEAMLESS, Role::CheckBox);
    click(&mut h, FILL, Role::CheckBox);
    for method in ["Stack Images", "Panorama", "Stack Images"] {
        click(&mut h, method, Role::RadioButton);
        assert!(checked(&h, Role::RadioButton, method));
        for label in [SEAMLESS, FILL] {
            assert!(!disabled(&h, Role::CheckBox, label), "{method}: {label} takes input");
        }
        assert!(!checked(&h, Role::CheckBox, SEAMLESS) && checked(&h, Role::CheckBox, FILL), "{method}: both boxes keep their states");
    }
    assert_eq!(sent(&h, id), json!({"method": "stack", "seamlessTones": false, "contentAwareFill": true}));
}

#[test]
fn ok_runs_and_the_dialog_reopens_with_the_values_it_ran_with() {
    let (mut h, id) = dialog();
    click(&mut h, "Stack Images", Role::RadioButton);
    click(&mut h, SEAMLESS, Role::CheckBox);
    let before = history(&h);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert_eq!(history(&h), before + 1, "OK runs Auto-Blend Layers");
    open(&mut h);
    assert!(checked(&h, Role::RadioButton, "Stack Images"), "reopens with Stack Images");
    assert!(!checked(&h, Role::CheckBox, SEAMLESS), "and Seamless Tones unticked");
    assert!(!checked(&h, Role::CheckBox, FILL));
}

/// A Stack Images saved by the generic dialog before #14207 (under `method`, with no `__method`) still reopens on
/// Stack Images (CodeRabbit on #22025).
#[test]
fn the_method_saved_by_the_generic_dialog_reopens() {
    use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
    use craft::ui::runtime::memory::{SaveKey, set_saved_value};
    let mut h = harness();
    let old = DialogFields::from_pairs([("method", FieldValue::Text("stack".into())), ("seamlessTones", FieldValue::Bool(true))]);
    set_saved_value::<Option<DialogFields>>(&h.ctx, &SaveKey::named(crate::dialogs::params::memory_scope(COMMAND)), Some(old));
    let id = open(&mut h);
    assert!(checked(&h, Role::RadioButton, "Stack Images"), "reopens with the old dialog's Stack Images");
    assert_eq!(sent(&h, id)["method"], json!("stack"));
}

/// A dialog confirmation stores Stack under the hidden remembered key, then a successful script run supersedes it.
#[test]
fn a_scripted_method_supersedes_the_last_confirmed_dialog_method() {
    let (mut h, id) = dialog();
    set(h.state_mut(), id, "method", json!("stack")).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    h.state_mut().run("history.undo", json!({})).unwrap();

    let id = open(&mut h);
    assert!(checked(&h, Role::RadioButton, "Stack Images"), "the dialog confirmation was remembered before the script");
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();

    h.state_mut().run(COMMAND, json!({"method": "panorama"})).unwrap();
    h.state_mut().run("history.undo", json!({})).unwrap();
    h.run_steps(2);

    let reopened = open(&mut h);
    assert!(checked(&h, Role::RadioButton, "Panorama"), "the successful script method wins over the prior dialog value");
    assert!(!checked(&h, Role::RadioButton, "Stack Images"));
    assert!(checked(&h, Role::CheckBox, SEAMLESS), "omitted options retain their dialog defaults");
    assert!(!checked(&h, Role::CheckBox, FILL));
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, reopened).unwrap();
}

/// An agent's method set and OK in one go, with no frame between, is the method the dialog reopens with (CodeRabbit on
/// #22025); a method that is not one of the two is refused.
#[test]
fn an_agents_method_is_remembered_without_a_frame_before_ok() {
    let (mut h, id) = dialog();
    set(h.state_mut(), id, "method", json!("stack")).unwrap();
    assert_eq!(sent(&h, id)["method"], json!("stack"));
    let before = history(&h);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert_eq!(history(&h), before + 1, "OK runs Auto-Blend Layers");
    // Back to the two selected layers, so the command can open again.
    h.state_mut().run("history.undo", json!({})).unwrap();
    h.run_steps(2);
    let id = open(&mut h);
    assert!(checked(&h, Role::RadioButton, "Stack Images"), "reopens with the agent's Stack Images");
    assert!(set(h.state_mut(), id, "method", json!("sideways")).is_err(), "an unknown method is refused");
    assert_eq!(sent(&h, id)["method"], json!("stack"));
}
