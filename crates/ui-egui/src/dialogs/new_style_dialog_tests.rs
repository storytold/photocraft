//! #32115: the Styles panel's New button opens the New Style dialog: `Style N` with the lowest free number, Include
//! Layer Effects on, Include Layer Blending Options on only for a layer away from Normal, 100 %, 100 %. OK stores what
//! is ticked, Cancel nothing, and neither adds a history state.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::presets::{PresetEvent, PresetFooterEvent};
use photocraft_color::BlendMode;
use photocraft_engine::presets::styles::StylePreset;
use serde_json::json;

use super::*;
use crate::dialogs::testing;
use crate::new_layer_ui::testing::{fields, set};
use crate::panels::preset_browser::{STYLES, apply};

/// An app with a document and one layer with a Drop Shadow, at Normal, 100 %, 100 %.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerStyle.dropShadow", json!({})).unwrap();
    app
}

fn press_new(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    apply(app, &ctx, STYLES, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::New)]);
    let id = open_id(app).expect("the New Style dialog opens");
    // A hosted form loads its defaults on its first pass.
    testing::show(app);
    id
}

fn styles(app: &PhotocraftApp) -> Vec<StylePreset> {
    app.session.presets().styles.iter().flat_map(|g| g.items.iter()).cloned().collect()
}

fn find(app: &PhotocraftApp, name: &str) -> Option<StylePreset> {
    styles(app).into_iter().find(|st| st.name == name)
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn new_opens_the_dialog_named_style_1_with_the_boxes_set_by_the_layer() {
    let mut app = app();
    let before = styles(&app).len();
    let id = press_new(&mut app);
    let f = fields(&app, id);
    assert_eq!((f.text("name"), f.bool("includeEffects"), f.bool("includeBlending")), (Some("Style 1"), Some(true), Some(false)));
    assert_eq!(styles(&app).len(), before, "nothing is stored before OK");
    testing::cancel(&mut app, id).unwrap();
    assert_eq!(styles(&app).len(), before, "Cancel stores nothing");

    // Opacity 89 % (or any blending away from the defaults) turns the blending box on.
    app.run("layer.setProps", json!({"opacity": 0.89})).unwrap();
    let id = press_new(&mut app);
    assert_eq!(fields(&app, id).bool("includeBlending"), Some(true));
    testing::cancel(&mut app, id).unwrap();

    // The lowest free number: a renamed Style 1 frees it again.
    app.run("style.presets.new", json!({"name": "Style 1"})).unwrap();
    let id = press_new(&mut app);
    assert_eq!(fields(&app, id).text("name"), Some("Style 2"));
    testing::cancel(&mut app, id).unwrap();
    app.run("style.presets.edit", json!({"action": "rename", "preset": "Style 1", "name": "Mine"})).unwrap();
    let id = press_new(&mut app);
    assert_eq!(fields(&app, id).text("name"), Some("Style 1"));
}

/// A style stored in a subgroup has its number taken too: the engine would save `Style 1` there as `Style 1 2`.
#[test]
fn the_suggested_name_skips_styles_in_subgroups() {
    use photocraft_engine::presets::Group;
    let mut app = app();
    let style = |name: &str| StylePreset { name: name.into(), effects: Vec::new(), blend: None, fill_opacity: None, opacity: None, builtin_reset: false };
    let mut group = Group::new("Library", Vec::new());
    group.subgroups.push(Group::new("Nested", vec![style("Style 1")]));
    app.session.presets_mut().styles.push(group);
    let id = press_new(&mut app);
    assert_eq!(fields(&app, id).text("name"), Some("Style 2"));
}

#[test]
fn ok_stores_what_is_checked_adds_no_history_and_leaves_a_targets_blending_alone() {
    let mut app = app();
    app.run("layer.setProps", json!({"opacity": 0.7, "blend": "multiply"})).unwrap();
    let history = past(&app);
    let id = press_new(&mut app);
    set(&mut app, id, "name", json!("Shadow Only")).unwrap();
    set(&mut app, id, "includeBlending", json!(false)).unwrap();
    testing::confirm(&mut app, id).unwrap();
    assert!(open_id(&app).is_none(), "OK closes the dialog");
    let saved = find(&app, "Shadow Only").expect("OK stores the style");
    assert_eq!(saved.effects.len(), 1, "with the layer's effect");
    assert_eq!((saved.blend, saved.opacity, saved.fill_opacity), (None, None, None), "and without the blending options");
    assert_eq!(past(&app), history, "OK adds no history state");
    assert_eq!(app.ui.presets_ui.selected.get(STYLES.id).map(String::as_str), Some("Shadow Only"), "the new style is selected");

    // Applied to a layer at Screen, 40 %, the style keeps the layer's blending.
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.setProps", json!({"opacity": 0.4, "blend": "screen"})).unwrap();
    app.run("style.presets.apply", json!({"preset": "Shadow Only"})).unwrap();
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!((layer.blend, layer.opacity), (BlendMode::Screen, 0.4));
    assert_eq!(layer.effects.items.len(), 1);

    // Only the blending options: the effects are left out.
    let id = press_new(&mut app);
    set(&mut app, id, "name", json!("Blend Only")).unwrap();
    set(&mut app, id, "includeEffects", json!(false)).unwrap();
    set(&mut app, id, "includeBlending", json!(true)).unwrap();
    testing::confirm(&mut app, id).unwrap();
    let saved = find(&app, "Blend Only").expect("OK stores the style");
    assert!(saved.effects.is_empty());
    assert_eq!((saved.blend, saved.opacity), (Some(BlendMode::Screen), Some(0.4)));
}

/// `style.presets.new` puts no limit on a style's name, so the dialog does not shorten one.
#[test]
fn a_long_name_is_stored_whole() {
    let mut app = app();
    let long = "n".repeat(photocraft_engine::brush_preset_cmds::MAX_NAME + 45);
    let id = press_new(&mut app);
    set(&mut app, id, "name", json!(long)).unwrap();
    testing::confirm(&mut app, id).unwrap();
    assert!(find(&app, &long).is_some(), "the whole name is stored");
}

/// From the Styles panel OK saves the layer as it was when the dialog opened, the preview's style, not as it is by then.
#[test]
fn ok_saves_the_layer_as_it_was_when_the_dialog_opened() {
    let mut app = app();
    let id = press_new(&mut app);
    set(&mut app, id, "includeBlending", json!(true)).unwrap();
    app.run("layer.setProps", json!({"opacity": 0.5, "blend": "multiply"})).unwrap();
    app.run("layer.layerStyle.stroke", json!({"size": 2, "color": "#ff0000", "position": "inside"})).unwrap();
    testing::confirm(&mut app, id).unwrap();
    let saved = find(&app, "Style 1").expect("OK stores the style");
    assert_eq!(saved.effects.len(), 1, "without the stroke added while the dialog was open");
    assert_eq!((saved.blend, saved.opacity), (Some(BlendMode::Normal), Some(1.0)), "with the blending it opened with");
}

#[test]
fn ok_waits_for_a_box_and_a_name() {
    let mut app = app();
    let before = styles(&app).len();
    let id = press_new(&mut app);
    set(&mut app, id, "includeEffects", json!(false)).unwrap();
    set(&mut app, id, "includeBlending", json!(false)).unwrap();
    testing::show(&mut app);
    assert!(testing::confirm(&mut app, id).is_err(), "OK is greyed with both boxes off");
    set(&mut app, id, "includeEffects", json!(true)).unwrap();
    set(&mut app, id, "name", json!("   ")).unwrap();
    testing::show(&mut app);
    assert!(testing::confirm(&mut app, id).is_err(), "a name is needed");
    assert_eq!(alerts::alerts(&app).len(), 1, "an alert says so");
    assert_eq!(open_id(&app), Some(id), "the dialog stays open");
    assert_eq!(fields(&app, id).bool("includeEffects"), Some(true), "with its settings");
    assert_eq!(styles(&app).len(), before);
}

/// Only Normal at exactly 100 % and 100 % counts as the defaults: an opacity of 99.8 % ticks the blending box.
#[test]
fn the_blending_box_starts_on_for_any_change() {
    assert!(default_blending(true, 100.0, 100.0));
    assert!(!default_blending(true, 99.8, 100.0));
    assert!(!default_blending(true, 100.0, 99.8));
    assert!(!default_blending(false, 100.0, 100.0));
}
