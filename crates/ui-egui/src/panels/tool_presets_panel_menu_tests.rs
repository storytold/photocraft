//! The Tool Presets panel menu: Show All / Show Current is the footer's Current Tool Only setting, Rename and Delete act
//! only on a listed selected preset, Rename Tool Preset… asks for the name and refuses an empty one with an alert, long
//! names are cut, and the three list views change the row height and are kept. Reset Tool and Reset All Tools run the
//! existing commands, whose own tests cover them.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
use serde_json::json;
use std::sync::Arc;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::preset_browser::{TOOL_PRESET_NAME, ToolPresetNameAlert, ToolPresetsCommand, ToolPresetsMenuFacts};
use crate::panels::preset_panels::{ToolPresetsListStyle, current_tool_only, tool_presets_list_style};
use crate::{PhotocraftApp, Services, Tool};

// The menu's own items (#19444) come from the panel module.
use super::{PendingToolPresetDelete, TOOL_PRESETS, remember_current_tool_only, tool_presets_source_states};

const FILTER: &str = "Current Tool Only";
const BRUSH: &str = "Menu fixture brush";
const BRUSH_TWO: &str = "Menu fixture second brush";
const CROP: &str = "Menu fixture crop";

type H = Harness<'static, Box<PhotocraftApp>>;

/// An app on the Brush tool with two Brush presets and a Crop preset.
fn app(services: Services) -> Result<Box<PhotocraftApp>, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    app.ui.tool = Tool::Brush;
    app.session.presets_mut().tool_presets = [(BRUSH, "brush"), (BRUSH_TWO, "brush"), (CROP, "crop")]
        .map(|(name, tool)| ToolPreset { name: name.into(), tool: tool.into(), options: json!({}) })
        .into();
    Ok(app)
}

/// The Tool Presets panel open in its own floating window.
fn open_panel(services: Services) -> Result<H, String> {
    let mut h = app_harness(app(services)?);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.toolPresets", json!({"show": true}))?;
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.window", json!({"panel": "toolPresets", "native": false}))?;
    h.run_steps(6);
    Ok(h)
}

/// Fires the panel menu's `command`, as a click on its row does.
fn fire(app: &mut PhotocraftApp, command: ToolPresetsCommand) {
    let ctx = app.ctx().clone();
    assert!(crate::panels::registry::run_fired(app, &ctx, &CommandRef::from(command)), "{command:?} belongs to a panel");
}

fn state(app: &PhotocraftApp, command: ToolPresetsCommand) -> CommandState {
    ToolPresetsMenuFacts::of(app).states().into_iter().find(|(c, _)| *c == CommandRef::from(command)).map_or_else(CommandState::new, |(_, state)| state)
}

fn enabled(app: &PhotocraftApp, command: ToolPresetsCommand) -> bool {
    state(app, command) != CommandState::new().enabled(false)
}

fn checked(app: &PhotocraftApp, command: ToolPresetsCommand) -> bool {
    state(app, command) == CommandState::new().checked(true)
}

fn filter_state(h: &H) -> Option<Toggled> {
    h.get_by_role_and_label(Role::CheckBox, FILTER).accesskit_node().toggled()
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.presets().tool_presets.iter().map(|preset| preset.name.clone()).collect()
}

fn select(app: &mut PhotocraftApp, name: &str) {
    crate::panels::preset_panels::tool_presets::remember_selection(app, name);
}

/// The open Tool Preset Name dialog, after a pass of the dialog host.
fn name_dialog(app: &mut PhotocraftApp) -> Option<DialogId> {
    crate::dialogs::testing::show(app);
    let dialog = app.framework.dialogs.get::<HostedParamDialog>()?;
    (dialog.key() == Some(TOOL_PRESET_NAME)).then(|| dialog.id())
}

fn dialog_name(app: &PhotocraftApp, id: DialogId) -> Option<String> {
    match app.framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields().get("name") {
        Some(FieldValue::Text(text)) => Some(text.clone()),
        _ => None,
    }
}

/// Opens Rename Tool Preset… on `preset`, types `name` and presses OK.
fn rename(app: &mut PhotocraftApp, preset: &str, name: &str) -> Result<(), String> {
    select(app, preset);
    fire(app, ToolPresetsCommand::Rename);
    let id = name_dialog(app).ok_or("Rename Tool Preset… opens the Tool Preset Name dialog")?;
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "name", json!(name))?;
    crate::dialogs::testing::confirm(app, id)
}

#[test]
fn show_all_and_show_current_are_the_current_tool_only_check_box() -> Result<(), String> {
    let mut h = open_panel(Services::default())?;
    assert!(checked(h.state(), ToolPresetsCommand::ShowCurrent) && !checked(h.state(), ToolPresetsCommand::ShowAll));
    assert!(h.query_by_label_contains(CROP).is_none());

    fire(h.state_mut(), ToolPresetsCommand::ShowAll);
    h.run_steps(4);
    assert_eq!(filter_state(&h), Some(Toggled::False), "Show All unticks the check box");
    assert!(h.query_by_label_contains(CROP).is_some(), "another tool's preset is listed");
    assert!(checked(h.state(), ToolPresetsCommand::ShowAll) && !checked(h.state(), ToolPresetsCommand::ShowCurrent));

    h.get_by_role_and_label(Role::CheckBox, FILTER).click();
    h.run_steps(4);
    assert!(current_tool_only(h.state()));
    assert!(checked(h.state(), ToolPresetsCommand::ShowCurrent) && !checked(h.state(), ToolPresetsCommand::ShowAll), "the check box moves the radio mark");
    assert!(h.query_by_label_contains(CROP).is_none());
    Ok(())
}

#[test]
fn rename_and_delete_need_a_listed_selected_preset() -> Result<(), String> {
    let mut app = app(Services::default())?;
    for command in [ToolPresetsCommand::Rename, ToolPresetsCommand::Delete] {
        assert!(!enabled(&app, command), "{command:?} without a selection");
    }
    select(&mut app, BRUSH);
    for command in [ToolPresetsCommand::Rename, ToolPresetsCommand::Delete] {
        assert!(enabled(&app, command), "{command:?} with a listed selection");
    }

    // Current Tool Only hides the selected Brush preset once the tool changes.
    app.ui.tool = Tool::Crop;
    for command in [ToolPresetsCommand::Rename, ToolPresetsCommand::Delete] {
        assert!(!enabled(&app, command), "{command:?} with a hidden selection");
    }
    let before = names(&app);
    fire(&mut app, ToolPresetsCommand::Delete);
    fire(&mut app, ToolPresetsCommand::Rename);
    assert!(!app.dialog_open(), "a hidden preset is neither deleted nor renamed");
    assert_eq!(names(&app), before);

    // Shown again, Delete asks first.
    fire(&mut app, ToolPresetsCommand::ShowAll);
    assert!(enabled(&app, ToolPresetsCommand::Delete));
    fire(&mut app, ToolPresetsCommand::Delete);
    assert!(app.dialog_open(), "Delete Tool Preset asks before deleting");
    assert_eq!(names(&app), before);
    Ok(())
}

#[test]
fn an_empty_tool_preset_name_alerts_and_keeps_the_dialog() -> Result<(), String> {
    let mut app = app(Services::default())?;
    select(&mut app, BRUSH);
    fire(&mut app, ToolPresetsCommand::Rename);
    let id = name_dialog(&mut app).ok_or("the Tool Preset Name dialog opens")?;
    assert_eq!(dialog_name(&app, id).as_deref(), Some(BRUSH), "the dialog opens on the preset's name");

    let ctx = app.ctx().clone();
    for name in ["", "   "] {
        app.framework.dialogs.set_json_field(&ctx, id, "name", json!(name))?;
        assert!(crate::dialogs::testing::confirm(&mut app, id).is_err(), "{name:?} is refused");
        assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some(), "{name:?}: the dialog stays open");
        assert!(crate::dialogs::alerts::prompt_tagged::<ToolPresetNameAlert>(&app).is_some(), "{name:?}: an alert says why");
        assert!(names(&app).iter().any(|preset| preset == BRUSH), "{name:?}: the preset keeps its name");
    }
    let alert = crate::dialogs::alerts::prompt_tagged::<ToolPresetNameAlert>(&app).ok_or("the alert is open")?;
    crate::dialogs::testing::confirm(&mut app, alert)?;
    assert!(crate::dialogs::alerts::prompt_tagged::<ToolPresetNameAlert>(&app).is_none(), "OK closes the alert");

    app.framework.dialogs.set_json_field(&ctx, id, "name", json!("Renamed brush"))?;
    crate::dialogs::testing::confirm(&mut app, id)?;
    assert!(names(&app).iter().any(|preset| preset == "Renamed brush") && !names(&app).iter().any(|preset| preset == BRUSH));
    assert_eq!(app.ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some("Renamed brush"), "the selection follows the rename");
    Ok(())
}

#[test]
fn long_tool_preset_names_are_cut() -> Result<(), String> {
    let mut app = app(Services::default())?;
    let long = "r".repeat(300);
    rename(&mut app, BRUSH, &long)?;
    let renamed = app.ui.presets_ui.selected.get("toolPresets").cloned().unwrap_or_default();
    assert!(renamed.len() < long.len() && long.starts_with(&renamed), "the dialog's name is cut: {} characters", renamed.len());
    assert!(names(&app).contains(&renamed), "the selection names the renamed preset");

    let made = app.run("tool.presets.new", json!({"name": "n".repeat(300), "tool": "brush"}))?;
    let made = made["name"].as_str().unwrap_or_default();
    assert_eq!(made.chars().count(), renamed.chars().count(), "a new preset's name is cut to the same length");
    Ok(())
}

/// The distance between the tops of the two Brush presets' rows.
fn row_step(h: &H) -> f32 {
    let top = |name: &str| h.get_by_label_contains(name).rect().top();
    (top(BRUSH_TWO) - top(BRUSH)).abs()
}

#[test]
fn the_list_views_change_the_row_height_and_are_kept() -> Result<(), String> {
    let files = Arc::new(craft::settings::testing::MemoryFiles::new());
    let dir = std::env::temp_dir().join("photocraft-tool-presets-panel-menu");
    let launch = || {
        let options = photocraft_engine::prefs::store_options(Some(&dir)).files(files.clone());
        open_panel(Services { settings: Some(craft::settings::SettingsStore::open_with(options)), ..Default::default() })
    };
    let mut h = launch()?;
    assert!(checked(h.state(), ToolPresetsCommand::SmallList), "Small List is the default");
    let small = row_step(&h);
    let mut steps = Vec::new();
    for (command, style) in [(ToolPresetsCommand::TextOnly, ToolPresetsListStyle::TextOnly), (ToolPresetsCommand::LargeList, ToolPresetsListStyle::LargeList)] {
        fire(h.state_mut(), command);
        h.run_steps(4);
        assert_eq!(tool_presets_list_style(h.state()), style);
        assert!(checked(h.state(), command), "{command:?} is marked");
        steps.push(row_step(&h));
    }
    let [text, large] = steps[..] else { return Err("two steps".into()) };
    assert!(text < small && small < large, "rows grow from Text Only ({text}) through Small ({small}) to Large List ({large})");

    // The filter, saved after the view, keeps the view.
    h.get_by_role_and_label(Role::CheckBox, FILTER).click();
    h.run_steps(4);
    crate::prefs_ui::save_preferences(h.state_mut())?;
    drop(h);

    let restarted = launch()?;
    assert_eq!(tool_presets_list_style(restarted.state()), ToolPresetsListStyle::LargeList, "the view is kept");
    assert!(!current_tool_only(restarted.state()), "and the filter beside it");
    Ok(())
}

// #19444: the menu's states keep the footer filter and translated titles; a hidden selection is never deleted.
#[test]
fn tool_presets_menu_uses_the_footer_filter_and_cannot_delete_a_hidden_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    app.ui.tool = Tool::Brush;
    app.session.presets_mut().tool_presets = vec![ToolPreset { name: "Crop fixture".into(), tool: "crop".into(), options: json!({}) }];
    crate::panels::preset_panels::tool_presets::remember_selection(&mut app, "Crop fixture");

    let delete = CommandRef::from(ToolPresetsCommand::Delete);
    let show_all = CommandRef::from(ToolPresetsCommand::ShowAll);
    let show_current = CommandRef::from(ToolPresetsCommand::ShowCurrent);
    let state = |app: &PhotocraftApp, command: &CommandRef| {
        tool_presets_source_states(app, TOOL_PRESETS.id)
            .iter()
            .find(|(key, _)| key.id == command.id)
            .map(|(_, state)| state.clone())
            .expect("the command has a menu state")
    };

    assert_eq!(state(&app, &delete), CommandState::new().enabled(false).title(tl!("Delete Tool Preset")));
    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &delete));
    assert_eq!(app.session.presets().tool_presets.len(), 1);
    assert!(!app.dialog_open(), "deleting a hidden preset does not open a prompt");
    assert!(app.ui.status_error, "the refused delete says so: {}", app.ui.status);

    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &show_all));
    assert!(!current_tool_only(&app));
    assert_eq!(state(&app, &show_all), CommandState::new().checked(true).title(tl!("Show All Tool Presets")));
    assert_eq!(state(&app, &delete), CommandState::new().enabled(true).title(tl!("Delete Tool Preset")));

    remember_current_tool_only(&mut app, true);
    assert_eq!(state(&app, &show_current), CommandState::new().checked(true).title(tl!("Show Current Tool Presets")));
    assert_eq!(state(&app, &delete), CommandState::new().enabled(false).title(tl!("Delete Tool Preset")));

    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &show_all));
    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &delete));
    let question = crate::dialogs::alerts::prompt_tagged::<PendingToolPresetDelete>(&app).expect("deleting the visible preset asks for confirmation");
    assert_eq!(app.session.presets().tool_presets.len(), 1, "the preset stays until confirmation");
    assert!(app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
    crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
    assert!(app.session.presets().tool_presets.is_empty());
    assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
}

#[test]
fn tool_presets_menu_keeps_cached_states_until_the_language_changes() {
    use crate::i18n::{Lang, fixture_lang, with_language};

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.tool = Tool::Brush;
    app.session.presets_mut().tool_presets = vec![ToolPreset { name: "Brush fixture".into(), tool: "brush".into(), options: json!({}) }];
    crate::panels::preset_panels::tool_presets::remember_selection(&mut app, "Brush fixture");
    remember_current_tool_only(&mut app, true);

    let french =
        fixture_lang("fr", "\tDelete Tool Preset\tSupprimer le préréglage d’outil\n\tShow Current Tool Presets\tAfficher les préréglages de l’outil actif\n");
    let assert_menu = |lang, delete_title: &'static str, current_title: &'static str| {
        with_language(lang, || {
            let states = tool_presets_source_states(&app, TOOL_PRESETS.id);
            let state = |command: ToolPresetsCommand| {
                let command = CommandRef::from(command);
                states.iter().find(|(key, _)| key.id == command.id).map(|(_, state)| state.clone()).expect("the command has a menu state")
            };
            assert_eq!(state(ToolPresetsCommand::Delete), CommandState::new().enabled(true).title(delete_title));
            assert_eq!(state(ToolPresetsCommand::ShowCurrent), CommandState::new().checked(true).title(current_title));
            assert!(Arc::ptr_eq(&states, &tool_presets_source_states(&app, TOOL_PRESETS.id)), "the same language reuses the menu states");
        });
    };

    assert_menu(Lang::EN, "Delete Tool Preset", "Show Current Tool Presets");
    assert_menu(french, "Supprimer le préréglage d’outil", "Afficher les préréglages de l’outil actif");
    assert_menu(Lang::EN, "Delete Tool Preset", "Show Current Tool Presets");
}

// Ported from main's test of the same name (#24421): main's Convert All was a plain OK / Cancel prompt, greyed with
// nothing to convert. The measured confirmation of #19840 replaces both: the entry stays enabled and opens the Convert
// Tool Presets dialog, so the test drives that dialog and checks the entry is enabled throughout.
#[test]
fn convert_all_from_the_menu_uses_sorted_presets_and_reveals_brushes_only_on_ok() {
    use crate::dialogs::convert_tool_presets_dialog as convert_dialog;
    use crate::panels::panel_docking::{is_front, show_panel};

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.ui.tool = Tool::Crop;
    app.session.presets_mut().tool_presets.clear();
    remember_current_tool_only(&mut app, true);
    let ctx = app.ctx().clone();
    let convert = CommandRef::from(ToolPresetsCommand::ConvertAll);
    let sort = CommandRef::from(ToolPresetsCommand::SortByTool);
    let state = |app: &PhotocraftApp, command: &CommandRef| {
        tool_presets_source_states(app, TOOL_PRESETS.id)
            .iter()
            .find(|(key, _)| key.id == command.id)
            .map(|(_, state)| state.clone())
            .expect("the menu command has a state")
    };
    let open_convert = |app: &mut PhotocraftApp| -> DialogId {
        assert!(crate::panels::registry::run_fired(app, &ctx, &convert));
        crate::dialogs::testing::show(app);
        let open = app.framework.dialogs.get::<HostedParamDialog>().filter(|d| d.key().is_some_and(convert_dialog::owns)).map(|d| d.id());
        open.expect("Convert All asks first")
    };

    assert!(state(&app, &convert).is_enabled(), "enabled with no tool preset (#19840)");
    app.run("tool.presets.new", json!({"name": "Crop fixture", "tool": "crop"})).unwrap();
    assert!(state(&app, &convert).is_enabled(), "enabled with only presets that cannot convert (#19840)");
    for name in ["Z Test Brush", "A Test Brush"] {
        app.run("tool.presets.new", json!({"name": name, "tool": "brush"})).unwrap();
    }
    assert!(state(&app, &convert).is_enabled());
    show_panel(&mut app, "brushes", Some(false)).unwrap();
    let before = app.session.tools.presets.len();
    let history = app.session.active().unwrap().history.past_len();

    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &sort));
    assert_eq!(state(&app, &sort), CommandState::new().checked(true).title(tl!("Sort by Tool")));
    let presets_before = app.session.presets().tool_presets.clone();
    let dialog = open_convert(&mut app);
    assert_eq!(app.session.tools.presets.len(), before, "the question has not converted anything");
    crate::dialogs::testing::cancel(&mut app, dialog).unwrap();
    assert_eq!(app.session.tools.presets.len(), before);
    assert!(!is_front(&app, "brushes"));

    let dialog = open_convert(&mut app);
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    let converted = &app.session.tools.presets[before..];
    assert_eq!(converted.iter().map(|preset| preset.name.as_str()).collect::<Vec<_>>(), ["A Test Brush", "Z Test Brush"]);
    assert_eq!(app.session.presets().tool_presets, presets_before);
    assert_eq!(app.session.active().unwrap().history.past_len(), history);
    assert!(is_front(&app, "brushes"));
}

#[test]
fn enabling_sort_clears_only_tool_preset_selection_and_disabling_preserves_selection_and_order() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.presets_mut().tool_presets = vec![
        ToolPreset { name: "A Brush".into(), tool: "brush".into(), options: json!({}) },
        ToolPreset { name: "Z Crop".into(), tool: "crop".into(), options: json!({}) },
    ];
    crate::panels::preset_panels::tool_presets::remember_selection(&mut app, "Z Crop");
    app.ui.presets_ui.selected.insert("patterns".into(), "keep this panel".into());
    let ctx = app.ctx().clone();
    let sort = CommandRef::from(ToolPresetsCommand::SortByTool);

    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &sort));
    assert!(app.session.presets().tool_presets_sorted);
    assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
    assert_eq!(app.ui.presets_ui.selected.get("patterns").map(String::as_str), Some("keep this panel"));
    let sorted_order: Vec<_> = app.session.presets().tool_presets.iter().map(|p| p.name.clone()).collect();
    assert_eq!(sorted_order, ["Z Crop", "A Brush"]);

    crate::panels::preset_panels::tool_presets::remember_selection(&mut app, "A Brush");
    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &sort));
    assert!(!app.session.presets().tool_presets_sorted);
    assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some("A Brush"));
    assert_eq!(app.ui.presets_ui.selected.get("patterns").map(String::as_str), Some("keep this panel"));
    let order_after_off: Vec<_> = app.session.presets().tool_presets.iter().map(|p| p.name.clone()).collect();
    assert_eq!(order_after_off, sorted_order);
}

fn click_at(h: &mut H, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// The Tool Presets panel docked as a tab in the Layers group, as the dock shows it, with its panel menu open.
fn open_docked_menu() -> Result<H, String> {
    let mut a = app(Services::default())?;
    crate::panels::panel_docking::show_panel(&mut a, "toolPresets", Some(true))?;
    a.run("window.panel.move", json!({"panel": "toolPresets", "anchor": "layers", "zone": "tab"}))?;
    a.run("window.panel.activate", json!({"panel": "toolPresets"}))?;
    let mut h = app_harness(a);
    h.run_steps(4);
    let at = h.get_by_role_and_label(Role::TabPanel, "Tool Presets").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click_at(&mut h, at);
    Ok(h)
}

// #26185: the rows the menu's states leave enabled are enabled in the drawn menu too, and a click on one runs it.
#[test]
fn the_docked_panel_menu_rows_are_live() -> Result<(), String> {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = open_docked_menu()?;
    for label in ["New Tool Preset…", "Sort by Tool", "Text Only", "Reset Tool", "Preset Manager…", "Load Tool Presets…", "Convert All to Brush Presets…"]
    {
        let row = h.get_by_label(label);
        assert!(!row.accesskit_node().is_disabled(), "{label} is enabled");
    }
    assert!(h.get_by_label("Rename Tool Preset…").accesskit_node().is_disabled(), "Rename needs a selected preset");

    assert!(!h.state().session.presets().tool_presets_sorted);
    let at = h.get_by_label("Sort by Tool").rect().center();
    click_at(&mut h, at);
    assert!(h.state().session.presets().tool_presets_sorted, "a click on Sort by Tool turns it on");
    Ok(())
}

#[test]
fn convert_one_menu_uses_the_selected_duplicate_row() -> Result<(), String> {
    let mut app = app(Services::default())?;
    app.session.presets_mut().tool_presets = vec![
        ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"brush": {"size": 20.0}}) },
        ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"brush": {"size": 80.0}}) },
    ];
    crate::panels::preset_panels::tool_presets::pick(&mut app, r#"tool-row:["Ink",1]"#);
    fire(&mut app, ToolPresetsCommand::ConvertOne);
    assert_eq!(app.session.tools.presets.last().unwrap().brush.size, 80.0);
    Ok(())
}

#[test]
fn external_edit_follows_the_selected_duplicate_or_clears_ambiguous_rows() -> Result<(), String> {
    use crate::panels::preset_panels::tool_presets as rows;
    let mut h = open_panel(Services::default())?;
    let app = h.state_mut();
    let first = ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"size": 10}) };
    let second = ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"size": 80}) };
    app.session.presets_mut().tool_presets = vec![first.clone(), second.clone()];
    rows::remember_selection(app, &rows::row_key("Ink", 1));
    app.run("tool.presets.edit", json!({"action": "delete", "preset": "Ink", "occurrence": 0}))?;
    assert!(!rows::selection_is_current(app), "a menu must not act before reconciliation");
    rows::reconcile_selection(app);
    assert_eq!(app.ui.presets_ui.selected.get("toolPresets"), Some(&rows::row_key("Ink", 0)));
    assert_eq!(app.session.presets().tool_presets, vec![second.clone()]);
    app.run("tool.presets.edit", json!({"action": "rename", "preset": "Ink", "occurrence": 0, "name": "Other"}))?;
    rows::reconcile_selection(app);
    assert!(!app.ui.presets_ui.selected.contains_key("toolPresets"), "an externally changed row is no longer provable");

    app.session.presets_mut().tool_presets = vec![first.clone(), first];
    rows::remember_selection(app, &rows::row_key("Ink", 1));
    app.run("tool.presets.edit", json!({"action": "delete", "preset": "Ink", "occurrence": 0}))?;
    rows::reconcile_selection(app);
    assert!(!app.ui.presets_ui.selected.contains_key("toolPresets"), "identical rows are ambiguous after mutation");
    h.run_steps(2);
    Ok(())
}

#[test]
fn delayed_duplicate_actions_check_the_ordered_library() -> Result<(), String> {
    use crate::panels::preset_panels::tool_presets as rows;
    let key = rows::row_key("Print Size", 1);
    let preset = ToolPreset { name: "Print Size".into(), tool: "crop".into(), options: json!({"width": 100}) };
    for rename in [false, true] {
        for change in [false, true] {
            let mut app = app(Services::default())?;
            app.ui.tool = Tool::Crop;
            app.session.presets_mut().tool_presets = vec![preset.clone(); 3];
            app.session.presets_mut().tool_presets_sorted = false;
            select(&mut app, &key);
            fire(&mut app, if rename { ToolPresetsCommand::Rename } else { ToolPresetsCommand::Delete });
            let name_id = if rename { Some(name_dialog(&mut app).expect("rename opens")) } else { None };
            let question = if rename { None } else { Some(crate::dialogs::alerts::prompt_tagged::<PendingToolPresetDelete>(&app).expect("delete opens")) };
            if change {
                app.run("tool.presets.edit", json!({"action": "delete", "preset": "Print Size", "occurrence": 0}))?;
            } else {
                app.run("tool.presets.save", json!({"path": "fixture.preset", "listOnly": true}))?;
                app.run("tool.presets.list", json!({}))?;
            }
            if let Some(id) = name_id {
                let ctx = app.ctx().clone();
                app.framework.dialogs.set_json_field(&ctx, id, "name", json!("Renamed"))?;
                crate::dialogs::testing::confirm(&mut app, id)?;
            } else if let Some(question) = question {
                let ctx = app.ctx().clone();
                crate::dialogs::confirm(&mut app, &ctx, question)?;
            }
            let names = names(&app);
            if change {
                assert_eq!(names, vec!["Print Size"; 2], "a shifted identical row is not mutated");
            } else if rename {
                assert_eq!(names, vec!["Print Size", "Print Size", "Renamed"]);
            } else {
                assert_eq!(names, vec!["Print Size"; 2]);
            }
        }
    }
    Ok(())
}

#[test]
fn dialog_snapshot_rejects_distinct_duplicate_reordering_and_replacement() -> Result<(), String> {
    use crate::panels::preset_panels::tool_presets as rows;
    let mut app = app(Services::default())?;
    app.session.presets_mut().tool_presets = vec![
        ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"size": 20}) },
        ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"size": 80}) },
    ];
    let snapshot = rows::dialog_snapshot(&app);
    assert!(rows::dialog_matches(&app, &snapshot));
    app.session.presets_mut().tool_presets.swap(0, 1);
    assert!(!rows::dialog_matches(&app, &snapshot));
    app.session.presets_mut().tool_presets.swap(0, 1);
    app.session.presets_mut().tool_presets[1].options = json!({"size": 90});
    assert!(!rows::dialog_matches(&app, &snapshot));
    Ok(())
}
