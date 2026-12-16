//! #12584 (with the alerts of #12016): a Classic gradient drag on a Smart Object shows the reference
//! application's alert with OK and Learn More, in that order; Learn More opens PhotoCraft's own help
//! page about painting on a Smart Object and closes the alert, and neither button changes the
//! document. The type layer's alert has OK only. Shape and fill layers, and the Brush, still ask to
//! rasterize.

use std::sync::{Arc, Mutex};

use craft::ui::dialog::{DialogId, HostedAlert, StackDialog, StandardPrompt};
use egui::Modifiers;
use serde_json::Value;

use super::tests::{active_content, app_with, past, prompt};
use super::*;
use crate::canvas::testing::{ToolEvent, tool_event};

const SMART_OBJECT_MESSAGE: &str = "Could not use the gradient tool because the smart object is not directly editable.";
const TYPE_MESSAGE: &str = "Could not use the gradient tool because the pixels in a type layer cannot be edited without first rasterizing the layer.";

/// A `kind` layer with the Classic gradient chosen, and the URLs the app opens recorded.
fn classic_gradient_on(kind: Kind) -> (Box<PhotocraftApp>, Arc<Mutex<Vec<String>>>) {
    let mut app = app_with(kind);
    let opened: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let record = opened.clone();
    app.services.open_url = Some(Box::new(move |url: &str| {
        record.lock().unwrap().push(url.to_owned());
        Ok(())
    }));
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = true;
    (app, opened)
}

/// A gradient drag across the canvas.
fn drag(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 10.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: 80.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 80.0, y: 20.0 }, Modifiers::NONE);
}

/// The open `StandardPrompt`: its id, message and buttons as shown, in the prompt's order.
fn open_prompt(app: &PhotocraftApp) -> Option<(DialogId, String, Vec<String>)> {
    let prompt = app.framework.dialogs.get::<StandardPrompt>()?;
    let host = app.framework.host();
    let buttons = prompt.shown_buttons(host).into_iter().map(|(_, label)| label).collect();
    Some((prompt.id(), prompt.shown_message(host), buttons))
}

/// The open plain alert's message.
fn alert_message(app: &PhotocraftApp) -> Option<String> {
    let fields = app.framework.dialogs.get::<HostedAlert>()?.json_fields()?;
    fields.get("message").and_then(Value::as_str).map(str::to_owned)
}

fn revision(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().revision
}

#[test]
fn the_smart_object_alert_has_ok_and_learn_more_and_ok_changes_nothing() {
    let (mut app, opened) = classic_gradient_on(Kind::SmartObject);
    let (steps, rev) = (past(&app), revision(&app));
    drag(&mut app);
    let (id, message, buttons) = open_prompt(&app).expect("the Smart Object alert is open");
    assert_eq!(message, SMART_OBJECT_MESSAGE);
    assert_eq!(buttons, ["OK", "Learn More"], "OK, then Learn More");
    assert!(prompt(&app).is_none(), "no rasterize prompt");
    assert!(alert_message(&app).is_none(), "one alert, not two");
    // A second drag while the alert is up opens nothing more.
    drag(&mut app);
    assert_eq!(app.framework.dialogs.open_dialogs().len(), 1, "{:?}", app.framework.dialogs.open_dialogs());

    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(app.framework.dialogs.is_empty(), "OK closes the alert: {:?}", app.framework.dialogs.open_dialogs());
    assert!(opened.lock().unwrap().is_empty(), "OK opens no page");
    assert_eq!(active_content(&app), "Smart Object");
    assert_eq!((past(&app), revision(&app)), (steps, rev), "no history state, no change");

    // Escape answers OK too.
    drag(&mut app);
    let (id, ..) = open_prompt(&app).expect("the alert opens again");
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(app.framework.dialogs.is_empty());
    assert!(opened.lock().unwrap().is_empty(), "Escape opens no page");
}

#[test]
fn learn_more_opens_the_smart_object_help_page_and_closes_the_alert() {
    let (mut app, opened) = classic_gradient_on(Kind::SmartObject);
    let (steps, rev) = (past(&app), revision(&app));
    drag(&mut app);
    let (id, ..) = open_prompt(&app).expect("the Smart Object alert is open");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", serde_json::json!("alternate")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

    let opened = opened.lock().unwrap().clone();
    assert_eq!(opened.len(), 1, "one page opens: {opened:?}");
    // PhotoCraft's own user guide (docs/user, published under /docs/photocraft), its Smart Object page.
    assert!(opened[0].starts_with("https://getartcraft.com/docs/photocraft/"), "{opened:?}");
    assert!(opened[0].contains("smart-object"), "{opened:?}");
    assert!(app.framework.dialogs.is_empty(), "Learn More closes the alert: {:?}", app.framework.dialogs.open_dialogs());
    assert_eq!(active_content(&app), "Smart Object");
    assert_eq!((past(&app), revision(&app)), (steps, rev), "the document is unchanged");
}

#[test]
fn the_type_layer_alert_keeps_ok_only() {
    let (mut app, opened) = classic_gradient_on(Kind::Type);
    let (steps, rev) = (past(&app), revision(&app));
    drag(&mut app);
    assert_eq!(alert_message(&app).as_deref(), Some(TYPE_MESSAGE));
    assert!(open_prompt(&app).is_none(), "a plain alert: no Learn More, no rasterize prompt");
    drag(&mut app);
    assert_eq!(app.framework.dialogs.open_dialogs().len(), 1, "{:?}", app.framework.dialogs.open_dialogs());

    let id = app.framework.dialogs.get::<HostedAlert>().map(StackDialog::id).unwrap();
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(app.framework.dialogs.is_empty());
    assert!(opened.lock().unwrap().is_empty());
    assert_eq!(active_content(&app), "Type");
    assert_eq!((past(&app), revision(&app)), (steps, rev), "no history state, no change");
}

#[test]
fn shape_and_fill_layers_and_the_brush_still_ask_to_rasterize() {
    for kind in [Kind::Shape, Kind::Fill] {
        let (mut app, _) = classic_gradient_on(kind);
        drag(&mut app);
        assert!(prompt(&app).is_some(), "{kind:?}: the Classic gradient still asks");
        assert!(alert_message(&app).is_none(), "{kind:?}");
    }
    for kind in [Kind::Type, Kind::SmartObject] {
        let (mut app, _) = classic_gradient_on(kind);
        app.ui.tool = Tool::Brush;
        drag(&mut app);
        assert!(prompt(&app).is_some(), "{kind:?}: the Brush still asks");
    }
}
