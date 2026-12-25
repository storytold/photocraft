//! Character Style Options' Preview checkbox (#28051): the canvas and the Properties panel show the pending style while
//! it is on and the document while it is off; it changes no document and adds no history state.

use std::sync::Arc;

use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::{Document, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::panels::type_panels_ui::color_picker::{self, Kind};
use crate::panels::type_panels_ui::options_dialog;

type Window = Harness<'static, Box<PhotocraftApp>>;

/// Properties and the dialogs over a document with two type layers in the 20 pt style "Strong", the second one active:
/// the ids of the layers and the style.
fn window() -> (Window, [u64; 2], u32) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
    app.run("file.new", json!({"width": 300, "height": 160, "background": "transparent"})).unwrap();
    let style = json!({"name": "Strong", "fromSelection": false, "attrs": {"size": 20, "color": "#ff0000"}});
    let style = app.run("type.characterStyle.new", style).unwrap()["id"].as_u64().unwrap();
    let layers = ["One", "Two"].map(|text| {
        let layer = app.run("type.create", json!({"x": 10, "y": 60, "text": text, "size": 30})).unwrap()["layer"].as_u64().unwrap();
        app.run("type.characterStyle.apply", json!({"id": style, "layer": layer, "clearOverrides": true})).unwrap();
        layer
    });
    app.sync_views();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 1200.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::region_versions::show_panel(app, ui, "properties");
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    (h, layers, u32::try_from(style).unwrap())
}

fn open(h: &mut Window, style: u32) {
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(4);
}

fn set(h: &mut Window, field: &str, value: Value) {
    let id = h.state().framework.dialogs.stack().top().expect("a dialog is open");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
    h.run_steps(4);
}

fn click(h: &mut Window, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(5);
}

/// Whether the dialog's Preview checkbox is checked.
fn preview(h: &Window) -> bool {
    h.get_by_role_and_label(Role::CheckBox, "Preview").accesskit_node().toggled() == Some(Toggled::True)
}

fn document(h: &Window) -> Arc<Document> {
    h.state().session.active().unwrap().doc.clone()
}

/// The size of the text of `layer` in `doc`.
fn size_in(doc: &Document, layer: u64) -> f32 {
    let LayerContent::Text(text) = &doc.layer(LayerId(layer)).unwrap().content else { panic!("a type layer") };
    text.char_runs()[0].style.size_pt
}

/// The sizes of `layers` as the canvas shows them.
fn shown(h: &mut Window, layers: [u64; 2]) -> [f32; 2] {
    let (doc, _) = crate::canvas::display_doc(h.state_mut(), 0);
    layers.map(|layer| size_in(&doc, layer))
}

/// The size in the Properties panel, which stands beside the dialog and its own size field.
fn properties_size(h: &Window) -> f64 {
    h.query_all_by_role(Role::SpinButton)
        .filter(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Font size"))
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("the Character size field")
        .accesskit_node()
        .numeric_value()
        .expect("the size field shows a value")
}

#[test]
fn preview_stands_at_the_bottom_left_of_every_page() {
    let (mut h, _, style) = window();
    open(&mut h, style);
    for page in ["basic", "advanced", "openType"] {
        set(&mut h, "page", json!(page));
        let preview = h.get_by_role_and_label(Role::CheckBox, "Preview").rect();
        let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
        assert!(preview.right() < ok.left(), "{page}: left of the buttons: {preview:?} {ok:?}");
        let dialog = h.get_by_role_and_label(Role::Dialog, "Character Style Options").rect();
        assert!(dialog.contains_rect(preview), "{page}: in view: {preview:?} {dialog:?}");
        let (left, below) = (preview.left() - dialog.left(), dialog.bottom() - preview.bottom());
        assert!(left < dialog.width() / 8.0 && below < dialog.height() / 8.0, "{page}: at the bottom left: {preview:?} {dialog:?}");
        for row in ["Basic Character Formats", "Advanced Character Formats", "OpenType Features"] {
            for listed in h.query_all_by_label(row) {
                assert!(preview.top() >= listed.rect().top(), "{page}: below {row}");
            }
        }
        for role in [Role::SpinButton, Role::TextInput] {
            // Properties' own fields are no part of the dialog; the dialog's are right of its page list.
            for field in h.query_all_by_role(role).filter(|n| n.rect().left() > preview.right() && n.rect().right() < ok.left()) {
                assert!(preview.top() >= field.rect().top(), "{page}: below the fields");
            }
        }
    }
}

#[test]
fn preview_is_on_at_every_opening() {
    let (mut h, _, style) = window();
    for button in ["OK", "Cancel", "OK"] {
        open(&mut h, style);
        assert!(preview(&h), "on when the dialog opens");
        click(&mut h, Role::CheckBox, "Preview");
        assert!(!preview(&h));
        click(&mut h, Role::Button, button);
        assert!(options_dialog::current(h.state()).is_none(), "{button} closes the dialog");
    }
}

#[test]
fn preview_switches_every_layer_of_the_style_and_edits_nothing() {
    let (mut h, layers, style) = window();
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    let (before, states) = (document(&h), h.state().session.active().unwrap().history.past_len());
    let old = shown(&mut h, layers);
    open(&mut h, style);
    set(&mut h, "attrs", json!({"size_pt": 44.0}));
    assert_eq!(shown(&mut h, layers), [44.0; 2], "both layers, with a pixel layer active");
    let on = crate::panels::region_versions::canvas(h.state());

    click(&mut h, Role::CheckBox, "Preview");
    assert_eq!(shown(&mut h, layers), old, "off: the look from before the dialog");
    assert_ne!(crate::panels::region_versions::canvas(h.state()), on, "the canvas draws again");
    set(&mut h, "attrs", json!({"size_pt": 50.0}));
    assert_eq!(shown(&mut h, layers), old, "an edit with Preview off stays unseen");

    click(&mut h, Role::CheckBox, "Preview");
    assert_eq!(shown(&mut h, layers), [50.0; 2], "on again: the pending values");
    assert!(Arc::ptr_eq(&document(&h), &before), "the document is untouched");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), states, "and no history state is added");
}

#[test]
fn ok_with_preview_off_applies_the_changes() {
    let (mut h, layers, style) = window();
    open(&mut h, style);
    set(&mut h, "attrs", json!({"size_pt": 44.0}));
    click(&mut h, Role::CheckBox, "Preview");
    click(&mut h, Role::Button, "OK");
    let doc = document(&h);
    assert_eq!(layers.map(|layer| size_in(&doc, layer)), [44.0; 2]);
}

#[test]
fn properties_shows_the_pending_values_while_preview_is_on() {
    let (mut h, _, style) = window();
    let old = properties_size(&h);
    open(&mut h, style);
    assert_eq!(properties_size(&h), old);
    set(&mut h, "attrs", json!({"size_pt": 44.0}));
    assert_eq!(properties_size(&h), 44.0, "on: the pending size");
    click(&mut h, Role::CheckBox, "Preview");
    assert_eq!(properties_size(&h), old, "off: the layer's own");
    click(&mut h, Role::CheckBox, "Preview");
    assert_eq!(properties_size(&h), 44.0);
    click(&mut h, Role::Button, "Cancel");
    assert_eq!(properties_size(&h), old, "Cancel brings the old size back");
}

/// A chosen type preset describes the next text until the selected type is formatted, which OK in the dialog does.
#[test]
fn the_pending_values_stand_over_a_chosen_type_preset() {
    let (mut h, [_, active], style) = window();
    h.state_mut().run("type.edit", json!({"layer": active, "transform": [2.0, 0.0, 0.0, 2.0, 10.0, 60.0]})).unwrap();
    assert!(crate::panels::preset_panels::tool_presets::select(h.state_mut(), "Body Text 12 pt"));
    h.run_steps(4);
    let preset = properties_size(&h);
    open(&mut h, style);
    assert_eq!(properties_size(&h), preset, "nothing is pending yet");
    set(&mut h, "attrs", json!({"size_pt": 44.0}));
    assert_eq!(properties_size(&h), 88.0, "on: the pending size at the scale of the layer");
    click(&mut h, Role::CheckBox, "Preview");
    assert_eq!(properties_size(&h), preset, "off: the preset again");
    click(&mut h, Role::Button, "OK");
    assert_eq!(properties_size(&h), 88.0, "OK formats the selected type and so ends the preset");
}

#[test]
fn a_colour_picked_with_preview_off_stays_pending() {
    let (mut h, _, style) = window();
    let before = document(&h);
    open(&mut h, style);
    click(&mut h, Role::CheckBox, "Preview");
    let picker = color_picker::open(h.state_mut(), Kind::Character, style).unwrap();
    h.run_steps(4);
    set(&mut h, "color", json!("#00ff00"));
    let red = |h: &mut Window| {
        let (doc, _) = crate::canvas::display_doc(h.state_mut(), 0);
        let color: photocraft_doc::Color = serde_json::from_value(doc.text_styles.character[0].attrs["color"].clone()).unwrap();
        color.to_rgb()[0] > 0.5
    };
    assert!(!red(&mut h), "the canvas shows the colour being picked");
    assert!(color_picker::pending_doc(h.state_mut()).is_none(), "off: Properties shows the document");
    crate::dialogs::testing::confirm(h.state_mut(), picker).unwrap();
    h.run_steps(4);
    let (doc, _) = crate::canvas::display_doc(h.state_mut(), 0);
    assert!(Arc::ptr_eq(&doc, &before), "off: the canvas shows the document");
    // The picker opened again stands on the pending colour, which the canvas shows while it is open.
    let picker = color_picker::open(h.state_mut(), Kind::Character, style).unwrap();
    h.run_steps(4);
    assert!(!red(&mut h), "the picker's colour, not the document's");
    crate::dialogs::testing::confirm(h.state_mut(), picker).unwrap();
    h.run_steps(4);
    assert!(red(&mut h), "the document's again");
    click(&mut h, Role::CheckBox, "Preview");
    let (doc, _) = crate::canvas::display_doc(h.state_mut(), 0);
    let color: photocraft_doc::Color = serde_json::from_value(doc.text_styles.character[0].attrs["color"].clone()).unwrap();
    let [r, g, b] = color.to_rgb();
    assert!(r < 0.1 && g > 0.9 && b < 0.1, "on: the picked colour: {r} {g} {b}");
}

#[test]
fn automation_reads_and_sets_preview() {
    let (mut h, layers, style) = window();
    let old = shown(&mut h, layers);
    open(&mut h, style);
    let call = |h: &mut Window, method: &str, params: Value| {
        let ctx = h.ctx.clone();
        let (request, _answer) = ControlRequest::new(method, params);
        let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method} replies at once") };
        h.run_steps(4);
        reply
    };
    let listed = call(&mut h, "ui.inspect", json!({}))["result"]["dialogs"].to_string();
    assert!(listed.contains(r#""preview":true"#), "{listed}");
    for (field, value) in [("attrs", json!({"size_pt": 44.0})), ("preview", json!(false))] {
        let reply = call(&mut h, "ui.dialog.set", json!({"dialog": "top", "field": field, "value": value}));
        assert!(reply.get("error").is_none(), "{field}: {reply}");
    }
    assert!(!preview(&h), "the checkbox follows");
    assert_eq!(shown(&mut h, layers), old);
    let reply = call(&mut h, "ui.dialog.set", json!({"dialog": "top", "field": "preview", "value": "yes"}));
    assert!(reply.get("error").is_some(), "only true and false: {reply}");
    assert!(!preview(&h));
}

#[test]
fn preview_of_a_duotone_document_keeps_its_inks() {
    let (mut h, layers, style) = window();
    h.state_mut().run("image.mode.grayscale", json!({})).unwrap();
    h.state_mut().run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Red", "color": "#ff0000"}]})).unwrap();
    h.run_steps(4);
    open(&mut h, style);
    set(&mut h, "attrs", json!({"size_pt": 44.0}));
    let (doc, _) = crate::canvas::display_doc(h.state_mut(), 0);
    assert_eq!(layers.map(|layer| size_in(&doc, layer)), [44.0; 2], "the pending size");
    assert_eq!(doc.layers.len(), document(&h).layers.len() + 1, "the ink layer is added");
    assert!(matches!(doc.layers.last().unwrap().content, LayerContent::Adjustment(_)), "on top");
}

#[test]
fn deleting_the_style_under_the_dialog_reports_no_error() {
    let (mut h, _, style) = window();
    open(&mut h, style);
    set(&mut h, "attrs", json!({"size_pt": 44.0}));
    h.state_mut().run("type.characterStyle.delete", json!({"id": style})).unwrap();
    h.run_steps(4);
    assert!(options_dialog::current(h.state()).is_none(), "the dialog is cancelled");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}
