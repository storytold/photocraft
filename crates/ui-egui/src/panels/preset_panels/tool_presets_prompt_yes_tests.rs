//! #19842: Yes in the Tool Presets New button's "brush preset instead?" question opens the New Brush dialog, the same
//! one as Brushes panel › New. Its OK adds one brush preset at the top level, at the end of the list, and makes it the
//! current one; no tool preset is added and the Brushes panel does not come to the front. Its Cancel, and Cancel in the
//! question, add nothing.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::json;

use super::*;
use crate::dialogs::alerts;
use crate::panels::preset_panels::new_tool_preset::BrushPresetFirst;

fn brush_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.sync_views();
    crate::tool_memory::select(&mut app, Tool::Brush);
    app
}

/// Presses the panel's New button and answers the question with Yes (`proceed`) or Cancel.
fn new_and_answer(app: &mut PhotocraftApp, choice: &str) {
    let ctx = app.ctx().clone();
    apply(app, &ctx, TOOL_PRESETS, &[], &[], vec![PresetEvent::Footer(PresetFooterEvent::New)]);
    let id = alerts::prompt_tagged::<BrushPresetFirst>(app).expect("the Brush tool is asked first");
    if choice == "cancel" {
        crate::dialogs::cancel(app, &ctx, id).unwrap();
    } else {
        app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
        crate::dialogs::confirm(app, &ctx, id).unwrap();
    }
}

/// The open New Brush dialog, after a pass of the dialog host.
fn new_brush(app: &mut PhotocraftApp) -> Option<DialogId> {
    crate::dialogs::testing::show(app);
    let dialogs = &app.framework.dialogs;
    dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some_and(|d| d.key().is_some_and(crate::brush_preset_dialog::owns)))
}

fn tool_presets(app: &PhotocraftApp) -> Vec<String> {
    app.session.presets().tool_presets.iter().map(|t| t.name.clone()).collect()
}

#[test]
fn yes_then_ok_adds_a_top_level_brush_preset_at_the_end_and_no_tool_preset() {
    let mut app = brush_app();
    // A brush group already ends the list, so "the end" and "the top level" are not the same place by chance.
    app.run("tool.presets.new", json!({"name": "Fixture brush", "tool": "brush"})).unwrap();
    app.run("tool.presets.convertAll", json!({})).unwrap();
    assert!(app.session.tools.presets.last().is_some_and(|p| !p.group.is_empty()), "the list ends in a group");
    let (tools, brushes) = (tool_presets(&app), app.session.tools.presets.len());
    let brushes_front = crate::panel_docking::is_front(&app, "brushes");

    new_and_answer(&mut app, "proceed");
    let id = new_brush(&mut app).expect("Yes opens the New Brush dialog");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "name", json!("From the question")).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    let presets = &app.session.tools.presets;
    assert_eq!(presets.len(), brushes + 1, "one brush preset is added");
    let added = presets.last().expect("a preset");
    assert_eq!(added.name, "From the question", "it is the last one");
    assert!(added.group.is_empty(), "at the top level, in no group: {:?}", added.group);
    assert_eq!(app.session.tools.current_preset.as_deref(), Some("From the question"), "and it is the current one");
    assert_eq!(tool_presets(&app), tools, "no tool preset is added");
    assert_eq!(crate::panel_docking::is_front(&app, "brushes"), brushes_front, "the Brushes panel is not brought up");
}

#[test]
fn cancel_in_new_brush_or_in_the_question_adds_nothing() {
    let mut app = brush_app();
    let (tools, brushes) = (tool_presets(&app), app.session.tools.presets.len());

    new_and_answer(&mut app, "proceed");
    let id = new_brush(&mut app).expect("Yes opens the New Brush dialog");
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert_eq!((tool_presets(&app), app.session.tools.presets.len()), (tools.clone(), brushes), "New Brush › Cancel");

    new_and_answer(&mut app, "cancel");
    assert!(new_brush(&mut app).is_none(), "Cancel in the question opens no dialog");
    assert_eq!((tool_presets(&app), app.session.tools.presets.len()), (tools, brushes), "the question's Cancel");
}
