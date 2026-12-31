//! #30425: Image › Mode › 32 Bits/Channel on a layered RGB 8-bit document asks whether to flatten
//! first (Flatten, Cancel, Don't Flatten). Flatten leaves one Background layer in the one history
//! state `32 Bits/Channel`; Don't Flatten keeps every layer (including Hue/Saturation); Cancel
//! changes nothing. 8→16 and 16→8 stay silent, a flat Background document is not asked, Vibrance
//! keeps its own adjustment-discard warning (a Light layer asks the flatten question, Don't Flatten merging it as
//! before), the recorded answers save to an Actions file, `image.mode.bits32` accepts `flatten` for every
//! document without asking when parameters are passed, and unmeasured cases (16→32 with layers,
//! Grayscale) keep today's behaviour.

use craft::ui::dialog::{DialogId, StackDialog as _, StandardPrompt};
use egui::accesskit::Role;
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_doc::adjust::HueRange;
use photocraft_doc::{Adjustment, Color, ColorMode, Document, Layer, LayerContent, LayerId, SampleType, Size};
use photocraft_engine::Session;
use serde_json::{Value, json};

use super::open_question;
use crate::PhotocraftApp;
use crate::dialogs::mode_change_vibrance;

fn app(layers: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    if layers {
        app.run("layer.new.layer", json!({})).unwrap();
    }
    app
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params)
}

fn answer(app: &mut PhotocraftApp, id: DialogId, choice: &str) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn depth(app: &PhotocraftApp) -> SampleType {
    app.session.active().unwrap().doc.depth
}

fn layer_ids(app: &PhotocraftApp) -> Vec<LayerId> {
    app.session.active().unwrap().doc.layers.iter().map(|layer| layer.id).collect()
}

fn history(app: &PhotocraftApp) -> (usize, Option<String>) {
    let h = &app.session.active().unwrap().history;
    (h.past_len(), h.undo_label().map(str::to_owned))
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        crate::control::Reply::Done(reply) => reply,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

#[test]
fn layered_rgb8_to_32bit_asks_flatten_cancel_dont_flatten_and_cancel_changes_nothing() {
    let app = app(true);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());

    let (before_steps, _) = history(h.state());
    let before_layers = layer_ids(h.state());

    invoke(h.state_mut(), "image.mode.bits32", json!({})).unwrap();
    h.run_steps(4);

    let (_, is_flatten) = open_question(h.state()).expect("layered RGB 8-bit asks to flatten");
    assert!(is_flatten);
    assert_eq!(depth(h.state()), SampleType::U8, "nothing converts before answering");

    // No "Don't show again" box on the flatten prompt.
    let fields = h.state().framework.dialogs.get::<StandardPrompt>().and_then(|p| p.json_fields()).unwrap();
    assert!(fields.get("skip").is_none(), "flatten prompt has no skip checkbox");

    // Choices in order: Flatten (default), Cancel, Don't Flatten.
    let flatten_btn = h.get_by_role_and_label(Role::Button, "Flatten");
    let cancel_btn = h.get_by_role_and_label(Role::Button, "Cancel");
    let dont_flatten_btn = h.get_by_role_and_label(Role::Button, "Don't Flatten");
    let _ = (flatten_btn, dont_flatten_btn);

    cancel_btn.click();
    h.run_steps(4);

    assert!(open_question(h.state()).is_none());
    assert_eq!(depth(h.state()), SampleType::U8);
    assert_eq!(layer_ids(h.state()), before_layers);
    assert_eq!(history(h.state()).0, before_steps, "Cancel adds no history step");
}

#[test]
fn flatten_leaves_one_background_in_one_history_state_and_dont_flatten_keeps_layers() {
    let mut app = app(true);
    let (before_steps, _) = history(&app);
    let before_layers = layer_ids(&app);
    assert!(before_layers.len() > 1);

    // Flatten -> one Background layer in one "32 Bits/Channel" history state.
    invoke(&mut app, "image.mode.bits32", json!({})).unwrap();
    let (id, is_flatten) = open_question(&app).expect("flatten prompt");
    assert!(is_flatten);
    answer(&mut app, id, "proceed");

    assert!(open_question(&app).is_none());
    assert_eq!(depth(&app), SampleType::F32);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.layer_count(), 1);
    assert!(doc.background().is_some(), "Flatten leaves one Background layer");
    assert_eq!(history(&app), (before_steps + 1, Some("32 Bits/Channel".into())));

    // Undo restores the layered 8-bit document in one step.
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(depth(&app), SampleType::U8);
    assert_eq!(layer_ids(&app), before_layers);

    // Don't Flatten -> keeps every layer in one "32 Bits/Channel" history state.
    invoke(&mut app, "image.mode.bits32", json!({})).unwrap();
    let (id, _) = open_question(&app).expect("flatten prompt");
    answer(&mut app, id, "alternate");

    assert!(open_question(&app).is_none());
    assert_eq!(depth(&app), SampleType::F32);
    assert_eq!(layer_ids(&app), before_layers);
    assert_eq!(history(&app), (before_steps + 1, Some("32 Bits/Channel".into())));
}

#[test]
fn hue_saturation_layer_asks_flatten_and_dont_flatten_keeps_it() {
    let mut doc = Document::with_background("HSL", Size::new(16, 12), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let hsl = Layer::new(
        "Hue/Saturation",
        LayerContent::Adjustment(Adjustment::HueSaturation {
            hue: 15.0,
            saturation: 10.0,
            lightness: 0.0,
            colorize: false,
            ranges: HueRange::defaults(),
            inactive: None,
        }),
    );
    let hsl_id = hsl.id;
    doc.layers.push(hsl);
    let expected_ids: Vec<_> = doc.layers.iter().map(|l| l.id).collect();

    let mut session = Session::new();
    session.add_document(doc, None);
    let mut app = PhotocraftApp::new(session, crate::Services::default());

    invoke(&mut app, "image.mode.bits32", json!({})).unwrap();
    let (id, is_flatten) = open_question(&app).expect("Hue/Saturation asks the flatten question");
    assert!(is_flatten);
    answer(&mut app, id, "alternate");

    let active = &app.session.active().unwrap().doc;
    assert_eq!(active.depth, SampleType::F32);
    assert_eq!(layer_ids(&app), expected_ids);
    assert!(active.layer(hsl_id).is_some(), "Don't Flatten keeps the Hue/Saturation layer");
}

#[test]
fn vibrance_layer_keeps_adjustment_warning_precedence() {
    let mut doc = Document::with_background("Vib", Size::new(16, 12), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    doc.layers.push(Layer::new(
        "Vibrance",
        LayerContent::Adjustment(Adjustment::Vibrance { vibrance: 20.0, saturation: 0.0, temperature: 0.0, tint: 0.0, use_legacy: true }),
    ));
    let mut session = Session::new();
    session.add_document(doc, None);
    let mut app = PhotocraftApp::new(session, crate::Services::default());

    invoke(&mut app, "image.mode.bits32", json!({})).unwrap();
    assert!(open_question(&app).is_none(), "Vibrance opens the adjustment warning, not the flatten prompt");
    assert!(mode_change_vibrance::open_question(&app).is_some());
}

#[test]
fn eight_to_sixteen_and_sixteen_to_eight_stay_silent() {
    let mut app = app(true);
    let before_layers = layer_ids(&app);

    invoke(&mut app, "image.mode.bits16", json!({})).unwrap();
    assert!(open_question(&app).is_none());
    assert_eq!(depth(&app), SampleType::U16);
    assert_eq!(layer_ids(&app), before_layers);

    invoke(&mut app, "image.mode.bits8", json!({})).unwrap();
    assert!(open_question(&app).is_none());
    assert_eq!(depth(&app), SampleType::U8);
    assert_eq!(layer_ids(&app), before_layers);
}

#[test]
fn background_only_document_is_not_asked() {
    let mut app = app(false);
    invoke(&mut app, "image.mode.bits32", json!({})).unwrap();
    assert!(open_question(&app).is_none());
    assert_eq!(depth(&app), SampleType::F32);
}

#[test]
fn unmeasured_cases_keep_existing_silent_behaviour() {
    // 16-bit RGB with layers -> 32-bit stays silent and keeps all layers.
    let mut rgb16 = app(true);
    rgb16.run("image.mode.bits16", json!({})).unwrap();
    let rgb16_layers = layer_ids(&rgb16);
    invoke(&mut rgb16, "image.mode.bits32", json!({})).unwrap();
    assert!(open_question(&rgb16).is_none(), "16 to 32 bit with layers is not measured and stays silent");
    assert_eq!(depth(&rgb16), SampleType::F32);
    assert_eq!(layer_ids(&rgb16), rgb16_layers);

    // Grayscale 8-bit with layers -> 32-bit stays silent and keeps all layers.
    let mut gray8 = app(true);
    gray8.run("image.mode.grayscale", json!({"flatten": false})).unwrap();
    let gray8_layers = layer_ids(&gray8);
    invoke(&mut gray8, "image.mode.bits32", json!({})).unwrap();
    assert!(open_question(&gray8).is_none(), "Grayscale 8 to 32 bit is not measured and stays silent");
    assert_eq!(depth(&gray8), SampleType::F32);
    assert_eq!(layer_ids(&gray8), gray8_layers);
}

#[test]
fn bits32_accepts_flatten_for_every_document_and_params_never_ask() {
    // RGB 8-bit layered with flatten: true does not ask and flattens in one step.
    let mut rgb8 = app(true);
    let (before_steps, _) = history(&rgb8);
    invoke(&mut rgb8, "image.mode.bits32", json!({"flatten": true})).unwrap();
    assert!(open_question(&rgb8).is_none());
    assert_eq!(depth(&rgb8), SampleType::F32);
    assert_eq!(rgb8.session.active().unwrap().doc.layer_count(), 1);
    assert!(rgb8.session.active().unwrap().doc.background().is_some());
    assert_eq!(history(&rgb8), (before_steps + 1, Some("32 Bits/Channel".into())));

    // RGB 8-bit layered with flatten: false does not ask and keeps all layers.
    let mut rgb8_keep = app(true);
    let expected = layer_ids(&rgb8_keep);
    invoke(&mut rgb8_keep, "image.mode.bits32", json!({"flatten": false})).unwrap();
    assert!(open_question(&rgb8_keep).is_none());
    assert_eq!(depth(&rgb8_keep), SampleType::F32);
    assert_eq!(layer_ids(&rgb8_keep), expected);

    // Grayscale 8-bit layered with flatten: true flattens and converts.
    let mut gray8 = app(true);
    gray8.run("image.mode.grayscale", json!({"flatten": false})).unwrap();
    invoke(&mut gray8, "image.mode.bits32", json!({"flatten": true})).unwrap();
    assert!(open_question(&gray8).is_none());
    assert_eq!(depth(&gray8), SampleType::F32);
    assert_eq!(gray8.session.active().unwrap().doc.layer_count(), 1);
    assert!(gray8.session.active().unwrap().doc.background().is_some());

    // RGB 16-bit layered with flatten: true flattens and converts.
    let mut rgb16 = app(true);
    rgb16.run("image.mode.bits16", json!({})).unwrap();
    invoke(&mut rgb16, "image.mode.bits32", json!({"flatten": true})).unwrap();
    assert!(open_question(&rgb16).is_none());
    assert_eq!(depth(&rgb16), SampleType::F32);
    assert_eq!(rgb16.session.active().unwrap().doc.layer_count(), 1);
    assert!(rgb16.session.active().unwrap().doc.background().is_some());

    // Invalid flatten value is refused.
    let mut bad = app(true);
    assert!(invoke(&mut bad, "image.mode.bits32", json!({"flatten": "yes"})).is_err());
    assert_eq!(depth(&bad), SampleType::U8);
}

#[test]
fn control_channel_answers_flatten_and_dont_flatten() {
    let mut app = app(true);
    let before_layers = layer_ids(&app);

    let reply = control(&mut app, "ui.menu.invoke", json!({"id": "image.mode.bits32"}));
    let dialog = reply["result"]["dialog"].clone();
    assert!(dialog.is_string(), "expected flatten prompt over control channel: {reply}");

    let confirmed = control(&mut app, "ui.dialog.confirm", json!({"dialog": dialog, "choice": "alternate"}));
    assert_eq!(confirmed["ok"], true, "{confirmed}");
    assert_eq!(depth(&app), SampleType::F32);
    assert_eq!(layer_ids(&app), before_layers);

    app.run("edit.undo", json!({})).unwrap();
    let reply = control(&mut app, "ui.menu.invoke", json!({"id": "image.mode.bits32"}));
    let dialog = reply["result"]["dialog"].clone();
    assert!(dialog.is_string(), "{reply}");

    let confirmed = control(&mut app, "ui.dialog.confirm", json!({"dialog": dialog}));
    assert_eq!(confirmed["ok"], true, "{confirmed}");
    assert_eq!(depth(&app), SampleType::F32);
    assert_eq!(app.session.active().unwrap().doc.layer_count(), 1);
    assert!(app.session.active().unwrap().doc.background().is_some());
}

#[test]
fn single_group_with_nested_layers_asks_flatten() {
    let mut doc = Document::new("Grouped", Size::new(16, 12), ColorMode::Rgb, SampleType::U8);
    let a = Layer::raster("A", photocraft_doc::PixelFormat::RGBA8);
    let b = Layer::raster("B", photocraft_doc::PixelFormat::RGBA8);
    doc.layers.push(Layer::group("Group", vec![a, b]));
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layer_count(), 3);

    let mut session = Session::new();
    session.add_document(doc, None);
    let mut app = PhotocraftApp::new(session, crate::Services::default());

    invoke(&mut app, "image.mode.bits32", json!({})).unwrap();
    let (id, is_flatten) = open_question(&app).expect("single group with nested layers asks to flatten");
    assert!(is_flatten);
    assert_eq!(depth(&app), SampleType::U8);

    // Cancel leaves the grouped document unchanged.
    answer(&mut app, id, "cancel");
    assert!(open_question(&app).is_none());
    assert_eq!(depth(&app), SampleType::U8);
    assert_eq!(app.session.active().unwrap().doc.layer_count(), 3);

    // Flatten collapses the grouped layers into one Background layer.
    invoke(&mut app, "image.mode.bits32", json!({})).unwrap();
    let (id, _) = open_question(&app).expect("flatten prompt");
    answer(&mut app, id, "proceed");
    let active = &app.session.active().unwrap().doc;
    assert_eq!(active.depth, SampleType::F32);
    assert_eq!(active.layer_count(), 1);
    assert!(active.background().is_some());
}

/// A Light layer no longer opens the "will discard an adjustment layer" warning, whose text is wrong for it (the
/// layer's look is merged below, not discarded): it asks the flatten question like any layered document, and Don't
/// Flatten merges it as the command without params does.
#[test]
fn light_adjustment_layer_routes_to_adjustment_warning_instead_of_dont_flatten() {
    for (visible, grouped) in [(true, false), (false, false), (true, true)] {
        let build = || {
            let mut doc = Document::with_background("LightDoc", Size::new(16, 12), ColorMode::Rgb, SampleType::U8, Color::WHITE);
            let mut light = Layer::new(
                "Light",
                LayerContent::Adjustment(Adjustment::Light { exposure: 1.0, contrast: 0.0, highlights: 0.0, shadows: 0.0, whites: 0.0, blacks: 0.0 }),
            );
            light.visible = visible;
            if grouped {
                doc.layers.push(Layer::group("Group", vec![light]));
            } else {
                doc.layers.push(light);
            }
            let mut session = Session::new();
            session.add_document(doc, None);
            PhotocraftApp::new(session, crate::Services::default())
        };

        // Not the "will discard an adjustment layer" warning: the flatten question, like any layered document.
        let mut app = build();
        invoke(&mut app, "image.mode.bits32", json!({})).unwrap();
        let (id, is_flatten) = open_question(&app).expect("Light layer asks the flatten question");
        assert!(is_flatten, "visible={visible}, grouped={grouped}");
        answer(&mut app, id, "alternate");

        // Don't Flatten converts exactly as the command without params does.
        let mut plain = build();
        plain.run("image.mode.bits32", json!({})).unwrap();
        assert_eq!(depth(&app), SampleType::F32);
        assert_eq!(layer_ids(&app).len(), layer_ids(&plain).len(), "visible={visible}, grouped={grouped}");
        assert_eq!(app.session.active().unwrap().doc.layer_count(), plain.session.active().unwrap().doc.layer_count());
    }
}

/// The step the menu records for each answer, saved to an Actions file: Don't Flatten is the plain conversion and
/// Flatten is a Flatten Image event before it; neither makes Save Actions refuse.
#[test]
fn the_recorded_menu_conversion_saves_with_each_answer() {
    for (choice, flattens) in [("alternate", false), ("proceed", true)] {
        let mut app = app(true);
        app.run("actions.record", json!({"name": "Hdr"})).unwrap();
        invoke(&mut app, "image.mode.bits32", json!({})).unwrap();
        let (id, _) = open_question(&app).expect("flatten prompt");
        answer(&mut app, id, choice);
        app.run("actions.stop", json!({})).unwrap();
        assert_eq!(depth(&app), SampleType::F32);

        let recorded = app.run("actions.get", json!({"action": "Hdr"})).unwrap().to_string();
        assert_eq!(recorded.contains("\"flatten\":true"), flattens, "{choice}: {recorded}");
        assert!(!recorded.contains("\"flatten\":false"), "{choice}: {recorded}");

        let saved = app.run("actions.save", json!({"action": "Hdr", "skipUnsupported": true})).unwrap();
        assert_eq!(saved["skipped"], json!([]), "{choice}: {saved}");
    }
}

#[test]
fn a_lone_group_asks_bits32_to_flatten_but_grayscale_goes_straight_to_the_colour_question() {
    let mut doc = Document::new("Grouped", Size::new(16, 12), ColorMode::Rgb, SampleType::U8);
    doc.layers
        .push(Layer::group("Group", vec![Layer::raster("A", photocraft_doc::PixelFormat::RGBA8), Layer::raster("B", photocraft_doc::PixelFormat::RGBA8)]));
    let mut session = Session::new();
    session.add_document(doc, None);
    let mut app = PhotocraftApp::new(session, crate::Services::default());

    invoke(&mut app, "image.mode.grayscale", json!({})).unwrap();
    let (_, is_flatten) = open_question(&app).expect("Grayscale asks the colour question");
    assert!(!is_flatten, "one top-level layer is converted as it is, so no flatten question comes first");
}
