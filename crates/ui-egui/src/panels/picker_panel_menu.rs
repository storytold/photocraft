//! Shared, command-backed rows for asset-picker panel menus.
//!
//! The dock owns the popup and appends its Float/Close/Close Tab Group rows. Picker controls are
//! ordinary panel commands, so they render in that popup rather than opening a second popup from
//! the panel body. Dialog-backed asset actions are deliberately not included in this migration.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};

use crate::PhotocraftApp;
use crate::app::framework::SourceStates;
use crate::pickers::browser::context_menu::SelectionMenuModel;
use crate::pickers::browser::labels::{PickerAction, PickerAsset, label};
use crate::pickers::state::PickerDisplayMode;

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
    let mut rows = Vec::new();
    if panel == "gradients" {
        rows.extend([
            PanelRow::Command(CommandRef::new(command_id(panel, "newPreset"))),
            PanelRow::Command(CommandRef::new(command_id(panel, "newGroup"))),
            PanelRow::Command(CommandRef::new(command_id(panel, "renameSelection"))),
            PanelRow::Command(CommandRef::new(command_id(panel, "deleteSelection"))),
            PanelRow::Separator,
        ]);
    }
    rows.extend(display_modes(panel).into_iter().map(|mode| PanelRow::Command(CommandRef::new(command_id(panel, &format!("display.{}", mode_key(mode)))))));
    rows.push(PanelRow::Separator);
    rows.extend([
        PanelRow::Command(CommandRef::new(command_id(panel, "wrapList"))),
        PanelRow::Command(CommandRef::new(command_id(panel, "searchVisible"))),
        PanelRow::Command(CommandRef::new(command_id(panel, "recentsVisible"))),
    ]);
    if !domain_rows.is_empty() {
        rows.push(PanelRow::Separator);
        if panel == "gradients" {
            rows.extend([
                PanelRow::Command(CommandRef::new(command_id(panel, "appendDefault"))),
                PanelRow::Command(CommandRef::new(command_id(panel, "import"))),
            ]);
        }
        rows.append(&mut domain_rows);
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
    let recents = state.recents_visible(panel);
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
    }
    states
}

fn with_states(app: &PhotocraftApp, panel: &str, base: Option<std::sync::Arc<SourceStates>>) -> std::sync::Arc<SourceStates> {
    let mut states = base.map_or_else(Vec::new, |states| (*states).clone());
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
    if panel == "gradients" && action == "appendDefault" {
        crate::panels::preset_browser::request_append_default_gradients(app);
        return true;
    }
    if panel == "gradients" && action == "import" {
        crate::preset_files_ui::import_gradients_dialog(app);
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
            let value = state.recents_visible(panel);
            state.recents_visible.insert(panel.to_owned(), !value);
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
panel_hooks!(
    "styles",
    super::preset_browser::styles_rows,
    super::preset_browser::styles_source_states,
    super::preset_browser::styles_run,
    styles_rows,
    styles_states,
    styles_run
);
panel_hooks!("patterns", no_rows, no_states, no_run, patterns_rows, patterns_states, patterns_run);
panel_hooks!("shapes", no_rows, no_states, no_run, shapes_rows, shapes_states, shapes_run);
panel_hooks!("brushes", no_rows, super::brush_panel::export::source_states, super::brush_panel::export::run_fired, brushes_rows, brushes_states, brushes_run);

#[cfg(all(test, feature = "picker-tests"))]
mod tests {
    use super::gradients_rows;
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
                "pickerPanel.gradients.searchVisible",
                "pickerPanel.gradients.recentsVisible",
                "|",
                "pickerPanel.gradients.appendDefault",
                "pickerPanel.gradients.import",
                "gradient.presets.exportGrd",
            ]
        );
    }
}
