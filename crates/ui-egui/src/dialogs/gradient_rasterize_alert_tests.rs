use craft::ui::dialog::{HostedAlert, StackDialog as _, StandardPrompt};

use super::tests::{active_content, app_with as base_app, click, past, prompt};
use super::*;

fn app_with(kind: Kind) -> Box<PhotocraftApp> {
    let mut app = base_app(kind);
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = true;
    app
}

/// The messages of the alerts on the host: plain alerts, and the Smart Object alert, a prompt for its Learn More (#12584).
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    let plain = app.framework.dialogs.get::<HostedAlert>().and_then(|a| a.json_fields()).and_then(|f| f.get("message")?.as_str().map(str::to_owned));
    let smart_object = alerts::prompt_tag::<GradientSmartObjectAlert>(app)
        .and_then(|_| app.framework.dialogs.get::<StandardPrompt>())
        .map(|prompt| prompt.shown_message(app.framework.host()));
    plain.into_iter().chain(smart_object).collect()
}

#[test]
fn a_classic_gradient_on_type_or_a_smart_object_alerts_and_changes_nothing() {
    for (kind, name, message) in [
        (Kind::Type, "Type", "Could not use the gradient tool because the pixels in a type layer cannot be edited without first rasterizing the layer."),
        (Kind::SmartObject, "Smart Object", "Could not use the gradient tool because the smart object is not directly editable."),
    ] {
        let mut app = app_with(kind);
        let before = past(&app);
        click(&mut app, 30.0, 20.0);
        assert_eq!(alerts(&app), [message], "{kind:?}");
        assert!(prompt(&app).is_none(), "{kind:?}: no rasterize prompt");
        assert_eq!(active_content(&app), name);
        assert_eq!(past(&app), before, "{kind:?}: no history state");
        // A second press while the alert is up doesn't stack another.
        click(&mut app, 30.0, 20.0);
        assert_eq!(app.framework.dialogs.open_dialogs().len(), 1, "{kind:?}");
    }
}

#[test]
fn shape_and_fill_layers_and_the_brush_still_ask_to_rasterize() {
    for kind in [Kind::Shape, Kind::Fill] {
        let mut app = app_with(kind);
        click(&mut app, 30.0, 20.0);
        assert!(prompt(&app).is_some(), "{kind:?}: the Classic gradient still asks");
        assert!(alerts(&app).is_empty());
    }
    for kind in [Kind::Type, Kind::SmartObject] {
        let mut app = app_with(kind);
        app.ui.tool = Tool::Brush;
        click(&mut app, 30.0, 20.0);
        assert!(prompt(&app).is_some(), "{kind:?}: the Brush still asks");
    }
}
