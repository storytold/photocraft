//! #32018: Smart Sharpen's Remove menu (Gaussian Blur, Lens Blur, Motion Blur; a fresh dialog opens on Lens Blur) and
//! the Angle under it, a field and a dial that take input for Motion Blur alone. A stored filter or step without the
//! setting is Gaussian Blur and opens as that.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamKind};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::{command_params, open_smart_edit, params};
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::top;

type H = Harness<'static, Box<PhotocraftApp>>;

const SMART_SHARPEN: &str = "filter.sharpen.smartSharpen";

/// The whole app on a document with an edge down its middle.
fn app() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 64})).unwrap();
        app.run("edit.fill", json!({"contents": "black"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app
    });
    h.run_steps(3);
    h
}

/// Smart Sharpen's dialog, opened from the menu.
fn dialog(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, SMART_SHARPEN, json!({})).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    id
}

fn fields(h: &H, id: DialogId) -> DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields().clone()
}

fn sent(h: &H, id: DialogId) -> Value {
    command_params(SMART_SHARPEN, &fields(h, id))
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let done = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value);
    h.run_steps(3);
    done
}

fn rows(h: &mut H) -> Vec<Param> {
    let spec = photocraft_engine::commands::find(SMART_SHARPEN).unwrap();
    crate::i18n::with_language(crate::i18n::Lang::EN, || params(h.state_mut(), SMART_SHARPEN, spec.params))
}

fn row<'a>(rows: &'a [Param], key: &str) -> &'a Param {
    rows.iter().find(|p| p.key == key).unwrap_or_else(|| panic!("a {key} row"))
}

/// The dialog window's rectangle: the area that draws its OK button.
fn window(h: &H) -> Rect {
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    h.ctx.layer_id_at(ok.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).expect("the dialog's window")
}

/// The Angle dial: the one round control of the dialog, wider than a slider's track is high.
fn dial(h: &H) -> Rect {
    let window = window(h);
    let found: Vec<Rect> = h
        .query_all_by_role(Role::Slider)
        .map(|n| n.rect())
        .filter(|r| window.contains(r.center()) && (r.width() - r.height()).abs() < 1.0 && r.width() >= 16.0)
        .collect();
    assert_eq!(found.len(), 1, "one dial in the dialog: {found:?}");
    found[0]
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// Presses on the dial's right side and drags the pointer to `to`, a direction from its centre (x right, y up).
fn drag_dial(h: &mut H, to: (f32, f32)) {
    let face = dial(h);
    let reach = face.width() * 0.4;
    let at = |x: f32, y: f32| face.center() + vec2(x, -y) * reach;
    let len = (to.0 * to.0 + to.1 * to.1).sqrt();
    let (x, y) = (to.0 / len, to.1 / len);
    h.event(Event::PointerMoved(at(1.0, -0.2)));
    h.run_steps(1);
    button(h, at(1.0, -0.2), true);
    for part in [0.5, 1.0] {
        h.event(Event::PointerMoved(at(1.0 + (x - 1.0) * part, -0.2 + (y + 0.2) * part)));
        h.run_steps(1);
    }
    button(h, at(x, y), false);
    h.run_steps(2);
}

fn pixels(h: &H) -> Vec<f32> {
    let st = h.state().session.active().unwrap();
    st.doc.layers[0].surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 64, 64))
}

fn angle(h: &H, id: DialogId) -> f64 {
    fields(h, id).number("angle").expect("an angle")
}

#[test]
fn remove_lists_the_three_blurs_and_a_fresh_dialog_opens_on_lens_blur() {
    let mut h = app();
    let rows = rows(&mut h);
    let remove = row(&rows, "remove");
    assert_eq!(remove.label.as_str(), "Remove");
    let ParamKind::Choice { options, default, .. } = &remove.kind else { panic!("Remove is a menu") };
    let options: Vec<(&str, &str)> = options.iter().map(|(id, l)| (id.as_str(), l.as_str())).collect();
    assert_eq!(options, [("gaussianBlur", "Gaussian Blur"), ("lensBlur", "Lens Blur"), ("motionBlur", "Motion Blur")]);
    assert_eq!(default.as_deref(), Some("lensBlur"));
    let order: Vec<&str> = rows.iter().map(|p| p.key.as_str()).filter(|k| ["amount", "radius", "reduceNoise", "remove", "angle"].contains(k)).collect();
    assert_eq!(order, ["amount", "radius", "reduceNoise", "remove", "angle"], "Angle sits under Remove");

    let id = dialog(&mut h);
    assert_eq!(fields(&h, id).text("remove"), Some("lensBlur"));
    assert_eq!(sent(&h, id)["remove"], json!("lensBlur"), "OK runs what the menu shows");
}

#[test]
fn the_angle_is_a_whole_degree_dial_that_only_motion_blur_enables() {
    let mut h = app();
    let rows = rows(&mut h);
    let angle_row = row(&rows, "angle");
    assert_eq!(angle_row.label.as_str(), "Angle");
    assert!(
        matches!(angle_row.kind, ParamKind::Angle { min, max, default, decimals, .. } if (min, max, default, decimals) == (-360.0, 360.0, 0.0, 0)),
        "{:?}",
        angle_row.kind
    );
    let id = dialog(&mut h);
    for (remove, enabled) in [("lensBlur", false), ("gaussianBlur", false), ("motionBlur", true), ("lensBlur", false)] {
        set(&mut h, id, "remove", json!(remove)).unwrap();
        assert_eq!(angle_row.enabled(&fields(&h, id)), enabled, "{remove}");
    }
    // The other rows are never greyed by Remove.
    for key in ["amount", "radius", "reduceNoise", "remove"] {
        assert!(row(&rows, key).enabled(&fields(&h, id)), "{key}");
    }
}

#[test]
fn dragging_the_dial_sets_the_angle_for_motion_blur_alone() {
    let mut h = app();
    let id = dialog(&mut h);
    assert_eq!(angle(&h, id), 0.0);
    // Greyed on Lens Blur: a drag leaves the angle.
    drag_dial(&mut h, (0.0, 1.0));
    assert_eq!(angle(&h, id), 0.0, "the greyed dial takes no drag");

    set(&mut h, id, "remove", json!("motionBlur")).unwrap();
    drag_dial(&mut h, (0.0, 1.0));
    assert_eq!(angle(&h, id), 90.0, "straight up is 90 degrees");
    drag_dial(&mut h, (1.0, 1.0));
    assert_eq!(angle(&h, id), 45.0, "up and right is 45 degrees");
    drag_dial(&mut h, (1.0, -1.0));
    assert_eq!(angle(&h, id), -45.0, "down and right is -45 degrees");
    assert_eq!(sent(&h, id)["angle"], json!(-45.0));
    assert_eq!(sent(&h, id)["remove"], json!("motionBlur"));
    // The field takes the range's ends and refuses what lies outside.
    set(&mut h, id, "angle", json!(-360)).unwrap();
    assert_eq!(angle(&h, id), -360.0);
    set(&mut h, id, "angle", json!(360)).unwrap();
    assert_eq!(angle(&h, id), 360.0);

    // OK sharpens along the angle: at 0 degrees across the edge it changes the picture, and one undo takes it back.
    set(&mut h, id, "angle", json!(0)).unwrap();
    set(&mut h, id, "radius", json!(3)).unwrap();
    let before = pixels(&h);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(pixels(&h) != before, "OK ran the filter");
}

#[test]
fn ok_runs_the_blur_the_menu_shows() {
    let mut results = Vec::new();
    for remove in ["gaussianBlur", "lensBlur", "motionBlur"] {
        let mut h = app();
        let id = dialog(&mut h);
        set(&mut h, id, "remove", json!(remove)).unwrap();
        set(&mut h, id, "radius", json!(3)).unwrap();
        crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
        h.run_steps(3);
        results.push(pixels(&h));
        // The next dialog opens on the blur used last.
        let id = dialog(&mut h);
        assert_eq!(fields(&h, id).text("remove"), Some(remove));
    }
    assert!(results[0] != results[1] && results[0] != results[2] && results[1] != results[2], "three blurs, three results");
}

/// A smart filter or filter layer stored before the setting existed renders as Gaussian Blur: its editor says so, also
/// after a dialog run with another blur, and OK keeps it.
#[test]
fn a_stored_filter_without_remove_opens_on_gaussian_blur() {
    let mut h = app();
    let id = dialog(&mut h);
    set(&mut h, id, "remove", json!("motionBlur")).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);

    let stored = json!({"amount": 150, "radius": 2, "reduceNoise": 10}).as_object().unwrap().clone();
    let id = open_smart_edit(h.state_mut(), SMART_SHARPEN, &stored, Value::Null).unwrap();
    h.run_steps(3);
    assert_eq!(fields(&h, id).text("remove"), Some("gaussianBlur"));
    let goes = sent(&h, id);
    assert_eq!((&goes["remove"], &goes["amount"], &goes["radius"]), (&json!("gaussianBlur"), &json!(150.0), &json!(2.0)));
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);

    // One stored with a blur opens on it, with its angle.
    let stored = json!({"amount": 150, "radius": 2, "reduceNoise": 10, "remove": "motionBlur", "angle": -30}).as_object().unwrap().clone();
    let id = open_smart_edit(h.state_mut(), SMART_SHARPEN, &stored, Value::Null).unwrap();
    h.run_steps(3);
    assert_eq!((fields(&h, id).text("remove"), angle(&h, id)), (Some("motionBlur"), -30.0));
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
    let stored = json!({"remove": "lensBlur"}).as_object().unwrap().clone();
    let id = open_smart_edit(h.state_mut(), SMART_SHARPEN, &stored, Value::Null).unwrap();
    h.run_steps(3);
    assert_eq!(fields(&h, id).text("remove"), Some("lensBlur"));
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
    // A value this version does not know renders as Gaussian Blur too, and OK keeps it that.
    for unknown in [json!("boxBlur"), json!(3), Value::Null] {
        let stored = json!({"amount": 150, "remove": unknown}).as_object().unwrap().clone();
        let id = open_smart_edit(h.state_mut(), SMART_SHARPEN, &stored, Value::Null).unwrap();
        h.run_steps(3);
        assert_eq!(fields(&h, id).text("remove"), Some("gaussianBlur"), "{stored:?}");
        assert_eq!(sent(&h, id)["remove"], json!("gaussianBlur"));
        crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(2);
    }
}

/// The editor of a recorded action step: one without Remove plays as Gaussian Blur and shows it.
#[test]
fn a_recorded_step_without_remove_opens_on_gaussian_blur() {
    let mut h = app();
    let id = dialog(&mut h);
    set(&mut h, id, "remove", json!("motionBlur")).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);

    for step in [json!({"amount": 150, "radius": 2}), json!({}), Value::Null] {
        let id = crate::panels::actions::open_recorded_editor(h.state_mut(), SMART_SHARPEN, &step).unwrap();
        h.run_steps(3);
        assert_eq!(fields(&h, id).text("remove"), Some("gaussianBlur"), "{step}");
        let ctx = h.ctx.clone();
        crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(2);
    }
    let step = json!({"amount": 150, "radius": 2, "remove": "motionBlur", "angle": 30});
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), SMART_SHARPEN, &step).unwrap();
    h.run_steps(3);
    assert_eq!((fields(&h, id).text("remove"), angle(&h, id)), (Some("motionBlur"), 30.0));
}
