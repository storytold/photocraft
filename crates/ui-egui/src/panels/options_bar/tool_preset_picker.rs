//! The tool preset picker (#16796): a click on the options bar's tool icon opens a popover under it that lists the
//! tool presets, the same rows as Window › Tool Presets. A click on a row applies the preset and keeps the picker open;
//! a double click applies it and closes the picker. Current Tool Only is the Tool Presets panel's own setting.
//!
//! The grips on its right and bottom edges and the corner between them resize it (#19786): the top left stays under the icon, it is never smaller than its
//! default size nor larger than the room right of and below the icon, and the size the user leaves it at is one size
//! for every tool, kept across restarts. In a right-to-left language the picker hangs from the icon's right edge and
//! its grips are on the left and bottom edges.
//!
//! The view only draws and reports [`PickerEvent`]s; the options bar applies them through the panel's paths
//! (`tool.presets.select`).

use craft::behavior::Selection;
use craft::behavior::overlay::{Align, Side};
use craft::ui::choice::Checkbox;
use craft::ui::contract::overlay::{Anchor, Place, ResizeEdges};
use craft::ui::contract::{Bind, MemoProps, Props as _, SaveKey, Show as _, ShowContainer as _, SizeLimits, clicked};
use craft::ui::layout_components::Stack;
use craft::ui::patterns::presets::{PresetBrowser, PresetEvent, PresetFns, PresetRowMenu, PresetSource, PresetState, PresetView};
use craft::ui::popover::Popover;
use craft::ui::runtime::overlay::CloseReason;

use crate::PhotocraftApp;
use crate::panels::preset_browser::{PresetKey, tool_preset_rows};
use crate::panels::preset_panels::{current_tool_only, remember_current_tool_only, tool_presets};

/// The picker's size until the user resizes it, and the least it may be resized to, in points (#19786).
// design: allow[literal-size/vec2](the tool preset picker's measured default and least size in points)
const DEFAULT_SIZE: egui::Vec2 = egui::vec2(267.0, 169.0);

/// Where the size the user leaves the picker at is saved: one size for every tool, across restarts.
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
    /// The selected tool preset, which the list highlights.
    selected: Option<String>,
    /// The size last reported for `ui.inspect`.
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
            selected: app.ui.presets_ui.selected.get("toolPresets").cloned(),
            size: app.ui.tool_preset_picker_size,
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
    /// Current Tool Only was turned on or off.
    CurrentToolOnly(bool),
    /// The picker was shown at this size, in points, other than the one last reported.
    Size(egui::Vec2),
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
        // The popover's layer, for its size: the size `ui.inspect` reports.
        let layer = std::cell::Cell::new(None);
        // The most it may grow is the room beside and below the icon, so the window never pushes the picker's start
        // corner away from under the icon: to the right of the icon, or to the left of it in a right-to-left language,
        // where the options bar is mirrored and the popover extends from the icon's right edge. The same room bounds the
        // layer, so a size remembered in a larger window is held to it too.
        let rtl = crate::direction::is_rtl();
        let room = ui.ctx().content_rect();
        let below = opener.rect.left_bottom();
        let (bounds, side, width) = if rtl {
            let start = egui::pos2(room.left().min(opener.rect.right() - DEFAULT_SIZE.x), below.y);
            (
                egui::Rect::from_min_max(start, egui::pos2(opener.rect.right(), room.bottom().max(below.y + DEFAULT_SIZE.y))),
                ResizeEdges::LEFT,
                opener.rect.right() - room.left(),
            )
        } else {
            let end = egui::pos2(room.right().max(below.x + DEFAULT_SIZE.x), room.bottom().max(below.y + DEFAULT_SIZE.y));
            (egui::Rect::from_min_max(below, end), ResizeEdges::RIGHT, room.right() - opener.rect.left())
        };
        let most = egui::vec2(width, room.bottom() - opener.rect.bottom()).max(DEFAULT_SIZE);
        let shown = Popover::new(tl!("Tool Preset Picker").to_owned(), Bind::bound(&mut open))
            .opened_by(opener)
            .collection_body()
            // Only the end and bottom grow: the grips of the bottom edge, the edge away from the icon (right, or left in
            // a right-to-left language) and the corner between them, so the popover's start corner stays under the icon.
            .resizable(true)
            .remember(SIZE_KEY)
            .overlay(|overlay| {
                overlay
                    .place(Place::anchored(Anchor::Response, Side::Below, Align::Start))
                    .resize_edges(side.union(ResizeEdges::BOTTOM))
                    .size(DEFAULT_SIZE)
                    .size_limits(SizeLimits::new(DEFAULT_SIZE, most))
                    .bounds(bounds)
            })
            .show(ui, |ui, body| {
                layer.set(Some(ui.layer_id()));
                // The list fills the room the popover leaves above Current Tool Only, so a larger picker lists more.
                let picked = Stack::new()
                    .fill()
                    .footer(|ui, _| {
                        Checkbox::new(Bind::bound(&mut only)).label(tl!("Current Tool Only")).show(ui);
                    })
                    .show(ui, |ui, _| {
                        let mut browser = PresetBrowser::new(tl!("Tool Presets").to_owned(), Bind::bound(&mut state), &source)
                            .view_lock(PresetView::List)
                            .row_menu(PresetRowMenu::Off)
                            .empty(if props.only { tl!("No Tool Presets Defined for Current Tool.") } else { tl!("No tool presets.") }.to_owned());
                        if let Some(name) = &props.selected {
                            browser = browser.selection(Bind::given(Selection::single(PresetKey::Item(name.clone()))));
                        }
                        browser.show(ui).events
                    })
                    .inner;
                // A double click reports Select and then Activate for the same row: only the last pick applies.
                let mut applied = None;
                for event in picked.into_iter().flatten() {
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
                        _ => {}
                    }
                }
                applied
            });
        ui.ctx().data_mut(|d| d.insert_temp(key, state));
        let size = layer.get().and_then(|layer| ui.ctx().memory(|m| m.area_rect(layer.id))).map(|rect| rect.size());
        if let Some(size) = size.filter(|_| shown.output.open)
            && props.size != Some(size)
        {
            events.push(PickerEvent::Size(size));
        }
        events.extend(shown.inner.flatten().map(PickerEvent::Apply));
        if only != props.only {
            events.push(PickerEvent::CurrentToolOnly(only));
        }
    }
    if open != props.open {
        events.push(PickerEvent::Open(open));
    }
    events
}

/// Applies `event` from a run of the picker.
pub(super) fn apply(app: &mut PhotocraftApp, event: PickerEvent) {
    match event {
        PickerEvent::Open(open) => app.ui.tool_preset_picker = open,
        PickerEvent::Apply(name) => tool_presets::pick(app, &name),
        PickerEvent::CurrentToolOnly(on) => remember_current_tool_only(app, on),
        PickerEvent::Size(size) => app.ui.tool_preset_picker_size = Some(size),
    }
}
