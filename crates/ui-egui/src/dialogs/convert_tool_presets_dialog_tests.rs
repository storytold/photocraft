//! #19840: Tool Presets panel menu › Convert All to Brush Presets… asks first. Cancel changes nothing; OK converts and,
//! with Remove Tool Presets After Conversion ticked, deletes the converted tool presets; the box is remembered for the
//! next opening; with nothing to convert the entry stays enabled and OK shows an alert instead.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::runtime::commands::CommandRef;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::tools::ToolPreset;
use serde_json::json;
use std::sync::{Arc, Mutex};

use super::convert_tool_presets_dialog::{self as dialog, NothingToConvert, REMOVE};
use crate::panels::preset_browser::{TOOL_PRESETS, ToolPresetsCommand, tool_presets_source_states};
use crate::{PhotocraftApp, Services};

/// An app whose tool presets are `presets` (name, tool).
fn app_with(services: Services, presets: &[(&str, &str)]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.session.presets_mut().tool_presets =
        presets.iter().map(|(name, tool)| ToolPreset { name: (*name).into(), tool: (*tool).into(), options: json!({}) }).collect();
    app
}

/// Brush and Pencil presets convert; the Healing Brush and Crop ones do not.
const MIXED: &[(&str, &str)] = &[("Mine brush", "brush"), ("Mine healing", "healing"), ("Mine pencil", "pencil"), ("Mine crop", "crop")];

fn tool_presets(app: &PhotocraftApp) -> Vec<String> {
    app.session.presets().tool_presets.iter().map(|t| t.name.clone()).collect()
}

fn brush_presets(app: &PhotocraftApp) -> usize {
    app.session.tools.presets.len()
}

/// Picks Convert All to Brush Presets… in the panel menu, as a click on its row does, and returns the open dialog.
fn pick(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    assert!(crate::panels::registry::run_fired(app, &ctx, &CommandRef::from(ToolPresetsCommand::ConvertAll)), "the entry belongs to the panel");
    crate::dialogs::testing::show(app);
    let open = app.framework.dialogs.get::<HostedParamDialog>().filter(|d| d.key().is_some_and(dialog::owns)).map(|d| d.id());
    open.expect("the confirmation opens")
}

fn remove_box(app: &PhotocraftApp, id: DialogId) -> Option<bool> {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields().bool(REMOVE)
}

fn tick_remove(app: &mut PhotocraftApp, id: DialogId, on: bool) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, REMOVE, json!(on)).unwrap();
}

#[test]
fn the_entry_asks_first_and_cancel_changes_nothing() {
    let mut app = app_with(Services::default(), MIXED);
    let (before, brushes) = (tool_presets(&app), brush_presets(&app));
    let id = pick(&mut app);
    assert_eq!(remove_box(&app, id), Some(false), "Remove starts off");
    assert_eq!((tool_presets(&app), brush_presets(&app)), (before.clone(), brushes), "nothing happens before OK");

    tick_remove(&mut app, id, true);
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert_eq!((tool_presets(&app), brush_presets(&app)), (before, brushes), "Cancel leaves both lists");
    let id = pick(&mut app);
    assert_eq!(remove_box(&app, id), Some(false), "a cancelled tick is not kept");
}

#[test]
fn ok_with_remove_deletes_the_converted_tool_presets_and_the_box_is_kept() {
    let mut app = app_with(Services::default(), MIXED);
    crate::panels::preset_panels::tool_presets::remember_selection(&mut app, "Mine pencil");
    let brushes = brush_presets(&app);
    let id = pick(&mut app);
    tick_remove(&mut app, id, true);
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    assert_eq!(brush_presets(&app), brushes + 2, "the Brush and Pencil presets became brush presets");
    assert_eq!(tool_presets(&app), ["Mine healing", "Mine crop"], "only the converted tool presets are gone");
    assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id), "a deleted preset is no longer selected");
    assert!(!app.ui.status_error, "{}", app.ui.status);

    let id = pick(&mut app);
    assert_eq!(remove_box(&app, id), Some(true), "the next opening keeps the box as it was at OK");
}

#[test]
fn ok_without_remove_keeps_the_tool_presets() {
    let mut app = app_with(Services::default(), MIXED);
    let (before, brushes) = (tool_presets(&app), brush_presets(&app));
    let id = pick(&mut app);
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(brush_presets(&app), brushes + 2);
    assert_eq!(tool_presets(&app), before, "the tool presets stay");
}

#[test]
fn with_nothing_to_convert_the_entry_is_enabled_and_ok_alerts() {
    let mut app = app_with(Services::default(), &[("Mine healing", "healing"), ("Mine crop", "crop")]);
    let entry = CommandRef::from(ToolPresetsCommand::ConvertAll);
    let state = tool_presets_source_states(&app, TOOL_PRESETS.id).iter().find(|(key, _)| key.id == entry.id).map(|(_, state)| state.clone());
    assert!(state.expect("the entry has a menu state").is_enabled(), "enabled with only presets that do not convert");

    let (before, brushes) = (tool_presets(&app), brush_presets(&app));
    let id = pick(&mut app);
    tick_remove(&mut app, id, true);
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let alert = crate::dialogs::alerts::prompt_tagged::<NothingToConvert>(&app).expect("OK says nothing could be converted");
    assert_eq!((tool_presets(&app), brush_presets(&app)), (before, brushes), "nothing changes");
    crate::dialogs::testing::confirm(&mut app, alert).unwrap();
    assert!(crate::dialogs::alerts::prompt_tagged::<NothingToConvert>(&app).is_none(), "its OK closes it");
}

#[test]
fn the_link_opens_the_tutorials() {
    let opened: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = opened.clone();
    let services = Services {
        open_url: Some(Box::new(move |url: &str| {
            seen.lock().unwrap().push(url.to_owned());
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = app_with(services, MIXED);
    pick(&mut app);
    let mut h = crate::shortcut_dispatch::tests::app_harness(app);
    h.run_steps(3);
    h.get_by_role_and_label(Role::Link, "PhotoCraft tutorials").click();
    h.run_steps(3);
    assert_eq!(opened.lock().unwrap().as_slice(), [crate::links::TUTORIALS.to_owned()], "one click, one page");
}
