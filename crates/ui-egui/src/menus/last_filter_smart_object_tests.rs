//! #30211: on a smart object Last Filter opens the dialog of the filter it repeats. Elsewhere it runs at once.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_doc::LayerContent;
use serde_json::json;

use crate::PhotocraftApp;

const LAST: &str = "filter.lastFilter";
const BLUR: &str = "filter.blur.gaussianBlur";

/// Runs `id` as the menu and its shortcut do.
fn choose(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap_or_else(|error| panic!("{id}: {error}"));
}

fn dialog(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework.dialogs.stack().ids().find(|id| app.framework.dialogs.get_by_id::<HostedParamDialog>(*id).is_some())
}

/// The open dialog's Radius, once its remembered values are loaded.
fn radius(app: &mut PhotocraftApp) -> Option<f64> {
    crate::dialogs::testing::show(app);
    app.framework.dialogs.get_mut::<HostedParamDialog>().expect("the filter's dialog is open").fields().number("radius")
}

fn confirm(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let id = dialog(app).expect("the filter's dialog is open");
    crate::dialogs::confirm(app, &ctx, id).expect("OK was accepted");
}

/// The active layer's smart filters, each with its radius, and the document's history states.
fn filters_and_states(app: &PhotocraftApp) -> (Vec<(String, Option<f64>)>, usize) {
    let st = app.session.active().unwrap();
    let filters = match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(sm) => sm.smart_filters.iter().map(|f| (f.command.clone(), f.params["radius"].as_f64())).collect(),
        _ => Vec::new(),
    };
    (filters, st.history.past_len())
}

#[test]
fn last_filter_asks_with_the_filters_dialog_on_a_smart_object_only() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();

    // The dialog remembers 7; a scripted run with 6 comes after it.
    choose(&mut app, BLUR);
    radius(&mut app);
    let (id, ctx) = (dialog(&app).unwrap(), app.ctx().clone());
    app.framework.dialogs.set_json_field(&ctx, id, "radius", json!(7.0)).unwrap();
    confirm(&mut app);
    app.run(BLUR, json!({"radius": 6.0})).unwrap();

    let (_, states) = filters_and_states(&app);
    choose(&mut app, LAST);
    assert_eq!(dialog(&app), None, "a pixel layer is filtered at once");
    assert_eq!(filters_and_states(&app).1, states + 1);

    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let before = filters_and_states(&app);
    choose(&mut app, LAST);
    assert_eq!(radius(&mut app), Some(7.0), "the value last entered in the dialog, not the scripted one");
    assert!(app.framework.dialogs.cancel::<HostedParamDialog>(&ctx));
    assert_eq!(filters_and_states(&app), before, "Cancel adds nothing");

    choose(&mut app, LAST);
    radius(&mut app);
    confirm(&mut app);
    assert_eq!(filters_and_states(&app), (vec![(BLUR.to_owned(), Some(7.0))], before.1 + 1), "OK adds one smart filter in one step");

    // A script's Last Filter, and a last filter without a dialog, are added at once.
    app.run(LAST, json!({})).unwrap();
    assert_eq!((dialog(&app), filters_and_states(&app).0.len()), (None, 2));
    app.run("filter.blur.blurMore", json!({})).unwrap();
    choose(&mut app, LAST);
    assert_eq!((dialog(&app), filters_and_states(&app).0.len()), (None, 4));

    // The filter's own dialog would edit a targeted filter mask, which Last Filter passes over: nothing is asked.
    app.run(BLUR, json!({"radius": 2.0})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.select_filter_mask_target(Some(layer.0));
    let count = filters_and_states(&app).0.len();
    choose(&mut app, LAST);
    assert_eq!((dialog(&app), filters_and_states(&app).0.len()), (None, count + 1), "a targeted filter mask");
}
