//! #29818, #29761, #29848, #30716, #30815, #31137, #31152, #31632, #32269, #32301, #32357: the sliders of these
//! filters set the whole numbers their fields show, and OK sends them.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

/// Each filter with the captions and keys of its whole-number rows.
const FILTERS: [(&str, &[(&str, &str)]); 11] = [
    ("filter.blur.motionBlur", &[("Distance", "distance")]),
    ("filter.distort.pinch", &[("Amount", "amount")]),
    ("filter.distort.twirl", &[("Angle", "angle")]),
    ("filter.noise.median", &[("Radius", "radius")]),
    ("filter.pixelate.mosaic", &[("Cell Size", "cellSize")]),
    ("filter.render.fibers", &[("Variance", "variance"), ("Strength", "strength")]),
    ("filter.render.lensFlare", &[("Brightness", "brightness")]),
    ("filter.sharpen.unsharpMask", &[("Amount", "amount"), ("Threshold", "threshold")]),
    ("filter.stylize.emboss", &[("Height", "height"), ("Amount", "amount")]),
    ("filter.stylize.extrude", &[("Size", "size"), ("Depth", "depth")]),
    ("filter.stylize.traceContour", &[("Level", "level")]),
];

/// The app with a small grey picture and its dialogs on screen.
fn app() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut App, command: &str) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), command).expect("the dialog opens");
    h.run_steps(4);
    id
}

/// The dialog's value `key`, as the command gets it.
fn value(h: &App, id: DialogId, command: &str, key: &str) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    crate::filter_dialog::command_params(command, dialog.fields())[key].clone()
}

fn named(node: &egui_kittest::Node<'_>, name: &str) -> bool {
    node.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == name)
}

/// Clicks the slider `name` at `at`, a share of its length.
fn slide(h: &mut App, name: &str, at: f32) {
    let rect = h.query_all_by_role(Role::Slider).find(|n| named(n, name)).unwrap().rect();
    let pos = egui::pos2(rect.left() + rect.width() * at, rect.center().y);
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
}

/// The number in the field `name`.
fn shown(h: &App, name: &str) -> f64 {
    let field = h.get_all_by_role(Role::SpinButton).find(|n| named(n, name)).unwrap();
    let text = field.accesskit_node().value().unwrap_or_default();
    text.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or_else(|_| panic!("{name}: {text}"))
}

#[test]
fn a_click_on_a_slider_sets_the_whole_number_the_field_shows() {
    for (command, rows) in FILTERS {
        let mut h = app();
        let id = open(&mut h, command);
        let sent = |h: &App, id| -> Vec<Value> { rows.iter().map(|(_, key)| value(h, id, command, key)).collect() };
        let at_opening = sent(&h, id);
        for at in [0.22, 0.37, 0.64, 0.91] {
            for (name, key) in rows {
                slide(&mut h, name, at);
                let sent = value(&h, id, command, key);
                assert!(sent.as_f64().is_some_and(|n| n.fract() == 0.0 && n == shown(&h, name)), "{command} {name} at {at}: {sent}");
            }
        }
        let before = sent(&h, id);
        assert!(before.iter().zip(&at_opening).all(|(a, b)| a != b), "{command}: the clicks moved every slider");
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(6);
        let id = open(&mut h, command);
        assert_eq!(sent(&h, id), before, "{command}: the next opening has the same");
    }
}

/// From before this fix, also in the dialog of a new filter layer.
#[test]
fn a_remembered_fraction_goes_out_rounded() {
    for (command, rows) in FILTERS {
        for (fraction, whole) in [(27.89, 28), (27.11, 27), (27.5, 28)] {
            let mut fields = DialogFields::new();
            for (_, key) in rows {
                fields.set(*key, fraction);
            }
            let layer = command.replacen("filter.", photocraft_engine::filter_layer::NEW_PREFIX, 1);
            for command in [command, layer.as_str()] {
                let sent = crate::filter_dialog::command_params(command, &fields);
                assert!(rows.iter().all(|(_, key)| sent[key] == json!(whole)), "{command}: {sent}");
            }
        }
    }
    let mut fields = DialogFields::new();
    fields.set("amount", -12.5);
    fields.set("centerX", 0.25);
    assert_eq!(crate::filter_dialog::command_params("filter.distort.pinch", &fields)["amount"], json!(-13), "away from zero");
    assert_eq!(crate::filter_dialog::command_params("filter.render.lensFlare", &fields)["centerX"], json!(0.25), "a position keeps its fraction");
}

/// A Median smart filter saved with a fraction renders with the radius cut off, so its dialog opens on that radius.
#[test]
fn a_saved_median_fraction_opens_as_the_radius_it_renders_with() {
    let mut h = app();
    let command = "filter.noise.median";
    // The renderer reads 2.99999999 as 3 in its single precision.
    for (saved, radius) in [(2.6, 2), (2.999_999_99, 3)] {
        let recorded = json!({"radius": saved}).as_object().cloned().unwrap();
        let id = crate::filter_dialog::open_smart_edit(h.state_mut(), command, &recorded, Value::Null).unwrap();
        h.run_steps(4);
        assert_eq!(value(&h, id, command, "radius"), json!(radius), "{saved}");
    }
    for command in [command, "layer.newFilterLayer.noise.median"] {
        let id = crate::panels::actions::open_recorded_editor(h.state_mut(), command, &json!({"radius": 2.6})).unwrap();
        h.run_steps(4);
        assert_eq!(value(&h, id, command, "radius"), json!(2), "{command}: an action's step, as it plays without the dialog");
    }
}

/// The parameters of the active layer's filter: its first smart filter, or the filter layer's own.
fn stored(h: &App) -> Value {
    let state = h.state().session.active().unwrap();
    match &state.doc.layer(state.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(smart) => smart.smart_filters[0].params.clone(),
        LayerContent::Filter(filter) => filter.params.clone(),
        _ => panic!("no filter"),
    }
}

/// Saves `amount` on the active layer's filter, as a version without whole numbers did.
fn save_amount(h: &mut App, amount: f64) {
    h.state_mut()
        .session
        .edit("old", |doc, active| {
            match &mut doc.layer_mut(active.unwrap()).unwrap().content {
                LayerContent::Smart(smart) => smart.smart_filters[0].params["amount"] = json!(amount),
                LayerContent::Filter(filter) => filter.params["amount"] = json!(amount),
                _ => panic!("no filter"),
            }
            Ok(())
        })
        .unwrap();
}

/// Opens the editor of the active layer's filter.
fn edit(h: &mut App) {
    let state = h.state().session.active().unwrap();
    let layer = state.active_layer.unwrap();
    match state.doc.layer(layer).unwrap().content.clone() {
        LayerContent::Smart(smart) => {
            let ctx = h.ctx.clone();
            crate::smart_ui::open_editor(h.state_mut(), &ctx, layer.0, &smart, 0);
        }
        _ => {
            crate::filter_layer_dialog::open(h.state_mut(), layer).unwrap().expect("the dialog opens");
        }
    }
    h.run_steps(4);
}

fn ok(h: &mut App) {
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(6);
}

#[test]
fn confirming_an_unchanged_editor_keeps_a_saved_fraction() {
    for smart in [true, false] {
        let mut h = app();
        if smart {
            h.state_mut().run("layer.new.layer", json!({})).unwrap();
            h.state_mut().run("edit.fill", json!({"contents": "black"})).unwrap();
            h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            h.state_mut().run("filter.sharpen.unsharpMask", json!({"amount": 100, "radius": 2, "threshold": 4})).unwrap();
        } else {
            h.state_mut().run("layer.newFilterLayer.sharpen.unsharpMask", json!({"amount": 100, "radius": 2, "threshold": 4})).unwrap();
        }
        save_amount(&mut h, 50.5);
        edit(&mut h);
        ok(&mut h);
        assert_eq!(stored(&h)["amount"].as_f64(), Some(50.5), "smart filter: {smart}");
        edit(&mut h);
        slide(&mut h, "Amount", 0.64);
        let moved = shown(&h, "Amount");
        ok(&mut h);
        assert_eq!(stored(&h)["amount"].as_f64(), Some(moved), "smart filter: {smart}: a moved slider sets its whole number");
    }
}

#[test]
fn an_unchanged_action_editor_answers_with_the_recorded_fraction() {
    let mut h = app();
    for (command, key, recorded) in [("filter.sharpen.unsharpMask", "amount", 50.5), ("filter.blur.motionBlur", "distance", 6.687)] {
        let id = crate::panels::actions::open_recorded_editor(h.state_mut(), command, &json!({ key: recorded })).unwrap();
        h.run_steps(4);
        assert_eq!(value(&h, id, command, key), json!(recorded), "{command}");
    }
}
