//! The brush picker adapter: the shared browser rows and brush-specific menu/actions. The canvas
//! picker host retains merge-2's BrushPresetPicker head and tool-aware recents strip.

use egui::Response;
use photocraft_engine::paint::BrushPreset;

use super::brushes::{self, Action};
use crate::PhotocraftApp;

#[derive(Debug)]
pub enum Pick {
    List(Box<Action>),
    OpenMenu(Response),
    NewPreset,
}

/// Apply the actions emitted by the shared browser and its brush-specific controls.
pub fn apply(app: &mut PhotocraftApp, picks: Vec<Pick>) {
    for pick in picks {
        match pick {
            Pick::List(action) => brushes::apply(app, vec![*action]),
            Pick::OpenMenu(response) => {
                egui::Popup::menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                    let selection = super::brush_engine_adapter::active_brush_selection(&app.ui.asset_browser_ui, "brushes").unwrap_or_default();
                    let menu = crate::pickers::browser::context_menu::SelectionMenuModel::new(crate::pickers::browser::labels::PickerAsset::Brush, &selection);
                    let run_panel = |app: &mut PhotocraftApp, ui: &egui::Ui, action: &str| {
                        crate::panels::picker_panel_menu::brushes_run(app, ui.ctx(), &craft::keymap::CommandRef::new(format!("pickerPanel.brushes.{action}")));
                    };
                    if ui.button(tl!("New Brush Preset…")).clicked() {
                        run_panel(app, ui, "newPreset");
                    }
                    if ui.button(tl!("New Brush Group…")).clicked() {
                        run_panel(app, ui, "newGroup");
                    }
                    if ui.add_enabled(menu.rename_action.is_some(), egui::Button::new(menu.rename_label.clone())).clicked() {
                        run_panel(app, ui, "renameSelection");
                    }
                    if ui.add_enabled(menu.delete.enabled, egui::Button::new(menu.delete.label.clone())).clicked() {
                        run_panel(app, ui, "deleteSelection");
                    }
                    ui.separator();
                    let view = &mut app.ui.asset_browser_ui.brush_picker;
                    ui.checkbox(&mut view.show_name, tl!("Brush Name"));
                    ui.checkbox(&mut view.show_stroke, tl!("Brush Stroke"));
                    ui.checkbox(&mut view.show_tip, tl!("Brush Tip"));
                    if !view.show_name && !view.show_stroke && !view.show_tip {
                        view.show_tip = true;
                    }
                    let mut search = app.ui.asset_browser_ui.search_visible.get("brushes").copied().unwrap_or(true);
                    if ui.checkbox(&mut search, tl!("Show Search Bar")).changed() {
                        run_panel(app, ui, "searchVisible");
                    }
                    ui.checkbox(&mut app.ui.brush_picker_state.recent_row, tl!("Show Recent Brushes"));
                    ui.separator();
                    if ui.button(tl!("Append Default Brushes…")).clicked() {
                        run_panel(app, ui, "appendDefault");
                    }
                    if ui.button(tl!("Import Brushes…")).clicked() {
                        run_panel(app, ui, "import");
                    }
                    if ui.add_enabled(!menu.export_items.is_empty(), egui::Button::new(tl!("Export Selected Brushes…"))).clicked() {
                        run_panel(app, ui, "exportSelected");
                    }
                });
            }
            Pick::NewPreset => {
                let selection = super::brush_engine_adapter::active_brush_selection(&app.ui.asset_browser_ui, "brushes");
                let destination = super::brush_engine_adapter::new_preset_destination(
                    &app.session.tools.presets,
                    &mut app.ui.asset_browser_ui,
                    "brushes",
                    selection.as_ref(),
                );
                crate::brush_preset_dialog::open_at(app, None, Some(destination));
            }
        }
    }
}

/// Draw the shared brush browser without its generic recents strip. The canvas picker supplies
/// merge-2's tool-aware recent-brush row above it instead.
pub(crate) fn browser_rows(
    ui: &mut egui::Ui,
    presets: &[BrushPreset],
    current: Option<&str>,
    preset_ui: &mut crate::pickers::state::PresetUi,
    max_height: f32,
) -> Vec<Pick> {
    let previous_recents = preset_ui.recents_visible.insert("brushes".into(), false);
    let actions = brushes::picker_browser_with_shell(
        ui,
        presets,
        current,
        preset_ui,
        crate::pickers::shell::ShellOptions { max_total_height: Some(max_height), ..Default::default() },
    );
    if let Some(previous) = previous_recents {
        preset_ui.recents_visible.insert("brushes".into(), previous);
    } else {
        preset_ui.recents_visible.remove("brushes");
    }
    let activated = ui.ctx().input(|input| input.pointer.button_double_clicked(egui::PointerButton::Primary));
    actions
        .into_iter()
        .map(|action| {
            Pick::List(Box::new(match action {
                Action::Select(key) if activated => Action::Choose(key),
                action => action,
            }))
        })
        .collect()
}
