//! Shared layout for preset pickers, independent of the asset-specific browser and commands.

use crate::pickers::browser::asset_browser::{BrowserAction, BrowserAdapter, browser};
use crate::pickers::footer::FooterOptions;
use crate::pickers::state::PresetUi;

const FOOTER_GUESS: f32 = 32.0;
type UiCallback<'a> = &'a mut dyn FnMut(&mut egui::Ui);

/// Creation UI selected by the panel adapter. The shared shell only presents workflows that are
/// genuinely generic; adapters retain ownership of domain-specific creation flows.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum CreationWorkflow {
    NamedPreset,
    #[default]
    AdapterOwned,
}
/// Controls for the standard asset-browser shell. The standard footer belongs only to this
/// contract because this shell owns the browser viewport and translates footer actions.
#[derive(Default)]
pub(crate) struct ShellOptions<'a> {
    /// Optional consumer-owned header content above the shared picker controls.
    pub(crate) header: Option<UiCallback<'a>>,
    /// Optional search control; the consumer owns its query state and filtering.
    pub(crate) search: Option<UiCallback<'a>>,
    /// Standard shared footer controls, when the picker needs them.
    pub(crate) footer: Option<FooterOptions<'a>>,
    /// Consumer footer content for controls such as a card-scale slider.
    pub(crate) custom_footer: Option<StatefulCustomFooter<'a>>,
    /// Total height reserved for the shell, including its controls and footer.
    pub(crate) max_total_height: Option<f32>,
    /// How the panel handles a New action emitted by the browser or footer.
    pub(crate) creation_workflow: CreationWorkflow,
}

pub(crate) type StatefulCustomFooter<'a> = (&'a mut dyn FnMut(&mut egui::Ui, &mut PresetUi) -> Vec<BrowserAction>, f32);

pub(crate) type CustomFooter<'a> = (UiCallback<'a>, f32);

/// Controls for a consumer-owned browser renderer. Its footer is a renderer plus an explicit
/// height reservation; it does not expose standard-browser options that this shell cannot honor.
#[derive(Default)]
pub(crate) struct CustomShellOptions<'a> {
    /// Optional consumer-owned header content above the shared picker controls.
    pub(crate) header: Option<UiCallback<'a>>,
    /// Optional search control; the consumer owns its query state and filtering.
    pub(crate) search: Option<UiCallback<'a>>,
    /// Consumer-owned footer renderer plus the height it reserves in the browser viewport.
    pub(crate) footer: Option<CustomFooter<'a>>,
    /// Total height budget for controls, browser and footer. When set, the shell subtracts its
    /// measured controls and footer before allocating the browser viewport.
    pub(crate) max_total_height: Option<f32>,
}

/// Compose the standard controls, generic browser viewport, and optional standard footer.
pub(crate) fn picker_shell(ui: &mut egui::Ui, st: &mut PresetUi, adapter: &mut BrowserAdapter<'_>, mut shell: ShellOptions<'_>) -> Vec<BrowserAction> {
    let panel = adapter.panel.to_string();
    let shell_top = ui.cursor().min.y;
    shell_controls(ui, &mut shell);
    crate::pickers::search::show_search_bar(ui, st, &panel);

    let mut events = if st.recents_visible(&panel) {
        let recent_options = crate::pickers::recents_bar::Options::for_panel(&panel);
        crate::pickers::recents_bar::show(ui, st, adapter, recent_options)
    } else {
        Vec::new()
    };

    let footer_id = egui::Id::unique(("preset-footer", panel.as_str()));
    let custom_footer_h = shell.custom_footer.as_ref().map_or(0.0, |(_, height)| *height + 4.0);
    let standard_footer_h = shell.footer.as_ref().map_or(0.0, |_| ui.data(|d| d.get_temp::<f32>(footer_id)).unwrap_or(FOOTER_GUESS));
    let footer_h = standard_footer_h + custom_footer_h;
    // Do not let a consumer's legacy thumbnail-grid cap leave unused space below a short control
    // row; the browser itself scrolls within the viewport reserved by the shell.
    let allocated_h = shell.max_total_height.map_or((ui.available_height() - footer_h).max(0.0), |height| {
        (height - (ui.cursor().min.y - shell_top) - footer_h).max(0.0).min((ui.available_height() - footer_h).max(0.0))
    });
    // Give the browser an explicit child rectangle. Besides making the shell's height budget a
    // real clip (rather than an advisory ScrollArea maximum), this keeps its layout origin stable
    // for consumers embedded in a docked panel or a floating egui Area.
    let browser_size = egui::vec2(ui.max_rect().width(), allocated_h);
    let (browser_rect, _) = ui.allocate_exact_size(browser_size, egui::Sense::hover());
    let mut browser_ui = ui.new_child(egui::UiBuilder::new().max_rect(browser_rect).layout(egui::Layout::top_down(egui::Align::Min)));
    browser_ui.set_min_size(browser_size);
    browser_ui.set_max_size(browser_size);
    browser_ui.set_clip_rect(browser_ui.clip_rect().intersect(browser_rect));
    events.extend(browser(&mut browser_ui, st, adapter, allocated_h));
    for event in &events {
        if let BrowserAction::SelectItem { group, group_path, key } = event {
            st.record_recent_item(&panel, group, group_path, key);
        }
    }

    if let Some(footer) = shell.footer {
        let footer_top = ui.min_rect().bottom();
        ui.add_space(4.0);
        let footer_actions = crate::pickers::footer::draw(ui, st, &panel, footer);
        for action in footer_actions {
            match action {
                crate::pickers::footer::FooterAction::DeleteItem { group, group_path, key } => {
                    events.push(BrowserAction::DeleteItem { group, group_path, key })
                }
                crate::pickers::footer::FooterAction::DeleteSelection => {
                    let selected =
                        st.browser_selection_snapshot.get(&panel).map(crate::pickers::browser::selection_operations::delete_selection).unwrap_or_default();
                    if selected.is_empty() {
                        if let (Some(key), Some(group), Some(group_path)) =
                            (st.selected.get(&panel).cloned(), st.selected_group.get(&panel).cloned(), st.selected_group_path.get(&panel).cloned())
                        {
                            events.push(BrowserAction::DeleteItem { group, group_path, key });
                        }
                    } else {
                        events.extend(selected);
                    }
                }
                crate::pickers::footer::FooterAction::New => events.push(BrowserAction::New),
                crate::pickers::footer::FooterAction::NewGroup => events.push(BrowserAction::NewGroup),
            }
        }
        let measured = ui.min_rect().bottom() - footer_top;
        if measured.is_finite() && (measured - footer_h).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(footer_id, measured));
            ui.ctx().request_repaint();
        }
    }
    if let Some((footer, _)) = shell.custom_footer {
        ui.add_space(4.0);
        events.extend(footer(ui, st));
    }
    match shell.creation_workflow {
        CreationWorkflow::NamedPreset => crate::pickers::browser::popup_dialogs::show_new_preset_dialog(ui, &panel, &mut events),
        CreationWorkflow::AdapterOwned => {}
    }
    crate::pickers::browser::popup_dialogs::show_new_group_dialog(ui, &panel, adapter.groups, &mut events);
    let tiny_thumbnail_border =
        st.display_mode(&panel) == crate::pickers::state::PickerDisplayMode::TinyThumbnail && adapter.capabilities.tiny_thumbnail_border;
    crate::pickers::browser::popup_dialogs::show_rename_selection_dialog(ui, &panel, adapter.groups, &mut events, adapter.paint_item, tiny_thumbnail_border);
    let events = crate::pickers::browser::popup_dialogs::confirm_deletions(ui, &panel, adapter.groups, events);
    crate::pickers::browser::popup_dialogs::show_picker_error_dialog(ui, st, &panel);
    events
}

/// Shared shell layout for consumers with a specialised browser renderer.
pub(crate) fn picker_shell_custom<R>(
    ui: &mut egui::Ui,
    max_h: f32,
    mut shell: CustomShellOptions<'_>,
    draw_browser: impl FnOnce(&mut egui::Ui, f32) -> R,
) -> R {
    let controls_top = ui.cursor().min.y;
    shell_controls_custom(ui, &mut shell);
    let controls_h = (ui.cursor().min.y - controls_top).max(0.0);
    let footer_h = shell.footer.as_ref().map_or(0.0, |(_, h)| *h + 4.0);
    let browser_budget = shell.max_total_height.map_or(max_h, |total_h| (total_h - controls_h - footer_h).max(0.0));
    let allocated_h = browser_budget.min((ui.available_height() - footer_h).max(0.0));
    // Give the renderer a child whose allocated rectangle is the browser viewport. Passing a
    // height alone is advisory: a renderer that asks for more can otherwise grow the picker past
    // its window and push the footer out of the shell.
    let browser_size = egui::vec2(ui.max_rect().width(), allocated_h);
    let (browser_rect, _) = ui.allocate_exact_size(browser_size, egui::Sense::hover());
    let mut browser_ui = ui.new_child(egui::UiBuilder::new().max_rect(browser_rect).layout(egui::Layout::top_down(egui::Align::Min)));
    browser_ui.set_min_size(browser_size);
    browser_ui.set_max_size(browser_size);
    browser_ui.set_clip_rect(browser_ui.clip_rect().intersect(browser_rect));
    let result = draw_browser(&mut browser_ui, allocated_h);
    if let Some((footer, _)) = shell.footer {
        ui.add_space(4.0);
        footer(ui);
    }
    result
}

fn shell_controls(ui: &mut egui::Ui, shell: &mut ShellOptions<'_>) {
    if let Some(header) = shell.header.as_deref_mut() {
        ui.horizontal(|ui| header(ui));
    }
    if let Some(search) = shell.search.as_deref_mut() {
        search(ui);
    }
}

fn shell_controls_custom(ui: &mut egui::Ui, shell: &mut CustomShellOptions<'_>) {
    if let Some(header) = shell.header.as_deref_mut() {
        ui.horizontal(|ui| header(ui));
    }
    if let Some(search) = shell.search.as_deref_mut() {
        search(ui);
    }
}
