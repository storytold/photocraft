//! Surface Blur's Radius and Threshold are whole numbers from the slider too. The sliders used to keep the
//! fraction under the pointer, so the fields showed 50 and 97 while OK blurred with 50.5 and 97.43.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::filter_dialog::command_params;
use crate::new_layer_ui::testing::{fields, top};

type H = Harness<'static, Box<PhotocraftApp>>;

const SURFACE_BLUR: &str = "filter.blur.surfaceBlur";
const NEW_FILTER_LAYER_SURFACE_BLUR: &str = "layer.newFilterLayer.blur.surfaceBlur";

/// The app on a document with the Surface Blur dialog open, remembering `remembered` as its last values.
fn dialog(command: &'static str, remembered: Option<(f64, f64)>) -> (H, DialogId) {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
        if let Some((radius, threshold)) = remembered {
            let key = SaveKey::named(crate::dialogs::params::memory_scope(command));
            let values = DialogFields::from_pairs([("radius", FieldValue::Number(radius)), ("threshold", FieldValue::Number(threshold))]);
            set_saved_value::<Option<DialogFields>>(app.ctx(), &key, Some(values));
        }
        app
    });
    h.run_steps(3);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    (h, id)
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// Presses `label`'s slider at `share` of its track, drags through a midpoint and lets go there.
fn drag_slider(h: &mut H, label: &str, share: f32) {
    let track: Rect = h.get_by_role_and_label(Role::Slider, label).rect();
    let at = |share: f32| Pos2::new(egui::lerp(track.left()..=track.right(), share), track.center().y);
    h.event(Event::PointerMoved(at(share)));
    h.run_steps(1);
    button(h, at(share), true);
    h.event(Event::PointerMoved(at(share * 0.5)));
    h.run_steps(1);
    h.event(Event::PointerMoved(at(share)));
    h.run_steps(1);
    button(h, at(share), false);
    h.run_steps(2);
}

/// The number `label`'s field shows, without its unit.
fn shown(h: &H, label: &str) -> f64 {
    let text = h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().value().unwrap_or_default();
    text.trim_end_matches(" px").trim_end_matches(" levels").parse().expect("a number")
}

/// The value `command_params` sends for `key`.
fn sent(h: &H, id: DialogId, command: &str, key: &str) -> f64 {
    command_params(command, fields(h.state(), id))[key].as_f64().expect("the dialog sends the value")
}

#[test]
fn dragged_radius_and_threshold_are_the_whole_numbers_the_fields_show() {
    let (mut h, id) = dialog(SURFACE_BLUR, None);
    for (label, key, range) in [("Radius", "radius", 1.0..=100.0), ("Threshold", "threshold", 2.0..=255.0)] {
        // Unchanged defaults are whole numbers in range too, so a drag that never moved the slider
        // would pass on those checks alone: every drag must move away from the opening value and
        // land further along the track than the previous one.
        let opening = shown(&h, label);
        let mut dragged: Vec<f64> = Vec::new();
        for share in [0.25_f32, 0.5, 0.75] {
            drag_slider(&mut h, label, share);
            let value = sent(&h, id, SURFACE_BLUR, key);
            assert!(range.contains(&value), "{label} at {share} moved into range: {value}");
            assert_ne!(value, opening, "{label} at {share}: the drag left the opening value {opening} unchanged");
            assert_eq!(value.fract(), 0.0, "{label} at {share}: OK would run with {value}");
            assert_eq!(fields(h.state(), id).number(key), Some(value), "{label} at {share}: the slider stores that number itself");
            assert_eq!(shown(&h, label), value, "{label} at {share}: the field shows what OK sends");
            dragged.push(value);
        }
        assert!(dragged.windows(2).all(|pair| pair[0] < pair[1]), "{label}: farther along the track must send a larger value, got {dragged:?}");
    }
}

#[test]
fn remembered_fractions_run_as_the_numbers_the_fields_show() {
    for (remembered, whole) in [((50.4, 97.43), (50.0, 97.0)), ((50.6, 97.6), (51.0, 98.0))] {
        let (h, id) = dialog(SURFACE_BLUR, Some(remembered));
        assert_eq!((shown(&h, "Radius"), sent(&h, id, SURFACE_BLUR, "radius")), (whole.0, whole.0), "{remembered:?} remembered radius");
        assert_eq!((shown(&h, "Threshold"), sent(&h, id, SURFACE_BLUR, "threshold")), (whole.1, whole.1), "{remembered:?} remembered threshold");
    }
}

#[test]
fn command_params_rounds_retained_fractions_to_whole_numbers() {
    let saved = DialogFields::from_pairs([("radius", FieldValue::Number(50.5)), ("threshold", FieldValue::Number(97.43))]);
    let sent = command_params(SURFACE_BLUR, &saved);
    assert_eq!(sent["radius"], json!(50.0));
    assert_eq!(sent["threshold"], json!(97.0));
}

#[test]
fn command_params_leaves_new_filter_layer_surface_blur_fractions_unchanged() {
    // Unmeasured alias: a New Filter Layer keeps the pre-PR parameters, fractions included (#32137).
    let saved = DialogFields::from_pairs([("radius", FieldValue::Number(50.5)), ("threshold", FieldValue::Number(97.43))]);
    let sent = command_params(NEW_FILTER_LAYER_SURFACE_BLUR, &saved);
    assert_eq!(sent["radius"], json!(50.5));
    assert_eq!(sent["threshold"], json!(97.43));
}

#[test]
fn new_filter_layer_surface_blur_keeps_its_fractional_values() {
    // The whole-number override is gated on the direct filter, so the alias dialog retains
    // and sends the remembered fractions exactly as stored. Its display may round them:
    // that pre-existing formatting is not this change's claim.
    let (h, id) = dialog(NEW_FILTER_LAYER_SURFACE_BLUR, Some((50.5, 97.43)));
    assert_eq!(fields(h.state(), id).number("radius"), Some(50.5));
    assert_eq!(fields(h.state(), id).number("threshold"), Some(97.43));
    assert_eq!(sent(&h, id, NEW_FILTER_LAYER_SURFACE_BLUR, "radius"), 50.5);
    assert_eq!(sent(&h, id, NEW_FILTER_LAYER_SURFACE_BLUR, "threshold"), 97.43);
}

#[test]
fn command_params_leaves_other_filters_fractions_alone() {
    // Negative control: normalizing the command must not widen the whole-number override past
    // Surface Blur. Gaussian Blur keeps its tenths, ordinary and as a New Filter Layer.
    for command in ["filter.blur.gaussianBlur", "layer.newFilterLayer.blur.gaussianBlur"] {
        let saved = DialogFields::from_pairs([("radius", FieldValue::Number(50.5))]);
        assert_eq!(command_params(command, &saved)["radius"], json!(50.5), "{command}");
    }
}

#[test]
fn a_reopened_surface_blur_filter_layer_previews_and_confirms_its_fractions() {
    use craft::ui::dialog::StackDialog;
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    use photocraft_doc::LayerId;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    let layer = app.run(NEW_FILTER_LAYER_SURFACE_BLUR, json!({"radius": 50.5, "threshold": 97.43})).unwrap()["layer"].as_u64().unwrap();
    let id = crate::filter_layer_dialog::open(&mut app, LayerId(layer)).unwrap().expect("the filter layer's dialog");
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    let key = dialog.key().expect("the dialog's command").to_owned();
    assert_eq!(key, SURFACE_BLUR);
    let target = crate::dialogs::params::captured(&app, &key);
    assert!(crate::filter_layer_dialog::is_target(&target), "the editor captured the filter layer: {target}");
    let kept = crate::filter_dialog::command_params_for(&key, dialog.fields(), &target);
    assert_eq!((kept["radius"].as_f64(), kept["threshold"].as_f64()), (Some(50.5), Some(97.43)), "the layer's own values, unchanged");
    // The direct filter, and a smart filter's editor (another target), still run the whole numbers their fields show.
    let direct = crate::filter_dialog::command_params(&key, dialog.fields());
    assert_eq!((direct["radius"].as_f64(), direct["threshold"].as_f64()), (Some(50.0), Some(97.0)));
}
