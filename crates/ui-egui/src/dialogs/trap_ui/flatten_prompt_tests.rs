//! "Flatten layers?" comes before the Trap dialog while several layers show (#26677).

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{ColorMode, Document, Layer, SampleType, Size};
use photocraft_geom::Rect;

use super::*;
use crate::dialogs::testing;

/// A CMYK document: cyan | magenta halves on the bottom layer and `empty` empty layers above it.
/// With `background`, the bottom layer is the Background.
fn app(empty: usize, background: bool) -> Box<PhotocraftApp> {
    let mut doc = Document::new("Press", Size::new(32, 8), ColorMode::Cmyk, SampleType::U8);
    let mut layer = Layer::raster("Inks", doc.pixel_format());
    layer.locks.transparency = background;
    layer.locks.position = background;
    let surface = layer.surface_mut().unwrap();
    surface.fill_rect(Rect::new(0, 0, 16, 8), &[1.0, 0.0, 0.0, 0.0, 1.0]);
    surface.fill_rect(Rect::new(16, 0, 32, 8), &[0.0, 1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    for _ in 0..empty {
        doc.layers.push(Layer::raster("Empty", doc.pixel_format()));
    }
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc, None);
    PhotocraftApp::new(session, crate::Services::default())
}

fn menu(app: &mut PhotocraftApp) -> Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).unwrap()
}

fn asking(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<FlattenLayers>(app)
}

fn answer(app: &mut PhotocraftApp, choice: &str) {
    let id = asking(app).unwrap();
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn width_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework.dialogs.get::<TrapDialog>().map(StackDialog::id)
}

/// The layer count and the history length.
fn state(app: &PhotocraftApp) -> (usize, usize) {
    let st = app.session.active().unwrap();
    (st.doc.layers.len(), st.history.past_len())
}

#[test]
fn several_layers_are_asked_about_before_the_width_and_flattened_only_by_its_ok() {
    let mut app = app(1, true);
    let (layers, steps) = state(&app);
    assert_eq!(layers, 2);

    let reply = menu(&mut app);
    let prompt = asking(&app).expect("the question comes first");
    assert_eq!(reply["dialog"], prompt.value().to_string());
    assert!(width_dialog(&app).is_none());
    answer(&mut app, "cancel");
    assert!(!app.dialog_open(), "Cancel opens nothing");
    assert_eq!(state(&app), (layers, steps));

    menu(&mut app);
    answer(&mut app, "proceed");
    let dialog = width_dialog(&app).expect("OK opens the Trap dialog");
    assert_eq!(state(&app), (layers, steps), "the question's OK alone flattens nothing");
    testing::cancel(&mut app, dialog).unwrap();
    assert_eq!(state(&app), (layers, steps), "Cancel in the Trap dialog keeps the layers");

    menu(&mut app);
    answer(&mut app, "proceed");
    let dialog = width_dialog(&app).unwrap();
    testing::confirm(&mut app, dialog).unwrap();
    assert_eq!(state(&app), (1, steps + 1), "one Background, one step");
    let st = app.session.active().unwrap();
    assert!(st.doc.background().is_some());
    assert_eq!(st.history.undo_label(), Some("Trap"));
    let inks = st.doc.layers[0].surface().unwrap().read_region(Rect::new(15, 2, 17, 3));
    let channels = inks.len() / 2;
    assert!(inks[1] > 0.0 || inks[channels] > 0.0, "the edge is trapped: {inks:?}");
}

#[test]
fn a_changed_document_refuses_the_answered_question() {
    let mut app = app(1, true);
    menu(&mut app);
    app.run("layer.new.layer", json!({})).unwrap();
    let before = state(&app);
    answer(&mut app, "proceed");
    assert!(width_dialog(&app).is_none());
    assert!(app.ui.status_error, "the refusal is reported");
    assert_eq!(state(&app), before);
}

#[test]
fn a_single_locked_layer_goes_straight_to_the_width_and_is_flattened() {
    let mut app = app(0, false);
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let (_, steps) = state(&app);
    menu(&mut app);
    assert!(asking(&app).is_none(), "one layer: no question");
    let dialog = width_dialog(&app).expect("the lock does not refuse a Trap that flattens");
    testing::confirm(&mut app, dialog).unwrap();
    assert_eq!(state(&app), (1, steps + 1));
    let st = app.session.active().unwrap();
    assert!(st.doc.background().is_some_and(|background| !background.locks.all));
}

#[test]
fn the_question_is_a_named_dialog_that_the_keyboard_answers() {
    let app = app(1, true);
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 700.0))
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let before = state(h.state());

    menu(h.state_mut());
    h.run_steps(5);
    // The question is exposed with its text, and its two answers are buttons.
    assert!(h.query_by_label_contains("Flatten layers?").is_some());
    h.get_by_role_and_label(Role::Button, "OK");
    h.get_by_role_and_label(Role::Button, "Cancel");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!h.state().dialog_open(), "Escape answers Cancel");
    assert_eq!(state(h.state()), before);

    menu(h.state_mut());
    h.run_steps(5);
    h.key_press(Key::Enter);
    h.run_steps(5);
    assert!(asking(h.state()).is_none());
    assert!(width_dialog(h.state()).is_some(), "Enter answers OK and the Trap dialog opens");
    assert!(h.get_by_role_and_label(Role::SpinButton, "Width").is_focused(), "focus moves into the Trap dialog");
    assert_eq!(state(h.state()), before);
}

#[test]
fn a_multichannel_document_is_trapped_whatever_its_active_layer_locks() {
    // Its inks are channels, which the command traps: a locked active layer is no reason to refuse.
    let mut app = app(0, true);
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let (_, steps) = state(&app);
    menu(&mut app);
    assert!(asking(&app).is_none(), "no layers to flatten");
    let dialog = width_dialog(&app).expect("the Trap dialog opens");
    testing::confirm(&mut app, dialog).unwrap();
    assert_eq!(state(&app).1, steps + 1);
}

#[test]
fn another_open_question_is_not_answered_for_trap() {
    struct Other;
    let mut app = app(1, true);
    let other = alerts::open_prompt(&mut app, StandardPrompt::custom("Other?".to_owned()).tag(Other)).unwrap();
    let ctx = app.ctx().clone();
    let refused = crate::menus::invoke(&mut app, &ctx, COMMAND, json!({}));
    assert!(refused.is_err(), "Trap handed out the other question: {refused:?}");
    assert!(asking(&app).is_none() && width_dialog(&app).is_none());
    assert_eq!(alerts::prompt_tagged::<Other>(&app), Some(other), "the other question stays open");
    app.framework.dialogs.cancel_by_id(&ctx, other);
    crate::dialogs::prompts_take(&mut app, &ctx);

    // Its own question, asked again about the same document, is the one already open.
    let first = menu(&mut app);
    assert_eq!(menu(&mut app), first);
}

/// Two plain pixel layers show, so Trap asks; the paragraph text being edited is hidden, and its
/// box drag is held.
fn app_holding_a_type_box() -> Box<PhotocraftApp> {
    use crate::canvas::{ToolEvent, tool_event};
    let mut doc = Document::new("Press", Size::new(1600, 900), ColorMode::Cmyk, SampleType::U8);
    for name in ["Inks", "More"] {
        doc.layers.push(Layer::raster(name, doc.pixel_format()));
    }
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc, None);
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.extras.snap = false;
    app.ui.tool = crate::state::Tool::Type;
    app.run("type.create", json!({"text": "Text", "size": 32, "x": 300, "y": 420, "box": [300, 300, 240, 180]})).unwrap();
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    app.run("layer.setProps", json!({"visible": false})).unwrap();
    app.background_jobs = true;
    tool_event(&mut app, ToolEvent::Down { x: 420.0, y: 480.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 420.0, y: 560.0, pressure: 1.0 }, egui::Modifiers::NONE);
    assert!(crate::type_box_preview::holds_drag(&app), "the drag is held");

    app
}

#[test]
fn a_held_type_box_is_applied_by_ok_and_not_by_cancel() {
    let mut app = app_holding_a_type_box();
    let before = state(&app);
    menu(&mut app);
    answer(&mut app, "cancel");
    assert_eq!(state(&app), before, "Cancel adds no step");
    assert!(crate::type_box_preview::holds_drag(&app), "the box is still held");
    menu(&mut app);
    answer(&mut app, "proceed");
    assert!(!crate::type_box_preview::holds_drag(&app), "OK applies the box");
    assert_eq!(state(&app), (before.0, before.1 + 1), "the box is one step");
    assert!(width_dialog(&app).is_some(), "and the Trap dialog opens on the document after it");
}

#[test]
fn a_trap_the_engine_cancels_leaves_a_held_type_box_alone() {
    let mut app = app_holding_a_type_box();
    let before = state(&app);
    let ctx = app.ctx().clone();
    // A scripted Trap without `flatten` is cancelled: the box is not applied for it.
    assert!(cancels(&app, COMMAND, &json!({"width": 2})));
    assert!(crate::menus::invoke(&mut app, &ctx, COMMAND, json!({"width": 2})).is_err());
    assert_eq!(state(&app), before, "the cancelled call adds no step");
    assert!(crate::type_box_preview::holds_drag(&app), "the box is still held");
    // With consent the call can proceed, so it applies the box as any command does.
    assert!(!cancels(&app, COMMAND, &json!({"width": 2, "flatten": true})));
}
