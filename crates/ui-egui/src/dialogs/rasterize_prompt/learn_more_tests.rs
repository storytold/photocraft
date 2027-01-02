//! #28508, #27752: an Eraser click on a type layer, a Smart Object or a shape layer asks with OK, Learn More and Cancel, in that
//! order; Learn More opens the kind's user guide page and closes the question without touching the document.

use std::sync::{Arc, Mutex};

use serde_json::json;

use craft::ui::dialog::StandardPrompt;

use super::tests::{BLUR, active_content, app_with, choose, click, menu, past, prompt};
use super::*;

#[test]
fn learn_more_opens_the_layer_kinds_page_and_changes_nothing() {
    for (kind, page) in [(Kind::Type, "type-layer"), (Kind::SmartObject, "smart-object"), (Kind::Shape, "shape-layer")] {
        let mut app = app_with(kind);
        let opened: Arc<Mutex<Vec<String>>> = Arc::default();
        let record = opened.clone();
        app.services.open_url = Some(Box::new(move |url: &str| {
            record.lock().unwrap().push(url.to_owned());
            Ok(())
        }));
        app.ui.tool = Tool::Eraser;
        let state = |app: &PhotocraftApp| (active_content(app), past(app), app.session.active().unwrap().revision);
        let before = state(&app);

        click(&mut app, 30.0, 20.0);
        let id = prompt(&app).unwrap_or_else(|| panic!("{kind:?}: no prompt"));
        let shown = app.framework.dialogs.get::<StandardPrompt>().unwrap().shown_buttons(app.framework.host());
        let labels: Vec<String> = shown.into_iter().map(|(_, label)| label).collect();
        assert_eq!(labels, ["OK", "Learn More", "Cancel"], "{kind:?}");

        choose(&mut app, id, "alternate").unwrap();
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        let opened = opened.lock().unwrap();
        assert!(opened.len() == 1 && opened[0].contains(page), "{kind:?}: {opened:?}");
        assert!(app.framework.dialogs.is_empty(), "{kind:?}: Learn More closes the question");
        assert_eq!(state(&app), before, "{kind:?}: the document is unchanged");
    }
}

/// The control adapter names Alternate by what it does: `smartObject` converts on a filter's question and is refused
/// on a painting tool's, whose Alternate is `learnMore`.
#[test]
fn the_control_adapter_keeps_conversion_and_learn_more_apart() {
    let map = |app: &PhotocraftApp, id, value: &str| crate::control::dialogs::map_request(app, id, "choice", json!(value));
    let mut app = app_with(Kind::Type);
    app.ui.tool = Tool::Eraser;
    click(&mut app, 30.0, 20.0);
    let id = prompt(&app).unwrap();
    assert_eq!(map(&app, id, "learnMore"), [("choice".to_owned(), json!("alternate"))]);
    let refused = map(&app, id, "smartObject");
    assert_eq!(refused, [("choice".to_owned(), json!("smartObject"))], "not mapped to Alternate");
    assert!(choose(&mut app, id, "smartObject").is_err());

    let mut app = app_with(Kind::Type);
    menu(&mut app, BLUR).unwrap();
    let id = prompt(&app).unwrap();
    assert_eq!(map(&app, id, "smartObject"), [("choice".to_owned(), json!("alternate"))]);
    assert_eq!(map(&app, id, "learnMore"), [("choice".to_owned(), json!("learnMore"))], "not mapped to Alternate");
}
