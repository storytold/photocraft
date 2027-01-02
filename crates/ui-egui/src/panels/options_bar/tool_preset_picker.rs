//! The tool preset picker (#16796): a click on the options bar's tool icon opens a popover under it that lists the
//! tool presets, the same rows as Window › Tool Presets. A click on a row applies the preset and keeps the picker open;
//! a double click applies it and closes the picker; a click below the rows clears the picker's selection without
//! applying anything (#19788). Current Tool Only is the Tool Presets panel's own setting. Beside the list, the gear
//! button opens the Tool Presets panel menu's rows without the dock's Close rows (#16797), and the New button stores
//! the current tool's options as a new preset, as the panel's New does (#16796). Neither button has a tooltip of its
//! own but New's `Create new tool preset`; picking a gear row keeps the picker open.
//!
//! The grip in its bottom right corner resizes it (#19786; the bottom left one in a right-to-left language, where the
//! picker hangs from the icon's right edge): the top left stays under the icon, it is never smaller than its default
//! size nor larger than the room right of and below the icon, the list grows with it, and the size the user leaves it
//! at is one size for every tool, kept across restarts. Its edges do not resize.
//!
//! A right-click on a row applies that preset as a click does and opens New Tool Preset…, Rename Tool Preset…, Delete
//! Tool Preset and Convert to Brush Preset for it; the dialogs open over the picker, which stays open (#19787).
//!
//! The keys while the picker is the top layer (#19790): Up and Down select and apply the previous and next preset
//! without wrapping (from no selection, Down applies the first and Up only selects it); Enter and Escape close it;
//! Space and digits do nothing in it; Home, End and Page Down go on to the document; a letter goes on to the app and
//! closes the picker. Tab moves the focus through the list, the gear, New and Current Tool Only.
//!
//! The view only draws and reports [`PickerEvent`]s; the options bar applies them through the panel's paths
//! (`tool.presets.select`, and the panel menu's own commands for the gear, New and the row menu).

use std::cell::{Cell, RefCell};

use craft::behavior::overlay::{Align, Side};
use craft::behavior::{IconId, Selection, SelectionChange};
use craft::keymap::CommandRef;
use craft::ui::buttons::IconButton;
use craft::ui::choice::Checkbox;
use craft::ui::contract::overlay::{Anchor, Place, ResizeEdges};
use craft::ui::contract::{Bind, Entry, MemoProps, Outcome as _, Props as _, SaveKey, Show as _, ShowContainer as _, SizeLimits, Trigger, clicked};
use craft::ui::layout_components::Stack;
use craft::ui::list::{ListRow, ThumbSize};
use craft::ui::menu::Menu;
use craft::ui::patterns::presets::{PresetBrowser, PresetEvent, PresetFns, PresetOutput, PresetRowMenu, PresetSource, PresetState, PresetView};
use craft::ui::popover::Popover;
use craft::ui::runtime::access::PopupKind;
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::runtime::overlay::CloseReason;
use craft::ui::style::StyleCx;

use crate::PhotocraftApp;
use crate::panels::preset_browser::{
    PresetKey, ToolPresetsCommand, report_stale_tool_preset, tool_preset_row_items, tool_preset_row_run, tool_preset_rows, tool_presets_menu_entries,
    tool_presets_run,
};
use crate::panels::preset_panels::{current_tool_only, remember_current_tool_only, tool_presets};

/// The most rows the list is sized for before the user first resizes the picker, and the room it asks for at the least
/// (#19788). It scrolls in the room the picker's size leaves it.
const ROWS: u16 = 6;

/// The picker's size until the user resizes it, and the least it may be resized to, in points: the reference
/// application's measured default (#19786). A list that needs more room scrolls.
// design: allow[literal-size/vec2](the tool preset picker's measured default and least size in points)
const DEFAULT_SIZE: egui::Vec2 = egui::vec2(267.0, 169.0);

/// Where the size the user leaves the picker at is saved: one size for every tool, across restarts (#19786).
const SIZE_KEY: SaveKey = SaveKey::new("photocraft.tool_preset_picker");

/// What the picker shows: whether it is open, the presets it lists and the Tool Presets panel's settings.
#[derive(Clone, Debug, PartialEq, MemoProps)]
pub(super) struct PickerProps {
    /// The picker is open.
    open: bool,
    /// Current Tool Only, shared with the Tool Presets panel.
    only: bool,
    /// The presets listed, as (name, tool name).
    presets: Vec<(String, String)>,
    /// [`tool_presets::rows_changes`] at render time.
    changes: u64,
    /// The selected tool preset, which the list highlights.
    selected: Option<String>,
    /// The gear menu's rows: the Tool Presets panel menu's, with its enabled and checked states (#16797).
    gear: Vec<Entry<ToolPresetsCommand>>,
    /// The size last reported for `ui.inspect` (#19786).
    size: Option<egui::Vec2>,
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
            // [`raw_keys`] brings it up to date before every frame.
            changes: app.ui.presets_ui.tool_rows.changes(),
            selected: app.ui.presets_ui.selected.get("toolPresets").cloned(),
            gear: if app.ui.tool_preset_picker { tool_presets_menu_entries(app) } else { Vec::new() },
            size: app.ui.tool_preset_picker_size,
        }
    }
}

/// What a run of the picker reports, in order.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum PickerEvent {
    /// The picker opened (`true`) or closed (`false`).
    Open(bool),
    /// A row was picked: apply the preset identified by this browser key.
    Apply(String),
    /// The list's empty part was clicked: clear the picker's selected preset, applying nothing (#19788).
    Deselect,
    /// Current Tool Only was turned on or off.
    CurrentToolOnly(bool),
    /// A row of the gear menu, or the New button (`ToolPresetsCommand::New`), was picked: run it as the Tool Presets
    /// panel menu does.
    Command(ToolPresetsCommand),
    /// A row of a preset's right-click menu was picked: the browser key and command (#19787).
    RowMenu(String, String, u64),
    /// The picker was shown at this size, in points, other than the one last reported (#19786).
    Size(egui::Vec2),
}

/// Where the picker's key state is stored between passes.
fn keys_id() -> egui::Id {
    egui::Id::unique("photocraft.tool-preset-picker.keys")
}

/// Forgets that the picker was resized in this session, as a restart does while the size the user left it at stays
/// saved.
#[cfg(test)]
pub(crate) fn forget_resized(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove_temp::<bool>(keys_id().with("resized")));
}

/// What the picker keeps between passes for its keys: its popover's id, to tell whether it is the top layer, the
/// controls whose own keys it leaves alone, a preset to scroll into view, and what a click on the list's empty part
/// asks of the list.
#[derive(Clone, Debug, Default)]
struct KeyState {
    popover: Option<egui::Id>,
    controls: Vec<egui::Id>,
    reveal: Option<String>,
    /// How often the list's empty part was clicked in this opening. A list marks the row it was last on while it has the
    /// key focus, selected or not; each such click makes it forget that row and stay scrolled where it is (#32015).
    cleared: u64,
    /// The list takes the key focus after such a click, so the keys stay in the picker.
    focus_list: bool,
    /// The actual context-menu target and [`tool_presets::rows_changes`] when its request first appeared.
    menu_stamp: Option<(String, u64)>,
}

/// Whether `key` is a letter or a digit key.
fn key_is(key: egui::Key, letter: bool) -> bool {
    let name = key.name();
    name.len() == 1 && name.chars().all(|c| if letter { c.is_ascii_alphabetic() } else { c.is_ascii_digit() })
}

/// The picker's keys (#19790), on the frame's raw input before the list's key focus could take them, while the picker
/// is open and the layer the keys go to (not while its gear or row menu, or a dialog it opened, is over it). Up and Down
/// select and apply the previous and next preset; Space (unless a button or the check box has the focus) and digits do
/// nothing; a letter goes on to the app and closes the picker; Home, End and Page Down go on to the document, the
/// list's focus given up for them. Enter closes the picker; Escape is its own close.
pub(crate) fn raw_keys(app: &mut PhotocraftApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    tool_presets::reconcile_selection(app);
    tool_presets::rows_changes(app);
    if !app.ui.tool_preset_picker {
        return;
    }
    let mut kept: KeyState = ctx.data(|d| d.get_temp(keys_id())).unwrap_or_default();
    let Some(popover) = kept.popover else { return };
    use craft::ui::runtime::overlay::{self, OpenFilter};
    // The picker is the top layer, or at least no menu, list or dialog is open but it.
    let on_top = overlay::top(ctx) == Some(popover)
        || (!overlay::any_open(ctx, OpenFilter::AnyModal) && overlay::open_popups(ctx).iter().all(|(id, ..)| *id == popover));
    if !on_top {
        return;
    }
    let focused = ctx.memory(|m| m.focused());
    let on_control = focused.is_some_and(|id| kept.controls.contains(&id));
    let plain = |modifiers: &egui::Modifiers| !modifiers.command && !modifiers.ctrl && !modifiers.alt && !modifiers.mac_cmd;
    let mut steps = Vec::new();
    let mut letter = false;
    let mut passed = false;
    let mut enter = false;
    raw.events.retain(|event| match event {
        egui::Event::Key { key: key @ (egui::Key::ArrowDown | egui::Key::ArrowUp), pressed, modifiers, .. } if modifiers.is_none() => {
            if *pressed {
                steps.push(*key == egui::Key::ArrowDown);
            }
            false
        }
        egui::Event::Key { key: egui::Key::Space, modifiers, .. } if modifiers.is_none() && !on_control => false,
        // Enter closes the picker and keeps the applied preset: it neither applies the list's focused row nor reaches
        // the canvas, where it would commit the crop.
        egui::Event::Key { key: egui::Key::Enter, pressed, modifiers, .. } if modifiers.is_none() && !on_control => {
            enter |= *pressed;
            false
        }
        egui::Event::Key { key, modifiers, .. } if key_is(*key, false) && plain(modifiers) => false,
        egui::Event::Key { key, pressed, modifiers, .. } if key_is(*key, true) && plain(modifiers) => {
            letter |= *pressed;
            true
        }
        egui::Event::Key { key: egui::Key::Home | egui::Key::End | egui::Key::PageDown, pressed: true, modifiers, .. } if modifiers.is_none() => {
            passed = true;
            true
        }
        // Typing finds nothing in the picker: digits and Space do nothing, and a letter is the app's.
        egui::Event::Text(text) => !text.chars().all(|c| c.is_ascii_alphanumeric() || (c == ' ' && !on_control)),
        _ => true,
    });
    for down in steps {
        let presets = tool_presets::listed(app);
        let selected = app.ui.presets_ui.selected.get("toolPresets").cloned();
        let Some((name, apply)) = stepped(&presets, selected.as_deref(), down) else { continue };
        kept.reveal = Some(name.clone());
        if apply {
            tool_presets::pick(app, &name);
        } else {
            tool_presets::remember_selection(app, &name);
        }
    }
    if passed && let Some(id) = focused.filter(|id| !kept.controls.contains(id)) {
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
    if letter || enter {
        app.ui.tool_preset_picker = false;
    }
    ctx.data_mut(|d| d.insert_temp(keys_id(), kept));
    ctx.request_repaint();
}

/// The preset Up (`down` false) or Down selects from `selected` among `presets`, and whether it applies: the next or
/// previous row, applied, without wrapping; from no selection, the first row, which only Down applies (#19790).
fn stepped(presets: &[(String, String)], selected: Option<&str>, down: bool) -> Option<(String, bool)> {
    let names: Vec<&str> = presets.iter().map(|(name, _)| name.as_str()).collect();
    match selected.and_then(|selected| names.iter().position(|name| *name == selected)) {
        None => names.first().map(|name| ((*name).to_owned(), down)),
        Some(at) => {
            let to = if down { at + 1 } else { at.checked_sub(1)? };
            names.get(to).map(|name| ((*name).to_owned(), true))
        }
    }
}

/// Shows the picker hanging from `opener`, the tool icon, and returns what the user did. A click on the opener opens
/// and closes it.
pub(super) fn show(ui: &mut egui::Ui, opener: &egui::Response, props: &PickerProps) -> Vec<PickerEvent> {
    let mut events = Vec::new();
    let mut open = props.open;
    if clicked(opener) {
        open = !open;
    }
    let mut kept: KeyState = ui.ctx().data(|d| d.get_temp(keys_id())).unwrap_or_default();
    if open && !props.open {
        // The props list no presets while the picker is closed: report the opening and draw it once they are listed.
        craft::ui::runtime::frame::request_repaint(ui.ctx());
        kept.reveal = props.selected.clone();
    } else if open {
        let mut only = props.only;
        let source = PresetSource::new(props.presets.as_slice(), PresetFns::new(tool_preset_rows));
        // The list's view state (its open groups, search and zoom) lives with the opener for the session.
        let key = opener.id.with("tool-preset-picker");
        let mut state: PresetState<PresetKey> = ui.ctx().data(|d| d.get_temp(key)).unwrap_or_default();
        // The browser calls row_items for the requested target, including keyboard and
        // accessibility requests. Keep the first note until that target is gone.
        let menu_stamp = RefCell::new(kept.menu_stamp.take());
        let menu_seen = Cell::new(false);
        // A measuring run shows nothing, so it leaves the request to the run that does: with the row brought into view
        // the list moves its own mark to it, and only the selected row is lit (#32015).
        let measuring = craft::ui::runtime::measure::active(ui.ctx());
        let reveal = if measuring { kept.reveal.clone() } else { kept.reveal.take() };
        let browser_id = key.with("list");
        let focus_list = std::cell::Cell::new(kept.focus_list);
        // The popover's layer, for its size: the size `ui.inspect` reports.
        let layer = std::cell::Cell::new(None);
        // Whether the user has resized the picker with its grip in this session: until then the list keeps to six
        // rows, so a tool with many presets opens no taller than a few, and the list scrolls (#19786). After it, the
        // list fills the size the user gave the picker.
        let resized_id = keys_id().with("resized");
        let resized: bool = ui.ctx().data(|d| d.get_temp(resized_id)).unwrap_or(false);
        let last_size: Option<egui::Vec2> = ui.ctx().data(|d| d.get_temp(keys_id().with("size")));
        let (bounds, side, most) = room(ui.ctx(), opener.rect);
        let mut controls = Vec::new();
        // The popover's layer as the overlay stack names it, read inside its body.
        let popover_layer = std::cell::Cell::new(None);
        let shown = Popover::new(tl!("Tool Preset Picker").to_owned(), Bind::bound(&mut open))
            .opened_by(opener)
            .collection_body()
            // Only the corner away from the icon resizes, so the popover's start corner stays under the icon.
            .resizable(true)
            .remember(SIZE_KEY)
            // The Rename, New and Delete dialogs of the row menu and the gear show over the open picker (#19787).
            .stays_under_modal()
            .close_on_enter(true)
            .overlay(|overlay| {
                overlay
                    .place(Place::anchored(Anchor::Response, Side::Below, Align::Start))
                    .resize_edges(side.union(ResizeEdges::BOTTOM))
                    .resize_corners_only()
                    .resize_corner_marks()
                    // Placed by the size it opens at, so its start corner is under the icon in both reading directions.
                    .opening_size(DEFAULT_SIZE)
                    .size_limits(SizeLimits::new(DEFAULT_SIZE, most))
                    .bounds(bounds)
            })
            .show(ui, |ui, body| {
                layer.set(Some(ui.layer_id()));
                popover_layer.set(craft::ui::runtime::overlay::drawing_parent(ui.ctx()));
                let mut command = None;
                let mut gear_ids = Vec::new();
                // Current Tool Only stays at the bottom left; the list fills the room above it, with the gear and New
                // at its top right, so a larger picker lists more.
                let picked = Stack::new()
                    .fill()
                    .footer(|ui, _| {
                        controls.push(Checkbox::new(Bind::bound(&mut only)).label(tl!("Current Tool Only")).show(ui).response().id);
                    })
                    .show(ui, |ui, _| {
                        let mut listed = None;
                        let _ = Stack::new()
                            .fill()
                            .footer(|ui, _| {
                                let (picked, ids) = buttons(ui, &props.gear);
                                command = command.or(picked);
                                gear_ids = ids;
                            })
                            .footer_beside()
                            .show(ui, |ui, _| {
                                let presets = props.presets.as_slice();
                                let mut browser = PresetBrowser::new(tl!("Tool Presets").to_owned(), Bind::bound(&mut state), &source)
                                    .browser_id(browser_id)
                                    .lead_version(kept.cleared)
                                    .view_lock(PresetView::List)
                                    .row_menu(PresetRowMenu::Host)
                                    .row_items(|key: &PresetKey| {
                                        if let PresetKey::Item(name) = key {
                                            menu_seen.set(true);
                                            tool_presets::observe_menu(&mut menu_stamp.borrow_mut(), name, props.changes);
                                        }
                                        tool_preset_row_items(presets, key)
                                    })
                                    // A right-click below the rows opens nothing (#19787).
                                    .row_menu_needs_row(true)
                                    // Room for six rows at the least, so a tool with fewer presets leaves empty room
                                    // below its rows to click (#19788).
                                    .min_rows(ROWS)
                                    .empty(if props.only { tl!("No Tool Presets Defined for Current Tool.") } else { tl!("No tool presets.") }.to_owned());
                                if let Some(name) = &props.selected {
                                    browser = browser.selection(Bind::given(Selection::single(PresetKey::Item(name.clone()))));
                                }
                                if !resized {
                                    browser = browser.max_rows(ROWS);
                                }
                                if let Some(name) = &reveal {
                                    browser = browser.reveal(PresetKey::Item(name.clone()));
                                }
                                let out = browser.show(ui);
                                let list = FocusTarget::Id(PresetBrowser::<PresetKey>::list_id(browser_id));
                                if focus_list.get() && focus::request(ui.ctx(), list) {
                                    focus_list.set(false);
                                }
                                // The height the list's scroll bar spans from the top of the browser, if it draws one. Until the
                                // user resizes the picker its list shows six rows and more presets scroll, whatever room the
                                // browser has below them. After it, the list scrolls when its rows are taller than the browser.
                                // The rows carry a thumbnail (the browser draws a list's at the medium size, the zoom this
                                // picker keeps), so they are as tall as the list lays out a row with one, not a plain row.
                                let row = ListRow::row_height(&StyleCx::of_env(ui.ctx(), &Env::of(ui)), ThumbSize::Medium, false);
                                let bar = if !resized {
                                    (presets.len() > usize::from(ROWS)).then_some(f32::from(ROWS) * row)
                                } else {
                                    (presets.len() as f32 * row > out.response.rect.height()).then_some(out.response.rect.height())
                                };
                                let empty_click = empty_click(ui, opener, &out, bar);
                                // A body may run more than once in a pass; only a run that read input reports anything.
                                if listed.is_none() || !out.events.is_empty() || empty_click {
                                    listed = Some((out.events, empty_click));
                                }
                            });
                        listed.unwrap_or_default()
                    })
                    .inner;
                controls.extend(gear_ids);
                // A double click reports Select and then Activate for the same row: only the last pick applies.
                let (picked_events, empty_click) = picked.unwrap_or_else(|| (Vec::new(), false));
                let raw_secondary =
                    ui.ctx().input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary) || i.pointer.button_released(egui::PointerButton::Secondary));
                let pointer = craft::ui::runtime::pointer::frame(ui.ctx());
                let secondary = raw_secondary
                    || pointer.press.is_some_and(|press| press.button == craft::behavior::PointerButton::Secondary)
                    || pointer.release == Some(craft::behavior::PointerButton::Secondary);
                let mut applied = None;
                let mut deselect = empty_click && !secondary;
                let mut row_menu = None;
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
                        // A right-click selects the row its menu acts on, and applies it as a click does (#19787).
                        PresetEvent::Selection(SelectionChange::Set(keys)) if secondary => {
                            if let Some(PresetKey::Item(name)) = keys.last() {
                                applied = Some(name.clone());
                            }
                        }
                        // A click below the rows reports the selection cleared (#19788).
                        PresetEvent::Selection(SelectionChange::Clear) if !secondary => deselect = true,
                        PresetEvent::Menu { target: PresetKey::Item(name), command, .. } => row_menu = Some((name, command)),
                        _ => {}
                    }
                }
                (applied, deselect, command, row_menu)
            });
        ui.ctx().data_mut(|d| d.insert_temp(key, state));
        kept.popover = popover_layer.get();
        kept.controls = controls;
        kept.focus_list = focus_list.get();
        let area = layer.get().and_then(|layer| ui.ctx().memory(|m| m.area_rect(layer.id)));
        let size = area.map(|rect| rect.size());
        if let Some(size) = size {
            // A size that changes while the primary button is held is the user's drag of the grip.
            let dragging = ui.ctx().input(|i| i.pointer.primary_down());
            if dragging && last_size.is_some_and(|last| (last - size).length() > 0.5) {
                ui.ctx().data_mut(|d| d.insert_temp(resized_id, true));
            }
            ui.ctx().data_mut(|d| d.insert_temp(keys_id().with("size"), size));
        }
        if let Some(size) = size.filter(|_| shown.output.open)
            && props.size != Some(size)
        {
            events.push(PickerEvent::Size(size));
        }
        let (applied, deselect, command, row_menu) = shown.inner.unwrap_or((None, false, None, None));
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
        kept.menu_stamp = if menu_seen.get() { menu_stamp.into_inner() } else { None };
        if let Some((name, command)) = row_menu
            && let Some((target, changes)) = kept.menu_stamp.take()
            && target == name
        {
            events.push(PickerEvent::RowMenu(name, command, changes));
        }
    }
    if !open {
        kept = KeyState::default();
    }
    ui.ctx().data_mut(|d| d.insert_temp(keys_id(), kept));
    if open != props.open {
        events.push(PickerEvent::Open(open));
    }
    events
}

/// Where the picker may be and how it grows, from the icon's rect `icon`: the room right of and below the icon (left
/// of and below it in a right-to-left language, where the options bar is mirrored and the popover hangs from the
/// icon's right edge), the edge away from the icon that resizes it, and the most it may grow (#19786). The same room
/// bounds the layer, so the window never pushes the picker's start corner away from under the icon, and a size
/// remembered in a larger window is held to it too.
fn room(ctx: &egui::Context, icon: egui::Rect) -> (egui::Rect, ResizeEdges, egui::Vec2) {
    let window = ctx.content_rect();
    let below = icon.left_bottom();
    let bottom = window.bottom().max(below.y + DEFAULT_SIZE.y);
    let (bounds, side, width) = if crate::direction::is_rtl() {
        let start = egui::pos2(window.left().min(icon.right() - DEFAULT_SIZE.x), below.y);
        (egui::Rect::from_min_max(start, egui::pos2(icon.right(), bottom)), ResizeEdges::LEFT, icon.right() - window.left())
    } else {
        let end = egui::pos2(window.right().max(below.x + DEFAULT_SIZE.x), bottom);
        (egui::Rect::from_min_max(below, end), ResizeEdges::RIGHT, window.right() - icon.left())
    };
    (bounds, side, egui::vec2(width, window.bottom() - icon.bottom()).max(DEFAULT_SIZE))
}

/// Whether this pass's primary click landed on the browser's empty part, below its rows (#19788). The browser does not
/// report it: its collection's allow-empty press is not threaded through PresetBrowser, so no Clear event arrives, and
/// its response never reports a click (only its rows sense clicks). So the empty press is read from the pointer: a
/// primary press inside the browser and a release there, barely moved, that picked no row. egui clears press_origin on
/// the release pass, so the press point is kept across passes. A list that scrolls still has an empty part when the
/// browser around it is taller than the list (a picker that opens at a remembered larger size, its list capped at six
/// rows). A press that began on the list's scroll bar's track or thumb is no press on the empty part: the click pages
/// or grabs the list and clears nothing. `bar` is the height the bar spans from the browser's top, `None` when the
/// list draws none, so a press in that strip of a list without a bar still counts as empty.
fn empty_click(ui: &egui::Ui, opener: &egui::Response, out: &PresetOutput<PresetKey>, bar: Option<f32>) -> bool {
    let rect = out.response.rect;
    let press_key = opener.id.with("tool-preset-picker-empty-press");
    let mut press_at: Option<egui::Pos2> = ui.ctx().data(|d| d.get_temp(press_key));
    let released = ui.ctx().input(|i| {
        if i.pointer.button_pressed(egui::PointerButton::Primary) {
            // The press event's own position, not `interact_pos()`: a press and a release in one pass leave
            // `interact_pos()` at the release, which would record an outside press as starting inside the browser.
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
        // A click, not only a release: a drag that wandered off and returned to its start is a release at the press
        // point but never a click (egui's click carries the accumulated movement and time), so it must not deselect.
        i.pointer.button_clicked(egui::PointerButton::Primary)
    });
    if let Some(p) = press_at {
        ui.ctx().data_mut(|d| d.insert_temp(press_key, p));
    } else {
        ui.ctx().data_mut(|d| d.remove_temp::<egui::Pos2>(press_key));
    }
    let at = ui.ctx().input(|i| i.pointer.interact_pos());
    // The bar's track lies along the end edge of the rows, as wide as the bar is thick (the left edge when mirrored).
    let thickness = Env::of(ui).tokens.tokens().size.handle.sm;
    let on_bar = |p: egui::Pos2| {
        let along = if crate::direction::is_rtl() { p.x < rect.left() + thickness } else { p.x > rect.right() - thickness };
        along && bar.is_some_and(|span| p.y < rect.top() + span)
    };
    rect.is_finite()
        && !press_at.is_some_and(on_bar)
        && released
        && at.is_some_and(|p| rect.contains(p))
        // Not a click on a menu or dialog over the picker.
        && at.is_some_and(|p| ui.ctx().layer_id_at(p) == Some(ui.layer_id()))
        && press_at.is_some_and(|o| rect.contains(o))
        && at.zip(press_at).is_some_and(|(p, o)| p.distance(o) <= 6.0)
        && !out.events.iter().any(|event| {
            matches!(
                event,
                PresetEvent::Select { .. } | PresetEvent::Activate { .. } | PresetEvent::Selection(SelectionChange::Set(_) | SelectionChange::Toggle(_))
            )
        })
}

/// The gear button over the New button, at the list's top right: the gear opens `gear`, the Tool Presets panel menu's
/// rows, and New stores a new preset. The gear has no tooltip and New's reads `Create new tool preset`, as in the
/// reference. The picked row or New, in the pass it was picked, and the two buttons' ids.
fn buttons(ui: &mut egui::Ui, gear: &[Entry<ToolPresetsCommand>]) -> (Option<ToolPresetsCommand>, Vec<egui::Id>) {
    let mut picked = None;
    let mut ids = Vec::new();
    let _ = Stack::new().show(ui, |ui, _| {
        // An explicit empty tooltip keeps the icon button's name from showing as one.
        let button = IconButton::new(IconId::new("settings")).label(tl!("Tool Preset Options").to_owned()).tooltip("").popup(PopupKind::Menu).show(ui);
        let row = Menu::new(tl!("Tool Preset Options").to_owned()).opened_by(&button, Trigger::Press).pick(ui, gear).picked;
        let new = tl!("Create new tool preset").to_owned();
        let add = IconButton::new(IconId::new("plus")).label(new.clone()).tooltip(new).show(ui);
        ids = vec![button.id, add.id];
        picked = picked.or(row).or(add.clicked().then_some(ToolPresetsCommand::New));
    });
    (picked, ids)
}

/// Applies `event` from a run of the picker.
pub(super) fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, event: PickerEvent) {
    match event {
        PickerEvent::Open(open) => app.ui.tool_preset_picker = open,
        PickerEvent::Apply(name) => tool_presets::pick(app, &name),
        // No preset is applied and the picker stays open; only its highlight goes (#19788).
        PickerEvent::Deselect => {
            app.ui.presets_ui.selected.remove("toolPresets");
            ctx.data_mut(|d| {
                let kept = d.get_temp_mut_or_default::<KeyState>(keys_id());
                kept.cleared = kept.cleared.wrapping_add(1);
                kept.focus_list = true;
            });
            ctx.request_repaint();
        }
        PickerEvent::CurrentToolOnly(on) => remember_current_tool_only(app, on),
        // The same path as the panel menu's row: New, Rename and Delete open their dialogs, the rest apply at once.
        PickerEvent::Command(command) => {
            let _ = tool_presets_run(app, ctx, &CommandRef::from(command));
        }
        PickerEvent::RowMenu(name, command, changes) => {
            if changes == tool_presets::rows_changes(app) {
                tool_preset_row_run(app, ctx, &name, &command);
            } else {
                report_stale_tool_preset(app);
            }
        }
        PickerEvent::Size(size) => app.ui.tool_preset_picker_size = Some(size),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
    use serde_json::json;

    #[test]
    fn menu_stamp_keeps_the_first_note_for_the_same_target() {
        let mut stamp = None;
        tool_presets::observe_menu(&mut stamp, "Ink", 2);
        tool_presets::observe_menu(&mut stamp, "Ink", 3);
        assert_eq!(stamp, Some(("Ink".into(), 2)));
        tool_presets::observe_menu(&mut stamp, "Other", 3);
        assert_eq!(stamp, Some(("Other".into(), 3)));
        stamp = None;
        tool_presets::observe_menu(&mut stamp, "Ink", 3);
        assert_eq!(stamp, Some(("Ink".into(), 3)));
    }

    #[test]
    fn delayed_row_menu_rejects_changed_occurrences() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.presets_mut().tool_presets =
            [10, 80].map(|size| ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"size": size}) }).into();
        let changes = tool_presets::rows_changes(&mut app);
        let key = tool_presets::row_key("Ink", 1);
        app.run("tool.presets.edit", json!({"action": "delete", "preset": "Ink", "occurrence": 0})).unwrap();
        let ctx = app.ctx().clone();
        let command = CommandRef::from(ToolPresetsCommand::Rename).id.to_string();
        apply(&mut app, &ctx, PickerEvent::RowMenu(key, command.clone(), changes));
        let dialog_open = |app: &PhotocraftApp| app.framework.dialogs.get::<craft::ui::patterns::form_dialogs::HostedParamDialog>().is_some();
        assert!(!dialog_open(&app));
        assert!(app.ui.status_error, "the dropped pick is reported");
        let changes = tool_presets::rows_changes(&mut app);
        // A write to another kind of preset moves no row.
        app.session.presets_mut().pattern = None;
        apply(&mut app, &ctx, PickerEvent::RowMenu("Ink".into(), command, changes));
        assert!(dialog_open(&app), "the row's own command runs");
    }
}
