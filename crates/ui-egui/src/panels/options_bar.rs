//! The options bar: the framework's `Bar` with its grip, the Home button, the active tool's icon and the members of the
//! active tool. The tools' own members live with their tools; this file orders them and hosts the bar's commit and
//! cancel buttons. Where the bar sits (docked under the menu bar or floating) is the workspace's
//! ([`set_options_place`](crate::workspace_ui::set_options_place)).

use std::ops::RangeInclusive;

use craft::behavior::overlay::Align;
use craft::behavior::{EditEvents, IconId, NumberCodec};
use craft::ui::bars::{Bar, BarCommands, BarHome, BarKind, BarOutput, BarTool};
use craft::ui::buttons::{IconButton, PopupMark, ToggleButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Gap, MemoProps, MemoView, Outbox, PopupKind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::display::Divider;
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::menu::Menu;
use craft::ui::runtime::commands::{CommandState, Commands as _};
use craft::ui::runtime::env::{Env, Label, UnitKind, WheelScope, with_env};
use craft::ui::shell::BarGrip;
use craft::ui::text::{NumberField, NumberKeys, RangeAlert};
use photocraft_paint::BrushSettings;

use photocraft_doc::BlendMode;

use super::{PhotocraftApp, Tool, Value, icons, json};
use crate::retouch_ui::bar::history::{BrushToggle, brush_angle, brush_toggle};
use paint::PaintMode;

pub(crate) mod fill;
mod navigate;
mod paint;
mod popup_focus;
pub(crate) use popup_focus::editor_asked as popup_focus_editor_asked;
pub(crate) use popup_focus::hand_back as hand_back_popup_focus;
pub(crate) mod selection;
mod tool_preset_picker;
#[cfg(test)]
pub(crate) use tool_preset_picker::forget_resized as forget_tool_preset_picker_resized;
pub(crate) use tool_preset_picker::raw_keys as tool_preset_picker_keys;

/// The right-click menu of the tool icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Reset {
    /// Reset Tool.
    Tool,
    /// Reset All Tools.
    All,
}

impl Reset {
    /// The menu command the row runs.
    fn command(self) -> &'static str {
        match self {
            Reset::Tool => "tool.reset",
            Reset::All => "tool.resetAll",
        }
    }
}

/// What the bar's commit and cancel buttons end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum End {
    /// The Transform Symmetry session.
    Symmetry,
    /// The live crop.
    Crop,
    /// The Perspective Crop's pending crop.
    PerspectiveCrop,
    /// The Remove or Content-Aware Move edit that waits for an answer.
    Retouch,
    /// The text being typed.
    Type,
}

/// The commit and cancel buttons of the bar and what they end.
struct Ending {
    end: End,
    commit: Label,
    cancel: Label,
    /// Whether the two cells answer; `false` draws them greyed (#12545).
    enabled: bool,
}

/// Whether `tool` is one of the four type tools.
fn is_type_tool(tool: Tool) -> bool {
    matches!(tool, Tool::Type | Tool::VerticalType | Tool::HorizontalTypeMask | Tool::VerticalTypeMask)
}

/// The edit the bar's commit and cancel buttons belong to, if one is waiting. A bar carries at most one pair.
fn ending(app: &PhotocraftApp, tool: Tool) -> Option<Ending> {
    if app.ui.transform.is_some() {
        return None;
    }
    let pair = |end, commit: &str, cancel: &str| Some(Ending { end, commit: commit.to_owned().into(), cancel: cancel.to_owned().into(), enabled: true });
    if crate::symmetry_ui::is_open(app) {
        return pair(End::Symmetry, tl!("Commit"), tl!("Cancel"));
    }
    match tool {
        Tool::Crop if crate::crop_ui::bar::commits_shown(app) => pair(End::Crop, tl!("Commit current crop operation"), tl!("Cancel current crop operation")),
        Tool::PerspectiveCrop if crate::perspective_crop_ui::commit_shown(app) => pair(End::PerspectiveCrop, tl!("Commit"), tl!("Cancel")),
        tool if is_type_tool(tool) && app.ui.text_edit.is_some() => pair(End::Type, tl!("Commit any current edits"), tl!("Cancel any current edits")),
        // Remove keeps its pair on the bar, greyed while nothing waits (#12545).
        tool => crate::retouch_ui::bar::cells(app, tool).map(|p| Ending { end: End::Retouch, commit: p.commit, cancel: p.cancel, enabled: p.enabled }),
    }
}

/// Whether the bar's own buttons (Home, the tool icon with its preset picker, Share and the workspace switcher) are
/// greyed: a crop frame was drawn or changed, text is being typed or Free Transform is open. Search stays live (#31225).
pub(crate) fn frame_greyed(app: &PhotocraftApp) -> bool {
    app.ui.transform.is_some() || app.ui.text_edit.is_some() || crate::crop_ui::edited(app)
}

/// A key of the bar's commit and cancel cells, of its greyed buttons ([`frame_greyed`]) and of the open outline its
/// hints follow: the canvas opens and ends these edits (a type session, a crop frame, a removal stroke, a lasso outline) without a command, so the options bar's
/// content version holds this key. It holds which edit the cells end and whether they answer: Remove keeps its pair on
/// the bar, greyed while nothing waits, so the enabled state is what moves (#12545).
pub(crate) fn edit_key(app: &PhotocraftApp) -> (Option<(End, bool)>, bool, bool) {
    (ending(app, app.ui.tool).map(|ending| (ending.end, ending.enabled)), frame_greyed(app), app.canvas_tools.selection.outline_open())
}

/// Whether the bar's grip takes a drag: Lock Workspace keeps a docked bar docked, but a floating bar still moves and
/// docks under the lock.
pub(crate) fn grip_enabled(app: &PhotocraftApp) -> bool {
    !app.workspaces.set.locked || app.workspaces.options_place.floating
}

/// The options bar of the active tool. It is the same arrangement in every theme.
///
/// Each pass applies the commit or cancel its own bar took; a second pass of a frame applies none of the first pass's.
pub fn options_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // While Fill is open the bar is the Eyedropper's (`canvas_input::shown_tool`); the selected tool stays.
    let tool = crate::dialogs::canvas_input::shown_tool(app);
    let hint = crate::layer_style::canvas_drag_hint(app);
    let ending = ending(app, tool);
    // The bar's right end stays for every tool. It reads only copies of the app's state: the body holds the app.
    let searching = app.ui.palette.open;
    let workspaces = crate::workspace_ui::switcher_entries(&app.workspaces);
    let mut ends = Vec::new();
    let grip = grip_enabled(app);
    // The grip at the bar's left end, before Home: a drag on it floats the bar, moves a floating bar, and docks it in
    // the band under the menu bar.
    let mut bar = Bar::new(tl!("Options").to_owned(), BarKind::Options).leading(move |ui, _| {
        BarGrip::new().enabled(grip).show(ui);
    });
    if let Some(ending) = &ending {
        bar = bar.commit_cancel(ending.commit.clone(), ending.cancel.clone());
    }
    // Share sits in the bar's end group, left of Search and the workspace switcher. The group never touches
    // `app`; it only records the click, which is handled after the bar is shown.
    // Systems where Share can't work don't get the button.
    let greyed = frame_greyed(app);
    let share_enabled = app.session.active().is_some() && !greyed;
    let mut share_clicked = false;
    // The Star tool's Align Edges leads the end group, which stays in view while the members scroll: its two radius
    // fields would push it out of reach in the body (#16868). The group never touches `app`, so the checkbox is read
    // here and its change applied after the bar.
    let star_align = star_align_edges_at_end(app, tool, hint).then(|| crate::vector_ui::alignment::shape_tool_checkbox(app));
    let mut star_align_picked = None;
    bar = bar.trailing(|ui, _| {
        if let Some(checkbox) = &star_align
            && let Some(value) = checkbox.show(ui)
        {
            star_align_picked = Some(value);
        }
        if crate::export_dialog::share_supported() {
            share_button(ui, share_enabled, &mut share_clicked);
        }
        right_end(ui, searching, !greyed, &workspaces, &mut ends);
    });
    // The bar's dropdowns take the wheel without a click; its number fields only once clicked into, and then over the
    // bar's body (not its leading or trailing group, which lie outside the scope's area) but not over the canvas
    // (#19747). Its number fields take the bar's keys (#16808): Escape puts back the value the field had when it took
    // the focus and leaves the field, and Enter commits and leaves it.
    let answers = ending.as_ref().is_some_and(|ending| ending.enabled);
    let shown = bar.show(ui, |ui, cx| {
        if ending.is_some() {
            // The bar owns its commit and cancel cells, so its body says whether they answer: greyed
            // when they stand there with nothing to answer (#12545).
            cx.publish(BarCommands::Commit, CommandState::new().enabled(answers));
            cx.publish(BarCommands::Cancel, CommandState::new().enabled(answers));
        }
        let env = |set: &mut craft::ui::runtime::env::Overrides| {
            set.wheel = Some(WheelScope::Bar);
            set.values.set(NumberKeys::Bar);
        };
        with_env(ui, env, |ui| body(app, ui, hint))
    });
    if let (Some(checkbox), Some(value)) = (star_align, star_align_picked) {
        checkbox.apply(app, value);
    }
    if share_clicked && let Err(e) = crate::menus::invoke(app, ui.ctx(), "file.export.shareJpg", json!({})) {
        app.ui.status = e;
    }
    if let Some(ending) = ending {
        answer(app, ui, tool, ending.end, &shown.output);
    }
    // The bar may run its right end more than once in a pass (it measures it first); each request runs once.
    for end in ends {
        match end {
            RightEnd::Search => run_menu_command(app, ui.ctx(), "edit.search"),
            RightEnd::Workspace(pick) => run_menu_command(app, ui.ctx(), &pick.command()),
        }
    }
}

/// What the bar's right end asked for this pass.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RightEnd {
    /// The Search button was clicked.
    Search,
    /// A row of the workspace switcher's menu was picked.
    Workspace(crate::workspace_ui::SwitcherPick),
}

/// The bar's right end: the Search button, which opens and closes the search Edit › Search opens, then the workspace
/// switcher, whose menu runs the Window › Workspace commands (`workspaces` are its rows). `switchable` is whether the
/// switcher takes input.
fn right_end(ui: &mut egui::Ui, searching: bool, switchable: bool, workspaces: &[Entry<crate::workspace_ui::SwitcherPick>], ends: &mut Vec<RightEnd>) {
    let mut send = |end: RightEnd| {
        if !ends.contains(&end) {
            ends.push(end);
        }
    };
    let tip = tl!("Search for tools, help, and more");
    let search = IconButton::new(IconId::new("search")).label(tip.to_owned()).tooltip(tip).selected(searching).show(ui);
    if search.clicked() {
        send(RightEnd::Search);
    }
    // The switcher is the bar's last member, so this greys it alone.
    if !switchable {
        ui.disable();
    }
    // One button with its arrow: a press on either opens the menu.
    let tip = tl!("Choose a Workspace");
    let switcher = IconButton::new(IconId::new("app_window")).label(tip.to_owned()).tooltip(tip).popup(PopupKind::Menu).popup_mark(PopupMark::Menu).show(ui);
    popup_focus::Opener::Workspace.note(&switcher.response);
    if let Some(pick) = Menu::new(tip.to_owned()).opened_by(&switcher.response, Trigger::Press).align(Align::End).pick(ui, workspaces).picked {
        send(RightEnd::Workspace(pick));
    }
}

/// Runs menu command `id` as its menu item does; a refusal shows in the status line.
fn run_menu_command(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) {
    if let Err(e) = crate::menus::invoke(app, ctx, id, json!({})) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The Share button for the bar's end group: it only records the click.
fn share_button(ui: &mut egui::Ui, enabled: bool, clicked: &mut bool) {
    ui.add_enabled_ui(enabled, |ui| {
        let label = "Share";
        let share = ToggleButton::new(tl!(label), Bind::given(false)).icon(IconId::new("share")).icon_only().tooltip(tl!(label).to_owned()).show(ui);
        if share.value().is_some() {
            *clicked = true;
        }
    });
}

/// Runs the ending the bar's commit or cancel button asked for.
fn answer(app: &mut PhotocraftApp, ui: &egui::Ui, tool: Tool, end: End, out: &BarOutput) {
    match end {
        End::Symmetry => {
            if out.committed {
                crate::symmetry_ui::commit(app);
            } else if out.cancelled {
                crate::symmetry_ui::cancel(app);
            }
        }
        End::Crop => {
            if out.committed || out.cancelled {
                crate::crop_ui::bar::committed(app, out.committed);
            }
        }
        End::PerspectiveCrop => crate::perspective_crop_ui::committed(app, out),
        End::Retouch => crate::retouch_ui::bar::answer(app, tool, out.committed, out.cancelled),
        End::Type => {
            if out.committed {
                let mods = ui.input(|i| i.modifiers);
                crate::type_tool::commit_with(app, mods);
            } else if out.cancelled {
                crate::type_tool::cancel(app);
            }
        }
    }
}

/// Whether this pass's body is the Star tool's shape bar (`tool` the bar's tool), whose Align Edges the end group shows
/// in its place (#16868): none of [`body`]'s hints or on-canvas modes stands in for the tool's members.
fn star_align_edges_at_end(app: &PhotocraftApp, tool: Tool, hint: Option<&'static str>) -> bool {
    tool == Tool::Star
        && hint.is_none()
        && crate::dialogs::canvas_input::drag_hint(app).is_none()
        && app.ui.transform.is_none()
        && !crate::symmetry_ui::is_open(app)
        && app.distort.puppet.is_none()
        && app.distort.perspective.is_none()
        && crate::canvas::compare_split::view(app).is_none()
}

/// The bar's members in order, after the grip the bar leads with: Home, the tool icon, then the active tool's options.
fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui, hint: Option<&'static str>) {
    lead(app, ui, hint.is_some());
    // A Layer Style page a drag on the image edits says so (#14985). Gradient Overlay's and Drop Shadow's hint
    // (`hint`) comes with the Move tool's lead; Satin's keeps the bar's own.
    if let Some(h) = hint.or_else(|| crate::dialogs::canvas_input::drag_hint(app)) {
        crate::option_cells::hint(ui, h);
        return;
    }
    if app.ui.transform.is_some() {
        crate::transform_tool::options_bar(app, ui);
        return;
    }
    if crate::symmetry_ui::is_open(app) {
        crate::symmetry_ui::bar_members(ui);
        return;
    }
    if crate::distort_ui::options_bar(app, ui) {
        return;
    }
    if crate::canvas::compare_split::options_bar(app, ui) {
        return;
    }
    // While Fill is open the bar is the Eyedropper's (`canvas_input::shown_tool`); the selected tool stays.
    let tool = crate::dialogs::canvas_input::shown_tool(app);
    // The Edit Toolbar pseudo-tool has no options: its icon in the lead, then a note saying so (#17833).
    if tool == Tool::EditToolbar {
        crate::option_cells::hint(ui, tl!("This tool has no options."));
        return;
    }
    // The bar shows the active tool's brush: switch it in before drawing, so a tool change swaps the brush with it
    // (Photoshop keeps one per tool).
    crate::paint_mouse::sync_tool_brush(app);
    // The Remove tool has its own plain Size field instead (#12547).
    if (tool.is_brushlike() && !matches!(tool, Tool::Brush | Tool::Pencil | Tool::MixerBrush | Tool::Eraser | Tool::AdjustmentBrush | Tool::Remove))
        || tool == Tool::QuickSelection
    {
        crate::brush_picker::show_field(ui, app, true);
        if tool == Tool::Healing {
            crate::brush_picker::clone_source_toggle(ui, app);
        } else {
            crate::brush_picker::settings_toggle(ui, app);
            if tool == Tool::CloneStamp {
                crate::brush_picker::clone_source_toggle(ui, app);
            }
        }
        Divider::vertical().show(ui);
    }
    if matches!(tool, Tool::CloneStamp | Tool::PatternStamp | Tool::HistoryBrush | Tool::Healing | Tool::ArtHistoryBrush) {
        stamp_members(app, ui, tool);
        Divider::vertical().show(ui);
    }
    if crate::adjustment_brush::options_bar(ui, app, tool)
        || crate::eraser_ui::options_bar(ui, app, tool)
        || crate::retouch_ui::bar::options_bar(ui, app, tool)
        || crate::vector_ui::options_bar(app, ui, tool)
        || crate::analysis::bars::options(app, ui, tool)
        || crate::slice_ui::options_bar(ui, app, tool)
        || crate::frame_tool::options_bar(app, ui, tool)
        || crate::artboard_tool::options_bar(app, ui, tool)
    {
        return;
    }
    match tool {
        Tool::Crop => crate::crop_ui::bar::bar(app, ui),
        Tool::PerspectiveCrop => crate::perspective_crop_ui::options(app, ui),
        Tool::Gradient => crate::gradient_ui::bar(app, ui),
        tool if is_type_tool(tool) => crate::type_tool::options_bar(app, ui),
        _ => {}
    }
    let _ = paint::members(app, ui, tool) || selection::members(app, ui, tool);
    fill::members(app, ui, tool);
    fill::outline_fill_members(app, ui, tool);
    navigate::members(app, ui, tool);
}

/// The modes the Art History Brush's Mode list greys in an 8-bit Grayscale document, where a stroke
/// stored with one of them paints exactly like Normal (#18329, measured).
const ART_HISTORY_GRAYSCALE_AS_NORMAL: [BlendMode; 4] = [BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Luminosity];

/// The modes the Art History Brush's Mode list greys in a Lab document (#18329, measured).
const ART_HISTORY_LAB_GREYED: [BlendMode; 2] = [BlendMode::Darken, BlendMode::Lighten];

/// The modes the Art History Brush's Mode list keeps enabled in a Bitmap document (#18509, measured).
const ART_HISTORY_BITMAP_ENABLED: [BlendMode; 3] = [BlendMode::Normal, BlendMode::Darken, BlendMode::Lighten];

/// How the Art History Brush's Mode list looks for one colour mode.
#[derive(Clone, Copy)]
enum ArtHistoryList {
    /// "Normal" first; these rows greyed.
    Greys(&'static [BlendMode]),
    /// "Threshold" in Normal's place; only these rows enabled (Indexed Color and Bitmap, #18509).
    ThresholdKeeps(&'static [BlendMode]),
}

impl ArtHistoryList {
    fn greys(self, mode: BlendMode) -> bool {
        match self {
            Self::Greys(greyed) => greyed.contains(&mode),
            Self::ThresholdKeeps(enabled) => !enabled.contains(&mode),
        }
    }
}

/// The Art History Brush's Mode list for the active document, or `None` when the bar has no Mode
/// list at all. Only the measured documents have one: RGB, Grayscale, CMYK and Lab at 8 bits
/// (#18329), Indexed Color and Bitmap (#18509, both 8-bit here). The other depths keep today's bar,
/// which has no Mode list.
fn art_history_list(app: &PhotocraftApp) -> Option<ArtHistoryList> {
    use photocraft_doc::{ColorMode, SampleType};
    let st = app.session.active()?;
    if st.doc.depth != SampleType::U8 {
        return None;
    }
    match st.doc.mode {
        ColorMode::Rgb | ColorMode::Cmyk => Some(ArtHistoryList::Greys(&[])),
        ColorMode::Grayscale => Some(ArtHistoryList::Greys(&ART_HISTORY_GRAYSCALE_AS_NORMAL)),
        ColorMode::Lab => Some(ArtHistoryList::Greys(&ART_HISTORY_LAB_GREYED)),
        ColorMode::Indexed => Some(ArtHistoryList::ThresholdKeeps(&[BlendMode::Normal])),
        ColorMode::Bitmap => Some(ArtHistoryList::ThresholdKeeps(&ART_HISTORY_BITMAP_ENABLED)),
        _ => None,
    }
}

/// The Art History Brush's Mode list: the rows the other retouch tools list, with the measured
/// colour-mode rule applied here, at this tool's own caller, so no other tool's list changes.
fn art_history_entries(app: &PhotocraftApp) -> Vec<Entry<PaintMode>> {
    let Some(list) = art_history_list(app) else { return Vec::new() };
    let threshold = matches!(list, ArtHistoryList::ThresholdKeeps(_));
    fill::mode_entries(Tool::ArtHistoryBrush, false, threshold)
        .into_iter()
        .map(|entry| match entry.value() {
            Some(PaintMode::Blend(blend)) if list.greys(*blend) => entry.enabled(false),
            _ => entry,
        })
        .collect()
}

/// The mode the Art History Brush's Mode list shows: while a row the list greys is stored, the bar
/// reads Normal (Threshold in Indexed Color and Bitmap), the mode the stroke actually paints with
/// (#18329, measured). The stored mode stays as it is.
fn art_history_shown_mode(app: &PhotocraftApp, mode: BlendMode) -> BlendMode {
    match art_history_list(app) {
        Some(list) if list.greys(mode) => BlendMode::Normal,
        _ => mode,
    }
}

/// Every input of the bar's lead: the Home button's state and the active tool.
#[derive(MemoProps)]
struct LeadProps<'a> {
    home_on: bool,
    home_enabled: bool,
    tool: Tool,
    /// The tool icon and its preset picker are greyed during an edit ([`frame_greyed`]), as in the reference.
    greyed: bool,
    repositioning: bool,
    /// The tool preset picker the tool icon opens.
    picker: tool_preset_picker::PickerProps,
    out: Outbox<'a, LeadEvent>,
}

/// What a run of the bar's lead reports.
enum LeadEvent {
    /// Home was toggled.
    Home,
    /// A row of the tool icon's menu was picked.
    Reset(Reset),
    /// The tool preset picker reported something.
    Picker(tool_preset_picker::PickerEvent),
}

/// The Home button and the tool's icon with its Reset Tool and Reset All Tools menu and its tool preset picker.
fn lead(app: &mut PhotocraftApp, ui: &mut egui::Ui, repositioning: bool) {
    let documents = app.session.documents().len();
    let auto = app.session.prefs().general.auto_show_home_screen;
    let on = app.ui.chrome.shows_home(documents, app.session.documents_generation(), auto);
    let greyed = frame_greyed(app);
    if greyed {
        // An edit that starts with the picker open (from the menu bar or a shortcut) closes it with its greyed icon.
        app.ui.tool_preset_picker = false;
    }
    let mut sent = Vec::new();
    let props = LeadProps {
        home_on: on,
        // Escape can reveal an empty workspace even while auto-show remains on.
        // During an edit Home does not open, but one shown over a floating bar can still be left.
        home_enabled: (documents > 0 || !on) && (on || !greyed),
        // While Fill is open the Eyedropper shows as current (`canvas_input::shown_tool`).
        tool: if repositioning { Tool::Move } else { crate::dialogs::canvas_input::shown_tool(app) },
        greyed,
        repositioning,
        picker: tool_preset_picker::PickerProps::of(app),
        out: Outbox::new(&mut sent),
    };
    let _ = MemoView::new("bar-lead", props, lead_view).show(ui);
    for event in sent {
        match event {
            LeadEvent::Home => crate::canvas::start_screen::toggle_home(app),
            LeadEvent::Reset(reset) => {
                if let Err(e) = crate::menus::invoke(app, ui.ctx(), reset.command(), json!({})) {
                    app.ui.status = e;
                }
            }
            LeadEvent::Picker(event) => tool_preset_picker::apply(app, ui.ctx(), event),
        }
    }
}

/// The bar lead's view. Its members sit in a row of their own: a memoized view's children take no slots on the bar's
/// line, so without the row they would stand at the top of the view, the small arrow above the icon's middle (#17946).
fn lead_view(props: &mut LeadProps<'_>, ui: &mut egui::Ui) {
    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
        let home = BarHome::new(tl!("Home").to_owned(), Bind::given(props.home_on)).enabled(props.home_enabled).show(ui);
        if home.events.value().is_some() {
            props.out.send(LeadEvent::Home);
        }
        let tool = BarTool::new(icons::tool_icon(props.tool), tl!(props.tool.label()).to_owned())
            .enabled(!props.greyed && !props.repositioning)
            .preset_picker(props.picker.open())
            .show(ui);
        popup_focus::Opener::Tool.note(&tool.response);
        if props.repositioning {
            return;
        }
        // Photoshop: right-click the tool icon for Reset Tool / Reset All Tools.
        let rows = [Entry::new(Reset::Tool, tl!("Reset Tool").to_owned()), Entry::new(Reset::All, tl!("Reset All Tools").to_owned())];
        if let Some(reset) = Menu::context(tl!("Tool").to_owned(), &tool.response).pick(ui, &rows).picked {
            props.out.send(LeadEvent::Reset(reset));
        }
        for event in tool_preset_picker::show(ui, &tool.response, &props.picker) {
            props.out.send(LeadEvent::Picker(event));
        }
    });
}

/// The Mode, Opacity and Flow of the stamp tools, Healing and Art History: the tool's own brush's, kept per tool like its
/// size. Art History has no Flow; its Mode list greys rows by the document's colour mode ([`art_history_entries`], #18329).
fn stamp_members(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) {
    let brush = (*app.session.tools.brush).clone();
    let doc_mode = app.session.active().map(|st| st.doc.mode);
    let entries = if tool == Tool::HistoryBrush {
        // Behind is greyed on the Background (#12849).
        let behind = crate::brush_mode_menu::enabled(app, crate::brush_mode_menu::Item::Behind);
        fill::history_brush_mode_entries(doc_mode).into_iter().map(|e| if e.value() == Some(&PaintMode::Behind) { e.enabled(behind) } else { e }).collect()
    } else if tool == Tool::ArtHistoryBrush {
        art_history_entries(app)
    } else {
        let threshold = doc_mode == Some(photocraft_doc::ColorMode::Indexed) && matches!(tool, Tool::CloneStamp | Tool::PatternStamp);
        fill::mode_entries(tool, crate::brush_mode_menu::enabled(app, crate::brush_mode_menu::Item::Behind), threshold)
    };
    if !entries.is_empty() {
        let current = if tool == Tool::Healing && app.ui.tool_options.healing_replace {
            PaintMode::HealingReplace
        } else if matches!(tool, Tool::PatternStamp | Tool::CloneStamp | Tool::HistoryBrush) && brush.behind {
            PaintMode::Behind
        } else if tool == Tool::ArtHistoryBrush {
            PaintMode::Blend(art_history_shown_mode(app, brush.mode))
        } else {
            PaintMode::Blend(crate::blend_keys::brush_tool_mode(tool, brush.mode))
        };
        let picked = labelled(ui, tl!("Mode"), |ui| {
            let select = fill::mode_select(Bind::given(current), &entries);
            let select = if tool == Tool::CloneStamp { select.tooltip(tl!("Painting Mode")) } else { select };
            select.show(ui)
        });
        if let Some(mode) = picked.and_then(|shown| shown.events.value().cloned()) {
            if mode == PaintMode::HealingReplace {
                // Replace (#12101): a tool option like the painting tools' Clear, with no brush
                // value to write: the next stroke carries mode:"replace", and picking a Mode adds
                // no History step.
                app.ui.tool_options.healing_replace = true;
            } else {
                if tool == Tool::Healing {
                    // Any of the seven blend modes leaves Replace (#12101).
                    app.ui.tool_options.healing_replace = false;
                }
                let mut after = brush.clone();
                match mode {
                    PaintMode::Blend(blend) => {
                        after.mode = blend;
                        if matches!(tool, Tool::PatternStamp | Tool::CloneStamp | Tool::HistoryBrush) {
                            after.behind = false;
                        }
                    }
                    PaintMode::Behind => after.behind = true,
                    PaintMode::Clear | PaintMode::HealingReplace => {}
                }
                // A pick is one step of its own.
                crate::brush_panel::commit_keyed(app, &brush, &after, None);
            }
        }
    }
    // Both stamps use whole percents. Only Clone Stamp alerts on an out-of-range commit (#12607).
    if matches!(tool, Tool::CloneStamp | Tool::PatternStamp) {
        let clone_stamp = tool == Tool::CloneStamp;
        let pattern_stamp = tool == Tool::PatternStamp;
        let (opacity, opacity_alert) = whole_percent_field(ui, tl!("Opacity"), brush.opacity, tl!("Set opacity for stroke"), clone_stamp);
        edit_brush(app, &opacity, |b, v| b.opacity = v);
        // The Pattern Stamp's Pressure for Opacity follows Opacity, its Airbrush follows Flow and its brush Angle
        // follows Airbrush (#12878); Pressure for Size comes last on the bar.
        if pattern_stamp {
            brush_toggle(ui, app, BrushToggle::PressureOpacity);
        }
        let (flow, flow_alert) = whole_percent_field(ui, tl!("Flow"), brush.flow, tl!("Set flow rate for stroke"), clone_stamp);
        edit_brush(app, &flow, |b, v| b.flow = v);
        if pattern_stamp {
            brush_toggle(ui, app, BrushToggle::Airbrush);
            brush_angle(ui, app);
        }
        if clone_stamp && let Some(alert) = opacity_alert.or(flow_alert) {
            crate::option_cells::range_alert(app, ui, &alert);
        }
        return;
    }
    if tool == Tool::HistoryBrush {
        let opacity = percent_field(ui, tl!("Opacity"), brush.opacity, 1.0..=100.0);
        edit_brush(app, &opacity, |b, v| b.opacity = v);
        // Pressure for Opacity follows Opacity (#12848).
        brush_toggle(ui, app, BrushToggle::PressureOpacity);
    }
    // The Art History Brush's Opacity carries the reference's tooltip (#12630), and its Pressure
    // for Opacity follows right after it, as measured (#12629).
    if tool == Tool::ArtHistoryBrush {
        let opacity = number_field_with_tip(ui, tl!("Opacity"), brush.opacity * 100.0, 1.0..=100.0, "%", Some(tl!("Set opacity for stroke")))
            .map(|percent| percent / 100.0);
        edit_brush(app, &opacity, |b, v| b.opacity = v);
        let pressure = ToggleButton::new(tl!("Always use pressure for opacity"), Bind::given(brush.pressure_opacity))
            .icon(IconId::new("target"))
            .icon_only()
            .tooltip(tl!("Always use Pressure for Opacity. When off, Brush Preset controls pressure").to_owned())
            .show(ui);
        if let Some(on) = pressure.value().copied() {
            let before = (*app.session.tools.brush).clone();
            let mut after = before.clone();
            after.pressure_opacity = on;
            let key = pressure.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
            crate::brush_panel::commit_keyed(app, &before, &after, key);
        }
    }
    if tool == Tool::HistoryBrush {
        let flow = percent_field(ui, tl!("Flow"), brush.flow, 1.0..=100.0);
        edit_brush(app, &flow, |b, v| b.flow = v);
        // Airbrush follows Flow, the brush Angle follows Airbrush, and Pressure for Size closes the bar (#12848).
        brush_toggle(ui, app, BrushToggle::Airbrush);
        brush_angle(ui, app);
        brush_toggle(ui, app, BrushToggle::PressureSize);
    }
}

/// Sends each event of a brush field to the engine, a scrub as one history step (`history_keys::coalesce`). The value
/// each event carries goes onto the brush as it is now, so events of one pass apply in order.
fn edit_brush(app: &mut PhotocraftApp, events: &EditEvents<f32>, set: impl Fn(&mut BrushSettings, f32)) {
    for event in events.iter() {
        let Some(value) = event.landed() else { continue };
        let before = (*app.session.tools.brush).clone();
        let mut after = before.clone();
        set(&mut after, *value);
        crate::brush_panel::commit_keyed(app, &before, &after, crate::history_keys::coalesce("brush", event));
    }
}

/// `add` captioned with `label` as a field: the label sits beside the control and a drag on it scrubs a number field.
/// `None` when the body did not run. `add` can run twice in a pass (the measuring run, then the real one).
pub(super) fn labelled<R>(ui: &mut egui::Ui, label: &str, mut add: impl FnMut(&mut egui::Ui) -> R) -> Option<R> {
    Field::new(label.to_owned()).show(ui, |ui, _| add(ui)).inner
}

/// A check box named `label` over `value`.
pub(super) fn check(ui: &mut egui::Ui, label: &str, value: Bind<'_, bool>) {
    Checkbox::new(value).label(label.to_owned()).show(ui);
}

/// A number field named `label` over `value` (in `unit` when it is not empty), limited to `range`. The events of this
/// pass carry the edited value; an emptied field gives none.
pub(super) fn number_field(ui: &mut egui::Ui, label: &str, value: f32, range: RangeInclusive<f64>, unit: &'static str) -> EditEvents<f32> {
    number_field_with_tip(ui, label, value, range, unit, None)
}

/// [`number_field`] with `tip` as the field's tooltip when there is one.
fn number_field_with_tip(ui: &mut egui::Ui, label: &str, value: f32, range: RangeInclusive<f64>, unit: &'static str, tip: Option<&str>) -> EditEvents<f32> {
    let events = labelled(ui, label, |ui| {
        let field = NumberField::new(label.to_owned(), Bind::given(Some(f64::from(value)))).range(range.clone()).label_scrub_only().bar_steps();
        let field = if unit.is_empty() { field } else { field.unit(unit) };
        let field = match tip {
            Some(tip) => field.tooltip(tip.to_owned()),
            None => field,
        };
        field.show(ui).events.clone()
    });
    events.unwrap_or_default().filter_map(|v| v.map(|v| v as f32))
}

/// A percent field over a fraction `fraction` (0.5 shows as 50 %); its events carry fractions. `range` is in percent.
pub(super) fn percent_field(ui: &mut egui::Ui, label: &str, fraction: f32, range: RangeInclusive<f64>) -> EditEvents<f32> {
    number_field(ui, label, fraction * 100.0, range, "%").map(|percent| percent / 100.0)
}

/// A whole-percent field 1–100 over a fraction, with a tooltip. Its edits carry fractions and a typed clamp reports
/// the range. When the caller shows that report, use the localized percent symbol next to each bound.
fn whole_percent_field(ui: &mut egui::Ui, label: &str, fraction: f32, tip: &str, show_range_alert: bool) -> (EditEvents<f32>, Option<RangeAlert>) {
    let percent = f64::from((fraction * 100.0).round());
    let (events, alert) = labelled(ui, label, |ui| {
        let codec = NumberCodec::new(Env::of(ui).units().reader(None), 0);
        let field = NumberField::new(label.to_owned(), Bind::given(Some(percent)))
            .range(1.0..=100.0)
            .label_scrub_only()
            .bar_steps()
            .step(1.0)
            .commit_decimals(0)
            .codec(codec)
            .tooltip(tip.to_owned());
        let field = if show_range_alert { field.unit_kind(UnitKind::Percent) } else { field.unit("%") };
        let shown = field.show(ui);
        (shown.edit.events, shown.out_of_range)
    })
    .unwrap_or_default();
    (events.filter_map(|v| v.map(|v| v.round() as f32 / 100.0)), alert)
}

/// The `layer.setProps` edit of a Layers panel Opacity or Fill (`key`) field at `pct` percent. A drag of the pop-up
/// slider carries its history step's `coalesce` key, so it is one step, as in Photoshop.
pub(super) fn pct_action(target: &Value, key: &str, pct: f32, coalesce: Option<String>) -> (String, Value) {
    let mut p = target.clone();
    p[key] = json!(pct / 100.0);
    if let Some(key) = coalesce {
        p["coalesce"] = json!(key);
    }
    ("layer.setProps".into(), p)
}

#[cfg(test)]
#[path = "../pattern_stamp_opacity_flow_tests.rs"]
mod pattern_stamp_opacity_flow_tests;

#[cfg(test)]
#[path = "../clone_stamp_fields_tests.rs"]
mod clone_stamp_fields_tests;

#[cfg(test)]
#[path = "../clone_stamp_bar_controls_tests.rs"]
mod clone_stamp_bar_controls_tests;

#[cfg(test)]
#[path = "art_history_bar_controls_tests.rs"]
mod art_history_bar_controls_tests;

#[cfg(test)]
#[path = "art_history_mode_threshold_tests.rs"]
mod art_history_mode_threshold_tests;

#[cfg(test)]
#[path = "../healing_mode_menu_tests.rs"]
mod healing_mode_menu_tests;

#[cfg(test)]
#[path = "../healing_source_bar_tests.rs"]
mod healing_source_bar_tests;

#[cfg(test)]
#[path = "../options_bar_search_button_tests.rs"]
mod options_bar_search_button_tests;

#[cfg(test)]
#[path = "../options_bar_workspace_switcher_tests.rs"]
mod options_bar_workspace_switcher_tests;

#[cfg(test)]
#[path = "../options_bar_field_escape_tests.rs"]
mod options_bar_field_escape_tests;

#[cfg(test)]
#[path = "options_bar/history_brush_indexed_mode_menu_tests.rs"]
mod history_brush_indexed_mode_menu_tests;

#[cfg(test)]
#[path = "../history_brush_bar_controls_tests.rs"]
mod history_brush_bar_controls_tests;

#[cfg(test)]
#[path = "../tools/gradient_method_dropdown_tests.rs"]
mod gradient_method_dropdown_tests;

#[cfg(test)]
#[path = "../tools/gradient_transparency_ui_tests.rs"]
mod gradient_transparency_ui_tests;

#[cfg(test)]
#[path = "options_bar_smoothing_off_tests.rs"]
mod options_bar_smoothing_off_tests;
