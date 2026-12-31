//! #31907: the Shape Blur dialog shows and sends only a radius and a shape, so OK and the preview blur. A library shape that
//! a smart filter or a recorded step holds stays until another one is chosen. Since #31908 the dialog opens on a
//! library shape, so the tests of the built-in shapes set one first.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, SmartObject};
use photocraft_geom::Rect;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

pub(crate) type App = Harness<'static, Box<PhotocraftApp>>;

pub(crate) const COMMAND: &str = "filter.blur.shapeBlur";
const LIBRARY_KEYS: [&str; 3] = ["shapeId", "shapeName", "shapePath"];

/// A white block on black, on request in a smart object, with a wedge in the shape library and the dialogs on screen.
pub(crate) fn app(smart: bool) -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 60, "height": 50, "background": "#000000"})).unwrap();
    app.session
        .edit("block", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(24, 18, 36, 30), &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    if smart {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    app.run("shape.presets.new", json!({"name": "Wedge", "id": "test-wedge", "path": "M 0 0 L 90 0 L 0 40 Z"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

pub(crate) fn open(h: &mut App) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), COMMAND).expect("the dialog opens");
    h.run_steps(4);
    id
}

/// Opens the dialog of the layer's smart filter, as a double click on its row does.
pub(crate) fn edit(h: &mut App) -> DialogId {
    let ctx = h.ctx.clone();
    let (layer, smart) = smart(h);
    crate::smart_ui::open_editor(h.state_mut(), &ctx, layer, &smart, 0);
    h.run_steps(4);
    h.state().framework.dialogs.stack().top().expect("the smart filter's dialog opens")
}

pub(crate) fn set(h: &mut App, id: DialogId, values: &Value) {
    let ctx = h.ctx.clone();
    for (key, value) in values.as_object().unwrap() {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value.clone()).unwrap();
    }
    h.run_steps(2);
}

/// Clicks a footer button. Alt turns Cancel into Reset.
pub(crate) fn click(h: &mut App, label: &str, modifiers: egui::Modifiers) {
    h.get_by_label(label).click_modifiers(modifiers);
    h.run_steps(5);
}

/// The parameters the open dialog gives its command.
pub(crate) fn sent(h: &App, id: DialogId) -> Map<String, Value> {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    crate::filter_dialog::command_params(COMMAND, dialog.fields()).as_object().cloned().unwrap_or_default()
}

fn smart(h: &App) -> (u64, SmartObject) {
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let LayerContent::Smart(smart) = &layer.content else { panic!("a smart object") };
    (layer.id.0, smart.clone())
}

pub(crate) fn smart_filter(h: &App) -> Map<String, Value> {
    let (_, smart) = smart(h);
    assert_eq!((smart.smart_filters.len(), smart.smart_filters[0].command.as_str()), (1, COMMAND));
    smart.smart_filters[0].params.as_object().cloned().unwrap()
}

pub(crate) fn picture(h: &App) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&h.state().session.active().unwrap().doc).into_px()
}

/// What the canvas shows while the dialog is open.
pub(crate) fn preview(h: &mut App) -> Vec<[f32; 4]> {
    let ctx = h.ctx.clone();
    crate::canvas::ensure_filter_preview(h.state_mut(), 0, &ctx).expect("a preview");
    let result = h.state().filter_preview.as_ref().and_then(|preview| preview.result.clone()).expect("the filter ran");
    photocraft_compose::flatten(&result).into_px()
}

#[test]
fn the_dialog_shows_and_sends_only_a_radius_and_a_shape() {
    let mut h = app(false);
    let id = open(&mut h);
    let numbers: Vec<String> = h.get_all_by_role(Role::SpinButton).filter_map(|node| node.accesskit_node().label()).collect();
    assert!(numbers.iter().any(|name| name == "Radius") && !numbers.iter().any(|name| name.starts_with("Shape")), "{numbers:?}");
    let sent = sent(&h, id);
    let shape = ["shapeId", "shapeName", "shapePath"];
    assert!(sent.get("radius") == Some(&json!(10.0)) && sent.contains_key("shapePath"), "{sent:?}");
    assert!(sent.keys().all(|key| key == "radius" || shape.contains(&key.as_str())), "{sent:?}");
    set(&mut h, id, &json!({"shape": "circle"}));
    assert_eq!(Value::Object(self::sent(&h, id)), json!({"radius": 10.0, "shape": "circle"}));
}

#[test]
fn ok_applies_what_the_command_and_the_preview_give() {
    let (mut h, mut command) = (app(false), app(false));
    let mut seen = vec![picture(&h)];
    for (values, params) in [
        (json!({"shape": "circle"}), json!({"radius": 10, "shape": "circle"})),
        (json!({"radius": 6}), json!({"radius": 6, "shape": "circle"})),
        (json!({"shape": "star"}), json!({"radius": 6, "shape": "star"})),
    ] {
        let id = open(&mut h);
        set(&mut h, id, &values);
        let previewed = preview(&mut h);
        let steps = h.state().session.active().unwrap().history.past_len();
        click(&mut h, "OK", egui::Modifiers::NONE);
        command.state_mut().run(COMMAND, params.clone()).unwrap();
        let applied = picture(&h);
        assert!(applied == picture(&command), "{params}: as the command");
        assert!(previewed == applied, "{params}: as the preview");
        assert!(!seen.contains(&applied), "{params}: a picture of its own");
        seen.push(applied);
        let history = &h.state().session.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Shape Blur")));
    }
}

#[test]
fn ok_on_a_smart_object_adds_a_smart_filter() {
    let mut h = app(true);
    let before = picture(&h);
    let id = open(&mut h);
    set(&mut h, id, &json!({"shape": "circle"}));
    click(&mut h, "OK", egui::Modifiers::NONE);
    let stored = smart_filter(&h);
    assert!(stored["radius"] == 10.0 && stored["shape"] == "circle", "{stored:?}");
    assert!(picture(&h) != before);
}

#[test]
fn a_smart_filter_keeps_its_library_shape_until_another_one_is_chosen() {
    let mut h = app(true);
    h.state_mut().run(COMMAND, json!({"radius": 8, "shapeId": "test-wedge", "shapeName": "Wedge"})).unwrap();
    let before = smart_filter(&h);
    let id = edit(&mut h);
    assert!(h.query_by_role(Role::ComboBox).is_some_and(|menu| menu.value().as_deref() == Some("Wedge")), "the Shape menu names it");
    set(&mut h, id, &json!({"radius": 12}));
    click(&mut h, "OK", egui::Modifiers::NONE);
    let after = smart_filter(&h);
    assert_eq!(after["radius"], 12.0);
    for key in LIBRARY_KEYS {
        assert!(!before[key].is_null() && after[key] == before[key], "{key} stays");
    }

    let id = edit(&mut h);
    set(&mut h, id, &json!({"shape": "square"}));
    click(&mut h, "OK", egui::Modifiers::NONE);
    let square = smart_filter(&h);
    assert_eq!(square["shape"], "square");
    assert!(LIBRARY_KEYS.iter().all(|key| !square.contains_key(*key)), "{square:?}");
}

#[test]
fn the_editor_of_a_recorded_step_keeps_its_library_shape() {
    let mut h = app(false);
    let step = json!({"radius": 8, "shapeId": "test-wedge", "shapeName": "Wedge", "shapeOriginType": 9});
    // The command prefers the library shape, and so does the editor.
    let mut both = step.clone();
    both["shape"] = json!("square");
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &both).unwrap();
    h.run_steps(4);
    set(&mut h, id, &json!({"radius": 12}));
    let mut wanted = step.as_object().cloned().unwrap();
    wanted.insert("radius".into(), json!(12.0));
    assert_eq!(sent(&h, id), wanted);
    set(&mut h, id, &json!({"shape": "heart"}));
    assert_eq!(Value::Object(sent(&h, id)), json!({"radius": 12.0, "shape": "heart"}));
}
