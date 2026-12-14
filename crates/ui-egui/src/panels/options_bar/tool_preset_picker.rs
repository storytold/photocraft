//! The tool preset picker (#16796): a click on the options bar's tool icon opens a popover under it that lists the
//! tool presets, the same rows as Window › Tool Presets. A click on a row applies the preset and keeps the picker open;
//! a double click applies it and closes the picker; a click below the rows clears the picker's selection without
//! applying anything (#19788). Current Tool Only is the Tool Presets panel's own setting. Beside the list, the gear
//! button opens the Tool Presets panel menu's rows without the dock's Close rows (#16797), and the New button stores
//! the current tool's options as a new preset, as the panel's New does (#16796). Neither button has a tooltip of its
//! own but New's `Create new tool preset`; picking a gear row keeps the picker open.
//!
//! The view only draws and reports [`PickerEvent`]s; the options bar applies them through the panel's paths
//! (`tool.presets.select`, and the panel menu's own commands for the gear and New).

use craft::behavior::overlay::{Align, Side};
use craft::behavior::{ColumnWidth, IconId, Selection, SelectionChange};
use craft::keymap::CommandRef;
use craft::ui::buttons::IconButton;
use craft::ui::choice::Checkbox;
use craft::ui::contract::overlay::{Anchor, Place};
use craft::ui::contract::{Bind, Entry, MemoProps, Props as _, Show as _, ShowContainer as _, Trigger, clicked};
use craft::ui::layout::{CellAlign, GridFit};
use craft::ui::layout_components::{Grid, Stack};
use craft::ui::menu::Menu;
use craft::ui::patterns::presets::{PresetBrowser, PresetEvent, PresetFns, PresetRowMenu, PresetSource, PresetState, PresetView};
use craft::ui::popover::Popover;
use craft::ui::runtime::access::PopupKind;
use craft::ui::runtime::overlay::CloseReason;

use crate::PhotocraftApp;
use crate::panels::preset_browser::{PresetKey, ToolPresetsCommand, tool_preset_rows, tool_presets_menu_entries, tool_presets_run};
use crate::panels::preset_panels::{current_tool_only, remember_current_tool_only, tool_presets};

/// The rows the list shows before it scrolls; the list is always this tall, so a tool with fewer presets leaves
/// empty room below its rows to click (#19788).
const ROWS: u16 = 6;

/// The list, then the gear and New buttons; each takes its own width, so the picker stays as wide as its list.
const COLUMNS: [ColumnWidth; 2] = [ColumnWidth::Content, ColumnWidth::Content];

/// What the picker shows: whether it is open, the presets it lists and the Tool Presets panel's settings.
#[derive(Clone, Debug, PartialEq, MemoProps)]
pub(super) struct PickerProps {
    /// The picker is open.
    open: bool,
    /// Current Tool Only, shared with the Tool Presets panel.
    only: bool,
    /// The presets listed, as (name, tool name).
    presets: Vec<(String, String)>,
    /// The selected tool preset, which the list highlights.
    selected: Option<String>,
    /// The gear menu's rows: the Tool Presets panel menu's, with its enabled and checked states (#16797).
    gear: Vec<Entry<ToolPresetsCommand>>,
}

impl PickerProps {
    /// Whether the picker is open.
    pub(super) fn open(&self) -> bool {
        self.open
    }

    /// The picker's inputs from `app`.
    pub(super) fn of(app: &PhotocraftApp) -> Self {
        PickerProps {
            open: app.ui.tool_preset_picker,
            only: current_tool_only(app),
            presets: if app.ui.tool_preset_picker { tool_presets::listed(app) } else { Vec::new() },
            selected: app.ui.presets_ui.selected.get("toolPresets").cloned(),
            gear: if app.ui.tool_preset_picker { tool_presets_menu_entries(app) } else { Vec::new() },
        }
    }
}

/// What a run of the picker reports, in order.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum PickerEvent {
    /// The picker opened (`true`) or closed (`false`).
    Open(bool),
    /// A row was picked: apply the preset of this name.
    Apply(String),
    /// The list's empty part was clicked: clear the picker's selected preset, applying nothing (#19788).
    Deselect,
    /// Current Tool Only was turned on or off.
    CurrentToolOnly(bool),
    /// A row of the gear menu, or the New button (`ToolPresetsCommand::New`), was picked: run it as the Tool Presets
    /// panel menu does.
    Command(ToolPresetsCommand),
}

/// Shows the picker hanging from `opener`, the tool icon, and returns what the user did. A click on the opener opens
/// and closes it.
pub(super) fn show(ui: &mut egui::Ui, opener: &egui::Response, props: &PickerProps) -> Vec<PickerEvent> {
    let mut events = Vec::new();
    let mut open = props.open;
    if clicked(opener) {
        open = !open;
    }
    if open && !props.open {
        // The props list no presets while the picker is closed: report the opening and draw it once they are listed.
        craft::ui::runtime::frame::request_repaint(ui.ctx());
    } else if open {
        let mut only = props.only;
        let source = PresetSource::new(props.presets.as_slice(), PresetFns::new(tool_preset_rows));
        // The list's view state (its open groups, search and zoom) lives with the opener for the session.
        let key = opener.id.with("tool-preset-picker");
        let mut state: PresetState<PresetKey> = ui.ctx().data(|d| d.get_temp(key)).unwrap_or_default();
        let shown = Popover::new(tl!("Tool Preset Picker").to_owned(), Bind::bound(&mut open))
            .opened_by(opener)
            .collection_body()
            .overlay(|overlay| overlay.place(Place::anchored(Anchor::Response, Side::Below, Align::Start)))
            .show(ui, |ui, body| {
                let mut command = None;
                let picked = Stack::new()
                    .show(ui, |ui, _| {
                        let mut listed = None;
                        let _ = Grid::new(&COLUMNS).fit(GridFit::Fixed).cells(CellAlign::Top).show(ui, |ui, _| {
                            if props.presets.is_empty() {
                                // The browser draws a notice instead of the list when nothing is listed, and the notice
                                // ignores `min_rows`: keep the six-row room below it to click.
                                ui.set_min_height(f32::from(ROWS) * ui.spacing().interact_size.y);
                            }
                            let mut browser = PresetBrowser::new(tl!("Tool Presets").to_owned(), Bind::bound(&mut state), &source)
                                .view_lock(PresetView::List)
                                .row_menu(PresetRowMenu::Off)
                                .max_rows(ROWS)
                                .min_rows(ROWS)
                                .empty(if props.only { tl!("No Tool Presets Defined for Current Tool.") } else { tl!("No tool presets.") }.to_owned());
                            if let Some(name) = &props.selected {
                                browser = browser.selection(Bind::given(Selection::single(PresetKey::Item(name.clone()))));
                            }
                            let out = browser.show(ui);
                            // The browser does not report a click on its empty part: its collection's allow-empty
                            // press is not threaded through PresetBrowser, so no Clear event arrives (#19788). A click
                            // on the browser that picked no row was on that empty part (or a group head).
                            // The browser's response never reports a click (only its rows sense clicks), so the empty
                            // press is read from the pointer: a primary press inside the browser and a release there,
                            // barely moved, that picked no row. egui clears press_origin on the release pass, so the
                            // press point is kept across passes.
                            let rect = out.response.rect;
                            let press_key = opener.id.with("tool-preset-picker-empty-press");
                            let mut press_at: Option<egui::Pos2> = ui.ctx().data(|d| d.get_temp(press_key));
                            let released = ui.ctx().input(|i| {
                                if i.pointer.button_pressed(egui::PointerButton::Primary) {
                                    // The press event's own position, not `interact_pos()`: a press and a
                                    // release in one pass leave `interact_pos()` at the release, which would
                                    // record an outside press as starting inside the browser.
                                    press_at = i
                                        .events
                                        .iter()
                                        .find_map(|event| match event {
                                            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some(*pos),
                                            _ => None,
                                        })
                                        .or_else(|| i.pointer.interact_pos());
                                } else if !i.pointer.any_down() && !i.pointer.button_released(egui::PointerButton::Primary) {
                                    press_at = None;
                                }
                                // A click, not only a release: a drag that wandered off and returned to its start
                                // is a release at the press point but never a click (egui's click carries the
                                // accumulated movement and time), so it must not deselect.
                                i.pointer.button_clicked(egui::PointerButton::Primary)
                            });
                            if let Some(p) = press_at {
                                ui.ctx().data_mut(|d| d.insert_temp(press_key, p));
                            } else {
                                ui.ctx().data_mut(|d| d.remove_temp::<egui::Pos2>(press_key));
                            }
                            let at = ui.ctx().input(|i| i.pointer.interact_pos());
                            let empty_click = props.selected.is_some()
                                && rect.is_finite()
                                && released
                                && at.is_some_and(|p| rect.contains(p))
                                && press_at.is_some_and(|o| rect.contains(o))
                                && at.zip(press_at).is_some_and(|(p, o)| p.distance(o) <= 6.0)
                                && !out.events.iter().any(|event| {
                                    matches!(
                                        event,
                                        PresetEvent::Select { .. }
                                            | PresetEvent::Activate { .. }
                                            | PresetEvent::Selection(SelectionChange::Set(_) | SelectionChange::Toggle(_))
                                    )
                                });
                            // A body may run more than once in a pass; only a run that read input reports anything.
                            if listed.is_none() || !out.events.is_empty() || empty_click {
                                listed = Some((out.events, empty_click));
                            }
                            command = command.or(buttons(ui, &props.gear));
                        });
                        Checkbox::new(Bind::bound(&mut only)).label(tl!("Current Tool Only")).show(ui);
                        listed.unwrap_or_default()
                    })
                    .inner;
                // A double click reports Select and then Activate for the same row: only the last pick applies.
                let (picked_events, empty_click) = picked.unwrap_or_else(|| (Vec::new(), false));
                let mut applied = None;
                let mut deselect = empty_click;
                for event in picked_events {
                    match event {
                        PresetEvent::Select { key: PresetKey::Item(name), .. } => applied = Some(name),
                        PresetEvent::Activate { key: PresetKey::Item(name), .. } => {
                            // The double click's first click, a run earlier, has applied the row already: Activate only
                            // closes. Enter on a row that is not the applied one still applies it.
                            if applied.is_some() || props.selected.as_ref() != Some(&name) {
                                applied = Some(name);
                            }
                            body.request_close_as(CloseReason::Activated);
                        }
                        // A click below the rows reports the selection cleared (#19788).
                        PresetEvent::Selection(SelectionChange::Clear) => deselect = true,
                        _ => {}
                    }
                }
                (applied, deselect, command)
            });
        ui.ctx().data_mut(|d| d.insert_temp(key, state));
        let (applied, deselect, command) = shown.inner.unwrap_or((None, false, None));
        if let Some(name) = applied {
            events.push(PickerEvent::Apply(name));
        } else if deselect {
            events.push(PickerEvent::Deselect);
        }
        if only != props.only {
            events.push(PickerEvent::CurrentToolOnly(only));
        }
        if let Some(command) = command {
            events.push(PickerEvent::Command(command));
        }
    }
    if open != props.open {
        events.push(PickerEvent::Open(open));
    }
    events
}

/// The gear button over the New button, at the list's top right: the gear opens `gear`, the Tool Presets panel menu's
/// rows, and New stores a new preset. The gear has no tooltip and New's reads `Create new tool preset`, as in the
/// reference. The picked row or New, in the pass it was picked.
fn buttons(ui: &mut egui::Ui, gear: &[Entry<ToolPresetsCommand>]) -> Option<ToolPresetsCommand> {
    let mut picked = None;
    let _ = Stack::new().show(ui, |ui, _| {
        // An explicit empty tooltip keeps the icon button's name from showing as one.
        let button = IconButton::new(IconId::new("settings")).label(tl!("Tool Preset Options").to_owned()).tooltip("").popup(PopupKind::Menu).show(ui);
        let row = Menu::new(tl!("Tool Preset Options").to_owned()).opened_by(&button, Trigger::Press).pick(ui, gear).picked;
        let new = tl!("Create new tool preset").to_owned();
        let add = IconButton::new(IconId::new("plus")).label(new.clone()).tooltip(new).show(ui).clicked();
        picked = picked.or(row).or(add.then_some(ToolPresetsCommand::New));
    });
    picked
}

/// Applies `event` from a run of the picker.
pub(super) fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, event: PickerEvent) {
    match event {
        PickerEvent::Open(open) => app.ui.tool_preset_picker = open,
        PickerEvent::Apply(name) => tool_presets::pick(app, &name),
        // No preset is applied and the picker stays open; only its highlight goes (#19788).
        PickerEvent::Deselect => {
            app.ui.presets_ui.selected.remove("toolPresets");
        }
        PickerEvent::CurrentToolOnly(on) => remember_current_tool_only(app, on),
        // The same path as the panel menu's row: New, Rename and Delete open their dialogs, the rest apply at once.
        PickerEvent::Command(command) => {
            let _ = tool_presets_run(app, ctx, &CommandRef::from(command));
        }
    }
}
