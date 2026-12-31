//! #30427: Image › Mode › 8 or 16 Bits/Channel of a layered RGB 32-bit document asks whether to merge the layers first
//! (Merge, the default, Cancel, Don't Merge). Don't Merge converts as before and keeps every layer, Merge leaves one
//! layer, Cancel changes nothing, and a run with params never asks and can pass the choice as `merge`.

use craft::ui::dialog::{DialogId, StackDialog as _, StandardPrompt};
use photocraft_doc::{ColorMode, SampleType};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// A grey (128) RGB document with an empty pixel layer above the Background, at 32 bits per channel when `float`.
fn app(float: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    if float {
        app.run("image.mode.bits32", json!({})).unwrap();
    }
    app
}

/// Runs `command` as the menu does; the question it opened, if any.
fn menu(app: &mut PhotocraftApp, command: &str, params: Value) -> Option<DialogId> {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, command, params).unwrap();
    let want = reply.get("dialog")?.as_str()?.to_owned();
    app.framework.dialogs.open_dialogs().into_iter().map(|dialog| dialog.id).find(|id| id.value().to_string() == want)
}

/// The open question's buttons in order, and its default answer.
fn buttons(app: &PhotocraftApp) -> (Vec<String>, Value) {
    let prompt = app.framework.dialogs.get::<StandardPrompt>().expect("a question");
    let labels = prompt.shown_buttons(app.framework.host()).into_iter().map(|(_, label)| label).collect();
    (labels, prompt.json_fields().expect("fields")["choice"].clone())
}

fn answer(app: &mut PhotocraftApp, id: DialogId, choice: &str) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn depth(app: &PhotocraftApp) -> SampleType {
    app.session.active().unwrap().doc.depth
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layer_count()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The red of the bottom layer's top-left pixel in 0–255.
fn bottom_red(app: &PhotocraftApp) -> u8 {
    let doc = &app.session.active().unwrap().doc;
    let pixel = doc.layers.first().unwrap().surface().unwrap().pixel(0, 0);
    (pixel[0] * 255.0).round() as u8
}

#[test]
fn layered_rgb_32_bit_to_8_and_16_bits_asks_merge_cancel_dont_merge() {
    for command in ["image.mode.bits8", "image.mode.bits16"] {
        let mut app = app(true);
        let id = menu(&mut app, command, json!({})).unwrap_or_else(|| panic!("{command} asks"));
        let (labels, default) = buttons(&app);
        assert_eq!(labels, ["Merge", "Cancel", "Don't Merge"], "{command}");
        assert_eq!(default, json!("proceed"), "{command}: Merge is the default");
        assert_eq!(depth(&app), SampleType::F32, "{command}: nothing converts before the answer");
        answer(&mut app, id, "cancel");
    }
}

#[test]
fn cancel_changes_nothing() {
    let mut app = app(true);
    let before = app.session.active().unwrap().doc.clone();
    let steps_before = steps(&app);
    let id = menu(&mut app, "image.mode.bits16", json!({})).expect("a question");
    answer(&mut app, id, "cancel");
    assert!(app.framework.dialogs.get::<StandardPrompt>().is_none(), "the question closed");
    assert_eq!(*app.session.active().unwrap().doc, *before);
    assert_eq!(steps(&app), steps_before, "Cancel adds no history step");
}

#[test]
fn dont_merge_converts_as_before_and_keeps_every_layer() {
    for (command, want) in [("image.mode.bits8", SampleType::U8), ("image.mode.bits16", SampleType::U16)] {
        let mut app = app(true);
        let (count, steps_before) = (layers(&app), steps(&app));
        let id = menu(&mut app, command, json!({})).expect("a question");
        answer(&mut app, id, "alternate");
        assert_eq!(depth(&app), want, "{command}");
        assert_eq!(layers(&app), count, "{command}: all layers kept");
        assert_eq!(bottom_red(&app), 128, "{command}: 128 returns as 128");
        assert_eq!(steps(&app), steps_before + 1, "{command}: one step");
        let name = format!("{} Bits/Channel", want.bits());
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some(name.as_str()));
    }
}

#[test]
fn merge_leaves_one_layer_in_one_step_that_undo_restores() {
    for (command, want) in [("image.mode.bits8", SampleType::U8), ("image.mode.bits16", SampleType::U16)] {
        let mut app = app(true);
        let before = app.session.active().unwrap().doc.clone();
        let steps_before = steps(&app);
        let id = menu(&mut app, command, json!({})).expect("a question");
        answer(&mut app, id, "proceed");
        assert_eq!(depth(&app), want, "{command}");
        assert_eq!(layers(&app), 1, "{command}: one layer");
        assert_eq!(bottom_red(&app), 128, "{command}: the merged image keeps its grey");
        assert_eq!(steps(&app), steps_before + 1, "{command}: one step");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(*app.session.active().unwrap().doc, *before, "{command}: one undo restores the 32-bit layers");
    }
}

#[test]
fn a_run_with_params_is_not_asked_and_can_pass_the_choice() {
    let mut app = app(true);
    assert!(menu(&mut app, "image.mode.bits16", json!({"merge": false})).is_none(), "params skip the question");
    assert_eq!((depth(&app), layers(&app)), (SampleType::U16, 2));

    let mut app = self::app(true);
    app.run("image.mode.bits8", json!({"merge": true})).unwrap();
    assert_eq!((depth(&app), layers(&app)), (SampleType::U8, 1));

    // The engine never asks: without `merge` it keeps the layers, as before.
    let mut app = self::app(true);
    app.run("image.mode.bits8", json!({})).unwrap();
    assert_eq!((depth(&app), layers(&app)), (SampleType::U8, 2));
}

#[test]
fn a_merge_that_is_not_true_or_false_is_refused_and_changes_nothing() {
    for bad in [json!("yes"), json!(1), json!(null), json!([true])] {
        let mut app = app(true);
        let before = app.session.active().unwrap().doc.clone();
        assert!(app.run("image.mode.bits8", json!({"merge": bad})).is_err(), "{bad}");
        assert_eq!(*app.session.active().unwrap().doc, *before, "{bad}");
    }
}

#[test]
fn cases_not_measured_are_not_asked() {
    // A lone layer, a document already at 8 or 16 bits, and Grayscale convert as before.
    let mut flat = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    flat.run("file.new", json!({"width": 20, "height": 20})).unwrap();
    flat.run("image.mode.bits32", json!({})).unwrap();
    assert!(menu(&mut flat, "image.mode.bits16", json!({})).is_none(), "one layer");
    assert_eq!(depth(&flat), SampleType::U16);

    let mut eight = app(false);
    assert!(menu(&mut eight, "image.mode.bits16", json!({})).is_none(), "8 to 16 bits");
    assert_eq!((depth(&eight), layers(&eight)), (SampleType::U16, 2));

    let mut gray = app(false);
    gray.run("image.mode.grayscale", json!({"flatten": false})).unwrap();
    gray.run("image.mode.bits32", json!({})).unwrap();
    assert_eq!(app_mode(&gray), ColorMode::Grayscale);
    assert!(menu(&mut gray, "image.mode.bits8", json!({})).is_none(), "Grayscale");
    assert_eq!((depth(&gray), layers(&gray)), (SampleType::U8, 2));
}

fn app_mode(app: &PhotocraftApp) -> ColorMode {
    app.session.active().unwrap().doc.mode
}

/// Prints the layer count, depth and history steps after each answer, for the change's evidence table.
#[test]
fn measured_layer_counts_per_answer() {
    for command in ["image.mode.bits8", "image.mode.bits16"] {
        for choice in ["proceed", "alternate", "cancel"] {
            let mut app = app(true);
            let (count, steps_before) = (layers(&app), steps(&app));
            let id = menu(&mut app, command, json!({})).expect("a question");
            answer(&mut app, id, choice);
            println!("measured {command} {choice}: layers {count} -> {}, depth {:?}, steps +{}", layers(&app), depth(&app), steps(&app) - steps_before);
        }
    }
}
