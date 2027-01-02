//! View › Compare with Original (#28252): the opened image ("before") left of a line across the canvas, the current
//! image right of it. The line keeps its place on screen while the view moves under it. The options bar's View
//! dropdown (#28253) puts "before" above a level line instead, or shows it alone ([`CompareView`]); that choice and the
//! one between Hand and Zoom are kept in the preferences for the next use ([`Remembered`]), the line's place is not.
//!
//! A document whose colour mode or bit depth changed since it was opened, and one in Indexed Color or Bitmap, shows the
//! opened image alone ([`SingleOnly`], #28254). The kept view stays as it was for the next document.
//!
//! The mode only shows: it stands on the Hand and Zoom tools, holds every command that edits back ([`blocks`]) and
//! adds no history state. The current side shows the committed document, no preview of an edit still being chosen. It
//! ends by the menu entry, the options bar's button, Enter, Esc, another tool, another document or a press in the
//! Layers panel, and gives the tool in use before it back unless another one was picked. A save, a closed document or an
//! opened one ends it first when Script Events has a script for that event, as the script runs past [`blocks`]
//! ([`end_before_scripts`]); a command that runs while it is on does the same when a script is bound to an event it
//! fires, a custom event on the command included ([`end_before_close`]). A print that ends runs its script from the job, so the mode does not start while one runs
//! ([`available`]).
//!
//! "Before" is [`DocState::before_image`](photocraft_engine::DocState::before_image), drawn by a second
//! [`RasterDisplay`] over the canvas picture and clipped at the line. The display reads the canvas's own view, so
//! rotation, View › Flip Horizontal and every zoom keep the two images aligned. View › Show › Pixel Grid is drawn on
//! each side from the picture it lies over ([`pixel_grid`]).

use std::sync::Arc;

use craft::behavior::kurbo::Point;
use craft::behavior::nav::{StepResult, ValueAxes, ValueSteps, step_value};
use craft::behavior::{CancelReason, CanvasView, CursorIcon, HitLevel, HitPriority, HitShape, IconId, Metrics, NavMove, PartKey, PixelSize, PressPhase, Sense};
use craft::ui::buttons::{IconButton, ToggleButton};
use craft::ui::canvas::{PixelRect, RasterDisplay, RasterSource};
use craft::ui::canvas_controls::PixelGrid;
use craft::ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Entry, Focus as _, MeasureCx, Name, Numeric, PaintUi, PartsCx, Pointer as _,
    Props as _, Role, Show as _,
};
use craft::ui::display::Divider;
use craft::ui::pickers::Select;
use craft::ui::primitives::{PaintShape, Revision, StrokeWidth};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::focus::{self, KeyUse};
use craft::ui::runtime::keys::{Intent, with_canvas_window_intents};
use craft::ui::style::{ComponentStyle, StyleColor, StyleCx};
use egui::accesskit::Action;
use egui::{Color32, ColorImage, Pos2, Rect, UiBuilder, Vec2};
use photocraft_color::ColorMode;
use photocraft_engine::display_color::CanvasDisplay;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::channel_view::Overlay;
use super::display::{BakedChecker, ShaderLook, canvas_display, display_image, hdr_preview};
use super::raster_source::write_region;
use super::{Document, PhotocraftApp};
use crate::state::Tool;
use crate::view_cmds::DocInstance;

/// The View menu's entry, which starts and ends the mode.
pub(crate) const COMMAND: &str = "view.compareWithOriginal";

/// Where egui's memory keeps the widget id of the line, for [`control_focused`].
const LINE_ID: &str = "pc-compare-line-widget";

/// How far to each side of the line a press takes it, in points.
const REACH: f32 = 8.0;

/// How the mode shows the opened image, in the order of the View dropdown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompareView {
    /// The opened image left of an upright line.
    #[default]
    LeftRight,
    /// The opened image above a level line.
    TopBottom,
    /// The opened image alone, without a line.
    Single,
}

impl CompareView {
    const ALL: [CompareView; 3] = [CompareView::LeftRight, CompareView::TopBottom, CompareView::Single];

    fn label(self) -> &'static str {
        match self {
            CompareView::LeftRight => tl!("Split Left/Right"),
            CompareView::TopBottom => tl!("Split Top/Bottom"),
            CompareView::Single => tl!("Original Only"),
        }
    }

    /// Whether the line lies level.
    fn level(self) -> bool {
        self == CompareView::TopBottom
    }
}

/// The "Don't show again" key of the message about a converted document.
pub(crate) const CONVERTED_PREF: &str = "compareWithOriginal.converted";

/// Why a document has no split view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum SingleOnly {
    /// Its colour mode is not the one it was opened with.
    ColorModeChanged,
    /// Its bit depth is not the one it was opened with.
    BitDepthChanged,
    /// Indexed Color and Bitmap have none, also without a conversion.
    ColorMode,
}

impl SingleOnly {
    /// What holds for the active document; `None`: it has all three views.
    fn of(app: &PhotocraftApp) -> Option<Self> {
        let state = app.session.active()?;
        // Once the history released the opened document, there is nothing to compare the document's own with.
        let opened = state.opened_document().unwrap_or(&state.doc);
        let (mode, depth) = (opened.mode, opened.depth);
        if state.doc.mode != mode {
            Some(SingleOnly::ColorModeChanged)
        } else if state.doc.depth != depth {
            Some(SingleOnly::BitDepthChanged)
        } else {
            matches!(mode, ColorMode::Indexed | ColorMode::Bitmap).then_some(SingleOnly::ColorMode)
        }
    }
}

/// The view the active document gets: the kept one, unless it can only show the single view.
fn view_now(app: &PhotocraftApp) -> CompareView {
    if SingleOnly::of(app).is_some() { CompareView::Single } else { Remembered::of(app).view }
}

/// What the mode keeps for its next use, as `Preferences::compare_view` holds it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Remembered {
    view: CompareView,
    /// The Zoom tool instead of the Hand.
    zoom: bool,
}

impl Remembered {
    /// The stored choice. A missing or unknown value reads as its default, each by itself.
    fn of(app: &PhotocraftApp) -> Self {
        let stored = &app.session.prefs().compare_view;
        Remembered {
            view: stored.get("view").and_then(|view| CompareView::deserialize(view).ok()).unwrap_or_default(),
            zoom: stored.get("zoom").and_then(Value::as_bool).unwrap_or_default(),
        }
    }

    fn store(self, app: &mut PhotocraftApp) {
        if self != Remembered::of(app) {
            app.session.prefs.remember(|prefs| prefs.compare_view = json!({"view": self.view, "zoom": self.zoom}));
        }
    }
}

/// The mode while it is on. It is never restored from settings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareSplit {
    /// The document compared.
    document: DocInstance,
    /// The tool the mode gives back.
    tool_before: Tool,
    /// The view `position` belongs to. The view shown is [`view_now`], which a preference write also changes.
    view: CompareView,
    /// Where the line is, as a share of the canvas's width from its left edge, or of its height from its top for a
    /// level line; `None` until a canvas has shown the document, which puts it at the image's centre.
    position: Option<f64>,
}

/// The mode, while the active document shows it. Another tool or document ends it at once; [`settle`] then clears it.
fn shown(app: &PhotocraftApp) -> Option<&CompareSplit> {
    let compare = app.ui.compare_split.as_ref()?;
    let active = crate::view_cmds::doc_instance(app, app.session.active()?.doc.id);
    (matches!(app.ui.tool, Tool::Hand | Tool::Zoom) && active == Some(compare.document)).then_some(compare)
}

/// Whether the mode is on.
pub(crate) fn on(app: &PhotocraftApp) -> bool {
    shown(app).is_some()
}

/// The view the mode shows, while it is on.
pub(crate) fn view(app: &PhotocraftApp) -> Option<CompareView> {
    on(app).then(|| view_now(app))
}

/// Where the opened document is in memory, 0 once the history released it: the canvas then draws again, which ends the
/// mode with the reason.
fn opened_address(state: &photocraft_engine::DocState) -> usize {
    state.opened_document().map_or(0, |opened| Arc::as_ptr(opened) as usize)
}

/// The part of the canvas's version the mode holds: whether it shows, how, where its line is, the opened document,
/// which a late font draws again without a change of the current one, and the scratch read errors, after which the
/// opened image is drawn again or the mode ends ([`crate::scratch_reads`]).
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<(CompareView, Option<u64>, usize, u64)> {
    let opened = opened_address(app.session.active()?);
    shown(app).map(|compare| (view_now(app), compare.position.map(f64::to_bits), opened, crate::scratch_reads::generation()))
}

/// Drops the place of a line of another view than the one shown, so that the new view's line starts at the centre.
fn follow_view(app: &mut PhotocraftApp) {
    let view = view_now(app);
    if let Some(compare) = app.ui.compare_split.as_mut().filter(|compare| compare.view != view) {
        compare.view = view;
        compare.position = None;
    }
}

/// The tool to remember while the mode has the Hand or Zoom tool: the one it gives back.
pub(crate) fn tool_before(app: &PhotocraftApp) -> Option<Tool> {
    shown(app).map(|compare| compare.tool_before)
}

/// Whether View › Compare with Original can start: a document without artboards, and no edit or dialog open whose
/// own tool the mode would take away, nor a background job that could still change the document. A print of any
/// document counts, as its Print Document script runs when it ends. Clicked corners of an unfinished Perspective Crop
/// leave every menu alone.
pub(crate) fn available(app: &PhotocraftApp) -> bool {
    let ui = &app.ui;
    app.session.active().is_some_and(|st| !st.doc.has_artboards())
        && ui.transform.is_none()
        && ui.text_edit.is_none()
        && ui.symmetry_transform.is_none()
        && !app.distort.active()
        && !crate::cam_transform::active(app)
        && !crate::actions::playback::pending(app)
        && app.session.active_job().is_none()
        && !app.printing()
        && !app.dialog_open()
        && !crate::crop_ui::pending(app)
        && crate::perspective_crop_ui::quad(app).is_none()
        && !crate::retouch_ui::bar::strokes_wait(app)
        && !super::tools::in_gesture(app)
}

/// Where the centre of an image of `size` lies on screen.
fn image_centre(view: &CanvasView, size: photocraft_doc::Size) -> Pos2 {
    view.to_screen(Point::new(f64::from(size.width) / 2.0, f64::from(size.height) / 2.0))
}

/// The screen point `at` as a share of `rect`'s width, or of its height for a `level` line, kept inside it.
fn share(rect: Rect, at: Pos2, level: bool) -> f64 {
    let (from, length) = if level { (at.y - rect.top(), rect.height()) } else { (at.x - rect.left(), rect.width()) };
    let at = f64::from(from) / f64::from(length.max(1.0));
    if at.is_finite() { at.clamp(0.0, 1.0) } else { 0.5 }
}

/// Runs [`COMMAND`]: `on` starts or ends the mode (without it the command toggles), `view` picks how it shows the
/// opened image and `position` moves the line, a share of the canvas's width from 0 (its left edge) to 1, or of its
/// height from its top. Either of the two starts the mode when it is off. Answers with all three. A split view is
/// refused for a document that has none.
pub(crate) fn command(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let given = |key: &str| params.get(key).filter(|value| !value.is_null());
    let position =
        given("position").map(|value| value.as_f64().filter(|at| (0.0..=1.0).contains(at)).ok_or("position must be a number from 0 to 1")).transpose()?;
    let view = given("view").map(|value| CompareView::deserialize(value).map_err(|_| "view must be \"leftRight\", \"topBottom\" or \"single\"")).transpose()?;
    let want = match given("on") {
        Some(value) => value.as_bool().ok_or("on must be a boolean")?,
        None => position.is_some() || view.is_some() || !on(app),
    };
    if view.is_some_and(|view| view != CompareView::Single) && SingleOnly::of(app).is_some() {
        return Err("the split views need a document in the color mode and bit depth it was opened with, other than Indexed Color and Bitmap".into());
    }
    if position.is_some() && view.unwrap_or(view_now(app)) == CompareView::Single {
        return Err("the view \"single\" has no line to put at a position".into());
    }
    if want && !on(app) {
        start(app, view)?;
    } else if !want {
        end(app);
    }
    if let Some(view) = view {
        show_as(app, view);
    }
    follow_view(app);
    if let (Some(at), Some(compare)) = (position, app.ui.compare_split.as_mut()) {
        compare.position = Some(at);
    }
    Ok(report(app))
}

/// Whether the mode is on, where its line is, and the view it shows or starts with next, as the command answers and
/// `ui.inspect` lists it. `singleOnly` says why the active document has no split view, when it has none.
pub(crate) fn report(app: &PhotocraftApp) -> Value {
    let view = view_now(app);
    let position = shown(app).filter(|compare| view != CompareView::Single && compare.view == view).and_then(|compare| compare.position);
    let mut report = json!({"on": on(app), "position": position, "view": view});
    if let (Some(why), Some(report)) = (SingleOnly::of(app), report.as_object_mut()) {
        report.insert("singleOnly".into(), json!(why));
    }
    report
}

/// Whether the active document has a split view to pick.
pub(crate) fn splits(app: &PhotocraftApp) -> bool {
    SingleOnly::of(app).is_none()
}

/// Shows and remembers `view`. Another view's line starts at the image's centre. A document that has only the single
/// view shows it without a choice, so nothing is remembered.
pub(crate) fn show_as(app: &mut PhotocraftApp, view: CompareView) {
    if SingleOnly::of(app).is_some() {
        return;
    }
    let now = Remembered::of(app);
    if now.view == view {
        return;
    }
    Remembered { view, ..now }.store(app);
    let position = centre_share(app, view);
    if let Some(compare) = app.ui.compare_split.as_mut() {
        compare.view = view;
        compare.position = position;
    }
    // The regions that ran before the change show it in the next pass.
    app.commands_run += 1;
    app.ctx().request_repaint();
}

/// The place of a line of `view` through the centre of the active document's image, once a canvas has shown it.
fn centre_share(app: &PhotocraftApp, view: CompareView) -> Option<f64> {
    let size = app.session.active()?.doc.size;
    super::document_display::active_view(app).map(|canvas| share(canvas.rect, image_centre(&canvas, size), view.level()))
}

/// Remembers which of the mode's two tools is in use. A held letter's tool goes when the letter does.
fn remember_tool(app: &mut PhotocraftApp) {
    if matches!(app.ui.tool, Tool::Hand | Tool::Zoom) && app.ui.spring.is_none() {
        Remembered { zoom: app.ui.tool == Tool::Zoom, ..Remembered::of(app) }.store(app);
    }
}

/// Starts the mode, for a command that asked for the view `asked`, if it did.
fn start(app: &mut PhotocraftApp, asked: Option<CompareView>) -> Result<(), String> {
    let document = app.session.active().and_then(|st| crate::view_cmds::doc_instance(app, st.doc.id));
    let Some(document) = document else { return Err("no document open".into()) };
    if !available(app) {
        return Err("Compare with Original is not available for a document with artboards, while an edit is open or while a task runs on it".into());
    }
    // The mode starts only when the opened image can be made: else the canvas would end it again at once.
    app.session.before_image().map_err(|error| error.to_string())?;
    // A left-over of a mode another tool or document ended goes first.
    settle(app);
    let tool_before = crate::tool_memory::selected(app);
    let kept = Remembered::of(app);
    let view = view_now(app);
    let position = centre_share(app, view);
    // An adjustment still being chosen: the mode holds its edit back, so its preview goes too.
    app.live_adjust = None;
    // Before the switch, which would else take the Hand for a new choice and drop the tool preset's highlight.
    app.ui.compare_split = Some(CompareSplit { document, tool_before, view, position });
    crate::tool_memory::select(app, if kept.zoom { Tool::Zoom } else { Tool::Hand });
    changed(app, tl!("Comparing with the original image."));
    if asked.unwrap_or(kept.view) != CompareView::Single {
        tell_converted(app);
    }
    Ok(())
}

/// Says once per session why a converted document shows without the split view that was chosen, unless the user
/// switched the message off.
fn tell_converted(app: &mut PhotocraftApp) {
    if app.ui.compare_converted_told || !matches!(SingleOnly::of(app), Some(SingleOnly::ColorModeChanged | SingleOnly::BitDepthChanged)) {
        return;
    }
    let message =
        tl!("The split views are unavailable because this document's color mode or bit depth has changed since it was opened. Only the original is shown.");
    app.ui.compare_converted_told = crate::dialogs::alerts::info_once(app, message, CONVERTED_PREF).is_some();
}

/// Ends the mode and gives the earlier tool back, unless another tool than the mode's two was picked.
pub(crate) fn end(app: &mut PhotocraftApp) {
    if app.ui.compare_split.is_some() {
        remember_tool(app);
    }
    let Some(compare) = app.ui.compare_split.take() else { return };
    // The Duotone copy of the opened image would else stay held after the mode, also past its document's close.
    forget_duotone(app.ctx());
    if matches!(app.ui.tool, Tool::Hand | Tool::Zoom) {
        crate::tool_memory::select(app, compare.tool_before);
    } else if let Some(spring) = app.ui.spring.as_mut().filter(|spring| matches!(spring.previous, Tool::Hand | Tool::Zoom)) {
        // A held letter ended the mode: its release gives back the tool from before the mode.
        spring.previous = compare.tool_before;
    } else if let Some(tool) = app.stylus.tool_before_eraser.as_mut().filter(|tool| matches!(tool, Tool::Hand | Tool::Zoom)) {
        // The pen's eraser end did: its tip gives back that tool.
        *tool = compare.tool_before;
    }
    changed(app, tl!("Comparison closed."));
}

/// Ends a mode another tool or document took the canvas from, else remembers its tool. Runs once a frame.
pub(crate) fn settle(app: &mut PhotocraftApp) {
    if on(app) {
        remember_tool(app);
    } else if app.ui.compare_split.is_some() {
        end(app);
    }
}

/// Ends the mode as soon as command `id` shows another document: switching back before the next frame must not bring
/// the comparison back.
pub(crate) fn settle_after(app: &mut PhotocraftApp, id: &str) {
    if id == "document.activate" {
        settle(app);
    }
}

/// Ends the mode before command `id` closes its document, which may ask to save first; it stays ended when the answer is
/// Cancel. A Close of another document ends it only when a script is bound to an event the Close fires (Close Document,
/// a custom event on the command, Everything), as that script runs on the shown document. A Close the engine refuses for
/// its `save`, for a parameter it does not document or for a document that is not open changes nothing.
/// Any other command that runs while the mode is on (it is not held back by [`blocks`]) ends it too when a script is
/// bound to an event it fires, a custom event on it included: the script runs on the shown document and can edit it.
/// The menus ask before the unsaved-changes prompt, and the command path asks again for a Close that skips them, such
/// as one held until a save ended.
pub(crate) fn end_before_close(app: &mut PhotocraftApp, id: &str, params: &Value) {
    let named = params.get("document").and_then(Value::as_u64);
    let own = named.is_none_or(|at| app.session.active_index().map(|index| index as u64) == Some(at));
    let exists = named.is_none_or(|at| at < app.session.documents().len() as u64);
    let runs = params.get("save").is_none_or(|save| save.is_null() || save == false || save == "discard" || save == "ask");
    if id != "file.close" {
        end_before_command_scripts(app, id);
    } else if runs && exists && photocraft_engine::check_command_parameter_keys(id, params).is_ok() {
        if own {
            end(app);
        } else {
            end_before_command_scripts(app, id);
        }
    }
}

/// Ends the mode before command `id` runs when it would fire a script: the engine fires the command's built-in and custom
/// events when it is done (`command_has_scripts` asks the same list), and their scripts run past [`blocks`].
fn end_before_command_scripts(app: &mut PhotocraftApp, id: &str) {
    if app.ui.compare_split.is_some() && photocraft_engine::automate_cmds::command_has_scripts(&app.session, id) {
        end(app);
    }
}

/// Ends the mode before the shell fires Script Events `event` (a save, an opened document, a closed one): the scripts
/// bound to it run through the engine, past [`blocks`], and could edit the document the mode shows. Without a script
/// bound to it the mode stays, so a save leaves the comparison alone. A mode that another document hides for a moment
/// ends too: a save of a background document makes that one active while it is recorded.
pub(crate) fn end_before_scripts(app: &mut PhotocraftApp, event: &str) {
    if app.ui.compare_split.is_some() && photocraft_engine::automate_cmds::event_has_scripts(&app.session, event) {
        end(app);
    }
}

/// The regions that ran before the change show it in the next pass, and assistive technology hears `message`.
fn changed(app: &mut PhotocraftApp, message: &str) {
    app.commands_run += 1;
    announce(app.ctx(), message.to_owned(), Politeness::Polite);
    app.ctx().request_repaint();
}

/// The menu `id` stands in: the catalog's, else the shell's or the engine's own.
fn menu_of(id: &str) -> Option<&'static str> {
    crate::menu_catalog::CATALOG
        .iter()
        .find(|item| item.3 == id)
        .and_then(|item| item.0.first())
        .or_else(|| crate::menus::UI_COMMANDS.iter().find(|command| command.0 == id).and_then(|command| command.2.first()))
        .or_else(|| photocraft_engine::commands::find(id).and_then(|command| command.menu.first()))
        .copied()
}

/// Whether command `id` runs while the mode is on: what changes the view, saves or closes the document, picks a tool
/// or only reads. Everything that edits waits, and so do the entries the reference application greys. Save in an Edit
/// Contents document is Save Contents, which writes into its parent document and leaves the compared one as it is.
fn runs_while_on(id: &str) -> bool {
    if id == COMMAND || id == photocraft_engine::actions_cmds::SAVE_CONTENTS || crate::tool_shortcuts::tool(id).is_some() {
        return true;
    }
    match menu_of(id) {
        Some("File") => {
            matches!(id, "file.close" | "file.save" | "file.saveAs" | "file.saveACopy" | "file.exit" | "file.clearRecent" | "file.removeRecent")
                || id.starts_with("file.openRecent.")
        }
        Some("Edit") => id == "edit.search",
        Some("View") => {
            !(id.starts_with("view.pixelAspectRatio")
                || id.starts_with("view.proofSetup")
                || matches!(
                    id,
                    "view.screenMode.standard"
                        | "view.screenMode.fullScreenWithMenuBar"
                        | "view.screenMode.fullScreen"
                        | "view.thirtyTwoBitPreviewOptions"
                        | "view.fitArtboardOnScreen"
                        | "view.patternPreview"
                        | "view.clearSlices"
                ))
        }
        Some("Window") => !(id.starts_with("window.arrange.") || id.starts_with("window.workspace.") || id.starts_with("workspace.")),
        Some("Help") => true,
        Some(_) => false,
        None => {
            let (group, name) = (id.split('.').next().unwrap_or(id), id.rsplit('.').next().unwrap_or(id));
            if photocraft_engine::commands::find(id).is_some() {
                // The engine does not say which commands only read, so one it adds waits until it is listed here.
                (matches!(group, "tools" | "swatches" | "library" | "prefs" | "document" | "session" | "command" | "jobs")
                    && !matches!(id, "document.openBefore" | "library.applyItem"))
                    || matches!(name, "list" | "info" | "get" | "inspect" | "fonts" | "hitTest" | "profileInfo" | "installedProfiles" | "revealInFinder")
                    || matches!(id, "view.moveGuide" | "view.editGuide" | "view.deleteGuide")
            } else {
                id != "ui.symmetryTransform"
                    && !matches!(group, "edit" | "image" | "layer" | "type" | "select" | "filter" | "history" | "actions" | "paint" | "path" | "shape")
            }
        }
    }
}

/// Whether the mode holds command `id` back.
pub(crate) fn blocks(app: &PhotocraftApp, id: &str) -> bool {
    on(app) && (!runs_while_on(id) || read_drops_piece(app, id))
}

/// Whether command `id`, which only reads, would drop a floating selection first: that is an edit of the image. Save,
/// Close and another document drop it as always.
fn read_drops_piece(app: &PhotocraftApp, id: &str) -> bool {
    photocraft_engine::float_cmds::drops_for(&app.session, id)
        && id != "document.activate"
        && menu_of(id).is_none()
        && photocraft_engine::commands::find(id).is_some()
}

/// What a command held back answers.
pub(crate) fn refusal() -> String {
    tl!("This command is unavailable while you compare with the original. Press Esc to leave the comparison.").into()
}

/// A press in the panel `ui` shows (the Layers panel) while the mode is on only ends it: the panel shows greyed for
/// this pass, so the press picks no layer and toggles no eye. Returns whether the panel takes nothing this pass.
pub(crate) fn holds_panel(app: &mut PhotocraftApp, ui: &egui::Ui) -> bool {
    if !on(app) {
        return false;
    }
    let press = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.press_origin()).flatten());
    if let Some(at) = press
        && ui.clip_rect().intersect(ui.max_rect()).contains(at)
        && ui.ctx().layer_id_at(at) == Some(ui.layer_id())
    {
        end(app);
    }
    true
}

/// Enter ends the mode, unless a popup, a dialog or a focused control other than the line has the key.
pub(crate) fn enter_key(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !on(app) || !idle(app, ctx) || control_focused(ctx) {
        return;
    }
    let key = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    // While the canvas or the line has the focus, the key is theirs and comes as what they leave of it. The direction
    // is for arrows only.
    let left = with_canvas_window_intents(ctx, false, |intents| intents.take(Intent::Submit));
    if key || left {
        end(app);
    }
}

/// The View dropdowns a window has shown so far (the options bar's and the contextual task bar's), each with whether it
/// had the keyboard when the window's last pass ended.
#[derive(Clone, Default)]
struct ViewFocus(Vec<(egui::Id, bool)>);

/// Each window has its own focus, and its passes know nothing of another's.
fn view_focus_key(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("pc-compare-view-focus", ctx.viewport_id()))
}

/// Whether a View dropdown had the keyboard before this pass, whose Esc egui itself already took the focus for.
fn view_had_focus(ctx: &egui::Context) -> bool {
    let key = view_focus_key(ctx);
    let Some(ViewFocus(mut selects)) = ctx.data(|data| data.get_temp(key)) else { return false };
    let had = selects.iter().any(|(_, had)| *had);
    for (id, had) in &mut selects {
        *had = focus::has(ctx, *id);
    }
    ctx.data_mut(|data| data.insert_temp(key, ViewFocus(selects)));
    had
}

/// A dropdown named `name` over the three views, which writes the picked one to `picked`. A document without a split
/// view (`splits` is false) can pick the single view only.
pub(crate) fn view_select(ui: &mut egui::Ui, name: &str, picked: &mut CompareView, splits: bool) {
    let views = CompareView::ALL.map(|view| Entry::new(view, view.label().to_owned()).enabled(splits || view == CompareView::Single));
    let select = Select::new(name.to_owned(), Bind::bound(picked), &views).tooltip(tl!("Choose how the original image is shown").to_owned()).show(ui);
    let (id, key) = (select.response.id, view_focus_key(ui.ctx()));
    ui.ctx().data_mut(|data| {
        let ViewFocus(selects) = data.get_temp_mut_or_default(key);
        if !selects.iter().any(|(known, _)| *known == id) {
            selects.push((id, false));
        }
    });
}

/// Esc ends the mode before it straightens a turned view, leaves a full screen mode or deselects. With the View
/// dropdown focused, the first Esc only takes the focus away.
pub(crate) fn escape_key(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    if on(app) && view_had_focus(ctx) && idle(app, ctx) && crate::window_keys::take_escape(ctx) {
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        return true;
    }
    let ends = on(app) && idle(app, ctx) && !super::tools::in_gesture(app) && crate::window_keys::take_escape(ctx);
    if ends {
        end(app);
    }
    ends
}

/// Whether a control other than the canvas and the comparison's line has the keyboard: Enter is its key.
fn control_focused(ctx: &egui::Context) -> bool {
    let line = ctx.data(|data| data.get_temp::<egui::Id>(egui::Id::unique(LINE_ID)));
    ctx.memory(|memory| memory.focused()).is_some() && !focus::document_focused(ctx) && !line.is_some_and(|line| focus::has(ctx, line))
}

/// No dialog, menu, picker or search waits for the key.
fn idle(app: &PhotocraftApp, ctx: &egui::Context) -> bool {
    !(app.dialog_open() || ctx.any_popup_open() || app.ui.palette.open || app.ui.canvas_tool_menu.is_some())
}

/// The options bar's members while the mode is on: the View dropdown, Zoom, Hand and the button that ends it.
/// Returns whether it is.
pub(crate) fn options_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) -> bool {
    let Some(mut picked) = view(app) else { return false };
    view_select(ui, tl!("View"), &mut picked, splits(app));
    show_as(app, picked);
    Divider::vertical().show(ui);
    for tool in [Tool::Zoom, Tool::Hand] {
        let label = tl!(tool.label());
        let button =
            ToggleButton::new(label, Bind::given(app.ui.tool == tool)).icon(crate::icons::tool_icon(tool)).icon_only().tooltip(label.to_owned()).show(ui);
        if button.value().is_some() {
            crate::tool_memory::select(app, tool);
        }
    }
    Divider::vertical().show(ui);
    let label = tl!("Close Comparison");
    if IconButton::new(IconId::new("check")).label(label.to_owned()).tooltip(label).show(ui).clicked() {
        end(app);
    }
    true
}

/// The opened image as a raster display or the pixel grid reads it.
struct BeforePicture {
    doc: Arc<Document>,
    display: Option<Arc<CanvasDisplay>>,
    revision: Revision,
    /// View › Pixel Art Preview: a reduced read takes one pixel per texel.
    sampled: bool,
    /// No transparency grid: transparent pixels show white, so the current image under them does not.
    on_white: bool,
    /// The transparency grid's cells, mixed under full-resolution texels as the canvas mixes them.
    checker: Option<BakedChecker>,
    /// Proof Colors, Gamut Warning and the 32-bit preview, while the canvas shows them.
    look: Option<Arc<ShaderLook>>,
    /// The channel or mask view the canvas shows over its picture.
    overlay: Option<Overlay>,
    /// Asked for another pass when a scratch tile could not be read.
    ctx: egui::Context,
}

impl RasterSource for BeforePicture {
    fn size(&self) -> PixelSize {
        PixelSize::new(self.doc.size.width, self.doc.size.height)
    }

    fn revision(&self) -> Revision {
        self.revision
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        (since == self.revision).then(PixelRect::default)
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        write_region(self.doc.bounds(), region, factor, out, |area, factor| {
            let render = if self.sampled { photocraft_compose::render_sampled_by } else { photocraft_compose::render_reduced_by };
            let generation = photocraft_raster::spill::read_error_generation();
            let buf = render(&self.doc, area, factor);
            let mut image = match &self.look {
                Some(look) => look.image(buf),
                None => display_image(self.display.as_deref(), &buf),
            };
            if let Some(checker) = self.checker.filter(|_| factor == 1) {
                checker.mix_under(&mut image, [area.x0, area.y0]);
            }
            if self.on_white {
                for pixel in &mut image.pixels {
                    *pixel = Color32::WHITE.blend(*pixel);
                }
            }
            if let Some(view) = self.overlay.as_ref().and_then(|overlay| overlay.render(&self.doc, area, factor)) {
                for (pixel, over) in image.pixels.iter_mut().zip(view) {
                    *pixel = pixel.blend(over);
                }
            }
            // A tile that could not be read draws as empty, which is not the opened image: the next pass finds it and
            // ends the mode, or draws the picture again once the tile reads.
            if photocraft_raster::spill::check_since(generation).and_then(|()| self.doc.scratch_health()).is_err() {
                self.ctx.request_repaint();
            }
            Some((image.size[0], image.pixels))
        });
    }
}

/// Where [`displayed`] keeps the opened Duotone image and the copy made to show its inks.
fn duotone_slot() -> egui::Id {
    egui::Id::unique("pc-compare-duotone")
}

/// Lets go of the kept Duotone pair, and with it the pixels of both documents.
fn forget_duotone(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<(Arc<Document>, Arc<Document>)>(duotone_slot()));
}

/// `before` as the canvas draws a document: a Duotone one through its inks, as the current image is, else as it is. The
/// document made for the inks is kept while `before` is the same one.
pub(crate) fn displayed(ctx: &egui::Context, before: Arc<Document>) -> Arc<Document> {
    let id = duotone_slot();
    if before.mode != photocraft_color::ColorMode::Duotone {
        forget_duotone(ctx);
        return before;
    }
    // Holding `before` keeps its address its own, so the pointer comparison cannot mistake a new document for it.
    if let Some((kept, shown)) = ctx.data(|data| data.get_temp::<(Arc<Document>, Arc<Document>)>(id))
        && Arc::ptr_eq(&kept, &before)
    {
        return shown;
    }
    let Some(shown) = photocraft_engine::mode_cmds::display_document(&before).map(Arc::new) else { return before };
    ctx.data_mut(|data| data.insert_temp(id, (before, shown.clone())));
    shown
}

/// The canvas of the compared document this pass.
pub(crate) struct CompareCanvas<'a> {
    /// This is the active document's own canvas, the one that shows the comparison.
    pub shows: bool,
    pub rect: Rect,
    pub view: &'a CanvasView,
    pub output: Option<u32>,
    pub label: &'a str,
    /// The canvas shows a transparency grid.
    pub grid: bool,
    /// The grid's cells, when they fall on whole document pixels.
    pub checker: Option<BakedChecker>,
    /// The GPU draws the current image: only its shader shows Proof Colors, Gamut Warning and the 32-bit preview.
    pub gpu: bool,
    /// How thick the vertical scroll bar along the canvas's right edge is, in points: the line stays clear of it.
    pub scroll_bar: f32,
}

/// What the pixel grid reads over the opened image. It takes each line's colour from the pixel under it, so there it
/// reads the opened image as the canvas's grid reads the current one: through the display's colour management, without
/// the checkerboard, the shader's views and the channel view.
pub(crate) struct OpenedGrid {
    picture: BeforePicture,
    /// The part of the canvas that shows the opened image.
    opened: Rect,
    /// The part that shows the current image; empty in the single view.
    current: Rect,
}

/// View › Show › Pixel Grid over the canvas in `rect`, named after the canvas's `label`: `current` reads the current
/// image. During a comparison it is drawn in two parts, each from the picture it lies over. Answers whether it drew.
pub(crate) fn pixel_grid(ui: &mut egui::Ui, rect: Rect, label: &str, current: Option<&dyn RasterSource>, compared: Option<&OpenedGrid>) -> bool {
    let clip = ui.clip_rect();
    if let Some(source) = current {
        if let Some(compared) = compared {
            ui.set_clip_rect(clip.intersect(compared.current));
        }
        PixelGrid::new(label.to_owned(), source).show_at(ui, rect);
        ui.set_clip_rect(clip);
    }
    if let Some(compared) = compared {
        ui.set_clip_rect(clip.intersect(compared.opened));
        let name = format!("{label} {}", tl!("Original"));
        PixelGrid::new(name, &compared.picture as &dyn RasterSource).id_salt("pc-compare-before-grid").show_at(ui, rect);
        ui.set_clip_rect(clip);
    }
    current.is_some() || compared.is_some()
}

/// The opened image left of the line or above it, and the line, over the picture of the active document's own canvas; in
/// the single view the opened image alone. `frame` gives the display the canvas picture's grid and edge. Answers what
/// the pixel grid, drawn later, reads over the opened image; `None` while the canvas shows no comparison.
pub(crate) fn show(
    app: &mut PhotocraftApp,
    ui: &mut egui::Ui,
    canvas: &CompareCanvas<'_>,
    frame: impl for<'d> Fn(RasterDisplay<'d>) -> RasterDisplay<'d>,
) -> Option<OpenedGrid> {
    follow_view(app);
    let compare = shown(app).copied().filter(|_| canvas.shows)?;
    let state = app.session.active()?;
    let view = view_now(app);
    let centre = image_centre(canvas.view, state.doc.size);
    let position = compare.position.unwrap_or_else(|| share(canvas.rect, centre, view.level()));
    let before = match app.session.before_image() {
        Ok(before) => before,
        Err(error) => {
            // Never the current image under the name of the opened one.
            let error = error.to_string();
            end(app);
            app.ui.status = error;
            app.ui.status_error = true;
            return None;
        }
    };
    let (display, display_key) = canvas_display(app, &before, canvas.output);
    let (sampled, on_white) = (app.ui.view.pixel_art_preview, !canvas.grid);
    // The opened document is in it as in [`canvas_key`]: a late font draws it again at the same canvas state, and the
    // image made from it may come at the address the last one had.
    let made = (compare.document, state.doc.canvas_state.0, Arc::as_ptr(&before) as usize, opened_address(state));
    // The views the current image is seen through: a difference across the line is always an edit.
    let look = canvas.gpu.then(|| ShaderLook::of(app, &before, &state.doc, canvas.output, hdr_preview(app, &state.doc))).flatten();
    let doc = displayed(ui.ctx(), before);
    let overlay = app.session.active_index().and_then(|idx| Overlay::of(app, idx, &doc, canvas.output));
    let views = (look.as_ref().map(|look| look.key), overlay.as_ref().map(|overlay| overlay.key), canvas.checker);
    let scratch = crate::scratch_reads::generation();
    let revision = Revision::of(&(made, display_key, sampled, on_white, views, scratch));
    let grid = BeforePicture {
        doc: doc.clone(),
        display: display.clone(),
        revision: Revision::of(&(made, display_key, scratch)),
        sampled: false,
        on_white: false,
        checker: None,
        look: None,
        overlay: None,
        ctx: ui.ctx().clone(),
    };
    let picture = BeforePicture { doc, display, revision, sampled, on_white, checker: canvas.checker, look, overlay, ctx: ui.ctx().clone() };
    let (mut opened, mut current) = (canvas.rect, canvas.rect);
    match view {
        CompareView::LeftRight => {
            opened.max.x = line_at(canvas.rect, position, false, canvas.scroll_bar);
            current.min.x = opened.max.x;
        }
        CompareView::TopBottom => {
            opened.max.y = line_at(canvas.rect, position, true, canvas.scroll_bar);
            current.min.y = opened.max.y;
        }
        CompareView::Single => current.max = current.min,
    }
    let grid = Some(OpenedGrid { picture: grid, opened, current });
    ui.scope_builder(UiBuilder::new().max_rect(canvas.rect).id_salt("pc-compare-before"), |ui| {
        ui.shrink_clip_rect(opened);
        let name = format!("{} {}", canvas.label, tl!("Original"));
        let picture = RasterDisplay::new(name, &picture as &dyn RasterSource).id_salt("pc-compare-before").unfiltered(sampled);
        frame(picture).show_at(ui, canvas.rect);
    });
    if view == CompareView::Single {
        return grid;
    }
    let mut next = position;
    let line = CompareLine::new(tl!("Comparison Line").to_owned(), Bind::bound(&mut next)).clear_of(canvas.scroll_bar);
    let line = if view.level() { line.level(centre.x) } else { line };
    let line = line.show_at(ui, canvas.rect);
    ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique(LINE_ID), line.response.id));
    if compare.position != Some(next)
        && let Some(compare) = app.ui.compare_split.as_mut()
    {
        compare.position = Some(next);
        ui.ctx().request_repaint();
    }
    grid
}

/// The screen coordinate of a line at the share `position` of `rect`'s width, or of its height for a `level` line. It is
/// kept clear of the scroll bar `bar` points thick along `rect`'s right or bottom edge, which a press there would take,
/// and of the band the line is grabbed by.
fn line_at(rect: Rect, position: f64, level: bool, bar: f32) -> f32 {
    let (from, to) = if level { (rect.top(), rect.bottom()) } else { (rect.left(), rect.right()) };
    let at = from + (to - from) * position as f32;
    at.min(to - bar - REACH).max(from)
}

const LINE: PartKey = PartKey::new("line");

/// The style of the comparison's line.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct CompareLineStyle {
    #[style(metrics)]
    metrics: Metrics,
    radius: f32,
    line: StyleColor,
    halo: StyleColor,
    face: StyleColor,
    rim: StyleColor,
    focus: StyleColor,
}

/// The comparison's line: a splitter down or across the whole canvas with a round handle, whose value is the share of
/// the canvas's width left of it, or of its height above it. It is where a pointer drags it on screen, also in a
/// right-to-left interface. It stops short of the scroll bar at the right or bottom edge, so a press on it never lands
/// on the bar.
#[derive(craft::ui::contract::Component)]
#[component(canvas_control)]
pub struct CompareLine<'a> {
    #[common]
    common: Common,
    position: Bind<'a, f64>,
    /// Where it was given: the clipped picture under it shows this place, so the line does too until the next pass.
    given: f64,
    /// The line lies level, with its handle at this screen x.
    level: Option<f32>,
    /// The thickness of the scroll bars along the right and bottom edges, which the line keeps clear of.
    bar: f32,
}

impl<'a> CompareLine<'a> {
    /// One arrow press and one Shift arrow or Page key, as shares of the width or height.
    const STEPS: (f64, f64) = (0.01, 0.1);

    /// A line named `label` at the share `position` of the canvas's width.
    pub fn new(label: impl Into<Label>, mut position: Bind<'a, f64>) -> Self {
        let given = position.reborrow().get().and_then(|value| value.same().copied()).unwrap_or(0.5);
        CompareLine { common: Common::new(), position, given, level: None, bar: 0.0 }.label(label)
    }

    /// The line across the canvas, at the share of its height, with its handle at the screen coordinate `handle_x`.
    #[must_use]
    pub fn level(mut self, handle_x: f32) -> Self {
        self.level = Some(handle_x);
        self
    }

    /// Keeps the line, and the band it is grabbed by, clear of scroll bars `bar` points thick at the right and bottom edge.
    #[must_use]
    pub fn clear_of(mut self, bar: f32) -> Self {
        self.bar = bar;
        self
    }

    /// The middle of the handle.
    fn handle(&self, rect: Rect) -> Pos2 {
        match self.level {
            Some(x) => Pos2::new(x, line_at(rect, self.given, true, self.bar)),
            None => Pos2::new(line_at(rect, self.given, false, self.bar), rect.center().y),
        }
    }
}

impl Component for CompareLine<'_> {
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::SPLITTER;
    type Style = CompareLineStyle;
    type Output = EditResponse<f64>;

    fn style(cx: &StyleCx<'_>, _: CompareLineStyleKey) -> CompareLineStyle {
        let colors = &cx.tokens.color;
        CompareLineStyle {
            metrics: Metrics::new(),
            radius: cx.tokens.size.icon.md / 2.0,
            line: cx.color(colors.overlay.marquee),
            halo: cx.color(colors.overlay.halo),
            face: cx.color(colors.overlay.handle_fill),
            rim: cx.color(colors.overlay.handle_stroke),
            focus: cx.color(colors.line.focus),
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn bind(&mut self) -> Option<BindMut<'_, f64>> {
        Some(self.position.reborrow())
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let at = line_at(rect, self.given, self.level.is_some(), self.bar);
        let (band, cursor) = if self.level.is_some() {
            (Rect::from_x_y_ranges(rect.x_range(), at - REACH..=at + REACH), CursorIcon::ResizeVertical)
        } else {
            (Rect::from_x_y_ranges(at - REACH..=at + REACH, rect.y_range()), CursorIcon::ResizeHorizontal)
        };
        let band = band.intersect(rect);
        cx.part(LINE, HitShape::Rect(band)).sense(Sense::DRAG | Sense::TAKE_FOCUS).priority(HitPriority::new(HitLevel::Handle, 0)).cursor(cursor).focusable();
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let (rect, level) = (cx.rect, self.level.is_some());
        match cx.part(LINE).press.phase {
            PressPhase::DragStart { pos, .. } => {
                cx.begin();
                cx.propose(share(rect, pos, level));
            }
            PressPhase::Drag { pos, .. } => cx.propose(share(rect, pos, level)),
            PressPhase::Release { click: false, .. } => cx.commit(),
            PressPhase::Cancel { .. } => cx.cancel(CancelReason::Escape),
            _ => {}
        }
        if let Some(set) = cx.intents().take_set_value_at(LINE) {
            cx.set(set.clamp(0.0, 1.0));
        } else if let Some(request) = cx.intents().take_access() {
            // Before the moves, which would read Increment as Forward: no move of a level line, and the way back of an
            // upright one in a right-to-left interface.
            match request.action {
                Action::Increment => cx.set((self.given + Self::STEPS.0).min(1.0)),
                Action::Decrement => cx.set((self.given - Self::STEPS.0).max(0.0)),
                _ => {}
            }
        } else if cx.active_part().is_some_and(|part| part.key == LINE)
            && let Some((step, mods)) = cx.intents().take_move()
        {
            // The line is a place on screen: an arrow moves it the way it points in a right-to-left interface too.
            // The value grows downwards, so Down and Page Down raise a level line's.
            let step = match step {
                NavMove::Up if level => NavMove::Down,
                NavMove::Down if level => NavMove::Up,
                NavMove::PageUp if level => NavMove::PageDown,
                NavMove::PageDown if level => NavMove::PageUp,
                NavMove::Forward if cx.flow.is_rtl() => NavMove::Back,
                NavMove::Back if cx.flow.is_rtl() => NavMove::Forward,
                step => step,
            };
            let (small, large) = Self::STEPS;
            let axes = if level { ValueAxes::Vertical } else { ValueAxes::Horizontal };
            if let StepResult::Set(next) = step_value(&ValueSteps::new(self.given, 0.0, 1.0, small, large), axes, step, mods) {
                cx.set(next);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (rect, style, centre) = (cx.rect, cx.style, self.handle(cx.rect));
        let draw = ui.draw();
        draw.clipped(rect, |draw| {
            let ends = if self.level.is_some() {
                [Pos2::new(rect.left(), centre.y), Pos2::new(rect.right(), centre.y)]
            } else {
                [Pos2::new(centre.x, rect.top()), Pos2::new(centre.x, rect.bottom())]
            };
            let line = PaintShape::Path(ends.to_vec());
            draw.stroke(&line, StrokeWidth::Heavy, style.halo);
            draw.stroke(&line, StrokeWidth::Medium, if cx.focus_visible() { style.focus } else { style.line });
            let handle = PaintShape::Circle(centre, style.radius);
            draw.fill(&handle, style.face);
            draw.stroke(&handle, StrokeWidth::Thin, style.rim);
            // Two arrow heads that point away from the line.
            let (near, far) = (style.radius * 0.25, style.radius * 0.6);
            for side in [-1.0, 1.0] {
                let head = [(near, -near), (far, 0.0), (near, near)]
                    .map(|(away, along)| centre + if self.level.is_some() { Vec2::new(along, side * away) } else { Vec2::new(side * away, along) });
                draw.stroke(&PaintShape::Path(head.to_vec()), StrokeWidth::Medium, style.rim);
            }
            if cx.focus_visible() {
                draw.stroke(&PaintShape::Circle(centre, style.radius + 2.0), StrokeWidth::Medium, style.focus);
            }
        });
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let at = cx.value().copied().unwrap_or(self.given);
        let node = access.node(LINE, Role::SPLITTER);
        node.name = Name::Text(tl!("Comparison Line").to_owned());
        let mut value = Numeric::new(at, 0.0..=1.0).step(Self::STEPS.0);
        value.text = Some(format!("{:.0} %", at * 100.0));
        node.numeric = Some(value);
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<f64> {
        cx.edit_response()
    }
}
