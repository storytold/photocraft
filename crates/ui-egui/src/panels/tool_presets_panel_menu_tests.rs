use photocraft_engine::presets::tools::ToolPreset;

use super::*;

#[test]
fn tool_presets_menu_uses_the_footer_filter_and_cannot_delete_a_hidden_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let ctx = app.ctx().clone();
    app.ui.tool = Tool::Brush;
    app.session.presets_mut().tool_presets = vec![ToolPreset { name: "Crop fixture".into(), tool: "crop".into(), options: json!({}) }];
    app.ui.presets_ui.selected.insert(TOOL_PRESETS.id.into(), "Crop fixture".into());

    let delete = CommandRef::from(ToolPresetsMenu::Delete);
    let show_all = CommandRef::from(ToolPresetsMenu::ShowAll);
    let show_current = CommandRef::from(ToolPresetsMenu::ShowCurrent);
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
    app.ui.presets_ui.selected.insert(TOOL_PRESETS.id.into(), "Brush fixture".into());
    remember_current_tool_only(&mut app, true);

    let french =
        fixture_lang("fr", "\tDelete Tool Preset\tSupprimer le préréglage d’outil\n\tShow Current Tool Presets\tAfficher les préréglages de l’outil actif\n");
    let assert_menu = |lang, delete_title: &'static str, current_title: &'static str| {
        with_language(lang, || {
            let states = tool_presets_source_states(&app, TOOL_PRESETS.id);
            let state = |command: ToolPresetsMenu| {
                let command = CommandRef::from(command);
                states.iter().find(|(key, _)| key.id == command.id).map(|(_, state)| state.clone()).expect("the command has a menu state")
            };
            assert_eq!(state(ToolPresetsMenu::Delete), CommandState::new().enabled(true).title(delete_title));
            assert_eq!(state(ToolPresetsMenu::ShowCurrent), CommandState::new().checked(true).title(current_title));
            assert!(Arc::ptr_eq(&states, &tool_presets_source_states(&app, TOOL_PRESETS.id)), "the same language reuses the menu states");
        });
    };

    assert_menu(Lang::EN, "Delete Tool Preset", "Show Current Tool Presets");
    assert_menu(french, "Supprimer le préréglage d’outil", "Afficher les préréglages de l’outil actif");
    assert_menu(Lang::EN, "Delete Tool Preset", "Show Current Tool Presets");
}

#[test]
fn convert_all_from_the_menu_uses_sorted_presets_and_reveals_brushes_only_on_ok() {
    use crate::panels::panel_docking::{is_front, show_panel};

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.ui.tool = Tool::Crop;
    app.session.presets_mut().tool_presets.clear();
    remember_current_tool_only(&mut app, true);
    let ctx = app.ctx().clone();
    let convert = CommandRef::from(ToolPresetsMenu::ConvertAll);
    let sort = CommandRef::from(ToolPresetsMenu::SortByTool);
    let state = |app: &PhotocraftApp, command: &CommandRef| {
        tool_presets_source_states(app, TOOL_PRESETS.id)
            .iter()
            .find(|(key, _)| key.id == command.id)
            .map(|(_, state)| state.clone())
            .expect("the menu command has a state")
    };

    let convert_title = tl!("Convert All to Brush Presets…");
    assert_eq!(state(&app, &convert), CommandState::new().enabled(false).title(convert_title));
    app.run("tool.presets.new", json!({"name": "Crop fixture", "tool": "crop"})).unwrap();
    assert_eq!(state(&app, &convert), CommandState::new().enabled(false).title(convert_title));
    for name in ["Z Test Brush", "A Test Brush"] {
        app.run("tool.presets.new", json!({"name": name, "tool": "brush"})).unwrap();
    }
    assert_eq!(state(&app, &convert), CommandState::new().enabled(true).title(convert_title));
    show_panel(&mut app, "brushes", Some(false)).unwrap();
    let before = app.session.tools.presets.len();
    let history = app.session.active().unwrap().history.past_len();

    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &sort));
    assert_eq!(state(&app, &sort), CommandState::new().checked(true).title(tl!("Sort by Tool")));
    let presets_before = app.session.presets().tool_presets.clone();
    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &convert));
    let prompt = crate::dialogs::alerts::prompt_tagged::<PendingToolPresetConversion>(&app).unwrap();
    assert_eq!(app.session.tools.presets.len(), before, "the question has not converted anything");
    crate::dialogs::cancel(&mut app, &ctx, prompt).unwrap();
    assert_eq!(app.session.tools.presets.len(), before);
    assert!(!is_front(&app, "brushes"));

    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &convert));
    let prompt = crate::dialogs::alerts::prompt_tagged::<PendingToolPresetConversion>(&app).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, prompt).unwrap();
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
    app.ui.presets_ui.selected.insert(TOOL_PRESETS.id.into(), "Z Crop".into());
    app.ui.presets_ui.selected.insert("patterns".into(), "keep this panel".into());
    let ctx = app.ctx().clone();
    let sort = CommandRef::from(ToolPresetsMenu::SortByTool);

    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &sort));
    assert!(app.session.presets().tool_presets_sorted);
    assert!(!app.ui.presets_ui.selected.contains_key(TOOL_PRESETS.id));
    assert_eq!(app.ui.presets_ui.selected.get("patterns").map(String::as_str), Some("keep this panel"));
    let sorted_order: Vec<_> = app.session.presets().tool_presets.iter().map(|p| p.name.clone()).collect();
    assert_eq!(sorted_order, ["Z Crop", "A Brush"]);

    app.ui.presets_ui.selected.insert(TOOL_PRESETS.id.into(), "A Brush".into());
    assert!(crate::panels::registry::run_fired(&mut app, &ctx, &sort));
    assert!(!app.session.presets().tool_presets_sorted);
    assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some("A Brush"));
    assert_eq!(app.ui.presets_ui.selected.get("patterns").map(String::as_str), Some("keep this panel"));
    let order_after_off: Vec<_> = app.session.presets().tool_presets.iter().map(|p| p.name.clone()).collect();
    assert_eq!(order_after_off, sorted_order);
}
