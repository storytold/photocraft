//! Shared, command-backed rows for asset-picker panel menus.
//!
//! The dock owns the popup and appends its Float/Close/Close Tab Group rows. Picker controls are
//! ordinary panel commands, so they render in that popup rather than opening a second popup from
//! the panel body. File-backed actions use the same preset import/export workflows as File › Open.

use crate::PhotocraftApp;
use crate::app::framework::SourceStates;
use crate::pickers::adapters::generic_browser::{GenericBrowserAdapter, GenericBrowserMenuPolicy};
use crate::pickers::browser::context_menu::SelectionMenuModel;
use crate::pickers::browser::labels::{PickerAction, PickerAsset, label};
use crate::pickers::state::PickerDisplayMode;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};

fn command_id(panel: &str, action: &str) -> String {
    format!("pickerPanel.{panel}.{action}")
}

fn display_modes(panel: &str) -> Vec<PickerDisplayMode> {
    let mut modes = PickerDisplayMode::ALL.to_vec();
    if panel == "swatches" {
        modes.insert(1, PickerDisplayMode::TinyThumbnail);
    }
    modes
}

fn display_label(mode: PickerDisplayMode) -> &'static str {
    match mode {
        PickerDisplayMode::TextOnly => tl!("Text Only"),
        PickerDisplayMode::TinyThumbnail => tl!("Tiny Thumbnail"),
        PickerDisplayMode::SmallThumbnail => tl!("Small Thumbnail"),
        PickerDisplayMode::LargeThumbnail => tl!("Large Thumbnail"),
        PickerDisplayMode::SmallList => tl!("Small List"),
        PickerDisplayMode::LargeList => tl!("Large List"),
    }
}

fn rows(panel: &str, mut domain_rows: Vec<PanelRow>) -> Vec<PanelRow> {
    // Brushes have their own card controls rather than the generic thumbnail/list modes. Keep
    // those controls after selection management, matching the brush picker gear menu.
    if panel == "brushes" {
        return vec![
            PanelRow::Command(CommandRef::new(command_id(panel, "newPreset"))),
            PanelRow::Command(CommandRef::new(command_id(panel, "newGroup"))),
            PanelRow::Separator,
            PanelRow::Command(CommandRef::new(command_id(panel, "renameSelection"))),
            PanelRow::Command(CommandRef::new(command_id(panel, "deleteSelection"))),
            PanelRow::Separator,
            PanelRow::Command(CommandRef::new(command_id(panel, "showName"))),
            PanelRow::Command(CommandRef::new(command_id(panel, "showStroke"))),
            PanelRow::Command(CommandRef::new(command_id(panel, "showTip"))),
            PanelRow::Separator,
            PanelRow::Command(CommandRef::new(command_id(panel, "searchVisible"))),
            PanelRow::Command(CommandRef::new(command_id(panel, "recentsVisible"))),
            PanelRow::Separator,
            PanelRow::Command(CommandRef::new(command_id(panel, "appendDefault"))),
            PanelRow::Command(CommandRef::new(command_id(panel, "import"))),
            PanelRow::Command(CommandRef::new(command_id(panel, "exportSelected"))),
        ];
    }

    let mut rows = Vec::new();
    let new_rows = if panel == "swatches" {
        let mut new_rows = Vec::new();
        domain_rows.retain(|row| {
            if matches!(row, PanelRow::Separator) {
                return false;
            }
            // `CommandSet` derives IDs from the snake_case variant names.
            let is_new = matches!(row, PanelRow::Command(command) if command.id == "swatches.new_swatch" || command.id == "swatches.new_group");
            if is_new {
                new_rows.push(row.clone());
            }
            // Import is placed with the shared Append Default / Export Selected actions below.
            !is_new && !matches!(row, PanelRow::Command(command) if command.id == "swatches.import")
        });
        new_rows
    } else {
        browser_new_action_rows(panel)
    };
    if panel == "swatches" {
        // PhotoCraft is pinned to a published craft-libs revision, so impose the desired order
        // here rather than relying on the newer SwatchesMenu row order in the sibling checkout.
        let mut exchange = None;
        let mut color_table = None;
        domain_rows.retain(|row| {
            let PanelRow::Command(command) = row else { return true };
            if command.id == "swatches.export_exchange" {
                exchange = Some(row.clone());
                false
            } else if command.id == "swatches.export_act" {
                color_table = Some(row.clone());
                false
            } else {
                true
            }
        });
        if let Some(row) = exchange {
            domain_rows.push(row);
        }
        if let Some(row) = color_table {
            domain_rows.push(row);
        }
    }
    rows.extend(new_rows.iter().cloned());
    let selection_rows = browser_selection_action_rows(panel);
    if !new_rows.is_empty() && !selection_rows.is_empty() {
        rows.push(PanelRow::Separator);
    }
    rows.extend(selection_rows);
    rows.push(PanelRow::Separator);
    rows.extend(display_modes(panel).into_iter().map(|mode| PanelRow::Command(CommandRef::new(command_id(panel, &format!("display.{}", mode_key(mode)))))));
    rows.push(PanelRow::Separator);
    rows.push(PanelRow::Command(CommandRef::new(command_id(panel, "wrapList"))));
    rows.push(PanelRow::Separator);
    rows.extend([
        PanelRow::Command(CommandRef::new(command_id(panel, "searchVisible"))),
        PanelRow::Command(CommandRef::new(command_id(panel, "recentsVisible"))),
    ]);
    if panel == "gradients" {
        if !domain_rows.is_empty() {
            rows.push(PanelRow::Separator);
            rows.extend([
                PanelRow::Command(CommandRef::new(command_id(panel, "appendDefault"))),
                PanelRow::Command(CommandRef::new(command_id(panel, "import"))),
            ]);
            rows.append(&mut domain_rows);
        }
    } else {
        let actions = domain_action_rows(panel);
        if !actions.is_empty() || !domain_rows.is_empty() {
            rows.push(PanelRow::Separator);
            rows.extend(actions);
            rows.append(&mut domain_rows);
        }
    }
    rows
}

/// Creation actions that used to be drawn by a second, in-panel menu button.
fn browser_new_action_rows(panel: &str) -> Vec<PanelRow> {
    let Some(kind) = crate::pickers::kind::PickerKind::from_panel(panel) else { return Vec::new() };
    let Some(adapter) = GenericBrowserAdapter::for_kind(kind) else { return Vec::new() };
    let (new_preset_visible, _) = adapter.new_preset_menu();
    let mut rows = Vec::new();
    if new_preset_visible && panel != "swatches" {
        rows.push(PanelRow::Command(CommandRef::new(command_id(panel, "newPreset"))));
    }
    // Swatches gets group creation from its native panel menu; Styles uses the shared browser action.
    if panel != "swatches" {
        rows.push(PanelRow::Command(CommandRef::new(command_id(panel, "newGroup"))));
    }
    rows
}

/// Selection actions, kept in their own section after the New entries.
fn browser_selection_action_rows(panel: &str) -> Vec<PanelRow> {
    if crate::pickers::kind::PickerKind::from_panel(panel).is_none() {
        return Vec::new();
    }
    vec![PanelRow::Command(CommandRef::new(command_id(panel, "renameSelection"))), PanelRow::Command(CommandRef::new(command_id(panel, "deleteSelection")))]
}

/// Import/export/default-library actions that follow the shared view and visibility controls.
fn domain_action_rows(panel: &str) -> Vec<PanelRow> {
    let Some(kind) = crate::pickers::kind::PickerKind::from_panel(panel) else { return Vec::new() };
    if GenericBrowserAdapter::for_kind(kind).is_none() {
        return Vec::new();
    }
    let mut rows = vec![PanelRow::Command(CommandRef::new(command_id(panel, "appendDefault")))];
    if panel == "swatches" {
        rows.push(PanelRow::Command(CommandRef::new("swatches.import")));
    } else {
        rows.push(PanelRow::Command(CommandRef::new(command_id(panel, "import"))));
    }
    rows.push(PanelRow::Command(CommandRef::new(command_id(panel, "exportSelected"))));
    if panel == "patterns" {
        rows.push(PanelRow::Command(CommandRef::new(command_id(panel, "exportAll"))));
    }
    rows
}

fn mode_key(mode: PickerDisplayMode) -> &'static str {
    match mode {
        PickerDisplayMode::TextOnly => "textOnly",
        PickerDisplayMode::TinyThumbnail => "tinyThumbnail",
        PickerDisplayMode::SmallThumbnail => "smallThumbnail",
        PickerDisplayMode::LargeThumbnail => "largeThumbnail",
        PickerDisplayMode::SmallList => "smallList",
        PickerDisplayMode::LargeList => "largeList",
    }
}

fn common_states(app: &PhotocraftApp, panel: &str) -> SourceStates {
    let state = &app.ui.asset_browser_ui;
    let selected_mode = state.display_mode(panel);
    let mut states = Vec::new();
    for mode in display_modes(panel) {
        states.push((
            CommandRef::new(command_id(panel, &format!("display.{}", mode_key(mode)))),
            CommandState::new().title(display_label(mode)).checked(selected_mode == mode),
        ));
    }
    let list_mode = selected_mode.is_list();
    let wrap = state.wrap_list.get(panel).copied().unwrap_or(true);
    let search = state.search_visible.get(panel).copied().unwrap_or(true);
    let recents = if panel == "brushes" { app.ui.brush_picker_state.recent_row } else { state.recents_visible(panel) };
    let recents_label = if panel == "brushes" { tl!("Show Recent Brushes") } else { tl!("Show Recents") };
    states.extend([
        (CommandRef::new(command_id(panel, "wrapList")), CommandState::new().title(tl!("Wrap List")).enabled(list_mode).checked(wrap)),
        (CommandRef::new(command_id(panel, "searchVisible")), CommandState::new().title(tl!("Show Search Bar")).checked(search)),
        (CommandRef::new(command_id(panel, "recentsVisible")), CommandState::new().title(recents_label).checked(recents)),
    ]);
    if panel == "gradients" {
        let selection = state.browser_selection_snapshot.get(panel).cloned().unwrap_or_default();
        let menu = SelectionMenuModel::new(PickerAsset::Gradient, &selection);
        states.extend([
            (CommandRef::new(command_id(panel, "newPreset")), CommandState::new().title(label(PickerAction::NewPreset, PickerAsset::Gradient).into_owned())),
            (CommandRef::new(command_id(panel, "newGroup")), CommandState::new().title(label(PickerAction::NewGroup, PickerAsset::Gradient).into_owned())),
            (CommandRef::new(command_id(panel, "renameSelection")), CommandState::new().title(menu.rename_label).enabled(menu.rename_action.is_some())),
            (CommandRef::new(command_id(panel, "deleteSelection")), CommandState::new().title(menu.delete.label).enabled(menu.delete.enabled)),
            (
                CommandRef::new("gradient.presets.exportGrd"),
                CommandState::new().title(label(PickerAction::ExportSelected, PickerAsset::Gradient).into_owned()).enabled(!menu.export_items.is_empty()),
            ),
            (
                CommandRef::new(command_id(panel, "appendDefault")),
                CommandState::new().title(label(PickerAction::AppendDefault, PickerAsset::Gradient).into_owned()),
            ),
            (CommandRef::new(command_id(panel, "import")), CommandState::new().title(label(PickerAction::Import, PickerAsset::Gradient).into_owned())),
        ]);
    } else {
        states.extend(browser_action_states(app, panel));
    }
    states
}

fn browser_action_states(app: &PhotocraftApp, panel: &str) -> SourceStates {
    let Some(kind) = crate::pickers::kind::PickerKind::from_panel(panel) else { return Vec::new() };
    let Some(adapter) = GenericBrowserAdapter::for_kind(kind) else { return Vec::new() };
    let Some(policy) = GenericBrowserMenuPolicy::for_kind(kind) else { return Vec::new() };
    let selection = app.ui.asset_browser_ui.browser_selection_snapshot.get(panel).cloned().unwrap_or_default();
    let menu = SelectionMenuModel::new(PickerAsset::from_kind(kind), &selection);
    let asset = PickerAsset::from_kind(kind);
    let mut states = Vec::new();
    let (new_preset_visible, new_preset_enabled) = adapter.new_preset_menu();
    if new_preset_visible && panel != "swatches" {
        states.push((
            CommandRef::new(command_id(panel, "newPreset")),
            CommandState::new().title(label(PickerAction::NewPreset, asset).into_owned()).enabled(new_preset_enabled),
        ));
    }
    if panel != "swatches" {
        states.push((CommandRef::new(command_id(panel, "newGroup")), CommandState::new().title(label(PickerAction::NewGroup, asset).into_owned())));
    }
    states.extend([
        (CommandRef::new(command_id(panel, "renameSelection")), CommandState::new().title(menu.rename_label).enabled(menu.rename_action.is_some())),
        (CommandRef::new(command_id(panel, "deleteSelection")), CommandState::new().title(menu.delete.label).enabled(menu.delete.enabled)),
        (
            CommandRef::new(command_id(panel, "appendDefault")),
            CommandState::new().title(label(PickerAction::AppendDefault, asset).into_owned()).enabled(policy.supports_append_default()),
        ),
    ]);
    if panel != "swatches" {
        states.push((
            CommandRef::new(command_id(panel, "import")),
            CommandState::new().title(label(PickerAction::Import, asset).into_owned()).enabled(policy.supports_import()),
        ));
    }
    states.push((
        CommandRef::new(command_id(panel, "exportSelected")),
        CommandState::new()
            .title(label(PickerAction::ExportSelected, asset).into_owned())
            .enabled(policy.supports_export_selected() && !menu.export_items.is_empty()),
    ));
    if panel == "patterns" {
        states.push((
            CommandRef::new(command_id(panel, "exportAll")),
            CommandState::new()
                .title(label(PickerAction::ExportAll, asset).into_owned())
                .enabled(!cfg!(target_arch = "wasm32") && !app.session.patterns.items.is_empty()),
        ));
    }
    states
}

fn with_states(app: &PhotocraftApp, panel: &str, base: Option<std::sync::Arc<SourceStates>>) -> std::sync::Arc<SourceStates> {
    let mut states = base.map_or_else(Vec::new, |states| (*states).clone());
    if panel == "swatches" {
        for (command, state) in &mut states {
            if command.id == "swatches.export_act" {
                *state = state.clone().title(tl!("Export Swatches as Color Table…"));
            }
        }
    }
    if panel == "gradients" {
        states.retain(|(command, _)| command.id != "gradient.presets.exportGrd");
    }
    states.extend(common_states(app, panel));
    std::sync::Arc::new(states)
}

fn run(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(rest) = command.id.strip_prefix("pickerPanel.") else { return false };
    let Some((panel, action)) = rest.split_once('.') else { return false };
    if crate::pickers::kind::PickerKind::from_panel(panel).is_none() {
        return false;
    }
    if panel == "brushes" {
        let selection = crate::pickers::adapters::brush_engine_adapter::active_brush_selection(&app.ui.asset_browser_ui, panel).unwrap_or_default();
        let menu = SelectionMenuModel::new(PickerAsset::Brush, &selection);
        match action {
            "newPreset" => {
                let destination = crate::pickers::adapters::brush_engine_adapter::new_preset_destination(
                    &app.session.tools.presets,
                    &mut app.ui.asset_browser_ui,
                    panel,
                    Some(&selection),
                );
                crate::brush_preset_dialog::open_at_panel(app, panel, None, Some(destination));
                ctx.request_repaint();
                return true;
            }
            "newGroup" => {
                crate::pickers::browser::popup_dialogs::request_new_group(ctx, panel);
                ctx.request_repaint();
                return true;
            }
            "renameSelection" => {
                if let Some(rename) = menu.rename_action {
                    crate::pickers::browser::popup_dialogs::request_rename_selection(ctx, panel, rename);
                }
                ctx.request_repaint();
                return true;
            }
            "deleteSelection" => {
                crate::pickers::browser::popup_dialogs::request_delete_selection(ctx, panel, menu.delete.actions);
                ctx.request_repaint();
                return true;
            }
            "appendDefault" => {
                crate::pickers::adapters::brush_engine_adapter::append_default_brush_library(app, panel);
                ctx.request_repaint();
                return true;
            }
            "import" => {
                if let Err(error) = crate::preset_files_ui::import_brushes(app) {
                    if error != crate::file_dialog::CANCELLED {
                        app.ui.status = error;
                        app.ui.status_error = true;
                    }
                }
                ctx.request_repaint();
                return true;
            }
            "exportSelected" => {
                if let Err(error) = crate::brush_panel::export_selected_brushes(app, &menu.export_items)
                    && error != crate::file_dialog::CANCELLED
                {
                    app.ui.status = error;
                    app.ui.status_error = true;
                }
                ctx.request_repaint();
                return true;
            }
            "showName" | "showStroke" | "showTip" => {
                let view = &mut app.ui.asset_browser_ui.brush_picker;
                match action {
                    "showName" => view.show_name = !view.show_name,
                    "showStroke" => view.show_stroke = !view.show_stroke,
                    _ => view.show_tip = !view.show_tip,
                }
                if !view.show_name && !view.show_stroke && !view.show_tip {
                    view.show_tip = true;
                }
                ctx.request_repaint();
                return true;
            }
            _ => {}
        }
    }
    if action == "appendDefault" && panel == "gradients" {
        crate::panels::preset_browser::request_append_default_gradients(app);
        return true;
    }
    if panel == "gradients" && action == "import" {
        crate::preset_files_ui::import_gradients_dialog(app);
        return true;
    }
    if panel != "gradients"
        && matches!(action, "newPreset" | "newGroup" | "renameSelection" | "deleteSelection" | "appendDefault" | "import" | "exportSelected" | "exportAll")
    {
        let Some(kind) = crate::pickers::kind::PickerKind::from_panel(panel) else { return false };
        let Some(adapter) = GenericBrowserAdapter::for_kind(kind) else { return false };
        let asset = PickerAsset::from_kind(kind);
        let selection = app.ui.asset_browser_ui.browser_selection_snapshot.get(panel).cloned().unwrap_or_default();
        let menu = SelectionMenuModel::new(asset, &selection);
        match action {
            "newPreset" if panel == "styles" => crate::pickers::adapters::styles::request_new_style_dialog(ctx),
            "newPreset" => return true, // Patterns deliberately expose this entry disabled.
            "newGroup" => crate::pickers::browser::popup_dialogs::request_new_group(ctx, panel),
            "renameSelection" => {
                if let Some(rename) = menu.rename_action {
                    crate::pickers::browser::popup_dialogs::request_rename_selection(ctx, panel, rename);
                }
            }
            "deleteSelection" => crate::pickers::browser::popup_dialogs::request_delete_selection(ctx, panel, menu.delete.actions),
            "appendDefault" => {
                let command = format!("{}.reset", adapter.command_prefix());
                let _ = crate::pickers::browser::browser_actions::run(app, &command, serde_json::json!({"append":true}));
            }
            "import" if panel == "patterns" => crate::preset_files_ui::import_patterns_dialog(app),
            "import" if panel == "styles" => crate::preset_files_ui::import_styles_dialog(app),
            "import" if panel == "shapes" => crate::preset_files_ui::import_shapes_dialog(app),
            "import" => return true,
            "exportSelected" if panel == "patterns" => crate::pickers::adapters::patterns::export_selected_patterns_dialog(app, &menu.export_items),
            "exportSelected" if panel == "swatches" => crate::pickers::adapters::swatches::export_selected_dialog(app, &menu.export_items),
            "exportSelected" if panel == "styles" => crate::preset_files_ui::export_styles_dialog(app, Some(menu.export_items)),
            "exportSelected" => return true,
            "exportAll" if panel == "patterns" => crate::pickers::adapters::patterns::export_patterns_dialog(app),
            "exportAll" => return true,
            _ => return false,
        }
        ctx.request_repaint();
        return true;
    }
    let state = &mut app.ui.asset_browser_ui;
    match action {
        "newPreset" if panel == "gradients" => crate::pickers::adapters::gradients::request_new_gradient_preset(ctx),
        "newGroup" if panel == "gradients" => crate::pickers::browser::popup_dialogs::request_new_group(ctx, panel),
        "renameSelection" if panel == "gradients" => {
            let selection = state.browser_selection_snapshot.get(panel).cloned().unwrap_or_default();
            if let Some(action) = SelectionMenuModel::new(PickerAsset::Gradient, &selection).rename_action {
                crate::pickers::browser::popup_dialogs::request_rename_selection(ctx, panel, action);
            }
        }
        "deleteSelection" if panel == "gradients" => {
            let selection = state.browser_selection_snapshot.get(panel).cloned().unwrap_or_default();
            let menu = SelectionMenuModel::new(PickerAsset::Gradient, &selection);
            crate::pickers::browser::popup_dialogs::request_delete_selection(ctx, panel, menu.delete.actions);
        }
        "wrapList" => {
            let value = state.wrap_list.get(panel).copied().unwrap_or(true);
            state.wrap_list.insert(panel.to_owned(), !value);
        }
        "searchVisible" => {
            let value = state.search_visible.get(panel).copied().unwrap_or(true);
            state.search_visible.insert(panel.to_owned(), !value);
            if value {
                state.search.remove(panel);
            }
        }
        "recentsVisible" => {
            if panel == "brushes" {
                app.ui.brush_picker_state.recent_row = !app.ui.brush_picker_state.recent_row;
            } else {
                let value = state.recents_visible(panel);
                state.recents_visible.insert(panel.to_owned(), !value);
            }
        }
        display if display.starts_with("display.") => {
            let Some(mode) = display.strip_prefix("display.").and_then(parse_mode) else { return false };
            if !display_modes(panel).contains(&mode) {
                return false;
            }
            state.display_modes.insert(panel.to_owned(), mode);
        }
        _ => return false,
    }
    ctx.request_repaint();
    true
}

fn parse_mode(key: &str) -> Option<PickerDisplayMode> {
    Some(match key {
        "textOnly" => PickerDisplayMode::TextOnly,
        "tinyThumbnail" => PickerDisplayMode::TinyThumbnail,
        "smallThumbnail" => PickerDisplayMode::SmallThumbnail,
        "largeThumbnail" => PickerDisplayMode::LargeThumbnail,
        "smallList" => PickerDisplayMode::SmallList,
        "largeList" => PickerDisplayMode::LargeList,
        _ => return None,
    })
}

macro_rules! panel_hooks {
    ($panel:literal, $rows:expr, $states:expr, $run:expr, $rows_fn:ident, $states_fn:ident, $run_fn:ident) => {
        pub(crate) fn $rows_fn(app: &PhotocraftApp) -> Vec<PanelRow> {
            rows($panel, ($rows)(app))
        }
        pub(crate) fn $states_fn(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<SourceStates> {
            let base = ($states)(app, name);
            with_states(app, $panel, Some(base))
        }
        pub(crate) fn $run_fn(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
            run(app, ctx, command) || ($run)(app, ctx, command)
        }
    };
}

fn no_rows(_: &PhotocraftApp) -> Vec<PanelRow> {
    Vec::new()
}

fn no_states(_: &PhotocraftApp, _: &'static str) -> std::sync::Arc<SourceStates> {
    std::sync::Arc::new(Vec::new())
}

fn no_run(_: &mut PhotocraftApp, _: &egui::Context, _: &CommandRef) -> bool {
    false
}

panel_hooks!(
    "swatches",
    super::swatches_ui::panel_rows,
    super::swatches_ui::source_states,
    super::swatches_ui::run_fired,
    swatches_rows,
    swatches_states,
    swatches_run
);
panel_hooks!(
    "gradients",
    super::preset_browser::gradient_export::panel_rows,
    super::preset_browser::gradient_export::source_states,
    super::preset_browser::gradient_export::run_fired,
    gradients_rows,
    gradients_states,
    gradients_run
);
panel_hooks!("styles", no_rows, no_states, no_run, styles_rows, styles_states, styles_run);
panel_hooks!("patterns", no_rows, no_states, no_run, patterns_rows, patterns_states, patterns_run);
panel_hooks!("shapes", no_rows, no_states, no_run, shapes_rows, shapes_states, shapes_run);
pub(crate) fn brushes_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    let _ = app;
    rows("brushes", Vec::new())
}

pub(crate) fn brushes_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<SourceStates> {
    let selection = crate::pickers::adapters::brush_engine_adapter::active_brush_selection(&app.ui.asset_browser_ui, "brushes").unwrap_or_default();
    let menu = SelectionMenuModel::new(PickerAsset::Brush, &selection);
    let view = &app.ui.asset_browser_ui.brush_picker;
    let mut base = vec![
        (CommandRef::new(command_id("brushes", "newPreset")), CommandState::new().title(label(PickerAction::NewPreset, PickerAsset::Brush).into_owned())),
        (CommandRef::new(command_id("brushes", "newGroup")), CommandState::new().title(label(PickerAction::NewGroup, PickerAsset::Brush).into_owned())),
        (CommandRef::new(command_id("brushes", "showName")), CommandState::new().title(tl!("Brush Name")).checked(view.show_name)),
        (CommandRef::new(command_id("brushes", "showStroke")), CommandState::new().title(tl!("Brush Stroke")).checked(view.show_stroke)),
        (CommandRef::new(command_id("brushes", "showTip")), CommandState::new().title(tl!("Brush Tip")).checked(view.show_tip)),
        (CommandRef::new(command_id("brushes", "renameSelection")), CommandState::new().title(menu.rename_label).enabled(menu.rename_action.is_some())),
        (CommandRef::new(command_id("brushes", "deleteSelection")), CommandState::new().title(menu.delete.label).enabled(menu.delete.enabled)),
        (
            CommandRef::new(command_id("brushes", "appendDefault")),
            CommandState::new().title(label(PickerAction::AppendDefault, PickerAsset::Brush).into_owned()),
        ),
        (CommandRef::new(command_id("brushes", "import")), CommandState::new().title(label(PickerAction::Import, PickerAsset::Brush).into_owned())),
        (
            CommandRef::new(command_id("brushes", "exportSelected")),
            CommandState::new().title(label(PickerAction::ExportSelected, PickerAsset::Brush).into_owned()).enabled(!menu.export_items.is_empty()),
        ),
    ];
    base.extend(common_states(app, "brushes"));
    let _ = name;
    std::sync::Arc::new(base)
}

pub(crate) fn brushes_run(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    run(app, ctx, command)
}

#[cfg(all(test, feature = "picker-tests"))]
mod tests {
    use super::{brushes_rows, gradients_rows};
    use crate::PhotocraftApp;
    use craft::ui::menu::PanelRow;

    #[test]
    fn gradient_panel_menu_keeps_the_feature_branch_order_and_sections() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let rows = gradients_rows(&app);
        let actual: Vec<String> = rows
            .iter()
            .map(|row| match row {
                PanelRow::Command(command) => command.id.to_string(),
                PanelRow::Separator => "|".to_owned(),
                other => panic!("unexpected gradient panel menu row: {other:?}"),
            })
            .collect();
        assert_eq!(
            actual,
            [
                "pickerPanel.gradients.newPreset",
                "pickerPanel.gradients.newGroup",
                "|",
                "pickerPanel.gradients.renameSelection",
                "pickerPanel.gradients.deleteSelection",
                "|",
                "pickerPanel.gradients.display.textOnly",
                "pickerPanel.gradients.display.smallThumbnail",
                "pickerPanel.gradients.display.largeThumbnail",
                "pickerPanel.gradients.display.smallList",
                "pickerPanel.gradients.display.largeList",
                "|",
                "pickerPanel.gradients.wrapList",
                "|",
                "pickerPanel.gradients.searchVisible",
                "pickerPanel.gradients.recentsVisible",
                "|",
                "pickerPanel.gradients.appendDefault",
                "pickerPanel.gradients.import",
                "gradient.presets.exportGrd",
            ]
        );
    }

    #[test]
    fn brush_panel_menu_omits_display_modes_and_orders_card_options_after_selection_actions() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let rows = brushes_rows(&app);
        let actual: Vec<String> = rows
            .iter()
            .map(|row| match row {
                PanelRow::Command(command) => command.id.to_string(),
                PanelRow::Separator => "|".to_owned(),
                other => panic!("unexpected brush panel menu row: {other:?}"),
            })
            .collect();
        assert_eq!(
            actual,
            [
                "pickerPanel.brushes.newPreset",
                "pickerPanel.brushes.newGroup",
                "|",
                "pickerPanel.brushes.renameSelection",
                "pickerPanel.brushes.deleteSelection",
                "|",
                "pickerPanel.brushes.showName",
                "pickerPanel.brushes.showStroke",
                "pickerPanel.brushes.showTip",
                "|",
                "pickerPanel.brushes.searchVisible",
                "pickerPanel.brushes.recentsVisible",
                "|",
                "pickerPanel.brushes.appendDefault",
                "pickerPanel.brushes.import",
                "pickerPanel.brushes.exportSelected",
            ]
        );
    }
}
