//! #14207: Edit › Auto-Blend Layers opens the reference application's dialog: a Blend Method group with the radios
//! Panorama and Stack Images, each with a picture under it, then the boxes Seamless Tones and Colors and Content-Aware
//! Fill Transparent Areas, OK and Cancel on the right. Switching the method greys nothing and keeps both boxes, a
//! picture takes no press, Halo Control and Depth Map are not shown (the command keeps them), the dialog reopens with
//! the last OK'd values and Cancel stores nothing, Enter runs OK and Escape cancels.

use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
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

/// The whole app with the two-layer document, before the dialog opens.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        two_layers(&mut app);
        app
    });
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

fn rect(h: &H, role: Role, label: &str) -> egui::Rect {
    h.get_by_role_and_label(role, label).rect()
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

fn shows(h: &H, text: &str) -> bool {
    h.query_all_by_label(text).next().is_some()
}

fn click(h: &mut H, label: &str, role: Role) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(3);
}

/// A primary press and release at `at`.
fn press_at(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn the_blend_method_group_then_the_two_boxes_then_ok_and_cancel_on_the_right() {
    let (h, _) = dialog();
    let frame = rect(&h, Role::Group, "Blend Method");
    let group = rect(&h, Role::Heading, "Blend Method");
    let panorama = rect(&h, Role::RadioButton, "Panorama");
    let stack = rect(&h, Role::RadioButton, "Stack Images");
    let seamless = rect(&h, Role::CheckBox, SEAMLESS);
    let fill = rect(&h, Role::CheckBox, FILL);
    assert!(group.bottom() <= panorama.top(), "the group title stands over the radios: {group:?} {panorama:?}");
    assert!(frame.contains_rect(panorama) && frame.contains_rect(stack), "both radios stand in the group: {frame:?}");
    assert!(seamless.top() >= frame.bottom() && fill.top() >= frame.bottom(), "the boxes stand under the group: {frame:?} {seamless:?}");
    assert!((panorama.center().y - stack.center().y).abs() < 4.0 && panorama.right() < stack.left(), "Panorama, then Stack Images: {panorama:?} {stack:?}");
    // Each radio has its picture under it, so the boxes stand well below the radios.
    assert!(seamless.top() > panorama.bottom() + 30.0, "room for the pictures: {panorama:?} {seamless:?}");
    assert!(fill.top() > seamless.bottom() - 1.0, "Seamless Tones and Colors, then Fill Transparent Areas: {seamless:?} {fill:?}");
    let ok = rect(&h, Role::Button, "OK");
    let cancel = rect(&h, Role::Button, "Cancel");
    assert!(ok.left() > stack.right() && ok.left() > fill.right(), "OK stands right of the rows: {ok:?} {fill:?}");
    assert!(cancel.top() >= ok.bottom() - 1.0 && (cancel.left() - ok.left()).abs() < 4.0, "Cancel under OK: {ok:?} {cancel:?}");
    assert!(checked(&h, Role::RadioButton, "Panorama") && !checked(&h, Role::RadioButton, "Stack Images"), "a fresh dialog opens on Panorama");
    assert!(checked(&h, Role::CheckBox, SEAMLESS), "Seamless Tones and Colors starts ticked, as the command's default");
    assert!(!checked(&h, Role::CheckBox, FILL), "Fill Transparent Areas starts clear, as the command's default");
}

#[test]
fn the_fill_box_is_named_after_content_aware_fill() {
    let label = photocraft_engine::commands::find("edit.contentAwareFill").unwrap().label.trim_end_matches('…');
    assert!(FILL.starts_with(label) && FILL.ends_with("Fill Transparent Areas"), "{label}");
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
fn a_press_on_a_picture_does_not_change_the_method() {
    let (mut h, id) = dialog();
    let stack = rect(&h, Role::RadioButton, "Stack Images");
    let seamless = rect(&h, Role::CheckBox, SEAMLESS);
    // Halfway between the Stack Images radio and the first box: the picture under the radio.
    press_at(&mut h, egui::pos2(stack.left() + 24.0, (stack.bottom() + seamless.top()) / 2.0));
    assert!(checked(&h, Role::RadioButton, "Panorama"), "the picture is not a button");
    assert_eq!(sent(&h, id)["method"], json!("panorama"));
}

#[test]
fn a_press_on_a_box_label_toggles_it() {
    let (mut h, id) = dialog();
    for (label, key) in [(SEAMLESS, "seamlessTones"), (FILL, "contentAwareFill")] {
        let before = checked(&h, Role::CheckBox, label);
        let r = rect(&h, Role::CheckBox, label);
        // Near the end of the label text, away from the box itself.
        press_at(&mut h, egui::pos2(r.right() - 8.0, r.center().y));
        assert_eq!(checked(&h, Role::CheckBox, label), !before, "{label}");
        assert_eq!(sent(&h, id)[key], json!(!before));
    }
}

#[test]
fn halo_control_and_depth_map_are_not_shown_and_the_command_keeps_them() {
    let (h, id) = dialog();
    for gone in ["Halo Control", "Depth Map", "Method"] {
        assert!(!shows(&h, gone), "no {gone} row");
    }
    let params = sent(&h, id);
    assert!(params.get("haloControl").is_none() && params.get("depthMap").is_none(), "the command's defaults apply: {params}");
    let spec = photocraft_engine::commands::find(COMMAND).unwrap();
    let keys: Vec<String> = craft::ui::patterns::form_dialogs::Param::parse_list(spec.params).into_iter().map(|p| p.key).collect();
    assert!(keys.iter().any(|k| k == "haloControl") && keys.iter().any(|k| k == "depthMap"), "{keys:?}");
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

#[test]
fn cancel_stores_nothing() {
    let (mut h, id) = dialog();
    click(&mut h, "Stack Images", Role::RadioButton);
    click(&mut h, SEAMLESS, Role::CheckBox);
    click(&mut h, FILL, Role::CheckBox);
    let before = history(&h);
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert_eq!(history(&h), before, "Cancel runs nothing");
    open(&mut h);
    assert!(checked(&h, Role::RadioButton, "Panorama"), "reopens on Panorama");
    assert!(checked(&h, Role::CheckBox, SEAMLESS) && !checked(&h, Role::CheckBox, FILL), "and the boxes as they were");
}

#[test]
fn enter_runs_ok() {
    let (mut h, _) = dialog();
    let before = history(&h);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!shows(&h, "Blend Method"), "Enter closes the dialog");
    assert_eq!(history(&h), before + 1, "and runs Auto-Blend Layers");
}

#[test]
fn escape_cancels_and_alt_keeps_cancel() {
    let (mut h, _) = dialog();
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    assert!(h.query_by_label("Reset").is_none(), "Alt does not turn Cancel into Reset");
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    let before = history(&h);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!shows(&h, "Blend Method"), "Escape closes the dialog");
    assert_eq!(history(&h), before, "Escape runs nothing");
}

#[test]
fn an_agent_sets_the_method_by_its_id() {
    let (mut h, id) = dialog();
    set(h.state_mut(), id, "method", json!("stack")).unwrap();
    h.run_steps(3);
    assert!(checked(&h, Role::RadioButton, "Stack Images"));
    assert_eq!(sent(&h, id)["method"], json!("stack"));
    let _ = set(h.state_mut(), id, "method", json!("sideways"));
    h.run_steps(3);
    let method = sent(&h, id)["method"].as_str().unwrap().to_owned();
    assert!(method == "stack" || method == "panorama", "{method}");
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
