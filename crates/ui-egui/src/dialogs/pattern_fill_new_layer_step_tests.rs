use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{BlendMode, Document, LabelColor, Layer};
use photocraft_engine::pattern_fill_cmds::CREATE;
use serde_json::{Value, json};
use std::sync::Arc;

use super::testing::{fields, set, top};
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app
}

fn menu(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, CREATE, json!({})).unwrap();
}

fn confirm(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let id = top(app);
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn assert_defaults(app: &PhotocraftApp) {
    let default_name = app.session.active().unwrap().doc.next_numbered_layer_name("Pattern Fill");
    let f = fields(app, top(app));
    assert_eq!(f.text("name"), Some(default_name.as_str()));
    assert_eq!(f.text("color"), Some("none"));
    assert_eq!(f.text("mode"), Some(BlendMode::Normal.key()));
    assert_eq!(f.bool("clipToPrevious"), Some(false));
    assert_eq!(f.number("opacity"), Some(100.0));
    assert_eq!(f.bool("fillNeutral"), None);
}

#[test]
fn menu_has_five_fields_with_name_selected_and_neither_cancel_remembers_them() {
    let mut app = app();
    let before = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    menu(&mut app);
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert_defaults(h.state());
    let name = h.get_by_role_and_label(Role::TextInput, "Name");
    assert!(name.is_focused());
    let selected = name.accesskit_node().text_selection().map(|range| range.text());
    assert_eq!(selected.as_deref(), Some(before.next_numbered_layer_name("Pattern Fill").as_str()));
    assert!(h.query_by_label("Fill with neutral color").is_none());
    h.get_by_role_and_label(Role::Heading, "New Layer");
    h.get_by_role_and_label(Role::ComboBox, "Color");
    h.get_by_role_and_label(Role::CheckBox, "Use previous layer to create clipping mask");
    h.get_by_role_and_label(Role::ComboBox, "Mode");
    h.get_by_role_and_label(Role::SpinButton, "Opacity");
    let id = top(h.state());
    set(h.state_mut(), id, "name", json!("Pat X")).unwrap();
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.open_dialogs().is_empty());

    menu(h.state_mut());
    h.run_steps(4);
    assert_defaults(h.state());
    let id = top(h.state());
    set(h.state_mut(), id, "opacity", json!(50)).unwrap();
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().framework.dialogs.open_dialogs()[0].key.as_deref(), Some("patternFill"));
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.open_dialogs().is_empty());
    assert!(Arc::ptr_eq(&h.state().session.active().unwrap().doc, &before));
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);

    menu(h.state_mut());
    h.run_steps(4);
    assert_defaults(h.state());
}

fn assert_pattern_layer(doc: &Document) -> &Layer {
    let layer = doc.layers.last().unwrap();
    assert_eq!((layer.name.as_str(), layer.label, layer.blend, layer.opacity, layer.clipped), ("Pat X", LabelColor::Blue, BlendMode::Multiply, 0.5, true));
    let mask = layer.mask.as_ref().unwrap();
    assert!(mask.surface.sample_channel(6, 6, 0) > mask.surface.sample_channel(25, 20, 0));
    layer
}

#[test]
fn both_confirmations_preview_and_commit_the_named_clipped_masked_fill_in_one_step() {
    let mut app = app();
    app.run("select.rect", json!({"x": 4, "y": 5, "width": 12, "height": 9})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    menu(&mut app);
    let id = top(&app);
    for (field, value) in [
        ("name", json!("Pat X")),
        ("color", json!("blue")),
        ("mode", json!(BlendMode::Multiply.key())),
        ("opacity", json!(50)),
        ("clipToPrevious", json!(true)),
    ] {
        set(&mut app, id, field, value).unwrap();
    }
    confirm(&mut app);
    assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &before));
    assert_eq!(app.session.active().unwrap().history.past_len(), history);
    let (shown, _) = crate::pattern_fill_ui::display_doc(&mut app, 0).unwrap();
    let preview_layer = assert_pattern_layer(&shown);
    assert_eq!(shown.layers.len(), before.layers.len() + 1);
    confirm(&mut app);
    let st = app.session.active().unwrap();
    let committed = assert_pattern_layer(&st.doc);
    assert_eq!(committed.content, preview_layer.content);
    assert_eq!(committed.mask, preview_layer.mask);
    assert_eq!(st.history.past_len(), history + 1);
    assert_eq!(st.history.current_label(), "New Pattern Fill Layer");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(*app.session.active().unwrap().doc, *before);
}

#[test]
fn footer_opens_pattern_fill_directly_and_stale_first_step_cannot_redirect() {
    let mut app = app();
    let ctx = app.ctx().clone();
    crate::panels::layers_events::run_actions(&mut app, &ctx, vec![(CREATE.to_owned(), Value::Null)]);
    assert_eq!(app.framework.dialogs.open_dialogs()[0].key.as_deref(), Some("patternFill"));
    let id = top(&app);
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    menu(&mut app);
    app.run("file.new", json!({"width": 60, "height": 20})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    confirm(&mut app);
    assert!(app.ui.status_error);
    assert!(app.framework.dialogs.open_dialogs().is_empty());
    assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &before));
}

fn custom_empty_layer(app: &mut PhotocraftApp) -> photocraft_doc::LayerId {
    let layer = app.run("layer.new.layer", json!({"name": "Sky", "color": "red", "mode": "Multiply", "opacity": 0.75})).unwrap()["layer"].as_u64().unwrap();
    photocraft_doc::LayerId(layer)
}

#[test]
fn untouched_form_keeps_the_reused_layers_own_properties() {
    let mut app = app();
    let sky = custom_empty_layer(&mut app);
    menu(&mut app);
    confirm(&mut app);
    confirm(&mut app);
    let layer = app.session.active().unwrap().doc.layer(sky).unwrap();
    assert_eq!((layer.name.as_str(), layer.label, layer.blend, layer.opacity), ("Sky", LabelColor::Red, BlendMode::Multiply, 0.75));
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Pattern { .. })));
}

#[test]
fn edited_form_values_replace_the_reused_layers_properties() {
    let mut app = app();
    let sky = custom_empty_layer(&mut app);
    menu(&mut app);
    let id = top(&app);
    for (field, value) in [("name", json!("Pat X")), ("color", json!("blue")), ("mode", json!(BlendMode::Screen.key())), ("opacity", json!(50))] {
        set(&mut app, id, field, value).unwrap();
    }
    confirm(&mut app);
    confirm(&mut app);
    let layer = app.session.active().unwrap().doc.layer(sky).unwrap();
    assert_eq!((layer.name.as_str(), layer.label, layer.blend, layer.opacity), ("Pat X", LabelColor::Blue, BlendMode::Screen, 0.5));
}

#[test]
fn form_over_an_empty_layer_opens_with_its_properties_and_a_default_choice_is_an_edit() {
    let mut app = app();
    let sky = custom_empty_layer(&mut app);
    menu(&mut app);
    let f = fields(&app, top(&app));
    assert_eq!((f.text("name"), f.text("color"), f.text("mode"), f.number("opacity")), (Some("Sky"), Some("red"), Some(BlendMode::Multiply.key()), Some(75.0)));
    let id = top(&app);
    // Away from the layer's value and onto the form's defaults: the user chose Normal, 100 % and no label.
    for (field, value) in [("color", json!("none")), ("mode", json!(BlendMode::Normal.key())), ("opacity", json!(100))] {
        set(&mut app, id, field, value).unwrap();
    }
    confirm(&mut app);
    confirm(&mut app);
    let layer = app.session.active().unwrap().doc.layer(sky).unwrap();
    assert_eq!((layer.name.as_str(), layer.label, layer.blend, layer.opacity), ("Sky", LabelColor::None, BlendMode::Normal, 1.0));
}

fn edit_the_reused_layer(app: &mut PhotocraftApp) {
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
}

#[test]
fn reused_layer_edited_while_the_properties_form_is_open_refuses_the_first_confirmation() {
    let mut app = app();
    let sky = custom_empty_layer(&mut app);
    menu(&mut app);
    edit_the_reused_layer(&mut app);
    let before = app.session.active().unwrap().doc.clone();
    confirm(&mut app);
    assert!(app.ui.status_error);
    assert!(app.framework.dialogs.open_dialogs().is_empty());
    assert!(Arc::ptr_eq(&app.session.active().unwrap().doc, &before));
    assert!(matches!(app.session.active().unwrap().doc.layer(sky).unwrap().content, photocraft_doc::LayerContent::Raster(_)));
}

#[test]
fn reused_layer_edited_while_pattern_fill_is_open_refuses_its_confirmation() {
    let mut app = app();
    let sky = custom_empty_layer(&mut app);
    menu(&mut app);
    confirm(&mut app);
    assert_eq!(app.framework.dialogs.open_dialogs()[0].key.as_deref(), Some("patternFill"));
    // A layer that is no longer empty is not taken over, so the omitted properties would fall back to defaults.
    edit_the_reused_layer(&mut app);
    let before = app.session.active().unwrap().doc.clone();
    confirm(&mut app);
    assert!(app.ui.status_error);
    let doc = &app.session.active().unwrap().doc;
    assert!(Arc::ptr_eq(doc, &before));
    assert!(matches!(doc.layer(sky).unwrap().content, photocraft_doc::LayerContent::Raster(_)));
}
