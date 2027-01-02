//! #30648: while the Layer Style dialog is open, the Layers panel's effect rows and effects badge follow the dialog,
//! with Preview on and with Preview off; Cancel brings the rows from before back, and nothing reaches the history
//! before OK. Opacity, Fill and the blending badge keep following only with Preview on (#14861), and the canvas
//! ignores the dialog with Preview off.

use craft::imaging::layer_style::EffectKind as StyleKind;
use craft::layers::ui::filter::LayerFilter;
use craft::layers::ui::tree::{LayerTree, SubRowGroup};
use photocraft_engine::presets::PresetsExt as _;
use serde_json::json;

use super::tests::{app_with_layer, cancel, edit, first_of, ok};
use super::{DialogId, apply_style_preset, open};
use crate::PhotocraftApp;
use crate::panels::layers_tree::{self, PhotoLayers};

/// The style preset the tests apply: a Drop Shadow and a Stroke, nothing else.
const STYLE: &str = "Shadow and Stroke";

/// Adds [`STYLE`] to the app's style presets, built on a scratch session so the app's document and history stay as
/// they are.
fn add_style(app: &mut PhotocraftApp) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 2})).unwrap();
    let st = s.active().unwrap();
    let effects = &st.doc.layer(st.active_layer.unwrap()).unwrap().effects.items;
    let item = json!({"name": STYLE, "effects": effects, "blend": null, "fill_opacity": null, "opacity": null});
    app.session.load_presets_json(json!({"styles": [{"name": "Tests", "items": [item]}]}));
}

/// An app with one empty layer, [`STYLE`] among its presets, and the Layer Style dialog open on the layer.
fn app_with_dialog() -> (Box<PhotocraftApp>, DialogId) {
    let mut app = app_with_layer(32);
    add_style(&mut app);
    let id = open(&mut app, None).unwrap();
    (app, id)
}

/// The Layers panel's model of the active document after a canvas pass, as the panel derives it.
fn panel(app: &mut PhotocraftApp) -> PhotoLayers {
    let idx = app.session.active_index().unwrap();
    let _ = super::display_doc(app, idx);
    let st = app.session.active_tracked().unwrap();
    let model = layers_tree::model(app, st, &LayerFilter::default(), false, None);
    (*model).as_ref().map(|m| (**m).clone()).unwrap()
}

/// What the panel shows of the active layer's effects: the effects badge, and the effect rows (header first) with
/// their eyes.
fn rows(app: &mut PhotocraftApp) -> (bool, Vec<(String, bool)>) {
    let id = app.session.active().unwrap().active_layer.unwrap();
    let tree = panel(app);
    let badge = tree.info(&id).has_effects;
    let rows =
        tree.sub_rows(&id, SubRowGroup::Effects).map(|r| r.header.into_iter().chain(r.items).map(|row| (row.label, row.on)).collect()).unwrap_or_default();
    (badge, rows)
}

fn shown(labels: &[(&str, bool)]) -> (bool, Vec<(String, bool)>) {
    (!labels.is_empty(), labels.iter().map(|(l, on)| (l.to_string(), *on)).collect())
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

const STYLED: [(&str, bool); 3] = [("Effects", true), ("Stroke", true), ("Drop Shadow", true)];

#[test]
fn an_applied_style_lists_its_effects_before_ok_with_preview_on() {
    let (mut app, id) = app_with_dialog();
    let before = steps(&app);
    assert_eq!(rows(&mut app), shown(&[]), "the layer has no effects at opening");
    apply_style_preset(&mut app, id, STYLE);
    assert_eq!(rows(&mut app), shown(&STYLED), "the rows and the badge show the style before OK");
    assert_eq!(steps(&app), before, "nothing in the history yet");
}

#[test]
fn an_applied_style_lists_its_effects_before_ok_with_preview_off() {
    let (mut app, id) = app_with_dialog();
    let before = steps(&app);
    edit(&mut app, id, |d| d.preview = false);
    let _ = rows(&mut app);
    apply_style_preset(&mut app, id, STYLE);
    assert_eq!(rows(&mut app), shown(&STYLED), "the rows and the badge follow with Preview off too");
    assert_eq!(steps(&app), before, "nothing in the history yet");
}

#[test]
fn rows_follow_an_effect_ticked_off_in_the_dialog() {
    let (mut app, id) = app_with_dialog();
    edit(&mut app, id, |d| d.preview = false);
    apply_style_preset(&mut app, id, STYLE);
    let _ = rows(&mut app);
    let shadow = first_of(&app, id, StyleKind::DropShadow);
    edit(&mut app, id, |d| d.style.effect_mut(shadow).unwrap().on = false);
    assert_eq!(rows(&mut app), shown(&[("Effects", true), ("Stroke", true), ("Drop Shadow", false)]));
}

#[test]
fn cancel_brings_the_rows_from_before_back_and_adds_no_history() {
    let mut app = app_with_layer(32);
    add_style(&mut app);
    app.run("layer.layerStyle.colorOverlay", json!({})).unwrap();
    let before = steps(&app);
    let old = shown(&[("Effects", true), ("Color Overlay", true)]);
    for preview in [true, false] {
        let id = open(&mut app, None).unwrap();
        edit(&mut app, id, |d| d.preview = preview);
        assert_eq!(rows(&mut app), old);
        apply_style_preset(&mut app, id, STYLE);
        assert_ne!(rows(&mut app), old, "the rows follow the dialog (Preview {preview})");
        cancel(&mut app, id);
        assert_eq!(rows(&mut app), old, "Cancel shows the rows from before (Preview {preview})");
        assert_eq!(steps(&app), before, "Cancel adds no history (Preview {preview})");
    }
}

#[test]
fn ok_keeps_the_rows_the_dialog_showed() {
    let (mut app, id) = app_with_dialog();
    let before = steps(&app);
    edit(&mut app, id, |d| d.preview = false);
    apply_style_preset(&mut app, id, STYLE);
    let open_rows = rows(&mut app);
    ok(&mut app, id);
    assert_eq!(rows(&mut app), open_rows);
    assert_eq!(steps(&app), before + 1, "OK is one step");
}

#[test]
fn with_preview_off_opacity_fill_and_the_canvas_keep_the_values_at_opening() {
    let (mut app, id) = app_with_dialog();
    edit(&mut app, id, |d| d.preview = false);
    apply_style_preset(&mut app, id, STYLE);
    edit(&mut app, id, |d| d.style.blending.opacity = 60.0);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let tree = panel(&mut app);
    let p = tree.properties().unwrap();
    assert_eq!((p.opacity.round(), p.fill.round()), (100.0, 100.0));
    assert!(tree.info(&layer).has_effects, "the effect rows follow all the same");
    let idx = app.session.active_index().unwrap();
    assert!(super::display_doc(&mut app, idx).is_none(), "the canvas shows the document");
}

#[test]
fn with_preview_on_opacity_and_fill_keep_following() {
    let (mut app, id) = app_with_dialog();
    apply_style_preset(&mut app, id, STYLE);
    edit(&mut app, id, |d| d.style.blending.opacity = 60.0);
    let p = panel(&mut app).properties().unwrap();
    assert_eq!(p.opacity.round(), 60.0);
}

/// The version the docked Layers panel's body replays under: a draft edit, with Preview on or off, and Cancel must
/// change it, or the panel keeps the rows it last ran with until input reaches it.
#[test]
fn the_layers_panel_runs_again_for_a_draft_edit_and_for_cancel_with_preview_on_or_off() {
    let mut app = app_with_layer(32);
    add_style(&mut app);
    let version = |app: &PhotocraftApp| crate::panels::region_versions::panel(app, "layers");
    for preview in [true, false] {
        let at_rest = version(&app);
        let id = open(&mut app, None).unwrap();
        edit(&mut app, id, |d| d.preview = preview);
        let opened = version(&app);
        assert_ne!(opened, at_rest, "an open dialog is in the version (Preview {preview})");
        apply_style_preset(&mut app, id, STYLE);
        let styled = version(&app);
        assert_ne!(styled, opened, "a draft edit runs the panel again (Preview {preview})");
        let shadow = first_of(&app, id, StyleKind::DropShadow);
        edit(&mut app, id, |d| d.style.effect_mut(shadow).unwrap().on = false);
        assert_ne!(version(&app), styled, "an effect ticked off runs it again (Preview {preview})");
        cancel(&mut app, id);
        assert_eq!(version(&app), at_rest, "Cancel puts the version back (Preview {preview})");
    }
}

#[test]
fn a_panel_on_another_document_lists_its_own_rows() {
    let (mut app, id) = app_with_dialog();
    apply_style_preset(&mut app, id, STYLE);
    let doc = app.session.active().unwrap().doc.id;
    assert!(super::panel_effects(&app, doc).is_some());
    let other = photocraft_doc::DocId(doc.0.wrapping_add(1000));
    assert!(super::panel_effects(&app, other).is_none());
}
