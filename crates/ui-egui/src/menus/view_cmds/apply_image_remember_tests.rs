//! #14487: after OK, Image › Apply Image opened again from the menu shows the values that were used (Source
//! document, Layer, Channel, Invert, Blending, Opacity, Preserve Transparency and the Mask group); Cancel keeps
//! nothing, a run with params changes nothing, and a remembered layer, channel or source document that is no longer
//! there falls back to the default.
//!
//! Three documents of the same size and depth, opened in this order: "first", "source" and "target" (RGB 8 bit,
//! 40 x 30; "target" has the alpha channel "Alpha 1" and the layers "Gone" and "Top" over its Background). "target" is
//! active with "Top" targeted, the composite channels targeted on every open.

use craft::ui::dialog::DialogId;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const APPLY: &str = "image.applyImage";
const SOURCE: &str = "__sourceDocument";

fn run(app: &mut PhotocraftApp, id: &str, params: Value) {
    app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn new_doc(app: &mut PhotocraftApp, name: &str) {
    run(app, "file.new", json!({"width": 40, "height": 30, "background": "#808080", "name": name}));
}

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_doc(&mut app, "first");
    new_doc(&mut app, "source");
    new_doc(&mut app, "target");
    run(&mut app, "select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 15}));
    run(&mut app, "select.saveSelection", json!({"name": "Alpha 1"}));
    run(&mut app, "select.deselect", json!({}));
    run(&mut app, "layer.new.layer", json!({"name": "Gone"}));
    run(&mut app, "layer.new.layer", json!({"name": "Top"}));
    app.sync_views();
    app
}

fn index_of(app: &PhotocraftApp, name: &str) -> usize {
    app.session.documents().iter().position(|st| st.doc.name == name).unwrap_or_else(|| panic!("no document {name}"))
}

fn activate(app: &mut PhotocraftApp, name: &str) {
    let i = index_of(app, name);
    run(app, "document.activate", json!({"document": i}));
}

fn close(app: &mut PhotocraftApp, name: &str) {
    activate(app, name);
    run(app, "file.close", json!({"save": false}));
    activate(app, "target");
}

fn frame(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    ctx.run_ui(Default::default(), |ui| crate::dialogs::run(app, ui)).textures_delta.clear();
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, APPLY, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).unwrap();
    frame(app);
    id
}

fn shown(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).unwrap()
}

fn set(app: &mut PhotocraftApp, id: DialogId, values: Value) {
    let ctx = app.ctx().clone();
    for (k, v) in values.as_object().unwrap() {
        app.framework.dialogs.set_json_field(&ctx, id, k, v.clone()).unwrap_or_else(|e| panic!("{k}: {e}"));
        frame(app);
    }
}

fn ok(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn cancel(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(app, &ctx, id).unwrap();
}

/// Opacity as a number, whether the form keeps it as a whole or a decimal percent.
fn opacity(f: &Value) -> Option<f64> {
    f["opacity"].as_f64()
}

/// The issue's first case: Blending Screen, Opacity 60, Invert on and Layer "Top".
fn first_case() -> Value {
    json!({"blending": "screen", "opacity": 60, "sourceInvert": true, "sourceLayer": "Top"})
}

#[test]
fn ok_values_come_back_on_the_next_open() {
    let mut app = app();
    let d = open(&mut app);
    let defaults = shown(&app, d);
    set(&mut app, d, first_case());
    ok(&mut app, d);
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!(
        (f["blending"].clone(), f["sourceInvert"].clone(), f["sourceLayer"].clone()),
        (json!("screen"), json!(true), json!("Top")),
        "defaults were {defaults}"
    );
    assert_eq!(opacity(&f), Some(60.0));
}

#[test]
fn channel_preserve_transparency_and_the_mask_come_back() {
    let mut app = app();
    let target = index_of(&app, "target").to_string();
    // Two colour channels are no single target, so the Source Channel is the remembered one, not the targeted one.
    run(&mut app, "channel.target", json!({"channel": "red"}));
    run(&mut app, "channel.target", json!({"channel": "green", "extend": true}));
    let d = open(&mut app);
    let mask_channel = format!("__maskChannel/{target}");
    // One at a time: the mask Channel row takes input once Mask is ticked and its Source chosen.
    set(&mut app, d, json!({"sourceChannel": "Alpha 1", "preserveTransparency": true, "__mask": true}));
    set(&mut app, d, json!({"__maskSource": target}));
    set(&mut app, d, json!({mask_channel.clone(): "Alpha 1", "__maskInvert": true}));
    ok(&mut app, d);
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!(f["sourceChannel"], json!("Alpha 1"));
    assert_eq!(f["preserveTransparency"], json!(true));
    assert_eq!(
        (f["__mask"].clone(), f["__maskSource"].clone(), f[&mask_channel].clone(), f["__maskInvert"].clone()),
        (json!(true), json!(target), json!("Alpha 1"), json!(true))
    );
}

#[test]
fn cancel_keeps_nothing() {
    let mut app = app();
    let d = open(&mut app);
    set(&mut app, d, first_case());
    ok(&mut app, d);
    let d = open(&mut app);
    set(&mut app, d, json!({"opacity": 30, "blending": "lighten"}));
    cancel(&mut app, d);
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!((opacity(&f), f["blending"].clone()), (Some(60.0), json!("screen")), "the last OK's values");
}

#[test]
fn a_disabled_ok_keeps_the_last_enabled_preserve_choice() {
    let mut app = app();
    let d = open(&mut app);
    set(&mut app, d, json!({"preserveTransparency": true, "opacity": 60}));
    ok(&mut app, d);

    // Cancel on a target where the checkbox is disabled must leave both saved choices alone.
    run(&mut app, "layer.select", json!({"name": "Background"}));
    let background_is_active =
        app.session.active().is_some_and(|st| st.active_layer.is_some_and(|id| st.doc.background().is_some_and(|background| background.id == id)));
    assert!(background_is_active, "the name-based selection targets the Background layer");
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!(f["preserveTransparency"], json!(false), "a disabled target opens unchecked");
    set(&mut app, d, json!({"opacity": 30}));
    cancel(&mut app, d);
    run(&mut app, "layer.select", json!({"name": "Top"}));
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!(f["preserveTransparency"], json!(true), "Cancel keeps the last accepted tick");
    assert_eq!(opacity(&f), Some(60.0), "Cancel keeps the last accepted opacity");
    cancel(&mut app, d);

    // OK still sends the disabled value for this operation, while retaining the earlier enabled preference.
    run(&mut app, "layer.select", json!({"name": "Background"}));
    let background_is_active =
        app.session.active().is_some_and(|st| st.active_layer.is_some_and(|id| st.doc.background().is_some_and(|background| background.id == id)));
    assert!(background_is_active, "the name-based selection targets the Background layer");
    let d = open(&mut app);
    assert_eq!(shown(&app, d)["preserveTransparency"], json!(false), "the disabled command value stays off");
    set(&mut app, d, json!({"opacity": 30}));
    let before_confirm = app.session.active().unwrap().revision;
    ok(&mut app, d);
    assert!(app.session.active().unwrap().revision > before_confirm, "confirm runs the Apply Image edit on the Background target");

    run(&mut app, "layer.select", json!({"name": "Top"}));
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!(f["preserveTransparency"], json!(true), "the prior enabled choice is restored");
    assert_eq!(opacity(&f), Some(30.0), "other accepted fields still update");
    set(&mut app, d, json!({"preserveTransparency": false}));
    ok(&mut app, d);
    let d = open(&mut app);
    assert_eq!(shown(&app, d)["preserveTransparency"], json!(false), "an enabled uncheck is remembered");
    cancel(&mut app, d);
}
#[test]
fn a_run_with_params_changes_nothing_the_dialog_shows() {
    let mut app = app();
    let d = open(&mut app);
    set(&mut app, d, first_case());
    ok(&mut app, d);
    run(&mut app, APPLY, json!({"blending": "lighten", "opacity": 30, "sourceInvert": false, "sourceLayer": "merged"}));
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!((f["blending"].clone(), f["sourceInvert"].clone(), f["sourceLayer"].clone()), (json!("screen"), json!(true), json!("Top")));
    assert_eq!(opacity(&f), Some(60.0));
}

#[test]
fn a_layer_that_is_gone_falls_back_to_merged() {
    let mut app = app();
    let d = open(&mut app);
    set(&mut app, d, json!({"sourceLayer": "Gone", "blending": "screen"}));
    ok(&mut app, d);
    run(&mut app, "layer.select", json!({"name": "Gone"}));
    run(&mut app, "layer.delete", json!({}));
    run(&mut app, "layer.select", json!({"name": "Top"}));
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!(f["sourceLayer"], json!("merged"), "Gone was deleted: Merged");
    assert_eq!(f["blending"], json!("screen"), "the rest comes back");
}

#[test]
fn a_channel_that_is_gone_falls_back_to_the_composite() {
    let mut app = app();
    let d = open(&mut app);
    let default = shown(&app, d)["sourceChannel"].clone();
    set(&mut app, d, json!({"sourceChannel": "Alpha 1", "blending": "screen"}));
    ok(&mut app, d);
    run(&mut app, "channel.delete", json!({"channel": "Alpha 1"}));
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!(f["sourceChannel"], default, "Alpha 1 was deleted: the composite");
    assert_eq!(f["sourceChannel"], json!("RGB"));
    assert_eq!(f["blending"], json!("screen"), "the rest comes back");
}

#[test]
fn the_source_document_comes_back_while_it_is_open() {
    let mut app = app();
    let source = index_of(&app, "source").to_string();
    let d = open(&mut app);
    set(&mut app, d, json!({SOURCE: source}));
    ok(&mut app, d);
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!(f[SOURCE], json!(source), "the source document of the last OK");
    assert_eq!(f["__sourceIsTarget"], json!(false), "its own Layer and Channel rows are shown");
}

#[test]
fn the_source_document_is_followed_when_an_earlier_document_closes() {
    let mut app = app();
    let source = index_of(&app, "source").to_string();
    let d = open(&mut app);
    set(&mut app, d, json!({SOURCE: source}));
    ok(&mut app, d);
    // Closing "first" moves "source" up one place in the list.
    close(&mut app, "first");
    let d = open(&mut app);
    assert_eq!(shown(&app, d)[SOURCE], json!(index_of(&app, "source").to_string()), "still \"source\"");
}

#[test]
fn a_closed_source_document_falls_back_to_the_active_one() {
    let mut app = app();
    let source = index_of(&app, "source").to_string();
    let d = open(&mut app);
    set(&mut app, d, json!({SOURCE: source}));
    ok(&mut app, d);
    close(&mut app, "source");
    // "target" now has the place "source" had: it is chosen as the active document, not by that place.
    new_doc(&mut app, "later");
    activate(&mut app, "target");
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!(f[SOURCE], json!(index_of(&app, "target").to_string()), "the active document");
    assert_eq!(f["__sourceIsTarget"], json!(true));
}

#[test]
fn a_source_document_that_no_longer_matches_falls_back_to_the_active_one() {
    let mut app = app();
    let source = index_of(&app, "source").to_string();
    let d = open(&mut app);
    set(&mut app, d, json!({SOURCE: source}));
    ok(&mut app, d);
    activate(&mut app, "source");
    run(&mut app, "image.canvasSize", json!({"width": 50, "height": 30}));
    activate(&mut app, "target");
    let d = open(&mut app);
    assert_eq!(shown(&app, d)[SOURCE], json!(index_of(&app, "target").to_string()), "another size is not in the list");
}

#[test]
fn another_target_opens_on_itself() {
    // Whether the Source document is kept per target is not measured: on another target the dialog opens on that
    // target, as before.
    let mut app = app();
    let source = index_of(&app, "source").to_string();
    let d = open(&mut app);
    set(&mut app, d, json!({SOURCE: source}));
    ok(&mut app, d);
    activate(&mut app, "first");
    let d = open(&mut app);
    assert_eq!(shown(&app, d)[SOURCE], json!(index_of(&app, "first").to_string()));
}

#[test]
fn the_source_layer_and_channel_follow_the_source_document_when_an_earlier_document_closes() {
    let mut app = app();
    activate(&mut app, "source");
    run(&mut app, "layer.new.layer", json!({"name": "S1"}));
    activate(&mut app, "target");
    let source = index_of(&app, "source");
    let d = open(&mut app);
    set(&mut app, d, json!({SOURCE: source.to_string()}));
    set(&mut app, d, json!({format!("__sourceLayer/{source}"): "S1", format!("__sourceChannel/{source}"): "Red"}));
    ok(&mut app, d);
    // Closing "first" moves "source" up one place in the list; its Layer and Channel rows move with it.
    close(&mut app, "first");
    let source = index_of(&app, "source");
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!(f[SOURCE], json!(source.to_string()), "still \"source\"");
    assert_eq!(
        (f[&format!("__sourceLayer/{source}")].clone(), f[&format!("__sourceChannel/{source}")].clone()),
        (json!("S1"), json!("Red")),
        "the Layer and Channel of the last OK on \"source\""
    );
}

/// Ticks Mask, chooses `source` as the mask Source and sets its Layer and Channel rows.
fn set_mask(app: &mut PhotocraftApp, d: DialogId, source: usize, layer: &str, channel: &str) {
    set(app, d, json!({"__mask": true}));
    set(app, d, json!({"__maskSource": source.to_string()}));
    set(app, d, json!({format!("__maskLayer/{source}"): layer, format!("__maskChannel/{source}"): channel}));
}

#[test]
fn the_mask_source_and_its_rows_follow_the_document_when_an_earlier_document_closes() {
    // #23604: the Mask group's Source and its Layer and Channel rows are kept by document, like the main Source.
    let mut app = app();
    activate(&mut app, "source");
    run(&mut app, "layer.new.layer", json!({"name": "S1"}));
    activate(&mut app, "target");
    let source = index_of(&app, "source");
    let d = open(&mut app);
    set_mask(&mut app, d, source, "S1", "Red");
    ok(&mut app, d);
    // Closing "first" moves "source" up one place in the list.
    close(&mut app, "first");
    let source = index_of(&app, "source");
    let d = open(&mut app);
    let f = shown(&app, d);
    assert_eq!((f["__mask"].clone(), f["__maskSource"].clone()), (json!(true), json!(source.to_string())), "still \"source\"");
    assert_eq!(
        (f[&format!("__maskLayer/{source}")].clone(), f[&format!("__maskChannel/{source}")].clone()),
        (json!("S1"), json!("Red")),
        "the mask Layer and Channel of the last OK on \"source\""
    );
}

#[test]
fn a_closed_mask_source_falls_back_to_the_first_document() {
    let mut app = app();
    let source = index_of(&app, "source");
    let d = open(&mut app);
    set(&mut app, d, json!({"__mask": true}));
    set(&mut app, d, json!({"__maskSource": source.to_string()}));
    set(&mut app, d, json!({format!("__maskChannel/{source}"): "Green"}));
    ok(&mut app, d);
    close(&mut app, "source");
    // "target" now has the place "source" had: the mask Source is the dialog's default, not that place.
    let d = open(&mut app);
    let f = shown(&app, d);
    let first = index_of(&app, "first");
    assert_eq!(f["__maskSource"], json!(first.to_string()), "the first document, as on a first opening");
    let target = index_of(&app, "target");
    assert_eq!(f[&format!("__maskChannel/{target}")], json!("Red"), "\"target\" does not inherit the Channel row of \"source\"");
}
