//! Layer › New Adjustment Layer's entries ask with the New Layer dialog first; the Layers panel's adjustment button
//! and explicit parameters make the layer at once (#25572).

use photocraft_doc::{BlendMode, LabelColor, Layer, LayerContent};
use serde_json::{Value, json};

use super::testing::{fields, set, top};
use crate::PhotocraftApp;

const BRIGHTNESS: &str = "layer.newAdjustmentLayer.brightnessContrast";
/// The key of the New Layer step the entry opens: not the command's own id, which the command's editor keeps.
const BRIGHTNESS_STEP: &str = "newAdjustmentLayerStep:layer.newAdjustmentLayer.brightnessContrast";

/// An app with a white document and a pixel layer "Base" above the Background, targeted.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Base"})).unwrap();
    app.sync_views();
    app
}

/// Runs `id` as a menu row does: through `invoke`, with no parameters.
fn menu(app: &mut PhotocraftApp, id: &str) -> Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap()
}

fn layer_count(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.walk().len()
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn active(app: &PhotocraftApp) -> &Layer {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn step_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.stack().top().is_some_and(|id| {
        use craft::ui::dialog::StackDialog as _;
        app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).is_some_and(|d| d.key() == Some(BRIGHTNESS_STEP))
    })
}

#[test]
fn the_menu_entry_opens_new_layer_with_the_defaults_and_makes_nothing_yet() {
    let mut app = app();
    let (layers, history) = (layer_count(&app), history_len(&app));
    menu(&mut app, BRIGHTNESS);
    assert!(step_open(&app), "the New Layer step is open");
    assert_eq!((layer_count(&app), history_len(&app)), (layers, history), "no layer and no history state before OK");

    let f = fields(&app, top(&app));
    assert_eq!(f.text("name"), Some("Brightness/Contrast 1"), "the layer's numbered default name");
    assert_eq!(f.text("color").and_then(LabelColor::from_id), Some(LabelColor::None));
    assert_eq!(f.bool("clipToPrevious"), Some(false));
    assert_eq!(super::mode(f), BlendMode::Normal);
    assert_eq!(f.number("opacity"), Some(100.0));
    assert!(f.bool("fillNeutral").is_none(), "no neutral fill row for an adjustment layer");
}

#[test]
fn ok_makes_the_layer_with_the_chosen_values_as_one_history_state() {
    let mut app = app();
    let history = history_len(&app);
    menu(&mut app, BRIGHTNESS);
    let id = top(&app);
    set(&mut app, id, "name", json!("Lift")).unwrap();
    set(&mut app, id, "color", json!("green")).unwrap();
    set(&mut app, id, "clipToPrevious", json!(true)).unwrap();
    set(&mut app, id, "mode", json!("multiply")).unwrap();
    set(&mut app, id, "opacity", json!(50)).unwrap();
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

    assert!(!step_open(&app));
    let layer = active(&app);
    assert!(matches!(layer.content, LayerContent::Adjustment(photocraft_doc::Adjustment::BrightnessContrast { .. })), "a Brightness/Contrast layer");
    assert_eq!(layer.name, "Lift");
    assert_eq!(layer.label, LabelColor::Green);
    assert!(layer.clipped, "clipped to Base below it");
    assert_eq!(layer.blend, BlendMode::Multiply);
    assert!((layer.opacity - 0.5).abs() < 1e-6, "{}", layer.opacity);
    assert_eq!(history_len(&app), history + 1, "one history state");
}

#[test]
fn cancel_makes_nothing() {
    let mut app = app();
    let (layers, history) = (layer_count(&app), history_len(&app));
    menu(&mut app, BRIGHTNESS);
    let ctx = app.ctx().clone();
    let id = top(&app);
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(!step_open(&app));
    assert_eq!((layer_count(&app), history_len(&app)), (layers, history), "no layer and no history state");
}

#[test]
fn the_layers_panel_button_and_explicit_parameters_make_the_layer_at_once() {
    let mut app = app();
    let layers = layer_count(&app);
    let ctx = app.ctx().clone();
    crate::panels::layers_events::run_actions(&mut app, &ctx, vec![(BRIGHTNESS.to_string(), json!({}))]);
    assert!(!step_open(&app), "the panel button asks nothing");
    assert_eq!(layer_count(&app), layers + 1);
    assert_eq!(active(&app).name, "Brightness/Contrast 1");

    crate::menus::invoke(&mut app, &ctx, BRIGHTNESS, json!({"name": "Direct", "layerColor": "red"})).unwrap();
    assert!(!step_open(&app), "explicit parameters go straight to the engine");
    assert_eq!(layer_count(&app), layers + 2);
    assert_eq!((active(&app).name.as_str(), active(&app).label), ("Direct", LabelColor::Red));
}

#[test]
fn the_command_takes_a_colour_tag_headless() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.newAdjustmentLayer.levels", json!({"layerColor": "violet"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().label, LabelColor::Violet);
    assert!(s.execute("layer.newAdjustmentLayer.levels", json!({"layerColor": "plaid"})).is_err(), "an unknown colour is refused");
}

/// Photo Filter's own `color` is the filter's RGB, so the layer's colour tag has its own key (autocraft-bot, CodeRabbit).
#[test]
fn photo_filter_keeps_its_own_colour_and_takes_the_layer_tag_separately() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.newAdjustmentLayer.photoFilter", json!({"color": "#ec8a00"})).unwrap();
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(layer.label, LabelColor::None, "an RGB `color` is the filter's, not a tag");
    let LayerContent::Adjustment(photocraft_doc::Adjustment::PhotoFilter { color, .. }) = &layer.content else { panic!("a Photo Filter layer") };
    assert!((color[0] - 236.0 / 255.0).abs() < 0.01, "{color:?}");

    s.execute("layer.newAdjustmentLayer.photoFilter", json!({"color": "#ec8a00", "layerColor": "violet"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().label, LabelColor::Violet);
}

#[test]
fn the_photo_filter_step_makes_the_layer_with_the_chosen_tag() {
    const PHOTO_FILTER: &str = "layer.newAdjustmentLayer.photoFilter";
    let mut app = app();
    let layers = layer_count(&app);
    menu(&mut app, PHOTO_FILTER);
    let id = top(&app);
    set(&mut app, id, "color", json!("green")).unwrap();
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(layer_count(&app), layers + 1, "OK made the Photo Filter layer");
    let layer = active(&app);
    assert!(matches!(layer.content, LayerContent::Adjustment(photocraft_doc::Adjustment::PhotoFilter { .. })));
    assert_eq!(layer.label, LabelColor::Green);
}

/// Record Again on a recorded New Adjustment Layer step opens the command's own editor under the bare command id; the
/// New Layer step's dialogs have a key of their own, so the editor keeps its Record Again handling (autocraft-bot).
#[test]
fn the_step_does_not_take_over_the_commands_own_editor() {
    assert!(!crate::new_layer_ui::owns(BRIGHTNESS), "the bare command id stays with the generic command dialogs");
    assert!(crate::new_layer_ui::owns(BRIGHTNESS_STEP), "the step's own key is this family's");
    assert!(crate::filter_dialog::owns(BRIGHTNESS), "the command's editor is the generic family's");
}

/// A request whose parameters are not an object is the engine's to refuse, not a request for the defaults (CodeRabbit).
#[test]
fn parameters_that_are_not_an_object_reach_the_engine_and_open_no_dialog() {
    let mut app = app();
    let (layers, history) = (layer_count(&app), history_len(&app));
    let ctx = app.ctx().clone();
    for bad in [json!(5), json!("red"), json!([1, 2])] {
        assert!(crate::menus::invoke(&mut app, &ctx, BRIGHTNESS, bad.clone()).is_err(), "{bad}: refused");
        assert!(!step_open(&app), "{bad}: no dialog");
    }
    assert_eq!((layer_count(&app), history_len(&app)), (layers, history));
}

/// The step belongs to the document it opened on: once another is active, OK is refused and nothing is made (CodeRabbit).
#[test]
fn ok_is_refused_once_another_document_is_active() {
    let mut app = app();
    menu(&mut app, BRIGHTNESS);
    let id = top(&app);
    app.run("file.new", json!({"width": 20, "height": 20, "background": "white"})).unwrap();
    app.sync_views();
    let (layers, history) = (layer_count(&app), history_len(&app));
    let ctx = app.ctx().clone();
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err(), "OK is refused");
    assert_eq!((layer_count(&app), history_len(&app)), (layers, history), "the new document is untouched");
}

/// Automation judges the step's OK as the command it runs, with that command's parameters (CodeRabbit).
#[test]
fn automation_judges_the_step_as_the_command_it_runs() {
    let mut app = app();
    menu(&mut app, BRIGHTNESS);
    let id = top(&app);
    set(&mut app, id, "color", json!("green")).unwrap();
    let (command, params) = crate::control::dialogs::hosted_command(&app, id).expect("the step stands for a command");
    assert_eq!(command, BRIGHTNESS);
    assert_eq!(params.get("layerColor"), Some(&json!("green")));
    assert!(params.get("color").is_none() && params.get("fillNeutral").is_none(), "{params}");
}

/// What automation judges is what OK runs: Opacity set to 50 (percent) is judged as the fraction 0.5 the engine gets
/// (CodeRabbit).
#[test]
fn automation_judges_the_opacity_as_the_engine_gets_it() {
    let mut app = app();
    menu(&mut app, BRIGHTNESS);
    let id = top(&app);
    set(&mut app, id, "opacity", json!(50.0)).unwrap();
    let (_, params) = crate::control::dialogs::hosted_command(&app, id).expect("the step stands for a command");
    assert_eq!(params.get("opacity"), Some(&json!(0.5)), "{params}");
}
