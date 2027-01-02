use super::{PhotocraftApp, Tool, json};
use craft::behavior::overlay::{Align, Side};
use craft::behavior::{ColumnWidth, IconId, Proposal};
use craft::color_ui::ui::{PairWell, SwatchPair, Well};
use craft::ui::buttons::{IconButton, PopupMark};
use craft::ui::contract::overlay::{Anchor, HoverOpen, HoverOpener, HoverStep, Place};
use craft::ui::contract::{Bind, Entry, Gap, MemoProps, MemoView, PopupKind, Props as _, Show as _, ShowContainer as _, Tracked, clicked};
use craft::ui::docking::{DockGrid, DockSizes};
use craft::ui::layout::{GridFit, RowAlign, empty_cell};
use craft::ui::layout_components::{Grid, Row, Stack};
use craft::ui::menu::Menu;
use craft::ui::popover::Popover;
use craft::ui::primitives::IconSpec;
use craft::ui::rails::{FlyoutButton, FlyoutMarks, LastUsed, RailDensity, RailFooter, RailTool, ToolRail, ToolSlot, ToolTips as _, visible_slots};
use craft::ui::runtime::commands::{CommandRef, CommandState};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::focus::request_first_in;
use craft::ui::shell::ScreenModeButton;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::ColorIndicates;
use photocraft_engine::color_cmds::ColorExt;
use photocraft_engine::prefs::ToolbarCustomization;
use std::sync::Arc;

use crate::app::framework::{SourceStates, derived_states};

#[path = "toolbar_quick_mask_tip.rs"]
mod quick_mask_tip;
#[path = "toolbar_tool_cards.rs"]
mod tool_cards;

#[cfg(test)]
#[path = "../toolbar_add_image_show_toggle_tests.rs"]
mod toolbar_add_image_show_toggle_tests;
#[cfg(test)]
#[path = "../toolbar_add_image_slot_tests.rs"]
mod toolbar_add_image_slot_tests;
#[cfg(test)]
#[path = "toolbar_docking_tests.rs"]
mod toolbar_docking_tests;
#[cfg(test)]
#[path = "toolbar_double_click_flyout_tests.rs"]
mod toolbar_double_click_flyout_tests;
#[cfg(test)]
#[path = "toolbar_flyout_mark_tests.rs"]
mod toolbar_flyout_mark_tests;
#[cfg(test)]
#[path = "toolbar_quick_mask_icon_tests.rs"]
mod toolbar_quick_mask_icon_tests;
#[cfg(test)]
#[path = "toolbar_quick_mask_tooltip_hint_tests.rs"]
mod toolbar_quick_mask_tooltip_hint_tests;
#[cfg(test)]
#[path = "toolbar_quick_mask_tooltip_tests.rs"]
mod toolbar_quick_mask_tooltip_tests;
#[cfg(test)]
#[path = "toolbar_rich_tooltips_tests.rs"]
mod toolbar_rich_tooltips_tests;
#[cfg(test)]
#[path = "toolbar_rotate_view_reset_tests.rs"]
mod toolbar_rotate_view_reset_tests;
#[cfg(test)]
#[path = "toolbar_short_window_tests.rs"]
mod toolbar_short_window_tests;
#[cfg(test)]
#[path = "toolbar_tab_reveal_tests.rs"]
mod toolbar_tab_reveal_tests;
#[cfg(test)]
#[path = "toolbar_tool_card_delay_tests.rs"]
mod toolbar_tool_card_delay_tests;
#[cfg(test)]
#[path = "toolbar_two_column_swatches_tests.rs"]
mod toolbar_two_column_swatches_tests;

#[cfg(test)]
#[path = "../toolbar_groups_on_hover_tests.rs"]
mod toolbar_groups_on_hover_tests;
#[cfg(test)]
#[path = "toolbar_measure_tests.rs"]
mod toolbar_measure_tests;
#[cfg(test)]
#[path = "../toolbar_triangle_hover_pref_tests.rs"]
mod toolbar_triangle_hover_pref_tests;

// ----------------------------------------------------------------------------- toolbar

/// Tool groups separated by hairlines, Photoshop order.
/// Photoshop toolbar: divider-separated sections of slots; each slot is a flyout group whose button
/// shows the group's last-used tool.
pub(crate) const TOOL_SECTIONS: &[&[&[Tool]]] = &[
    &[&[Tool::Move, Tool::Artboard]],
    &[
        &[Tool::RectMarquee, Tool::EllipseMarquee, Tool::SingleRowMarquee, Tool::SingleColumnMarquee],
        &[Tool::SelectionBrush, Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso],
        &[Tool::ObjectSelection, Tool::QuickSelection, Tool::MagicWand],
        &[Tool::Crop, Tool::PerspectiveCrop, Tool::Slice, Tool::SliceSelect],
        &[Tool::Frame],
        &[Tool::Eyedropper, Tool::ColorSampler, Tool::Ruler, Tool::Note, Tool::Count],
    ],
    &[
        &[Tool::SpotHealing, Tool::Remove, Tool::Healing, Tool::Patch, Tool::ContentAwareMove, Tool::RedEye],
        &[Tool::Brush, Tool::Pencil, Tool::ColorReplacement, Tool::MixerBrush],
        &[Tool::CloneStamp, Tool::PatternStamp],
        &[Tool::HistoryBrush, Tool::ArtHistoryBrush],
        &[Tool::Eraser, Tool::BackgroundEraser, Tool::MagicEraser],
        &[Tool::Gradient, Tool::PaintBucket, Tool::OutlineFill],
        &[Tool::Blur, Tool::Sharpen, Tool::Smudge],
        &[Tool::AdjustmentBrush],
        &[Tool::Dodge, Tool::Burn, Tool::Sponge],
    ],
    &[
        &[Tool::Pen, Tool::FreeformPen, Tool::CurvaturePen, Tool::AddAnchorPoint, Tool::DeleteAnchorPoint, Tool::ConvertPoint],
        &[Tool::Type, Tool::VerticalType, Tool::VerticalTypeMask, Tool::HorizontalTypeMask],
        &[Tool::PathSelection, Tool::DirectSelection],
        &[Tool::Rectangle, Tool::EllipseShape, Tool::Triangle, Tool::Polygon, Tool::Star, Tool::Line, Tool::CustomShape],
    ],
    &[&[Tool::Hand, Tool::RotateView], &[Tool::Zoom]],
];

/// Position of `tool` in [`TOOL_SECTIONS`] read top to bottom, slot by slot. Tools outside the
/// toolbar sort last. A key's first tool follows this order.
pub(crate) fn toolbar_position(tool: Tool) -> usize {
    TOOL_SECTIONS.iter().flat_map(|section| section.iter()).flat_map(|slot| slot.iter()).position(|&t| t == tool).unwrap_or(usize::MAX)
}

/// The toolbar's group layout from Edit › Toolbar (`edit.toolbar`), as tools: the slots' groups
/// in order, then the Extra Tools groups. Names were resolved by the engine
/// (`ToolbarCustomization::layout`), which writes `Tool` debug names.
pub(crate) fn tool_layout(custom: &ToolbarCustomization) -> (Vec<Vec<Tool>>, Vec<Vec<Tool>>) {
    let layout = custom.layout();
    let tools = |groups: Vec<Vec<String>>| -> Vec<Vec<Tool>> {
        groups.iter().map(|g| g.iter().filter_map(|n| Tool::from_name(n)).collect::<Vec<Tool>>()).filter(|g| !g.is_empty()).collect()
    };
    (tools(layout.toolbar), tools(layout.extras))
}

/// Edit › Toolbar's extra tools, as the toolbar's resolved layout has them ([`tool_layout`]), in order. Only the
/// toolbar's Extra Tools slot (the Edit Toolbar button's cell while there are any) and their letters reach them.
pub(crate) fn extra_tools(custom: &ToolbarCustomization) -> Vec<Tool> {
    tool_layout(custom).1.into_iter().flatten().collect()
}

/// Every tool in layout order: the slots' groups, then the extras. Shift+letter steps through a
/// key's tools in this order, across slots.
pub(crate) fn layout_order(custom: &ToolbarCustomization) -> Vec<Tool> {
    let (toolbar, extras) = tool_layout(custom);
    toolbar.into_iter().chain(extras).flatten().collect()
}

/// The default slot (section, index in [`TOOL_SECTIONS`] read slot by slot) that holds `tool`.
fn home_slot(tool: Tool) -> Option<(usize, usize)> {
    let mut index = 0usize;
    for (si, section) in TOOL_SECTIONS.iter().enumerate() {
        for slot in section.iter() {
            if slot.contains(&tool) {
                return Some((si, index));
            }
            index += 1;
        }
    }
    None
}

/// The slots the toolbar draws: one per toolbar group of the stored layout, in order, each
/// listing its group's tools in order. Consecutive groups whose first tools come from the same
/// default section share a section, so the default layout keeps its dividers. Each slot carries
/// the index of its first tool's default slot in `TOOL_SECTIONS` (or one past the defaults when
/// that index is taken), so its flyout stays put when other slots are hidden or moved.
pub(crate) fn layout_sections(custom: &ToolbarCustomization) -> Vec<Vec<(usize, Vec<Tool>)>> {
    let (groups, _) = tool_layout(custom);
    let defaults: usize = TOOL_SECTIONS.iter().map(|section| section.len()).sum();
    let mut used: Vec<usize> = Vec::new();
    let mut sections: Vec<Vec<(usize, Vec<Tool>)>> = Vec::new();
    let mut last_section = None;
    for (i, group) in groups.into_iter().enumerate() {
        let home = group.first().copied().and_then(home_slot);
        let index = match home {
            Some((_, slot)) if !used.contains(&slot) => slot,
            _ => defaults + i,
        };
        used.push(index);
        let section = home.map(|(si, _)| si);
        if sections.is_empty() || section != last_section {
            sections.push(Vec::new());
        }
        last_section = section;
        if let Some(current) = sections.last_mut() {
            current.push((index, group));
        }
    }
    sections
}

/// The tool each slot, the Extra Tools slot included, shows when the current tool is not in it: the most recent tool of
/// `group_tools` (most recent first) that the slot holds.
fn last_used(slots: &[ToolSlot<Tool>], extras: &ToolSlot<Tool>, group_tools: &[Tool]) -> LastUsed<Tool> {
    let mut last = LastUsed::default();
    for slot in slots.iter().chain(std::iter::once(extras)) {
        if let Some(tool) = group_tools.iter().find(|tool| slot.tools.iter().any(|held| held.id == **tool)) {
            last.set(slot.id, *tool);
        }
    }
    last
}

/// The remembered tools the slots' buttons show ([`last_used`]), for the toolbar's version.
pub(crate) fn remembered(app: &PhotocraftApp) -> LastUsed<Tool> {
    last_used(&app.toolbar_slots.get(&app.session.prefs), &app.toolbar_slots.extras(&app.session.prefs), &app.ui.group_tools)
}

/// The cells of the toolbar's grid: its visible slots and the Edit Toolbar button, the last of them
/// only while the toolbar's Show flags ask for it (#14622). The dock column's width in steps goes
/// up to this many content columns.
pub(crate) fn cells(app: &PhotocraftApp) -> usize {
    visible_slots(&app.toolbar_slots.get(&app.session.prefs), &[]).len() + usize::from(shown(app).0)
}

/// The toolbar's five Show flags (#14622, #25470): its "…" slot, then the footer's colour chips, Quick Mask
/// button, Screen Mode button and "Add or generate images" button. While Customize Toolbar is open its Show row
/// decides them (#28257), else the stored preferences.
pub(super) fn shown(app: &PhotocraftApp) -> (bool, bool, bool, bool, bool) {
    if let Some(live) = crate::prefs_ui::customize_toolbar_live_show(app) {
        return live.into();
    }
    let toolbar = &app.session.prefs().toolbar;
    (toolbar.show_more, toolbar.show_colors, toolbar.show_quick_mask, toolbar.show_screen_mode, toolbar.show_add_images)
}

/// The Edit in Quick Mask Mode command, which the rail's footer shows as a rail button.
pub(crate) const QUICK_MASK: &str = "select.editInQuickMaskMode";

/// The File > Place Embedded command, which the rail footer's "Add or generate images" flyout runs (#16880).
pub(crate) const PLACE_IMAGE: &str = "file.placeEmbedded";

/// The Quick Mask "Don't show again" for [`run_quick_mask`]'s warning.
pub(crate) const QUICK_MASK_NO_PIXELS_PREF: &str = "quickMask.noPixelsSelected";

/// Edit in Quick Mask Mode as the button, Q and the menu run it: leaving with a mask that selects nothing, after
/// entering with a selection, warns "No pixels are selected." with OK and "Don't show again", as the reference
/// application does (#17492). The command channel's `engine.execute` doesn't come here and stays non-modal.
pub(crate) fn run_quick_mask(app: &mut PhotocraftApp, params: serde_json::Value) -> Result<serde_json::Value, String> {
    // The button runs this without the menus' check, and Quick Mask would drop waiting Remove strokes.
    if crate::retouch_ui::wait::blocks(app, QUICK_MASK) {
        return Err(tl!("Apply or reset the Remove strokes first").into());
    }
    let reply = app.run(QUICK_MASK, params)?;
    if reply.get("noPixels").and_then(serde_json::Value::as_bool) == Some(true) {
        let _ = crate::dialogs::alerts::alert_once(app, tl!("No pixels are selected."), QUICK_MASK_NO_PIXELS_PREF);
    }
    Ok(reply)
}

/// The Quick Mask glyph and selected state shown for the active document.
#[derive(Clone, Copy, PartialEq, Eq, Hash, MemoProps)]
pub(super) enum QuickMaskState {
    Off,
    MaskedAreas,
    SelectedAreas,
}

impl QuickMaskState {
    pub(super) fn of(app: &PhotocraftApp) -> Self {
        match app.session.active().and_then(|st| st.doc.quick_mask.as_ref()).map(|mask| mask.indicates) {
            None => Self::Off,
            Some(ColorIndicates::MaskedAreas) => Self::MaskedAreas,
            Some(ColorIndicates::SelectedAreas) => Self::SelectedAreas,
        }
    }

    fn icon(self) -> IconSpec<'static> {
        IconSpec::svg(match self {
            Self::Off => IconId::new("quick-mask-off"),
            Self::MaskedAreas => IconId::new("quick-mask-masked-areas"),
            Self::SelectedAreas => IconId::new("quick-mask-selected-areas"),
        })
    }
}

/// The Quick Mask button's accessible description follows the active document's mask.
pub(super) fn source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    let state = QuickMaskState::of(app);
    let facts = (state, crate::i18n::current().code());
    derived_states(app, name, &facts, || {
        let hint = match state {
            QuickMaskState::Off => return Vec::new(),
            QuickMaskState::MaskedAreas => tl!("Color marks masked areas"),
            QuickMaskState::SelectedAreas => tl!("Color marks selected areas"),
        };
        vec![(CommandRef::new(QUICK_MASK), CommandState::new().hint(hint.to_string()))]
    })
}

/// A rail button that runs Edit in Quick Mask Mode and shows which areas the active mask marks. While the active
/// document is in Quick Mask its tooltip and accessible name read "Exit Quick Mask Mode", whichever areas the colour
/// marks, as the reference application's do (#19870); the command, its shortcut and the Select menu item keep their
/// own name.
fn quick_mask_button(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let state = QuickMaskState::of(app);
    let tools = [RailTool::new(0_u8, CommandRef::new(QUICK_MASK)).icon(state.icon())];
    let tip = quick_mask_tip::QuickMaskTip::new(app, state != QuickMaskState::Off);
    let mut button = FlyoutButton::new(&tools, &0).id_salt("quick-mask").selected(state != QuickMaskState::Off).tips(&tip);
    if state != QuickMaskState::Off {
        button = button.button_title(tl!("Exit Quick Mask Mode"));
    }
    let out = button.show_with_tip(ui, |ui| tip.show(&0, ui));
    quick_mask_tip::after_button(app, ui, out.double_clicked);
}

/// Whether the pointer over a toolbar button opens its flyout (#28430): Preferences › Tools › Show Tool Groups on Hover
/// in the Toolbar.
fn opens_on_hover(app: &PhotocraftApp) -> bool {
    app.session.prefs().tools.show_tool_groups_on_hover_in_toolbar
}

/// Which toolbar buttons draw the small corner triangle (#28431): none while the pointer opens their flyouts, else every
/// tool's, a one-tool slot's too, with the "…", Screen Mode and "Add or generate images" buttons. Quick Mask never does.
fn corner_marks(on_hover: bool) -> FlyoutMarks {
    if on_hover { FlyoutMarks::None } else { FlyoutMarks::Every }
}

/// The footer's Screen Mode button, whose press may open the full screen notice.
fn screen_mode_button(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let on_hover = opens_on_hover(app);
    let button = ScreenModeButton::new(app.ui.view.screen_mode).hover_opens(on_hover).marks(corner_marks(on_hover)).show(ui);
    crate::dialogs::full_screen_notice::after_button(app, ui, button.response.id);
}

/// The flyout of the "Add or generate images" button between passes.
#[derive(Clone, Copy, Default)]
struct AddImageFlyout {
    open: bool,
    /// How the open flyout follows the pointer, while the preference opens it on hover.
    hover: HoverOpen,
    /// The flyout's layer, once it has shown.
    layer: Option<egui::Id>,
    /// The press under way closed the flyout the pointer had opened, so its click does not open it again.
    closed_by_press: bool,
}

/// The footer's "Add or generate images" button (#16880): the picture-and-plus icon with the tool flyouts'
/// corner mark, while they have one ([`corner_marks`]), and that tooltip. A left or a right click opens its flyout to the button's right, holding the
/// single current entry "Add from device", which runs [`PLACE_IMAGE`] exactly as File > Place Embedded... does;
/// Escape or a click outside closes the flyout and changes nothing. While the preference
/// [`opens_on_hover`] is on (the default), the pointer alone opens the flyout and it closes once the pointer has
/// left; a left click on a flyout the pointer opened closes it and does not open it again, while a right click
/// opens it to stay. The open flyout takes the tooltip's place, so the tooltip is only there while the flyout is
/// closed or the preference is off. The entry is disabled while the File menu's row is. The ticket marks a
/// shortcut not measured, so the button has none.
///
/// `measuring` is the dock's measuring run of the rail. The framework skips sensing there, so the run's button reports
/// no click; keeping the open flag and the entry out of the run makes that a rule of this view and not an accident of
/// the pass, so one frame's click opens the flyout once and runs [`PLACE_IMAGE`] once (#16880).
fn add_image_button(app: &mut PhotocraftApp, ui: &mut egui::Ui, measuring: bool, key: egui::Id) {
    let tip = tl!("Add or generate images");
    let mut flyout = ui.ctx().data(|d| d.get_temp::<AddImageFlyout>(key)).unwrap_or_default();
    let mark = if corner_marks(opens_on_hover(app)) == FlyoutMarks::None { PopupMark::None } else { PopupMark::ToolGroup };
    let button = IconButton::new(IconSpec::svg(IconId::new("image-plus"))).label(tip.to_owned()).popup(PopupKind::Menu).popup_mark(mark);
    // A flyout that opens under the pointer stands where the tooltip would, so it takes the tooltip's place. The empty
    // tooltip says so: a button without any shows its label.
    let covered = flyout.open && opens_on_hover(app);
    let button = button.tooltip(if covered { String::new() } else { tip.to_owned() }).show(ui).response;
    if measuring {
        // The measuring pass drew its button; the flyout and its entry stay out of a run that only wants a height.
        return;
    }
    let mut open = flyout.open;
    // The button only senses the primary button; the right click reads the frame's pointer.
    let right = button.contains_pointer() && ui.input(|i| i.pointer.secondary_clicked());
    let click = clicked(&button);
    let mut step = None;
    if opens_on_hover(app) {
        let pressed = button.is_pointer_button_down_on() || click || right;
        let seen = HoverOpener::new(button.id, flyout.layer).pointer(button.hovered(), pressed).open(open);
        step = flyout.hover.follow(ui.ctx(), &seen);
        match step {
            Some(HoverStep::Open) => open = true,
            Some(HoverStep::Close) => {
                open = false;
                flyout.closed_by_press = pressed;
            }
            _ => {}
        }
    } else {
        // The preference went off under an open flyout: from here on it is one a click opened.
        flyout.hover = HoverOpen::default();
    }
    // A right click on a flyout the pointer opened, which the press above closed, opens it to stay.
    if right || (click && !flyout.closed_by_press) {
        open = !open;
    }
    if !button.is_pointer_button_down_on() {
        flyout.closed_by_press = false;
    }
    let mut ran = false;
    if open {
        let entry = [Entry::new(0_u8, tl!("Add from device")).checked(true).enabled(crate::menus::is_enabled(app, PLACE_IMAGE))];
        let popover = Popover::new(tip.to_owned(), Bind::bound(&mut open))
            .opened_by(&button)
            .overlay(|overlay| flyout.hover.layer(overlay.place(Place::anchored(Anchor::Response, FLYOUTS_OPEN, Align::Start))));
        let ctx = ui.ctx().clone();
        let show = || popover.show(ui, |ui, _| Menu::inline(tip.to_owned()).pick(ui, &entry).picked);
        let shown = if step == Some(HoverStep::Enter) { request_first_in(&ctx, show).0 } else { show() };
        flyout.layer = Some(shown.output.response.id);
        if shown.inner.flatten().is_some() {
            (ran, open) = (true, false);
        }
    }
    flyout.open = open;
    ui.ctx().data_mut(|d| d.insert_temp(key, flyout));
    if ran {
        let ctx = ui.ctx().clone();
        if let Err(e) = crate::menus::invoke(app, &ctx, PLACE_IMAGE, json!({})) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// The side of the toolbar its tool flyouts and "…" flyout open on: the end (the right in a
/// left-to-right layout) wherever the toolbar is docked or floats, as in the reference application, which opens them
/// to the right even when the toolbar sits on the right between the dock's columns. The overlay flips them to the
/// other side only when they would leave the window.
const FLYOUTS_OPEN: Side = Side::End;

/// The rail over `slots`, with the Extra Tools slot over `extras` in the Edit Toolbar button's cell while it holds tools
/// (#14620), its flyouts opening on `opens`, under the pointer and without the corner triangles with `on_hover`, and the "…" slot when `show_more` asks for it.
fn rail<'a>(
    slots: &'a Tracked<Vec<ToolSlot<Tool>>>,
    extras: &'a Tracked<ToolSlot<Tool>>,
    current: &'a Tool,
    remembered: &'a Tracked<LastUsed<Tool>>,
    opens: Side,
    show_more: bool,
    on_hover: bool,
) -> ToolRail<'a, Tool> {
    // A double-click on a tool's button opens its group's flyout, as in the reference application (#17745); Hand,
    // Zoom and Rotate View keep their view actions below as well.
    let rail = ToolRail::new(Label::Empty, slots, current, remembered).extras(extras).opens(opens).flyout_marks(corner_marks(on_hover)).double_click_flyouts();
    let rail = if on_hover { rail.hover_flyouts() } else { rail };
    // Without the "…" slot the rail lays out its tool slots alone (#14622), the Extra Tools with it.
    let rail = if show_more { rail.edit_toolbar(tl!("Edit Toolbar…").to_string()) } else { rail };
    // The "…" button is drawn selected while its pseudo-tool is current (#17833).
    if *current == Tool::EditToolbar { rail.edit_toolbar_current() } else { rail }
}

/// The footer's view: the app it reads, which its version stands for, the rail's columns, which lay its buttons
/// out side by side or stacked, and whether this is the dock's measuring run, which draws the footer inert.
#[derive(MemoProps)]
struct FooterProps<'a> {
    version: u64,
    columns: usize,
    measuring: bool,
    #[memo_props(covered_by = "version", reason = "the footer's version holds everything the footer shows of the app")]
    app: &'a mut PhotocraftApp,
}

/// The rail's footer, a memoized view: it replays while [`region_versions::toolbar_footer`](super::region_versions::toolbar_footer)
/// holds and no input reaches it. The rail replays its tool buttons but calls its footer every pass, and running the
/// chips and the buttons was more than half of the toolbar's time in a frame whose pointer only moved over the
/// canvas (#15493).
fn footer(app: &mut PhotocraftApp, ui: &mut egui::Ui, rail: RailFooter, measuring: bool) {
    let version = super::region_versions::toolbar_footer(app);
    let props = FooterProps { version, columns: rail.columns, measuring, app };
    let _ = MemoView::new("photocraft.toolbar_footer", props, |props: &mut FooterProps<'_>, ui: &mut egui::Ui| {
        footer_now(props.app, ui, props.columns, props.measuring)
    })
    .show(ui);
}

/// The footer's content: the colour chips, then the Quick Mask and Screen Mode buttons, and the Add or generate images
/// button (#16880), each drawn only while its Show flag is on (#14622, #25470). The footer's version holds the flags.
fn footer_now(app: &mut PhotocraftApp, ui: &mut egui::Ui, columns: usize, measuring: bool) {
    let (_, show_colors, show_quick_mask, show_screen_mode, show_add_images) = shown(app);
    // The Add or generate images flyout's open flag is kept under an id of the footer, not of the button, so a footer
    // that stops drawing the button (its Show flag off) can drop the flag: switched on again, the button comes back
    // with its flyout closed.
    let flyout_key = ui.scope_id().with("add-image-flyout");
    if !show_add_images {
        ui.ctx().data_mut(|d| d.remove_temp::<AddImageFlyout>(flyout_key));
    }
    if show_colors {
        color_chips(app, ui, columns);
    }
    let row = || Row::new().fill_width().align(RowAlign::Center).gap(Gap::Tight);
    if columns > 1 {
        if !(show_quick_mask || show_screen_mode || show_add_images) {
            return;
        }
        // As in the reference application (#32153), Quick Mask has a row of its own, at its start, and Screen Mode and
        // Add or generate images share the next. The cells are the tool grid's, centred in the rail as it is, so the
        // buttons line up with the tool columns; each button sits in the middle of its cell.
        let env = craft::ui::runtime::env::Env::of(ui);
        let cell = ColumnWidth::Fixed(env.get::<RailDensity>().button(&env.tokens));
        row().show(ui, |ui, _| {
            Grid::of_columns(vec![cell; columns]).fit(GridFit::Fixed).gap(Gap::Tight).show(ui, |ui, _| {
                if show_quick_mask {
                    row().show(ui, |ui, _| quick_mask_button(app, ui));
                    (1..columns).for_each(|_| empty_cell(ui));
                }
                if show_screen_mode {
                    row().show(ui, |ui, _| screen_mode_button(app, ui));
                }
                if show_add_images {
                    row().show(ui, |ui, _| add_image_button(app, ui, measuring, flyout_key));
                }
            });
        });
    } else {
        // The mode and image buttons can have different widths. Give each its own centered row.
        Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
            if show_quick_mask {
                row().show(ui, |ui, _| quick_mask_button(app, ui));
            }
            if show_screen_mode {
                row().show(ui, |ui, _| screen_mode_button(app, ui));
            }
            if show_add_images {
                row().show(ui, |ui, _| add_image_button(app, ui, measuring, flyout_key));
            }
        });
    }
}

/// What the rail's measured height depends on: the width and room it is laid out in, the slots (the same `Arc` while
/// the preferences are the same), the Show flags, where its flyouts open, and the scale, direction and resolved
/// tokens (theme, density, text size) it is drawn with. The current and remembered tools change which icon a button
/// shows, not its size, and the footer's buttons keep their sizes whatever they show.
#[derive(Clone)]
struct MeasureKey {
    width: u32,
    room: [u32; 2],
    slots: super::tool_commands::RailSlots,
    /// The Show flags, which the open Customize Toolbar dialog changes without a new `slots` (#28257).
    shown: (bool, bool, bool, bool, bool),
    opens: Side,
    pixels_per_point: u32,
    rtl: bool,
    tokens: std::sync::Arc<craft::ui::style::UiTokens>,
}

impl PartialEq for MeasureKey {
    fn eq(&self, other: &Self) -> bool {
        (self.width, self.room, self.shown, self.opens, self.pixels_per_point, self.rtl)
            == (other.width, other.room, other.shown, other.opens, other.pixels_per_point, other.rtl)
            && std::sync::Arc::ptr_eq(&self.slots, &other.slots)
            && std::sync::Arc::ptr_eq(&self.tokens, &other.tokens)
    }
}

/// The height of the toolbar's rail laid out `width` wide: as many tool columns as `width` holds, with the footer.
///
/// The dock asks for it on every frame before it shows the rail, and a measuring run of the rail (every tool button
/// and the footer, each resolving its command) was the largest part of the UI pass (#15493). The last height is kept
/// with what it depends on ([`MeasureKey`]) and measured again only when one of them changes.
pub(crate) fn measure(app: &mut PhotocraftApp, ui: &egui::Ui, width: f32) -> f32 {
    thread_local! {
        static LAST: std::cell::RefCell<Option<(MeasureKey, f32)>> = const { std::cell::RefCell::new(None) };
    }
    let key = measure_key(app, ui, width);
    if let Some(height) = LAST.with(|last| last.borrow().as_ref().filter(|(kept, _)| *kept == key).map(|(_, height)| *height)) {
        return height;
    }
    let height = measure_now(app, ui, width);
    LAST.with(|last| *last.borrow_mut() = Some((key, height)));
    height
}

/// What the rail's height laid out `width` wide in `ui` depends on ([`MeasureKey`]).
fn measure_key(app: &PhotocraftApp, ui: &egui::Ui, width: f32) -> MeasureKey {
    let env = craft::ui::runtime::env::Env::of(ui);
    let room = ui.available_size();
    MeasureKey {
        width: width.to_bits(),
        room: [room.x.to_bits(), room.y.to_bits()],
        slots: app.toolbar_slots.get(&app.session.prefs),
        shown: shown(app),
        opens: FLYOUTS_OPEN,
        pixels_per_point: ui.ctx().pixels_per_point().to_bits(),
        rtl: env.direction.is_rtl(),
        tokens: std::sync::Arc::clone(&env.tokens),
    }
}

/// What [`fit_steps`] depends on: what the rail's height depends on, measured in the toolbar's group, and the column's
/// own steps.
type FitKey = (MeasureKey, u16);

/// The tool columns the docked toolbar shows in a group `room` tall, when its column's own width is `steps` columns
/// (#13426): `None` while the rail with its footer fits `room` at that width, else the fewest more columns at which
/// it fits, or every column when none does. `None` also when the column already has every column, where there is
/// nothing more to add. The column keeps its own steps in the workspace, so the toolbar goes back to the width the
/// user chose once the window is tall enough again.
///
/// The answer is kept with what it depends on (the room, the steps and what the rail's height depends on) and found
/// again only when one of them changes: finding it measures the rail at each width it tries.
pub(crate) fn fit_steps(app: &mut PhotocraftApp, ui: &egui::Ui, room: f32, steps: u16) -> Option<u16> {
    thread_local! {
        static LAST: std::cell::RefCell<Option<(FitKey, Option<u16>)>> = const { std::cell::RefCell::new(None) };
    }
    let key = (measure_key(app, ui, room), steps);
    if let Some(fit) = LAST.with(|last| last.borrow().as_ref().filter(|(kept, _)| *kept == key).map(|(_, fit)| *fit)) {
        return fit;
    }
    let grid = DockGrid::rail(cells(app)).resolved(&DockSizes::of(ui.ctx()));
    let fit = if grid.valid() {
        let steps = grid.clamp(steps);
        let mut height = |width: f32| measure_now(app, ui, width);
        // The slack the dock allows a stepped column's content: the rounding of laid-out sizes.
        let fits = height(grid.width(steps)) <= room + 0.5;
        if fits { None } else { Some(grid.steps_above_for_height(steps, room, height)).filter(|to| *to > steps) }
    } else {
        None
    };
    LAST.with(|last| *last.borrow_mut() = Some((key, fit)));
    fit
}

/// [`measure`] without the kept height: a measuring run of the rail.
fn measure_now(app: &mut PhotocraftApp, ui: &egui::Ui, width: f32) -> f32 {
    let slots = app.toolbar_slots.get(&app.session.prefs);
    let extras = app.toolbar_slots.extras(&app.session.prefs);
    let remembered = app.toolbar_slots.remembered(last_used(&slots, &extras, &app.ui.group_tools));
    // While Fill is open the Eyedropper shows as current (`canvas_input::shown_tool`); the selected tool stays.
    let current = crate::dialogs::canvas_input::shown_tool(app);
    let opens = FLYOUTS_OPEN;
    let (show_more, ..) = shown(app);
    rail(&slots, &extras, &current, &remembered, opens, show_more, opens_on_hover(app)).measure_rail(ui, width, |ui, at| footer(app, ui, at, true)).y
}

/// Whether `tool` is the one its slot's button shows: the current tool when the slot holds it, else the slot's
/// remembered tool, else its first. A click on the button selects it; a flyout row can pick any other tool of the slot.
fn is_shown(slots: &[ToolSlot<Tool>], extras: &ToolSlot<Tool>, current: &Tool, remembered: &LastUsed<Tool>, tool: Tool) -> bool {
    let Some(slot) = slots.iter().chain(std::iter::once(extras)).find(|slot| slot.tools.iter().any(|held| held.id == tool)) else { return false };
    let held = |tool: &Tool| slot.tools.iter().any(|held| held.id == *tool);
    let shown = if held(current) { Some(*current) } else { remembered.get(slot.id).copied().filter(held).or_else(|| slot.tools.first().map(|held| held.id)) };
    shown == Some(tool)
}

/// The tool palette: a `ToolRail` over the slots, with the colour chips and then the Quick Mask, Screen Mode and
/// Add or generate images buttons in its footer. The Toolbar panel's group view shows it in the group's full rect; the
/// rail takes as many tool columns as the rect's width holds.
///
/// A frame can run this twice. Every outcome comes from the pass's own widgets (a click, a drop), and the slots and
/// remembered tools are read again at the start of each pass, so a second pass applies only its own input.
pub fn toolbar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let slots = app.toolbar_slots.get(&app.session.prefs);
    let extras = app.toolbar_slots.extras(&app.session.prefs);
    let remembered = app.toolbar_slots.remembered(last_used(&slots, &extras, &app.ui.group_tools));
    // While Fill is open the Eyedropper shows as current (`canvas_input::shown_tool`); the selected tool stays.
    let current = crate::dialogs::canvas_input::shown_tool(app);
    let opens = FLYOUTS_OPEN;
    // The rail takes its current tool as the last one used in its group. A shown tool that isn't the selected one is no
    // choice of the user's, so what the rail reports as last used is dropped then.
    let shows_selected = current == app.ui.tool;
    let (show_more, ..) = shown(app);
    // Rich Tooltips (#17389): a tool's button and flyout row show its card in place of the plain label.
    let cards = tool_cards::ToolCards::new(app);
    let out =
        rail(&slots, &extras, &current, &remembered, opens, show_more, opens_on_hover(app)).tips(&cards).show_rail(ui, |ui, at| footer(app, ui, at, false));
    crate::haptics::on_flyout(app, out.flyout);

    // A click on another tool with a Perspective Crop quad pending asks "Crop the image?" first (#11969): the tool and the
    // double click wait for the answer.
    // Only a click on a slot's shown tool asks: a flyout's other rows keep switching at once (not measured).
    let asked =
        out.select.is_some_and(|tool| is_shown(&slots, &extras, &current, &remembered, tool) && crate::perspective_crop_ui::ask_before_switch(app, tool));
    if let Some(tool) = out.select.filter(|_| !asked) {
        crate::tool_memory::select(app, tool);
    }
    // A double click on Hand fits the image on screen, Rotate View resets its angle, and Zoom shows it at 100%; with no document open there
    // is nothing to do. The framework reports no double click after a modified click.
    match out.double_clicked.filter(|_| !asked) {
        Some(Tool::Hand) => {
            let _ = crate::menus::invoke(app, &ctx, "view.fitOnScreen", json!({}));
        }
        Some(Tool::Zoom) => {
            let _ = crate::menus::invoke(app, &ctx, "view.actualPixels", json!({}));
        }
        Some(Tool::RotateView) => {
            let _ = crate::menus::invoke(app, &ctx, "view.resetView", json!({}));
        }
        _ => {}
    }
    if shows_selected && let Some(next) = &out.last_used {
        for slot in slots.iter().chain(std::iter::once(&**extras)) {
            if let Some(tool) = next.get(slot.id)
                && remembered.get(slot.id) != Some(tool)
            {
                app.ui.remember_group_tool(*tool);
            }
        }
    }
    // A click on the Edit Toolbar cell while Extra Tools is empty (not the release ending a hold, which opens its flyout,
    // #17831) makes its pseudo-tool current and opens nothing, as in the reference application (#17833). The Edit
    // Toolbar row of its flyout or of the Extra Tools slot's flyout opens Customize Toolbar, as Edit › Toolbar… does
    // (#14616).
    if out.edit_toolbar_clicked {
        crate::tool_memory::select(app, Tool::EditToolbar);
    }
    if out.edit_toolbar_row {
        // As the greyed Edit › Toolbar…: Done could not keep the changes while comparing.
        if crate::canvas::compare_split::blocks(app, "edit.toolbar") {
            app.ui.status = crate::canvas::compare_split::refusal();
            app.ui.status_error = true;
            return;
        }
        crate::prefs_ui::open_customize_toolbar(app);
    }
}

/// Photoshop's foreground / background colour chips: `SwatchPair` in host-picker mode, the
/// foreground in front, Default Colors (D) and Switch Colors (X) over them, centred in the tool
/// column.
fn chip_pair<'a>(app: &PhotocraftApp, active: &'a mut Well) -> SwatchPair<'a> {
    let [fg, bg] = chip_colors(app);
    // With the Eyedropper in hand a chip's colour is sampled instead of edited (#11012), and the well says so.
    let sample = app.ui.tool == Tool::Eyedropper;
    let fg_label = if sample { tl!("Sample the foreground color") } else { tl!("Set foreground color") };
    let bg_label = if sample { tl!("Sample the background color") } else { tl!("Set background color") };
    let wells = [PairWell::new(fg_label, crate::panels::color::srgba(fg)), PairWell::new(bg_label, crate::panels::color::srgba(bg))];
    SwatchPair::new(tl!("Colors"), wells, Bind::bound(active))
        .popover(false)
        .click_activates(false)
        .default_button(tl!("Default Foreground and Background Colors (D)"))
        .swap_button(tl!("Switch Foreground and Background Colors (X)"))
}

/// The foreground and background as the chips draw them. In a Bitmap or 8-bit Grayscale document each is drawn as
/// its grey equivalent in the Gray working space (red 255,0,0 as 129,129,129); the stored colours keep their RGB
/// values. In a Duotone document each is drawn as its grey prints in the document's inks (#28507). Other modes, and
/// Grayscale at 16 and 32 bit, draw the colours as they are (#17605, #27767).
/// In Quick Mask, or with a layer mask or an ordinary alpha channel targeted, every mode draws them in grey (#17490).
/// A smart filter mask draws as a layer mask does (#28513).
/// With one colour channel of an RGB document targeted they are greys too (#17567). An 8-bit Lab document draws the
/// Bitmap greys with one channel, a layer mask or an alpha channel targeted (#28562).
/// An RGB 32-bit document holds linear light, so its composite draws the colours encoded to sRGB (#27759);
/// a component above 1.0 keeps its stored value.
pub(crate) fn chip_colors(app: &PhotocraftApp) -> [[f32; 4]; 2] {
    let tools = &app.session.tools;
    let colors = [tools.foreground, tools.background];
    let lab8 = app.session.active().is_some_and(|st| st.doc.mode == ColorMode::Lab && st.doc.depth == SampleType::U8);
    // The chips show the tone of the current swatches on a mask or an ordinary alpha channel, and in Quick Mask (#17490).
    let mask = tools.quick_mask_on || app.layer_mask_targeted() || app.filter_mask_targeted();
    if mask || crate::panels::color::alpha_target(app) {
        // Lab was measured with a layer mask and an alpha channel, not in Quick Mask, which keeps the plain level (#28562).
        if lab8 && !tools.quick_mask_on {
            return colors.map(|c| grey_equivalent(&app.session, c).unwrap_or(c));
        }
        // In an RGB 8-bit document a layer mask and Quick Mask draw the grey as the Gray working space shows it
        // (#27758); a filter mask follows the layer mask (#28513), its own grey was not measured. An alpha channel
        // and other documents were not measured and keep the plain level.
        let rgb8 = app.session.active().is_some_and(|st| st.doc.mode == ColorMode::Rgb && st.doc.depth == photocraft_doc::SampleType::U8);
        if mask && rgb8 && !crate::panels::color::alpha_target(app) {
            return colors.map(|c| channel_grey(&app.session, c).unwrap_or(c));
        }
        return colors.map(|c| {
            let g = photocraft_color::convert::rgb_to_gray([c[0], c[1], c[2]]).clamp(0.0, 1.0);
            [g, g, g, c[3]]
        });
    }
    // An 8-bit Grayscale document draws the greys a Bitmap document draws (#27767).
    if app.session.active().is_some_and(|st| st.doc.mode == ColorMode::Grayscale && st.doc.depth == SampleType::U8) {
        return colors.map(|c| grey_equivalent(&app.session, c).unwrap_or(c));
    }
    // Exactly one colour channel of an RGB document targeted: the chips draw the grey level that painting the colour
    // there writes, as the Gray working space shows it (#17567). An 8-bit Lab document draws the colour's own grey in
    // that space instead, not the level painting writes (#28562). Two channels keep the stored colours, and so do the
    // other modes and Lab at 16 bit, which were not measured.
    let one_channel = photocraft_engine::color_channels::selected(&app.session).is_some_and(|c| c.len() == 1);
    if one_channel && lab8 {
        return colors.map(|c| grey_equivalent(&app.session, c).unwrap_or(c));
    }
    if one_channel && app.session.active().is_some_and(|st| st.doc.mode == ColorMode::Rgb) {
        return colors.map(|c| channel_grey(&app.session, c).unwrap_or(c));
    }
    // Two targeted channels keep the stored colours.
    let linear = app.session.active().is_some_and(|st| st.doc.mode == ColorMode::Rgb && st.doc.depth == SampleType::F32)
        && photocraft_engine::color_channels::selected(&app.session).is_none();
    if linear {
        let encode = |v: f32| if v > 1.0 { v } else { photocraft_color::convert::linear_to_srgb(v) };
        return colors.map(|[r, g, b, a]| [encode(r), encode(g), encode(b), a]);
    }
    match app.session.active().map(|st| &st.doc) {
        Some(doc) if doc.mode == ColorMode::Bitmap => colors.map(|c| grey_equivalent(&app.session, c).unwrap_or(c)),
        Some(doc) if doc.mode == ColorMode::Duotone => colors.map(|c| ink_equivalent(&app.session, doc, c).unwrap_or(c)),
        _ => colors,
    }
}

/// A tool colour (stored as sRGB) as a Duotone document prints it (#28507): the whole 8-bit level it has in the
/// document's gray profile, through the document's inks, as Image › Mode › RGB Color turns that level into a colour.
/// `None` without inks or when the conversion fails.
fn ink_equivalent(session: &photocraft_engine::Session, doc: &photocraft_doc::Document, c: [f32; 4]) -> Option<[f32; 4]> {
    let duotone = doc.duotone.as_ref().filter(|d| !d.inks.is_empty())?;
    let srgb = Arc::new(craft::cms::Builtin::Srgb.profile().clone());
    let opts = craft::cms::TransformOptions { intent: craft::cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let mut gray = [0.0f32; 16];
    craft::cms::cached(&srgb, &session.color().document_profile(doc), opts).ok()?.eval(&[c[0], c[1], c[2]], &mut gray).ok()?;
    let level = gray[0].is_finite().then(|| (gray[0].clamp(0.0, 1.0) * 255.0).round() / 255.0)?;
    let [r, g, b] = duotone.render(level);
    Some([r, g, b, c[3]])
}

/// What a one-channel or mask target shows for a tool colour (#17567, #27758): the flat 8-bit grey level a brush
/// writes there (`0.30 R + 0.59 G + 0.11 B`, as `mask_rgb_gray` in the paint engine: 0,0,255 writes 28),
/// read in the Gray working space and drawn in sRGB (0,0,255 shows 40, 255,255,0 shows 233, 220,30,30 shows 110).
/// `None` when a conversion fails.
fn channel_grey(session: &photocraft_engine::Session, c: [f32; 4]) -> Option<[f32; 4]> {
    let level = ((0.30 * f64::from(c[0]) + 0.59 * f64::from(c[1]) + 0.11 * f64::from(c[2])) * 255.0).round_ties_even();
    draw_grey_level(&chip_gray(session), level, c[3])
}

/// A tool colour (stored as sRGB, whatever the RGB working space) as the whole 8-bit level it has in the Gray
/// working space, drawn in sRGB (red is level 107 and shows 129); `None` when a conversion fails.
fn grey_equivalent(session: &photocraft_engine::Session, c: [f32; 4]) -> Option<[f32; 4]> {
    grey_equivalent_in(&chip_gray(session), c)
}

/// [`grey_equivalent`] in the gray space `space` (as [`gray_space`] gives it).
pub(crate) fn grey_equivalent_in(space: &(std::sync::Arc<craft::cms::Profile>, f64), c: [f32; 4]) -> Option<[f32; 4]> {
    let level = gray_level(space, c)? * 255.0;
    draw_grey_level(space, level.round_ties_even(), c[3])
}

/// A tool colour (stored as sRGB) as its level in the gray space `space` (as [`gray_space`] gives it), unrounded,
/// 0 black to 1 white: red is about 107/255 in Dot Gain 20 %. `None` when a conversion fails.
pub(crate) fn gray_level((gray, gamma): &(std::sync::Arc<craft::cms::Profile>, f64), c: [f32; 4]) -> Option<f64> {
    let srgb = std::sync::Arc::new(craft::cms::Builtin::Srgb.profile().clone());
    let opts = craft::cms::TransformOptions { intent: craft::cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let mut g = [0.0f32; 16];
    craft::cms::cached(&srgb, gray, opts).ok()?.eval(&[c[0], c[1], c[2]], &mut g).ok()?;
    let level = f64::from(g[0]).clamp(0.0, 1.0).powf(1.0 / gamma);
    level.is_finite().then_some(level)
}

/// The Gray working space the chips convert through: a profile, and the gamma from a level to that profile's value.
///
/// The default Dot Gain 20 % is taken by its definition, 50 % ink printing as 70 % (a gamma of `ln 0.3 / ln 0.5`,
/// about 1.737), over linear light. The built-in profile's fitted 1.732 draws up to 0.3 levels lighter, which rounds
/// red to 130 where the reference application draws 129 (#18311). The resolved profile decides, not its id, so an
/// alias and an id that falls back to the default count too.
pub(crate) fn chip_gray(session: &photocraft_engine::Session) -> (std::sync::Arc<craft::cms::Profile>, f64) {
    gray_space(session.color().working(ColorMode::Grayscale))
}

/// A gray profile as the space [`chip_gray`] and the Color panel convert through: Dot Gain 20 % by its definition
/// (see [`chip_gray`]), any other profile as it is. A document's embedded copy of Dot Gain 20 % counts by its colours.
pub(crate) fn gray_space(profile: std::sync::Arc<craft::cms::Profile>) -> (std::sync::Arc<craft::cms::Profile>, f64) {
    if is_dot_gain_20(&profile) { (std::sync::Arc::new(craft::cms::builtin::linear_gray().clone()), 0.3f64.ln() / 0.5f64.ln()) } else { (profile, 1.0) }
}

/// Whether the Gray working space is Dot Gain 20 %.
pub(crate) fn working_gray_is_dot_gain_20(session: &photocraft_engine::Session) -> bool {
    is_dot_gain_20(&session.color().working(ColorMode::Grayscale))
}

/// Whether `profile` is Dot Gain 20 %: the built-in, or a copy that describes the same colours (`same_colors`, so the
/// profile another application embeds counts too). The colour comparison runs once per profile content: the verdicts are
/// kept per content hash beside the profile they were given for, and a hash hit counts only when the bytes are the same
/// (the hash is 64 bits, so another profile can share it).
pub(crate) fn is_dot_gain_20(profile: &craft::cms::Profile) -> bool {
    type Verdicts = std::collections::HashMap<u64, Vec<(craft::cms::Profile, bool)>>;
    static SAME: std::sync::OnceLock<std::sync::Mutex<Verdicts>> = std::sync::OnceLock::new();
    let dot_gain = craft::cms::Builtin::DotGain20Compat.profile();
    if *profile == *dot_gain {
        return true;
    }
    let key = profile.content_hash();
    let mut seen = SAME.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, verdict)) = seen.get(&key).and_then(|judged| judged.iter().find(|(known, _)| known.same_bytes(profile))) {
        return *verdict;
    }
    if seen.values().map(Vec::len).sum::<usize>() >= 256 {
        seen.clear();
    }
    let verdict = profile.same_colors(dot_gain);
    seen.entry(key).or_default().push((profile.clone(), verdict));
    verdict
}

/// An 8-bit grey level (0..=255) of a gray space (as [`gray_space`] gives it) in the sRGB the chips draw in.
pub(crate) fn draw_grey_level((gray, gamma): &(std::sync::Arc<craft::cms::Profile>, f64), level: f64, alpha: f32) -> Option<[f32; 4]> {
    let value = (level / 255.0).clamp(0.0, 1.0).powf(*gamma) as f32;
    let srgb = std::sync::Arc::new(craft::cms::Builtin::Srgb.profile().clone());
    let opts = craft::cms::TransformOptions { intent: craft::cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let mut out = [0.0f32; 16];
    craft::cms::cached(gray, &srgb, opts).ok()?.eval(&[value], &mut out).ok()?;
    let [r, g, b] = [out[0], out[1], out[2]];
    [r, g, b].iter().all(|v| v.is_finite()).then(|| [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0), alpha])
}

/// The colour chips: a click on a chip opens the Color Picker for that colour (Photoshop), except
/// with the Eyedropper in hand, where the chip's colour is sampled instead (#11012). A press let go away from its chip
/// opens that chip's Color Picker too, and does nothing with the Eyedropper (#27766).
///
/// With more than one tool column the pair is larger, as in the reference application (#27035): as wide as a whole
/// one-column rail, padding included, which is about one and a half times the pair a one-column rail holds.
pub(super) fn color_chips(app: &mut PhotocraftApp, ui: &mut egui::Ui, columns: usize) {
    let mut active = Well::Primary;
    let shown = Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
        let pair = chip_pair(app, &mut active);
        if columns <= 1 {
            return pair.show(ui);
        }
        let mut pair = pair.fill_width(true);
        let width = craft::ui::runtime::env::Env::of(ui).tokens.size.rail.width;
        let size = pair.measure_in(ui, Proposal::Width(width));
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        pair.show_at(ui, rect)
    });
    let Some(out) = shown.inner else { return };
    match out.clicked {
        Some(Well::Secondary) => {
            chip_action(app, "background");
        }
        Some(_) => {
            chip_action(app, "foreground");
        }
        None => {}
    }
    // As in the reference application (#27766). With the Eyedropper in hand this release was not measured.
    if let Some(well) = out.released_away
        && app.ui.tool != Tool::Eyedropper
    {
        chip_action(app, if well == Well::Secondary { "background" } else { "foreground" });
    }
    if out.swap {
        chip_command(app, "tools.swapColors");
    }
    if out.defaults {
        chip_command(app, "tools.defaultColors");
    }
}

/// Run Switch Colors or Default Colors from the chips. As in Photoshop, characters highlighted
/// in the type layer being edited take the new foreground colour, like picking one (#5690).
fn chip_command(app: &mut PhotocraftApp, id: &str) {
    if app.run(id, json!({})).is_ok() {
        crate::type_tool::foreground_changed(app);
    }
}

#[cfg(test)]
#[path = "../toolbar_bitmap_swatch_tests.rs"]
mod toolbar_bitmap_swatch_tests;

#[cfg(test)]
#[path = "../toolbar_duotone_swatch_tests.rs"]
mod toolbar_duotone_swatch_tests;

#[cfg(test)]
#[path = "../toolbar_swatch_lab_channel_tests.rs"]
mod toolbar_swatch_lab_channel_tests;

#[cfg(test)]
#[path = "../toolbar_mask_swatch_grey_level_tests.rs"]
mod toolbar_mask_swatch_grey_level_tests;

#[cfg(test)]
#[path = "../toolbar_swatch_grey_channel_tests.rs"]
mod toolbar_swatch_grey_channel_tests;

#[cfg(test)]
#[path = "../toolbar_swatch_drag_off_tests.rs"]
mod toolbar_swatch_drag_off_tests;

#[cfg(test)]
#[path = "../toolbar_32_bit_swatch_tests.rs"]
mod toolbar_32_bit_swatch_tests;

#[cfg(test)]
#[path = "../screen_mode_button_shift_click_tests.rs"]
mod screen_mode_button_shift_click_tests;

/// A colour chip was clicked, or pressed and let go elsewhere without the Eyedropper in hand.
/// Every tool but the Eyedropper edits the colour in the Color
/// Picker, as Photoshop's chips do. With the Eyedropper in hand a chip is sampled like a pixel
/// of the canvas (#11012): a chip click always lands on the foreground, so the background
/// chip's colour moves into it and the replaced foreground falls to the background — Photoshop's
/// own behaviour, a swap — while the foreground chip is already where it would be sampled to
/// and changes nothing.
fn chip_action(app: &mut PhotocraftApp, chip: &str) {
    if app.ui.tool != Tool::Eyedropper {
        crate::color_picker_ui::open(app, chip);
        return;
    }
    if chip == "background" {
        chip_command(app, "tools.swapColors");
    }
}

#[cfg(test)]
#[path = "../toolbar_swatches_filter_mask_tests.rs"]
mod toolbar_swatches_filter_mask_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn chips(tool: Tool) -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.ui.tool = tool;
        app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
        app.session.tools.background = [0.0, 0.0, 1.0, 1.0];
        app
    }

    /// #11012: with the Eyedropper, a chip click samples instead of editing.
    #[test]
    fn the_eyedropper_samples_the_chips_instead_of_editing_them() {
        let mut app = chips(Tool::Eyedropper);
        chip_action(&mut app, "background");
        assert_eq!(app.session.tools.foreground, [0.0, 0.0, 1.0, 1.0], "the background colour became the foreground");
        assert_eq!(app.session.tools.background, [1.0, 0.0, 0.0, 1.0], "the replaced foreground fell to the background");
        chip_action(&mut app, "foreground");
        assert_eq!(app.session.tools.foreground, [0.0, 0.0, 1.0, 1.0], "the foreground chip is already where it samples to");
        assert_eq!(app.session.tools.background, [1.0, 0.0, 0.0, 1.0], "and does not swap");
        assert!(crate::color_picker_ui::top(&app).is_none(), "the Eyedropper opens no Color Picker");
        // Every other tool keeps the chips' Photoshop edit behaviour.
        let mut app = chips(Tool::Brush);
        chip_action(&mut app, "background");
        assert_eq!(app.session.tools.foreground, [1.0, 0.0, 0.0, 1.0], "the Brush click edits, it does not swap");
        assert_eq!(app.session.tools.background, [0.0, 0.0, 1.0, 1.0]);
        let picker = crate::color_picker_ui::top(&app).expect("the chip opens the Color Picker");
        assert!(
            matches!(crate::color_picker_ui::target(&app, picker), Some(crate::color_picker_ui::PickTarget::Background)),
            "the background chip edits the background"
        );
        let mut app = chips(Tool::Brush);
        chip_action(&mut app, "foreground");
        assert_eq!(app.session.tools.foreground, [1.0, 0.0, 0.0, 1.0], "the foreground chip edits too");
        assert_eq!(app.session.tools.background, [0.0, 0.0, 1.0, 1.0]);
        let picker = crate::color_picker_ui::top(&app).expect("the foreground chip opens the Color Picker");
        assert!(
            matches!(crate::color_picker_ui::target(&app, picker), Some(crate::color_picker_ui::PickTarget::Foreground)),
            "the foreground chip edits the foreground"
        );
    }
}

#[cfg(test)]
#[path = "../toolbar_grayscale_swatch_tests.rs"]
mod toolbar_grayscale_swatch_tests;
