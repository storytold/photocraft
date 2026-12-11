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
