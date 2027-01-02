//! The canvas's tool dispatcher. Every tool is a framework `CanvasTool` built for one pass over the app; the framework's
//! `ToolHost` runs it (press arena, momentary Hand and Zoom, stand-ins, autoscroll, snapping, readouts). This module
//! picks the tool for the pass, wraps it in the press preflight, runs the host and hands what the host reports to the
//! families that keep state between passes.
//!
//! A family tool holds the [`ToolScope`] and its own state, never a `&mut PhotocraftApp`: the scope gives the app to one
//! method at a time (`with_app`), so the host can borrow the app's `Ui` and the tool in the same pass.

// PLAN: the sheet's Files row says "no `mod crop`", but canvas-widgets-w20's decision (cw.P5) makes `canvas/tools/crop.rs`
// the adapter `run` calls (`crop::pass`, `crop::finish`); the `mod` line is declared here.
pub(crate) mod crop;
pub(crate) mod dialog;
pub(crate) mod move_tool;
pub(crate) mod outline_fill;
pub(crate) mod retouch;
mod scrollbar_hover;
pub(crate) mod selection;

#[cfg(test)]
mod hand_zoom_scrubby_off_tests;
#[cfg(test)]
mod momentary_zoom_other_tile_tests;
#[cfg(test)]
mod momentary_zoom_scrubby_tests;
#[cfg(test)]
mod space_pan_floating_document_tests;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use craft::behavior::geometry::SnapLine;
use craft::behavior::kurbo::{Size, Vec2};
use craft::behavior::{CancelReason, Cursor, GesturePhase, PointerButton, PointerKind, PointerSample, PressStart};
use craft::draw::ui::{CropShown, CropToolPass};
use craft::keymap::{Key, Mods};
use craft::ui::canvas::{
    CanvasTool, ContextSource, CoveredEdges, HandTool, Momentary, MomentaryCommands, NavigationOptions, NoTool, RotateViewTool, Snap, StandInKey, ToolAccess,
    ToolAction, ToolClaims, ToolContext, ToolHost, ToolHostResponse, ToolKey, ToolPass, ToolPath, ToolPointer, ToolRegion, ZoomTool, canvas_snap,
};
use craft::ui::primitives::Draw;
use craft::ui::runtime::env::Env;
use craft::ui::runtime::{keys, pointer};

use super::document_display::{self, CanvasHost};
use super::paint_mouse::{ColorHudPress, color_hud_press};
use super::scroll_all_windows::{self, Source};
use super::zoom_all_windows;
use crate::PhotocraftApp;
use crate::state::Tool;
use crate::stylus::touch_drawing::Maker;

/// A family tool built for one pass: it borrows the pass's [`ToolScope`] and its family's state.
pub(crate) type FamilyTool<'a> = Box<dyn CanvasTool + 'a>;

/// A tool borrowed for the host's run.
type DynTool<'x> = &'x mut (dyn CanvasTool + 'x);

/// The tool of the selection a canvas gesture began with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GesturePick {
    /// The armed pick of the top dialog.
    Dialog,
    /// The open Free Transform session's tool.
    Transform,
    /// The open symmetry session's tool.
    Symmetry,
    /// The selected family's tool.
    Selected,
}

/// A document (its id) and the canvas that shows it.
type ShownOn = (u64, CanvasHost);

/// Whether `a` and `b` are the same canvas of the same document: the document, window and view. The document's index
/// is no part of it, as closing an earlier document moves it.
fn same_canvas(a: ShownOn, b: ShownOn) -> bool {
    a.0 == b.0 && a.1.window == b.1.window && a.1.view == b.1.view
}

/// Ends the Hand's glide and forgets its canvas once that canvas (the view that took the last press) is off screen, so
/// the glide does not go on when it is shown again. `main_hidden`: the main document area shows no canvas at all.
fn retire_hand_glide(app: &PhotocraftApp, tools: &mut CanvasTools, main_hidden: bool) {
    let gone = tools.hand_on.is_some_and(|(doc, on)| {
        (on.window.is_none() && main_hidden) || !crate::canvas::document_area::canvas_view_is_shown(app, photocraft_doc::DocId(doc), on.window, on.view)
    });
    if gone {
        tools.hand.stop_glide();
        tools.hand_on = None;
    }
}

/// [`retire_hand_glide`] for the pass's app work, which runs also when no canvas does: the Home screen, a Batch
/// preview or an opening file's card in place of the documents, or only a floating document open.
pub(crate) fn each_pass_retire_hand_glide(app: &mut PhotocraftApp) {
    if app.canvas_tools.hand_on.is_none() {
        return;
    }
    let main_hidden = app.home_screen_up() || crate::jobs_ui::batch_preview_key(app).is_some() || app.jobs.focus.is_some();
    let mut tools = std::mem::take(&mut app.canvas_tools);
    retire_hand_glide(app, &mut tools, main_hidden);
    app.canvas_tools = tools;
}

/// Every canvas family's state between passes. `run` takes it out of the app for a pass (`std::mem::take`), so a family
/// reads its own state through the tool it is given, and readers outside a pass read the fields through the app.
// PLAN: each family module's `tool(scope, state, host)` / `drain(app, state, response)` path and state type follow cw.P1's
// family shape; the owners' sheets (w18 selection, w21 move, w22 retouch, w25 paint, w27 eyedropper, tools-w22 type,
// tools-w33 vector, tools-w44 gradient, tools-w51 analysis, tools-w66 artboard, tools-w6x frame, slice, perspective crop)
// fix the names.
pub(crate) struct CanvasTools {
    /// The Space, Cmd+Space and Alt+Space Hand and Zoom, held in place of the selected tool.
    pub(crate) momentary: Momentary,
    /// The Hand tool.
    pub(crate) hand: HandTool,
    /// The Zoom tool.
    pub(crate) zoom: ZoomTool,
    /// The Rotate View tool.
    pub(crate) rotate: RotateViewTool,
    /// The selection tools.
    pub(crate) selection: selection::SelectionTools,
    /// The Move tool, also the Command stand-in of the tools that take ⌘ as Move.
    pub(crate) mover: move_tool::MoveTool,
    /// The armed pick of the top dialog.
    pub(crate) dialog: dialog::DialogTools,
    /// Which tool of the selection the canvas's gesture in progress began with: set at each pass with no gesture, so
    /// a dialog pick, a Free Transform or a symmetry session that opens during another tool's drag leaves that drag
    /// its tool until it ends (the host keeps a gesture's tool only for stand-ins and momentary tools).
    gesture_pick: GesturePick,
    /// Brush, pencil, eraser, bucket and the other painting tools.
    pub(crate) paint: super::paint_tool::PaintState,
    /// The Eyedropper, also the Alt stand-in of the painting tools that sample.
    pub(crate) eyedropper: super::eyedropper_tool::EyedropperState,
    /// Pen, Freeform, Curvature, Path Selection and the shape tools.
    pub(crate) vector: crate::vector_ui::VectorTools,
    /// Type, Vertical Type and the two Type Masks.
    pub(crate) type_tool: crate::type_tool::TypeState,
    /// The live Gradient.
    pub(crate) gradient: crate::gradient_ui::tool::GradientDraw,
    /// Ruler, Color Sampler, Count and Note.
    pub(crate) analysis: crate::analysis::canvas::AnalysisTools,
    /// The Artboard tool.
    pub(crate) artboard: craft::draw::ui::artboard::ArtboardTool,
    /// The Frame tool.
    pub(crate) frame: crate::frame_tool::FrameTool,
    /// The Slice and Slice Select tools.
    pub(crate) slice: craft::draw::ui::slice::SliceTool,
    /// Patch, Content-Aware Move, Red Eye, Object Selection and the Clone Stamp and Healing source pick.
    pub(crate) retouch: retouch::RetouchTools,
    /// The Outline Fill tool's outline.
    pub(crate) outline_fill: outline_fill::OutlineFillState,
    /// The Perspective Crop tool.
    pub(crate) perspective: crate::perspective_crop_ui::PerspectiveCrop,
    /// The Crop tool.
    pub(crate) crop: crate::crop_ui::CropHost,
    /// The document and canvas a running gesture began on: the canvas pass ends it with `tool_changed` once another
    /// document is the one shown.
    gesture_on: Option<(u64, CanvasHost)>,
    /// The document and canvas of the selected Hand's last press: every canvas runs the one Hand, and only this one
    /// takes the glide of its flick (#32983).
    hand_on: Option<ShownOn>,
    /// Where a zoom step of the running press starts from, for Zoom All Windows.
    zoom_origin: Option<zoom_all_windows::StepOrigin>,
    /// The painting stroke being drawn, by where it began, and whether its press came from automation (injected
    /// input) rather than the person's pointer; `None` while no stroke is drawn. While the person holds a stroke, the
    /// control channel refuses what would change the document or drive the pointer (#17589).
    stroke_origin: Option<([f64; 2], StrokeOrigin)>,
    /// The active document which an inactive Eyedropper gesture deliberately left active.
    inactive_eyedropper_from: Option<u64>,
    /// The last press that made a floating window the active one, with that window's canvas (#27193).
    pub(crate) activating_press: Option<(CanvasHost, PressStart)>,
    /// Secondary angles before their first shared update, keyed by document identity. Keep these through an option
    /// change so cancelling a live drag can still undo its earlier updates without changing any other camera state.
    rotation_before: HashMap<photocraft_doc::DocId, f32>,
    /// The zooms from before the scrub the other views follow (Zoom All Windows).
    zoom_before: Option<zoom_all_windows::Before>,
    /// Whether a zoom rectangle of the Zoom that the selected Hand's keys lend fills the view. Set at each pass with no
    /// gesture: a key that goes up or down during the drag changes nothing.
    lent_rectangle_fills: bool,
    /// Whether the selected Hand's own zoom takes the other views along because Shift is held, as Zoom All Windows
    /// does. Set with [`lent_rectangle_fills`](Self::lent_rectangle_fills), so the press decides for its whole drag.
    hand_zooms_all: bool,
    /// The app context's frame loop for the canvas test driver (`canvas::testing`).
    #[cfg(test)]
    pub(crate) frames: Option<craft::ui::testing::Frames>,
    /// What the host reported in the document's own canvas pass, for the test driver's `tool_event`.
    #[cfg(test)]
    pub(crate) last_response: Option<ToolHostResponse>,
}

impl Default for CanvasTools {
    fn default() -> Self {
        let options = NavigationOptions::default();
        Self {
            momentary: Momentary::new(options),
            hand: HandTool::new(options),
            zoom: ZoomTool::new(options),
            rotate: RotateViewTool::default(),
            selection: Default::default(),
            mover: Default::default(),
            dialog: Default::default(),
            gesture_pick: GesturePick::Selected,
            paint: Default::default(),
            eyedropper: Default::default(),
            vector: Default::default(),
            type_tool: Default::default(),
            gradient: Default::default(),
            analysis: Default::default(),
            artboard: Default::default(),
            frame: Default::default(),
            slice: Default::default(),
            retouch: Default::default(),
            outline_fill: Default::default(),
            perspective: Default::default(),
            crop: Default::default(),
            gesture_on: None,
            hand_on: None,
            zoom_origin: None,
            stroke_origin: None,
            inactive_eyedropper_from: None,
            activating_press: None,
            rotation_before: HashMap::new(),
            zoom_before: None,
            lent_rectangle_fills: false,
            hand_zooms_all: false,
            #[cfg(test)]
            frames: None,
            #[cfg(test)]
            last_response: None,
        }
    }
}

/// Who began the painting stroke being drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StrokeOrigin {
    /// The person's pointer or pen.
    Person,
    /// Automation's injected input (`ui.pointer`, `ui.click`), which may drive its stroke over several requests.
    Automation,
}

impl CanvasTools {
    /// Whether the person holds a painting stroke now (not one automation drives).
    pub(crate) fn person_stroking(&self) -> bool {
        self.paint.stroke.is_some() && self.stroke_origin.is_some_and(|(_, origin)| origin == StrokeOrigin::Person)
    }

    /// Records who began the painting stroke, at the pass that runs its press: a press in the platform's own input is
    /// the person's, also when an injected step shares the pass ([`PersonPress`]); otherwise a pass whose input carries
    /// injected input acts for automation. A stroke that began at another point is a new one.
    fn note_stroke_origin(&mut self, ctx: &egui::Context) {
        let Some(start) = self.paint.stroke.as_ref().map(|stroke| stroke.start) else {
            self.stroke_origin = None;
            return;
        };
        if self.stroke_origin.is_some_and(|(at, _)| at == start) {
            return;
        }
        let injected = !person_press(ctx) && craft::ui::runtime::windows::WindowHost::of(ctx).injected_pass();
        self.stroke_origin = Some((start, if injected { StrokeOrigin::Automation } else { StrokeOrigin::Person }));
    }
}

/// Notes, for each viewport's pass, whether the platform's own input carries a pointer press. It must be added ahead of
/// the runtime's plugin (`app::framework::install`), whose input hook appends the injected steps.
pub(crate) struct PersonPress;

fn person_press_key(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("person press", viewport))
}

/// Whether the platform's own input carries a press in this pass. The runtime holds an injected step's events back
/// from such a frame, but still counts the step as that pass's: the press there is the person's.
pub(super) fn person_press(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(person_press_key(ctx.viewport_id()))).unwrap_or(false)
}

impl egui::Plugin for PersonPress {
    fn debug_name(&self) -> &'static str {
        "photocraft.person_press"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let pressed = input.events.iter().any(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. }));
        ctx.data_mut(|data| data.insert_temp(person_press_key(input.viewport_id), pressed));
    }
}

/// The live overview belongs only to the document whose mouse gesture started it.
pub(crate) fn birds_eye_view(app: &PhotocraftApp, idx: usize) -> Option<craft::ui::canvas::BirdsEyeView> {
    let id = app.session.documents().get(idx)?.doc.id.0;
    let (started, _) = app.canvas_tools.gesture_on?;
    (started == id).then(|| app.canvas_tools.hand.birds_eye_view()).flatten()
}

/// A floating status readout uses raw canvas zoom, and only the canvas that owns the gesture
/// may replace its shown Fit value with the captured zoom.
pub(crate) fn floating_status_zoom(app: &PhotocraftApp, host: CanvasHost, shown_zoom: f64) -> f64 {
    let Some(st) = app.session.documents().get(host.idx) else { return shown_zoom };
    if app.canvas_tools.gesture_on != Some((st.doc.id.0, host)) {
        return shown_zoom;
    }
    app.canvas_tools.hand.birds_eye_view().map_or(shown_zoom, |overview| overview.original().zoom)
}

/// The captured zoom remains in the title and status while the actual canvas is temporarily fitted.
pub(crate) fn display_zoom(app: &PhotocraftApp, idx: usize) -> Option<f32> {
    let overview = birds_eye_view(app, idx)?;
    Some((overview.original().zoom * f64::from(app.canvas_ppp())) as f32)
}

/// The tool families: each has one module that builds its tool and drains what the host reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    /// Marquees, lassos, Magic Wand and Quick Selection.
    Selection,
    /// The Move tool.
    Move,
    /// The Hand tool.
    Hand,
    /// The Zoom tool.
    Zoom,
    /// The Rotate View tool.
    RotateView,
    /// The Crop tool.
    Crop,
    /// The Perspective Crop tool.
    PerspectiveCrop,
    /// Brushes, erasers, stamps, the toning tools, Gradient-less fills and the healing brushes.
    Paint,
    /// The Eyedropper.
    Eyedropper,
    /// Pen, Freeform, Curvature, anchor tools, Path Selection and the shape tools.
    Vector,
    /// The four Type tools.
    Type,
    /// The Gradient tool.
    Gradient,
    /// Ruler, Color Sampler, Count and Note.
    Analysis,
    /// The Artboard tool.
    Artboard,
    /// The Frame tool.
    Frame,
    /// Slice and Slice Select.
    Slice,
    /// Patch, Content-Aware Move, Red Eye and Object Selection.
    Retouch,
    /// The Edit Toolbar pseudo-tool (#17833): it does nothing on the canvas.
    Inert,
    /// The Outline Fill tool.
    OutlineFill,
}

/// The family `tool` belongs to. Clone Stamp and Healing are painting tools whose Alt press is the retouch source pick;
/// Quick Selection paints its selection with a brush stroke, as they paint pixels.
pub(crate) fn family(tool: Tool) -> Family {
    match tool {
        Tool::RectMarquee
        | Tool::EllipseMarquee
        | Tool::SingleRowMarquee
        | Tool::SingleColumnMarquee
        | Tool::Lasso
        | Tool::PolygonLasso
        | Tool::MagneticLasso
        | Tool::MagicWand => Family::Selection,
        Tool::Move => Family::Move,
        Tool::Hand => Family::Hand,
        Tool::Zoom => Family::Zoom,
        Tool::RotateView => Family::RotateView,
        Tool::Crop => Family::Crop,
        Tool::PerspectiveCrop => Family::PerspectiveCrop,
        Tool::Eyedropper => Family::Eyedropper,
        Tool::ColorSampler | Tool::Ruler | Tool::Note | Tool::Count => Family::Analysis,
        Tool::Gradient => Family::Gradient,
        Tool::Type | Tool::VerticalType | Tool::HorizontalTypeMask | Tool::VerticalTypeMask => Family::Type,
        Tool::Artboard => Family::Artboard,
        Tool::Frame => Family::Frame,
        Tool::Slice | Tool::SliceSelect => Family::Slice,
        Tool::Patch | Tool::ContentAwareMove | Tool::RedEye | Tool::ObjectSelection => Family::Retouch,
        Tool::OutlineFill => Family::OutlineFill,
        Tool::Pen
        | Tool::FreeformPen
        | Tool::CurvaturePen
        | Tool::AddAnchorPoint
        | Tool::DeleteAnchorPoint
        | Tool::ConvertPoint
        | Tool::PathSelection
        | Tool::DirectSelection
        | Tool::Rectangle
        | Tool::EllipseShape
        | Tool::Triangle
        | Tool::Polygon
        | Tool::Star
        | Tool::Line
        | Tool::CustomShape => Family::Vector,
        Tool::EditToolbar => Family::Inert,
        _ => Family::Paint,
    }
}

/// Whether holding ⌘ (Ctrl off the Mac) over `tool` makes the Move tool take the press: every tool but the ones ⌘ means
/// something else to (Hand, Rotate View, the crops, Slice, the path and shape tools) and the Edit Toolbar
/// pseudo-tool, which does nothing on the canvas. The Zoom tool is not one of them (#9931): ⌘ alone means
/// nothing to it, and ⌘Space is the momentary Zoom's key, which wins. Rotate View hands off only drags, so it
/// keeps the ordinary press behavior around guides and other controls. Perspective Crop hands off only while
/// nothing is pending (`perspective_crop_ui::hands_command_to_move`), so `run` reads its state. The selection
/// tools read ⌘ per press themselves and hand the press to the stand-in (`Ignored`) where ⌘ moves the layer,
/// and so do the Type tools once the text is committed; while type is being edited ⌘ is the type box's
/// ([`command_stand_in_now`]). `run` installs the Command stand-in by it. Snapping also considers the Rotate
/// View and Perspective Crop handoffs.
pub(crate) fn takes_command_stand_in(tool: Tool) -> bool {
    !matches!(family(tool), Family::Move | Family::Hand | Family::RotateView | Family::Crop | Family::PerspectiveCrop | Family::Slice | Family::Inert)
        && family(tool) != Family::Vector
}

/// [`takes_command_stand_in`] for the selected tool as the app stands: a Type tool keeps ⌘ while its type box is open.
/// As in the reference app an open box is being edited whatever is in it (a new, empty box, or one clicked into with nothing
/// typed yet), so ⌘↵ commits and ⌘ still held then moves the text layer (#9994).
pub(crate) fn command_stand_in_now(app: &PhotocraftApp) -> bool {
    takes_command_stand_in(app.ui.tool) && !(app.ui.tool.is_type() && app.ui.text_edit.is_some())
}

/// The app for one tool method at a time. A tool in the pass holds the scope instead of `&mut PhotocraftApp`, so the
/// canvas's `Ui` and the tool coexist.
pub(crate) struct ToolScope<'a> {
    app: RefCell<&'a mut PhotocraftApp>,
    ctx: egui::Context,
}

impl<'a> ToolScope<'a> {
    fn new(app: &'a mut PhotocraftApp, ctx: egui::Context) -> Self {
        Self { app: RefCell::new(app), ctx }
    }

    /// A scope for a family tool's unit test, with no canvas pass.
    // PLAN: the contract takes `&PhotocraftApp`, but `with_app` hands out `&mut PhotocraftApp`; the constructor takes `&mut`.
    #[cfg(test)]
    pub(crate) fn for_test(app: &'a mut PhotocraftApp) -> Self {
        let ctx = super::testing::ctx(app);
        Self::new(app, ctx)
    }

    /// Runs `f` on the app. A nested call panics: a tool method calls `with_app` once at a time.
    pub(crate) fn with_app<R>(&self, f: impl FnOnce(&mut PhotocraftApp) -> R) -> R {
        f(&mut self.app.borrow_mut())
    }

    /// The egui context of the pass.
    pub(crate) fn ctx(&self) -> &egui::Context {
        &self.ctx
    }
}

/// Why a press with `tool` must not start: it would paint on or move a hidden target layer (the engine refuses the
/// command; refusing the press keeps the live stroke from drawing first). `alt`: ⌥ is held, which flips the Eraser's
/// Erase to History and swaps Dodge and Burn.
fn hidden_target(app: &PhotocraftApp, tool: Tool, alt: bool) -> Option<&'static str> {
    // A plain Eraser stroke may paint a mask inside a hidden group (#28515), so the check gets its flag and its target,
    // which a filter mask targeted in the Layers panel has in the app only. Erase to History keeps the general check.
    if tool == Tool::Eraser && crate::eraser_ui::planned_drag_tool(app, tool, alt, false) == Some(Tool::Eraser) {
        let params = serde_json::json!({"erase": true, "target": super::paint_target(app)});
        return photocraft_engine::hidden_target::refusal(&app.session, "paint.stroke", &params);
    }
    // Dodge and Burn have their own rule for a pixel layer in a hidden group (#33248, #33523), not for its mask.
    if let (Tool::Dodge | Tool::Burn, false) = (tool, alt) {
        let cmd = if tool == Tool::Dodge { "paint.dodge" } else { "paint.burn" };
        let params = serde_json::json!({"target": super::paint_target(app)});
        return photocraft_engine::hidden_target::refusal(&app.session, cmd, &params);
    }
    let cmd = match tool {
        Tool::Move => "layer.translate",
        Tool::RedEye => "paint.redEye",
        // The live Gradient makes a new Gradient Fill layer above the target, which Photoshop allows over a hidden
        // layer; only the classic one paints the target itself.
        Tool::Gradient if !app.ui.tool_options.gradient_classic => return None,
        // Likewise an Outline Fill with New Layer paints a new layer above the target.
        Tool::OutlineFill if app.ui.tool_options.outline_fill_makes_layer() => return None,
        // Every painting command follows the same target (layer, mask or channel) as a stroke.
        t if t.is_brushlike() || matches!(t, Tool::Gradient | Tool::PaintBucket | Tool::OutlineFill | Tool::MagicEraser) => "paint.stroke",
        _ => return None,
    };
    photocraft_engine::hidden_target::refusal(&app.session, cmd, &serde_json::json!({}))
}

/// The press-time refusals: a hidden target layer, and for the tools with an alert in `brush_refusal` a locked layer or
/// a group's pixels. Those tools say why in an alert; the other tools say a hidden target in the status bar. True when
/// the press is refused.
fn press_refused(app: &mut PhotocraftApp, tool: Tool, alt: bool, context: crate::brush_refusal::PressContext) -> bool {
    if crate::eraser_ui::background_eraser_blocked(app, tool) {
        return true;
    }
    let hidden = hidden_target(app, tool, alt);
    if let Some(message) = crate::brush_refusal::alert_for_press(app, tool, hidden.is_some(), context) {
        let _ = crate::dialogs::alerts::alert(app, message);
        return true;
    }
    if let Some(why) = hidden {
        if !quiet_hidden_refusal(app, tool) {
            app.ui.status = why.into();
            app.ui.status_error = true;
        }
        return true;
    }
    refuse_before_clip(app, tool, alt)
}

/// A press that would paint a video layer before its clip starts is refused in the status bar, as the engine refuses the
/// stroke. An ⌥-click that only picks a colour or a source goes on, and so does a Remove press that only builds the
/// pending brushed area. Returns whether it was refused.
fn refuse_before_clip(app: &mut PhotocraftApp, tool: Tool, alt: bool) -> bool {
    let mods = egui::Modifiers { alt, ..Default::default() };
    if !crate::rasterize_prompt::paints_pixels(app, tool) || crate::alt_grab::alt_click_tool(tool, mods) {
        return false;
    }
    // A Remove press that only adds to or subtracts from the pending brushed area runs no command: the one that removes
    // is refused by the engine.
    let pending_only = tool == Tool::Remove && crate::retouch_ui::remove_stays_pending(&app.ui.tool_options, craft::keymap::Mods { alt, ..Default::default() });
    if pending_only {
        return false;
    }
    let (command, params) = match tool {
        // Its fill can go to a new layer above the target.
        Tool::Remove => ("paint.remove", crate::retouch_ui::remove_press_params(app)),
        _ => ("paint.stroke", serde_json::json!({"target": super::paint_target(app)})),
    };
    let Some(why) = photocraft_engine::video_cmds::paint_refusal(&app.session, command, &params) else { return false };
    app.ui.status = why.into();
    app.ui.status_error = true;
    true
}

/// A Remove press on a hidden active pixel layer does nothing and says nothing, as in Photoshop (#12554). Only that
/// case was measured: a layer inside a hidden group, a targeted mask, Sample All Layers and the other layer kinds keep
/// the status-bar error. Hidden is checked before the lock, so a hidden layer with Lock All is quiet too.
fn quiet_hidden_refusal(app: &PhotocraftApp, tool: Tool) -> bool {
    if crate::brush_refusal::spot_healing_quiet(app, tool) {
        return true;
    }
    if tool != Tool::Remove || app.ui.tool_options.sample_all.remove || super::paint_target(app) != serde_json::json!("pixels") {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    let Some(id) = st.active_layer.filter(|&id| st.doc.layer(id).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Raster(_)))) else {
        return false;
    };
    let Some(path) = st.doc.path_of(id) else { return false };
    (1..path.len()).all(|n| path.get(..n).and_then(|p| st.doc.layer_at(p)).is_some_and(|l| l.visible))
}

/// A press with `tool` that would paint the pixels of a group (the active layer, with neither its mask, an alpha channel
/// nor the Quick Mask targeted): a group has none, so the press is refused with Photoshop's message. Returns whether it
/// was refused.
fn refuse_group(app: &mut PhotocraftApp, tool: Tool) -> bool {
    crate::rasterize_prompt::paints_pixels(app, tool) && group_alert(app, tool)
}

/// The alert of [`refuse_group`] when the target is a group's pixels, for a tool that refuses at its drop instead of
/// its press (Content-Aware Move). Returns whether it was refused.
pub(crate) fn group_alert(app: &mut PhotocraftApp, tool: Tool) -> bool {
    let group = super::paint_target(app) == serde_json::json!("pixels")
        && app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(photocraft_doc::Layer::is_group);
    if group {
        let message = crate::i18n::fmt(tl!("Could not use the {tool} because the target layer is a group."), &[("tool", tl!(tool.label()))]);
        crate::dialogs::alerts::alert(app, message);
    }
    group
}

/// The press preflight around the pass's tool (M21): the quick-pick chord and the press refusals come before any tool
/// or stand-in sees the press, and an arrow key the tool did not take nudges as the Move tool does.
struct Preflight<'a, 'x> {
    scope: &'a ToolScope<'a>,
    inner: DynTool<'x>,
    tool: Tool,
    /// A hosted dialog's pick runs the pass: its presses are the dialog's own, so the painting refusals and the quick-pick
    /// chord (which belong to the selected tool) do not apply.
    dialog: bool,
    /// The selected tool owns the normal canvas, with no dialog or session tool standing in.
    selected_canvas: bool,
    /// The selection tools' outline is open (a Polygonal or Magnetic Lasso being drawn): an arrow nudges it, not the
    /// layer. Read before the pass takes the families' state out of the app.
    outline_open: bool,
    /// The pass has an Alt stand-in, so a press the preflight hands on (`Ignored`) reaches it.
    alt_stand_in: bool,
    /// The pass's tool is the framework's Zoom tool, which takes every primary press, and the pass has a Command
    /// stand-in: a ⌘ primary press is the Move tool's (#9931).
    command_yields: bool,
    /// Rotate View's primary drag can go to Move when the unmodified Command chord is held.
    rotate_view_stand_in: bool,
    /// Only the active docked document owns the selected Rotate View tool's idle Escape. Other picks and floating
    /// windows retain their key routing; cancelling a running gesture is handled separately by the host.
    idle_rotation_document: Option<usize>,
    /// Perspective Crop with nothing pending gives a primary ⌘ press to Move; with ⌥ as well it still draws its box.
    perspective_stand_in: bool,
    /// The Ruler, Color Sampler, Count and Note tools give a primary ⌘ press to Move, as the painting tools do, so ⌘
    /// shows Move's cursor over them too (#13457); with ⌥ as well they keep their own press.
    analysis_stand_in: bool,
    /// The selected tool's own family tool takes the press: no dialog pick, open Free Transform or symmetry session
    /// stands in for it, so a press is a stroke attempt of the selected tool.
    own_tool: bool,
    /// Set while Warp mode is open: an arrow no control of the grid took moves the warp (#27831), never the layer or
    /// selection behind it. The pass holds the session, so the move (document units) is left here and applied after it.
    warp_nudge: Option<&'a Cell<Option<Vec2>>>,
    /// Set while the selected Hand runs the pass: where its last press was (`CanvasTools::hand_on`), and this canvas
    /// with the document it shows.
    hand: Option<(&'a mut Option<ShownOn>, ShownOn)>,
}

impl CanvasTool for Preflight<'_, '_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        // The Hand's pass only steps its glide, which belongs to the canvas that was flicked.
        if self.hand.as_ref().is_some_and(|(pressed, here)| pressed.is_some_and(|on| !same_canvas(on, *here))) {
            return;
        }
        self.inner.each_pass(cx);
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        // A finger under Disable Touch Drawing only moves the view: the press, its drags and its release reach no tool.
        let (blocked, maker) = self.scope.with_app(|app| (app.stylus.touch_drawing.blocks(pointer.pos), app.stylus.touch_drawing.maker(pointer.pos)));
        if blocked && pointer.button == PointerButton::Primary && !self.inner.view_only() {
            self.scope.with_app(|app| app.stylus.touch_drawing.refuse(pointer.pos));
            return ToolAction::Done;
        }
        // A pen's press that comes a pass after its touch event has lost its force, which would paint a mouse's full dab.
        let forced;
        let pointer = match maker {
            Maker::Pen { force } if pointer.kind == PointerKind::Mouse && pointer.button == PointerButton::Primary => {
                forced = pointer.kind(PointerKind::Touch).sample(PointerSample::new(force).with_rotation(None));
                &forced
            }
            _ => pointer,
        };
        let tool = self.tool;
        let doc = cx.space().map(|space| space.view.to_doc(pointer.pos));
        if self.selected_canvas
            && let Some(press) = color_hud_press(tool, pointer.button, pointer.mods)
        {
            if let ColorHudPress::Open = press
                && let Some(doc) = doc
            {
                self.scope.with_app(|app| crate::color_hud::open_for_canvas_tool(app, tool, pointer.pos, [doc.x, doc.y]));
            }
            // The HUD owns the held pointer independently. Spending the secondary press prevents
            // the underlying tool from dragging or issuing a context menu on release.
            return ToolAction::Done;
        }
        if pointer.button == PointerButton::Primary
            && !self.dialog
            && let Some(doc) = doc
        {
            if self.scope.with_app(|app| super::quick_pick::press(app, pointer, doc)) {
                return ToolAction::Done;
            }
            let at = [doc.x, doc.y];
            // Paint Bucket ⇧-click on the pasteboard sets the pasteboard colour (#12534): a
            // preference, so it runs before the painting refusals, as quick pick does.
            if tool == Tool::PaintBucket && self.scope.with_app(|app| super::paint_tool::bucket_pasteboard_click(app, at, pointer.mods)) {
                return ToolAction::Done;
            }
            // Let the Eyedropper take an Alt press that samples the shape tool's Fill.
            if self.alt_stand_in && self.scope.with_app(|app| super::cursor_policy::shape_alt_samples(app, pointer.mods, at[0], at[1])) {
                return ToolAction::Ignored;
            }
            // The Control+Alt resize drag changes the brush, not the layer: it runs where a stroke would be refused
            // (a hidden layer, a Clone Stamp without a source), as quick pick does before it.
            let resizes = crate::brush_resize::PaintResize::chord(tool, pointer.button, pointer.mods);
            if !resizes && self.refused(pointer, at) {
                return ToolAction::Done;
            }
            // The Adjustment Brush's ⌥-click samples; the tool answers the press itself, while the ⌥ stand-in only
            // lends its pointer (#20043, #31615).
            if self.alt_stand_in && self.scope.with_app(|app| crate::adjustment_brush::alt_click(app, pointer.mods, at)) {
                return ToolAction::Done;
            }
        }
        if let Some((pressed, here)) = &mut self.hand {
            **pressed = Some(*here);
        }
        self.inner.press(pointer, cx)
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.inner.drag(pointer, cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.inner.release(pointer, cx);
    }

    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.inner.hover(pointer, cx);
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.inner.cancel(reason, cx);
    }

    fn claims(&self) -> ToolClaims {
        self.inner.claims()
    }

    fn regions(&self) -> Vec<ToolRegion> {
        self.inner.regions()
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        if matches!(key, ToolKey::Cancel)
            && cx.gesture_id().is_none()
            && self.idle_rotation_document.is_some_and(|index| self.scope.with_app(|app| app.session.active_index() != Some(index)))
        {
            return false;
        }
        // Perspective Warp takes every arrow, whatever the modifiers: a focused corner (Shift for the far step) or the
        // Apply prompt. The same key must not also move the layer or selection underneath (#31085).
        if matches!(key, ToolKey::Nudge { .. }) && self.scope.with_app(|app| app.distort.perspective.is_some()) {
            return true;
        }
        if self.inner.key(key, cx) {
            return true;
        }
        let ToolKey::Nudge { direction, mods, .. } = key else { return false };
        if let Some(warp_nudge) = self.warp_nudge {
            warp_nudge.set(cx.space().and_then(|space| crate::transform_tool::nudge_step(space.view.unmap_vec(*direction), mods.shift)));
            return true;
        }
        if cx.gesture_id().is_some() {
            return false;
        }
        let time = self.scope.ctx().input(|i| i.time);
        let outline_open = self.outline_open;
        self.scope.with_app(|app| crate::move_mods::arrow_key(app, *direction, *mods, time, outline_open))
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.inner.paint(draw, cx);
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        self.inner.cursor(cx)
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        // No stand-in gets a blocked finger's press either.
        if button == PointerButton::Primary && !self.inner.view_only() && self.scope.with_app(|app| app.stylus.touch_drawing.blocks_now()) {
            return true;
        }
        if self.selected_canvas && color_hud_press(self.tool, button, mods).is_some() {
            return true;
        }
        if !self.dialog && self.scope.with_app(|app| super::quick_pick::takes(app, mods)) {
            return true;
        }
        if self.command_yields && button == PointerButton::Primary && mods.cmd {
            return false;
        }
        if self.rotate_view_stand_in && button == PointerButton::Primary && mods == Mods::CMD {
            return false;
        }
        if self.perspective_stand_in && button == PointerButton::Primary && mods.cmd && !mods.alt {
            return false;
        }
        if self.analysis_stand_in && button == PointerButton::Primary && mods.cmd && !mods.alt {
            return false;
        }
        self.inner.takes(button, mods)
    }

    /// A quick-pick chord keeps the pointer: the press is the preflight's. Otherwise the Adjustment
    /// Brush keeps its own ⌥-press but lends the pointer to the Eyedropper stand-in, so ⌥ shows the
    /// eyedropper (#20043, #31615); a dialog's canvas pick keeps its own ⌥.
    /// A shape tool lends the pointer where its ⌥-press samples (#28276).
    fn lends(&self, cx: &ToolContext<'_>) -> bool {
        (self.dialog || !self.scope.with_app(|app| super::quick_pick::takes(app, cx.mods)))
            && (self.inner.lends(cx)
                || (self.own_tool && self.alt_stand_in && super::cursor_policy::adjustment_brush_alt_samples(self.tool, cx.mods))
                || self.shape_lends(cx))
    }

    fn autoscrolls(&self) -> bool {
        self.inner.autoscrolls()
    }

    fn autoscrolls_on_hover(&self) -> bool {
        self.inner.autoscrolls_on_hover()
    }

    fn view_only(&self) -> bool {
        self.inner.view_only()
    }

    fn takes_every_move(&self) -> bool {
        self.inner.takes_every_move()
    }

    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        self.inner.access(cx)
    }

    fn command_form(&self) -> ToolPath {
        self.inner.command_form()
    }
}

impl Preflight<'_, '_> {
    /// Whether an ⌥-press of the selected shape tool at the pointer would go to the Eyedropper stand-in (`press`).
    fn shape_lends(&self, cx: &ToolContext<'_>) -> bool {
        if self.dialog || !self.own_tool || !self.alt_stand_in {
            return false;
        }
        let (Some(space), Some(pointer)) = (cx.space(), cx.pointer.as_ref()) else { return false };
        let at = space.view.to_doc(pointer.pos);
        self.scope.with_app(|app| super::cursor_policy::shape_alt_hover_samples(app, cx.mods, [at.x, at.y]))
    }

    /// The refusals of a painting press: a hidden or locked target, a layer that must be rasterized first, a group, a
    /// Clone Stamp with no source, the Spot Healing Brush's Alt-click, and the first Mixer Brush stroke under a symmetry
    /// (its one-time alert). Each says why itself; true when the press is refused.
    fn refused(&self, pointer: &ToolPointer, at: [f64; 2]) -> bool {
        let tool = self.tool;
        let pressure = pointer.sample.pressure;
        let mods = pointer.mods;
        let context = if pointer.button == PointerButton::Primary && super::cursor_policy::alt_loads_mixer(tool, mods) && !mods.cmd {
            crate::brush_refusal::PressContext::MixerAltLoad
        } else {
            crate::brush_refusal::PressContext::Stroke
        };
        self.scope.with_app(|app| {
            // The Adjustment Brush paints a new layer's mask whatever the active layer is (hidden, locked, a group or
            // type): only Indexed Color refuses it (#12519), and a hidden adjustment layer whose own mask it would
            // paint (#31672). An Alt-click that samples a colour paints nothing, so a hidden layer does not stop it.
            if tool == Tool::AdjustmentBrush {
                return crate::adjustment_brush::press_refused(app)
                    || (!super::cursor_policy::adjustment_brush_alt_samples(tool, mods) && crate::adjustment_brush::hidden_refused(app));
            }
            // Auto-Select's press picks the layer to move, so the hidden active layer is not its target. A press inside
            // the selection picks nothing while a layer is active (#27053); with none, it picks.
            // ⌘ flips Auto-Select only in the Move tool itself, not in the Move that ⌘ summons (#9619).
            let flip = mods.cmd && app.ui.tool == Tool::Move;
            let picks = tool == Tool::Move && !crate::move_ui::press_inside_selection(app, at) && app.ui.tool_options.move_auto_select != flip;
            // The Spot Healing Brush's Alt-click heals nothing whatever the target is, so its alert comes before the
            // target-painting refusals (#12563).
            let refused = crate::retouch_ui::spot_healing_alt_click(app, tool, mods)
                || (!picks && press_refused(app, tool, mods.alt, context))
                || crate::rasterize_prompt::intercept(app, tool, at[0], at[1], pressure)
                || refuse_group(app, tool)
                || crate::retouch_ui::clone_stamp_without_source(app, tool);
            // The symmetry alert does not refuse the press: the stroke still paints, without symmetry (#21614).
            if !refused && self.own_tool {
                crate::symmetry_ui::unsupported_tool_alert(app, tool, mods);
            }
            refused
        })
    }
}

/// What the canvas body reported for the host's pass of the same frame.
#[derive(Default)]
pub(crate) struct BodyShown {
    /// The Crop tool's frame.
    pub(crate) crop: Option<CropShown>,
    /// The canvas snap supplied to the Rotate View Move stand-in.
    pub(crate) move_snap: Option<Snap>,
    /// The snap lines of the open Free Transform's box, which its canvas tool hands to the host.
    pub(crate) transform_snapped: Vec<SnapLine>,
    /// The open Free Transform's preview, which the body adds to the canvas's picture slot after the document.
    pub(crate) transform_picture: Vec<egui::Shape>,
    /// The horizontal Type tool's snap from the current canvas pass.
    type_snap: Option<Snap>,
}

/// Borrows a family tool as the host's `dyn`.
fn dynamic<'x>(tool: &'x mut FamilyTool<'_>) -> DynTool<'x> {
    &mut **tool
}

/// Builds the pass's tool and the stand-ins, wraps the tool in the preflight and calls `f` with it and the tool host
/// over the momentary set and the stand-ins, so the pass (`run`) and the cancel (`tool_changed`) pick from the same
/// tools. The tool is, in order: the top dialog's armed pick, the open Free Transform's tool, the painting tool with a
/// symmetry session, else the selected tool's family. The crop pass finishes after `f`, with the app free again.
fn with_rig<R>(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    host: CanvasHost,
    tools: &mut CanvasTools,
    stand_ins: bool,
    shown: BodyShown,
    f: impl FnOnce(&mut dyn CanvasTool, ToolHost<'_>) -> R,
) -> R {
    let tool = app.ui.tool;
    let fam = family(tool);
    let primary = host.is_primary(app);
    let scale_ruler = crate::analysis::canvas::scale_ruler_on(app, host);
    let in_gesture = ToolHost::in_gesture(ctx, host.canvas_id());
    // The one Zoom tool keeps the press of the canvas it began on, and its pass advances that press; another
    // canvas (an Arrange tile beside it) runs no Zoom tool until the press ends, or it would take the press's view.
    let zoom_elsewhere = tools.gesture_on.is_some_and(|(_, on)| on != host && ToolHost::in_gesture(ctx, on.canvas_id()));
    // Tools that own state the app lends nobody are built before the scope takes the app. The Crop tool edits the active
    // document's frame, so only that document's canvas runs it (#18368); a gesture keeps it to its cancel.
    let crops_here = app.session.active_index() == Some(host.idx) || in_gesture;
    let crop_run = (fam == Family::Crop && crops_here).then(|| crate::crop_ui::CropRun::of(app)).flatten();
    let mut crop_tool = crop_run.as_ref().map(|_| std::mem::take(&mut tools.crop.tool));
    if in_gesture && tools.gesture_pick == GesturePick::Dialog {
        dialog::end_if_disarmed(app, &mut tools.dialog, host);
    }
    // The open Free Transform session moves into the pass and back after it, so its tool borrows the session, not the
    // app. Only the primary canvas draws and drives the box; a secondary window's tool is the selected tool's own. A
    // gesture another pick began leaves it in the app, where that tool edits it: the Frame tool's press on an image
    // handle opens the session and its drag moves the box.
    let transform_open = app.ui.transform.is_some();
    let warping = app.ui.transform.as_ref().is_some_and(|t| t.session.warp().is_some());
    let warp_nudge = Cell::new(None);
    let lends_transform = stand_ins && !scale_ruler && (!in_gesture || tools.gesture_pick == GesturePick::Transform);
    let free_transform = if lends_transform { app.ui.transform.take() } else { None };
    let BodyShown { crop: crop_shown, move_snap, transform_snapped, type_snap, .. } = shown;
    let mut transform = free_transform.as_ref().map(|session| crate::transform_tool::canvas_tool(session, transform_snapped));
    // The symmetry session moves into the pass the same way.
    let symmetry_transform = if stand_ins && fam == Family::Paint { app.ui.symmetry_transform.take() } else { None };
    let mut symmetry = symmetry_transform.as_ref().and_then(|t| crate::symmetry_ui::session_tool(app, t));
    let mut crop_pass = match (crop_tool.as_mut(), crop_run.as_ref()) {
        (Some(tool), Some(run)) => Some(crop::pass(tool, run, ctx, crop_shown)),
        _ => None,
    };
    let rotate_view = fam == Family::RotateView;
    // No stand-in at all while anything is pending: the tool answers a press off its quad `Ignored`, and the host hands
    // an ignored press to the stand-in of a held key.
    let perspective_idle = fam == Family::PerspectiveCrop && crate::perspective_crop_ui::hands_command_to_move(&tools.perspective);
    let command_wanted = stand_ins && !scale_ruler && !transform_open && (rotate_view || perspective_idle || command_stand_in_now(app));
    let alt_wanted = stand_ins && !transform_open && (super::cursor_policy::alt_eyedropper(tool) || tool == Tool::AdjustmentBrush);
    let source_wanted = stand_ins && matches!(tool, Tool::CloneStamp | Tool::Healing);

    let CanvasTools {
        momentary,
        hand,
        zoom,
        rotate,
        selection,
        mover,
        dialog,
        gesture_pick,
        paint,
        eyedropper,
        vector,
        type_tool,
        gradient,
        analysis,
        artboard,
        frame,
        slice,
        retouch,
        perspective,
        outline_fill,
        hand_on,
        ..
    } = tools;
    let shown_doc = app.session.documents().get(host.idx).map(|state| state.doc.id.0);
    let outline_open = selection.outline_open() || outline_fill.outline_open();
    // A press that ended without reaching the Eyedropper leaves its ring; drop it in the first pass after the press,
    // under any selected tool, so no later gesture of another tool inherits it (#27175).
    eyedropper.forget_ended(ctx);
    let result = {
        let scope = ToolScope::new(app, ctx.clone());
        let mut boxed: Option<FamilyTool<'_>> = None;
        let mut command_t: Option<FamilyTool<'_>> = None;
        let mut alt_t: Option<FamilyTool<'_>> = None;
        let mut mover = Some(mover);
        let mut eyedropper = Some(eyedropper);
        let mut retouch = Some(retouch);
        // A gesture keeps the pick it began with; with none running the dialog's pick, then a Free Transform, then a
        // symmetry session, then the family's tool.
        let began = in_gesture.then_some(*gesture_pick);
        let may = |pick: GesturePick| began.is_none_or(|began| began == pick);
        let dialog_picked = may(GesturePick::Dialog)
            && dialog::dialog_tool(&scope, dialog, host).is_some_and(|picked| {
                boxed = Some(picked);
                true
            });
        let transform_picked = !dialog_picked && transform.is_some() && may(GesturePick::Transform);
        let symmetry_picked = !dialog_picked && !transform_picked && symmetry.is_some() && may(GesturePick::Symmetry);
        if !in_gesture {
            *gesture_pick = match (dialog_picked, transform_picked, symmetry_picked) {
                (true, _, _) => GesturePick::Dialog,
                (_, true, _) => GesturePick::Transform,
                (_, _, true) => GesturePick::Symmetry,
                _ => GesturePick::Selected,
            };
        }
        let selected: DynTool<'_> = 'select: {
            if dialog_picked && let Some(picked) = boxed.as_mut() {
                break 'select dynamic(picked);
            }
            if transform_picked && let Some(t) = transform.as_mut() {
                break 'select t as &mut dyn CanvasTool;
            }
            if symmetry_picked && let Some(t) = symmetry.as_mut() {
                break 'select t as &mut dyn CanvasTool;
            }
            match fam {
                Family::Hand => hand as &mut dyn CanvasTool,
                Family::Zoom if zoom_elsewhere => dynamic(boxed.insert(Box::new(NoTool))),
                Family::Zoom => zoom as &mut dyn CanvasTool,
                Family::RotateView => rotate as &mut dyn CanvasTool,
                Family::Crop => match crop_pass.as_mut() {
                    Some(pass) => pass as &mut dyn CanvasTool,
                    None => dynamic(boxed.insert(Box::new(NoTool))),
                },
                Family::Selection => dynamic(boxed.insert(selection::tool(&scope, selection, host))),
                Family::Move => match mover.take() {
                    Some(state) => dynamic(boxed.insert(move_tool::tool(&scope, state, host, false, None))),
                    None => dynamic(boxed.insert(Box::new(NoTool))),
                },
                Family::Paint => dynamic(boxed.insert(super::paint_tool::tool(&scope, paint, host))),
                Family::Eyedropper => match eyedropper.take() {
                    Some(state) => {
                        // The points are the active document's: another document's canvas carries none.
                        let active = scope.with_app(|app| app.session.active_index() == Some(host.idx));
                        let samplers = if active { crate::analysis::canvas::sampler_pass(&scope, analysis) } else { None };
                        dynamic(boxed.insert(super::eyedropper_tool::tool(&scope, state, host, samplers)))
                    }
                    None => dynamic(boxed.insert(Box::new(NoTool))),
                },
                Family::Vector => dynamic(boxed.insert(crate::vector_ui::host::tool(&scope, vector, host))),
                Family::Type => dynamic(boxed.insert(crate::type_tool::tool(&scope, type_tool, type_snap))),
                Family::Gradient => dynamic(boxed.insert(crate::gradient_ui::tool::tool(&scope, gradient, host))),
                Family::Analysis => dynamic(boxed.insert(crate::analysis::canvas::tool(&scope, analysis, host))),
                Family::Artboard => dynamic(boxed.insert(crate::artboard_tool::tool(&scope, artboard, host))),
                Family::Frame => dynamic(boxed.insert(crate::frame_tool::tool(&scope, frame, host))),
                Family::Slice => dynamic(boxed.insert(crate::slice_ui::tool(&scope, slice, host))),
                Family::Retouch => match retouch.take() {
                    Some(state) => dynamic(boxed.insert(retouch::tool(&scope, state, host))),
                    None => dynamic(boxed.insert(Box::new(NoTool))),
                },
                Family::PerspectiveCrop => dynamic(boxed.insert(crate::perspective_crop_ui::tool(&scope, perspective, host))),
                Family::Inert => dynamic(boxed.insert(Box::new(NoTool))),
                Family::OutlineFill => dynamic(boxed.insert(outline_fill::tool(&scope, outline_fill, host))),
            }
        };
        if command_wanted
            && !dialog_picked
            && let Some(state) = mover.take()
        {
            command_t = Some(move_tool::tool(&scope, state, host, rotate_view, move_snap.as_ref()));
        }
        if alt_wanted
            && !dialog_picked
            && let Some(state) = eyedropper.take()
        {
            alt_t = Some(crate::gradient_ui::tool::alt_stop_tool(&scope, host).unwrap_or_else(|| super::eyedropper_tool::stand_in_tool(&scope, state, host)));
        } else if source_wanted
            && !dialog_picked
            && let Some(state) = retouch.take()
        {
            alt_t = Some(retouch::source_tool(&scope, state, host));
        }
        let alt_stand_in = alt_t.is_some();
        let command_yields = command_t.is_some() && fam == Family::Zoom;
        let rotate_view_stand_in = rotate_view && command_t.is_some();
        let idle_rotation_document =
            (rotate_view && !dialog_picked && !transform_picked && !symmetry_picked && !scale_ruler && host.window.is_none()).then_some(host.idx);
        let perspective_stand_in = perspective_idle && command_t.is_some();
        // The Color Sampler keeps a plain ⌘ press that lands on one of its points (its own `takes`).
        let analysis_stand_in = fam == Family::Analysis && command_t.is_some() && tool != Tool::ColorSampler;
        let own_tool = !dialog_picked && !transform_picked && !symmetry_picked;
        let mut pre = Preflight {
            scope: &scope,
            inner: selected,
            tool,
            dialog: dialog_picked || scale_ruler,
            selected_canvas: primary && !(dialog_picked || scale_ruler || transform_picked || symmetry_picked),
            outline_open,
            alt_stand_in,
            command_yields,
            rotate_view_stand_in,
            idle_rotation_document,
            perspective_stand_in,
            analysis_stand_in,
            own_tool,
            warp_nudge: warping.then_some(&warp_nudge),
            hand: shown_doc.filter(|_| fam == Family::Hand && own_tool).map(|doc| (hand_on, (doc, host))),
        };
        let mut tool_host = ToolHost::new().momentary(momentary);
        if let Some(mover) = command_t.as_mut() {
            tool_host = tool_host.stand_in(StandInKey::Command, dynamic(mover));
        }
        if let Some(stand_in) = alt_t.as_mut() {
            tool_host = tool_host.stand_in(StandInKey::Alt, dynamic(stand_in));
        }
        f(&mut pre, tool_host)
    };
    let transform_keys = transform.as_mut().map(|t| t.take_keys());
    drop(transform);
    // A session a tool opened in the pass (no session was lent) stays.
    if free_transform.is_some() {
        app.ui.transform = free_transform;
    }
    // Before Enter and Escape: an arrow pressed in the same pass belongs to the warp Enter applies.
    if let Some(by) = warp_nudge.take() {
        crate::transform_tool::nudge_warp(app, by, ctx.input(|i| i.time));
    }
    if let Some(keys) = transform_keys {
        crate::transform_tool::tool_keys(app, keys);
    }
    let symmetry_events = symmetry.as_mut().map(|t| t.take_events());
    drop(symmetry);
    if symmetry_transform.is_some() {
        app.ui.symmetry_transform = symmetry_transform;
    }
    if let Some(events) = symmetry_events {
        crate::symmetry_ui::finish_tool(app, events);
    }
    if let Some(pass) = crop_pass {
        let output = CropToolPass::finish(pass);
        if let Some(tool) = crop_tool {
            tools.crop.tool = tool;
        }
        crop::finish(app, &mut tools.crop.tool, output);
    }
    result
}

fn creating_selection(tools: &CanvasTools, tool: Tool, mods: Mods) -> bool {
    match tool {
        Tool::ObjectSelection => tools.retouch.press().is_some_and(|press| press.tool == tool),
        Tool::QuickSelection => tools.paint.stroke.as_ref().is_some_and(|stroke| stroke.tool == tool),
        _ if family(tool) == Family::Selection => tools.selection.creating(tool, mods),
        _ => false,
    }
}

/// Whether the momentary tool held from the last pass (`held`) is the Hand and Space, the only key that holds it, went up
/// in this window in this pass: the host ends the hold later in the pass, so a press in it is not the Hand's. A Hand
/// with a key of its own besides Space, or rebound to another key, is not let go by this: neither is a Hand whose key
/// went up in another window, which this window sees no release of. A Space down again by the end of the pass holds it.
fn space_let_go_of_hand(ctx: &egui::Context, held: Option<MomentaryCommands>) -> bool {
    held == Some(MomentaryCommands::Hand) && !keys::held(ctx).contains(&Key::Space) && keys::release(ctx, Key::Space).is_some() && {
        let bindings = craft::ui::runtime::commands::bindings(ctx, &craft::ui::runtime::commands::CommandRef::from(MomentaryCommands::Hand));
        !bindings.is_empty() && bindings.iter().all(|binding| binding.trigger.chord().is_some_and(|chord| chord.key == Key::Space))
    }
}

/// Whether an open popup or modal keeps the canvas behind it from scrolling on hover, as in the tool host.
fn overlay_blocks_hover(ctx: &egui::Context) -> bool {
    !craft::ui::runtime::overlay::open_popups(ctx).is_empty() || craft::ui::runtime::overlay::any_open(ctx, craft::ui::runtime::overlay::OpenFilter::AnyModal)
}

/// Runs the tool host for the canvas `host` on the canvas's tool input `out`, in the canvas's body after its controls
/// (`shown` is what they reported) and before its picture, and applies what it reports: the view a tool or the
/// autoscroll moved (in the response's `view`), the Scroll All Windows follow, and each family's drain, which feeds
/// the picture of the same pass. The document's own canvas (`CanvasHost::primary`) also offers tool stand-ins.
pub(crate) fn run(app: &mut PhotocraftApp, ui: &egui::Ui, host: CanvasHost, out: &ToolPass, mut shown: BodyShown, covered: CoveredEdges) -> ToolHostResponse {
    let ctx = ui.ctx().clone();
    app.stylus.touch_drawing.note_pass(&ctx);
    let scoped_eyedropper = super::sampling::has_inactive_source(app);
    if app.ui.tool == Tool::Eyedropper && app.session.active_index() != Some(host.idx) && !scoped_eyedropper {
        // Let the pane or window activate the document without running the Eyedropper.
        // The host still records the view and reports ordinary secondary context requests.
        return ToolHost::new().run(ui, out, &mut NoTool);
    }
    let primary = host.is_primary(app);
    if app.session.active_index() == Some(host.idx) && !ToolHost::in_gesture(&ctx, host.canvas_id()) {
        // Not a press that ⌘/Ctrl (Direct Selection), a held Space (Hand, Zoom), Free Transform or a dialog's pick takes.
        // The momentary tool is the last pass's: a Space that went down in this pass already takes the press. A Space
        // let go in this pass ends the Hand the host still holds from the last one, so the press is the selected tool's
        // and counts as none here (`space_let_go_of_hand`). Another momentary tool let go in this pass leaves it stale the
        // other way: the press then counts as none here, and the Pen's first anchor selects the interrupted path instead
        // (`vector_ui::host::ensure_draft`), so the new path joins it.
        let space_down = keys::held(&ctx).contains(&Key::Space);
        let momentary_in_effect = app.canvas_tools.momentary.held().is_some() && !space_let_go_of_hand(&ctx, app.canvas_tools.momentary.held());
        let draws = !out.press.mods.cmd
            && !momentary_in_effect
            && !space_down
            && app.ui.transform.is_none()
            && crate::dialogs::canvas_input::armed(app).is_none()
            && !crate::analysis::canvas::scale_ruler_on(app, host);
        let pressed = draws && out.press.phase.start().is_some_and(|start| start.button == PointerButton::Primary);
        crate::vector_ui::resume_interrupted(app, pressed);
    }
    let mut tools = std::mem::take(&mut app.canvas_tools);
    let tool = app.ui.tool;
    if tool == Tool::Type {
        shown.type_snap = canvas_snap(&Env::of(ui).view());
    }
    if primary
        && !ToolHost::in_gesture(&ctx, host.canvas_id())
        && (!matches!(tool, Tool::RectMarquee | Tool::EllipseMarquee | Tool::SingleRowMarquee | Tool::SingleColumnMarquee) || app.current_zoom() != 1.0)
    {
        tools.selection.cancel_rectangle_scan();
    }
    // A tool switch ends the other lassos' outlines between presses; a gesture keeps its tool (`ToolHost`).
    if primary && !ToolHost::in_gesture(&ctx, host.canvas_id()) {
        tools.selection.end_outlines_but(tool);
        // A canvas hidden by a tab switch or screen mode change can no longer finish its Lasso outline.
        tools.selection.retain_lasso_canvas(|doc, window| crate::canvas::document_area::canvas_is_shown(app, doc, window));
        if tool != Tool::OutlineFill {
            tools.outline_fill.end_outline();
        }
        tools.outline_fill.retain_canvas(|doc, window| crate::canvas::document_area::canvas_is_shown(app, doc, window));
    }
    // A glide ends once its canvas is off screen, so it does not go on when its tab is shown again.
    retire_hand_glide(app, &mut tools, false);
    let navigation = document_display::navigation(app);
    // A pick a dialog arms on the canvas stands in for the selected tool, so the Hand's Cmd and Alt zoom is not in effect.
    let dialog_picks = app.session.active_index() == Some(host.idx) && crate::dialogs::canvas_input::armed(app).is_some();
    // Shift+Alt+right belongs to the selected Hand's HUD. Alt+primary still lends the Zoom tool,
    // and an actual held Space command still routes independently inside Momentary.
    let hand_hud_press =
        primary && tool == Tool::Hand && out.press.phase.start().is_some_and(|start| color_hud_press(tool, start.button, out.press.mods).is_some());
    let hand_zooms = tool == Tool::Hand && app.ui.transform.is_none() && !dialog_picks && !hand_hud_press;
    tools.momentary.hand_selected(hand_zooms);
    let mut momentary_navigation = navigation;
    if !app.ui.tool_options.zoom_scrubby {
        let mods = pointer::mods(&ctx);
        let held = tools.momentary.held();
        // Use the same held Space and modifiers as ToolHost. ZoomDrag keeps this choice from the pointer press.
        let draws = if keys::held(&ctx).contains(&Key::Space) {
            (mods.cmd || mods.ctrl) && !mods.alt && held != Some(MomentaryCommands::ZoomOut)
        } else {
            // The selected Hand's own zoom, with no key held: Cmd draws the rectangle, Alt steps out on release.
            hand_zooms && held.is_none()
        };
        if draws {
            momentary_navigation.scrubby_zoom = false;
        }
    }
    // With Zoom All Windows a zoom rectangle fills the view, as with Shift. A Zoom held by its own keys keeps fitting.
    let zoom_all = app.ui.tool_options.zoom_all_windows;
    // Another tile's pass shares the set, so the gesture can be on any canvas.
    if !tools.gesture_on.is_some_and(|(_, on)| ToolHost::in_gesture(&ctx, on.canvas_id())) {
        tools.lent_rectangle_fills = zoom_all && hand_zooms && tools.momentary.held().is_none() && !keys::held(&ctx).contains(&Key::Space);
        tools.hand_zooms_all = hand_zooms && pointer::mods(&ctx).shift;
    }
    momentary_navigation.zoom_rectangle_fills = tools.lent_rectangle_fills;
    tools.momentary.set_options(momentary_navigation);
    tools.hand.options = navigation;
    // The selected Zoom tool has its own direction and uses the option even without a held Space.
    tools.zoom.out = !app.ui.tool_options.zoom_in && !crate::spring_tools::holds(app, Tool::Zoom);
    tools.zoom.options = navigation;
    tools.zoom.options.scrubby_zoom = app.ui.tool_options.zoom_scrubby;
    tools.zoom.options.zoom_rectangle_fills = zoom_all && !crate::spring_tools::holds(app, Tool::Zoom);
    // At the minimum, a zoom-out click steps up once and the next one returns. Only the selected tool's clicks do:
    // View > Zoom Out and the held-key zooms keep stopping at the minimum.
    tools.zoom.options.zoom_out_click_toggles_minimum = true;
    let smart = super::snap_ui::smart_guide_color(app);
    // A Zoom tool held by its key (spring-loaded) zooms only its own view: Zoom All Windows is the selected tool's.
    let temporary = crate::spring_tools::holds(app, tool);
    let dragging = tools.gradient.from.is_some();
    // The reposition key as the live state holds it: `app.canvas_tools` was taken for this pass.
    let reposition = app.ui.text_edit.is_none() && tools.momentary.held() == Some(MomentaryCommands::Hand);
    // The drag belongs to the canvas whose host holds its gesture: another tile (drawn first, and also its document's
    // own canvas) would read the press through its own view.
    let in_gesture = primary && ToolHost::in_gesture(&ctx, host.canvas_id());
    let mut consumed_secondary = in_gesture && crate::gradient_ui::tool::secondary_press(app, &mut tools.gradient, &ctx, out, false, reposition);
    if !in_gesture {
        // The left button may have come up first: the press that ended the drag is over once the right one is up too.
        crate::gradient_ui::tool::forget_released_secondary(&mut tools.gradient, &ctx);
    }
    // In any canvas, unlike `in_gesture`: a New Window's Zoom click leads the other views too.
    let in_canvas_gesture = ToolHost::in_gesture(&ctx, host.canvas_id());
    let (mut response, hover_scrolls) = with_rig(app, &ctx, host, &mut tools, primary, shown, |selected, tool_host| {
        let response = tool_host.smart_guide_color(smart).temporary_tool(temporary).run(ui, out, selected);
        (response, selected.autoscrolls_on_hover())
    });
    // The Zoom tool reports a step for a click alone, not for a drag, a scrub or a press held still. The click whose
    // press made this window the active one does no more than that: its step is taken back, here and for the windows
    // that would follow it.
    let activated = out.press.phase.start().is_some_and(|start| tools.activating_press == Some((host, start)));
    if activated && response.zoom_step.take().is_some() {
        response.view = out.view;
    }
    // `out.space` is the view this pass started from, before the drag's turn.
    if let (Some(angle), Some(space)) = (response.rotation, out.space.as_ref()) {
        crate::haptics::on_rotation(app, pointer::mods(&ctx).shift, space.view.rotation, angle);
    }
    // A secondary press in the pass of the primary press that began the drag comes after the host started it.
    if primary && !dragging && !consumed_secondary && tools.gradient.from.is_some() {
        consumed_secondary = crate::gradient_ui::tool::secondary_press(app, &mut tools.gradient, &ctx, out, true, reposition);
    }
    if consumed_secondary && response.context.is_some_and(|request| matches!(request.source, ContextSource::Pointer)) {
        response.context = None;
    }
    // #23923: the scroll bars take the hover, so over them the host scrolls nothing; the tool's outline still wants it.
    // An open popup or modal stops it, as it stops the host's own hover scroll.
    if hover_scrolls && response.scroll.is_none() && tools.momentary.held().is_none() && app.ui.transform.is_none() && !overlay_blocks_hover(&ctx) {
        let (pos, down, focused, dt) = ctx.input(|input| (input.pointer.latest_pos(), input.pointer.any_down(), input.focused, input.stable_dt));
        if let (Some(pos), Some(space), false, true) = (pos, out.space.as_ref(), down, focused)
            // Another layer (a floating bar, a panel) over the bars takes the pointer, so the canvas is not under it.
            && ctx.layer_id_at(pos) == Some(ui.layer_id())
            // Only the part of the shared strip to the right of the readouts is a scroll bar.
            && Env::of(ui).get::<super::document_area::ScrollRow>().0.is_none_or(|row| pos.y < row.top() || row.contains(pos))
        {
            let band = Env::of(ui).tokens.tokens().size.hit.edge;
            response.scroll = scrollbar_hover::step(space.view.rect, covered, band, pos, dt.min(0.05));
        }
    }
    // The autoscroll moves the view the pass ended with; the caller copies the response's view into its own.
    if let (Some(mut scroll), Some(space)) = (response.scroll, out.space.as_ref()) {
        // #13024: Shift accelerates the edge scroll while drawing a new selection.
        if out.press.mods.shift
            && response.gesture == Some(GesturePhase::Update)
            && tools.gesture_pick == GesturePick::Selected
            && out.press.phase.start().is_some_and(|press| press.button == PointerButton::Primary)
            && creating_selection(&tools, tool, out.press.mods)
        {
            scroll *= 2.0;
        }
        let size = app.session.documents().get(host.idx).map(|state| Size::new(f64::from(state.doc.size.width), f64::from(state.doc.size.height)));
        if let Some(size) = size {
            let mut view = response.view.unwrap_or(space.view);
            if document_display::autoscroll_view(&mut view, scroll, size, covered) {
                response.view = Some(view);
            }
        }
        craft::ui::runtime::frame::request_repaint(&ctx);
    }
    match response.gesture {
        Some(GesturePhase::Begin) => {
            tools.gesture_on = app.session.documents().get(host.idx).map(|state| (state.doc.id.0, host));
            tools.inactive_eyedropper_from = if scoped_eyedropper { app.session.active().map(|state| state.doc.id.0) } else { None };
        }
        Some(GesturePhase::Commit | GesturePhase::Cancel) if tools.gesture_on.is_none_or(|(_, owner)| owner == host) => {
            tools.gesture_on = None;
            tools.inactive_eyedropper_from = None;
        }
        _ => {}
    }
    let pressed = in_canvas_gesture || response.gesture.is_some();
    let zoomed_from = out.space.as_ref().filter(|_| pressed).map(|space| {
        if !in_canvas_gesture {
            tools.zoom_origin = None;
        }
        let origin = tools.zoom_origin.get_or_insert_with(|| zoom_all_windows::StepOrigin::press(space));
        // Only a click of the selected tool reports `zoom_step`; the Hand's lent Zoom does not.
        let click = response.zoom_step.is_some() || matches!(out.press.phase, craft::behavior::PressPhase::Release { click: true, .. });
        origin.pass(space, click)
    });
    after_run(app, &mut tools, host, &response, zoomed_from);
    #[cfg(test)]
    if primary {
        tools.last_response = Some(response.clone());
    }
    app.canvas_tools = tools;
    response
}

/// The regions the tool of the canvas `host`'s next pass claims over the canvas controls (`CanvasTool::regions`), for
/// `Canvas::tool_regions`: asked before the canvas shows, from the same pick as the pass (`with_rig`). Tools run in the
/// document's own canvas only (`CanvasHost::primary`), so the other canvases claim nothing.
pub(crate) fn claimed_regions(app: &mut PhotocraftApp, ctx: &egui::Context, host: CanvasHost) -> Vec<ToolRegion> {
    let primary = host.is_primary(app);
    if !primary {
        return Vec::new();
    }
    let mut tools = std::mem::take(&mut app.canvas_tools);
    let regions = with_rig(app, ctx, host, &mut tools, primary, BodyShown::default(), |selected, _| selected.regions());
    app.canvas_tools = tools;
    regions
}

/// Ends a gesture that began on another document than the one the canvas `host` shows now: a document switch while the
/// button is down. Call it at the start of the canvas pass of the active document.
pub(crate) fn end_foreign_gesture(app: &mut PhotocraftApp, ctx: &egui::Context, shown: u64) {
    let Some((started, host)) = app.canvas_tools.gesture_on else { return };
    if app.canvas_tools.inactive_eyedropper_from == Some(shown) && inactive_eyedropper_owns(app, host) {
        return;
    }
    if started != shown {
        app.canvas_tools.gesture_on = None;
        app.canvas_tools.inactive_eyedropper_from = None;
        tool_changed(app, ctx, host);
    }
}

/// A held inactive Eyedropper drag retains its source even after the pointer or modifiers move.
pub(super) fn inactive_eyedropper_owns(app: &PhotocraftApp, host: CanvasHost) -> bool {
    app.ui.tool == Tool::Eyedropper
        && !app.dialog_open()
        && app.canvas_tools.inactive_eyedropper_from.is_some()
        && app.canvas_tools.inactive_eyedropper_from == app.session.active().map(|state| state.doc.id.0)
        && app
            .canvas_tools
            .gesture_on
            .is_some_and(|(doc, owner)| owner == host && app.session.documents().get(host.idx).is_some_and(|state| state.doc.id.0 == doc))
        && ToolHost::in_gesture(app.ctx(), host.canvas_id())
}

/// What the app does with a finished pass of the host: each family takes its gesture's events (the painting family
/// first, so a fed stroke shows in the pass's picture), and a pan or a zoom follows into the other views when
/// Scroll All Windows or Zoom All Windows asks. `zoomed_from` is the zoom a step of the Zoom tool released in the pass
/// started from (`zoom_all_windows::StepOrigin`); `None` when no press ran in it.
pub(crate) fn after_run(app: &mut PhotocraftApp, tools: &mut CanvasTools, host: CanvasHost, response: &ToolHostResponse, zoomed_from: Option<f64>) {
    super::paint_tool::drain(app, &mut tools.paint, host.is_primary(app));
    tools.note_stroke_origin(&app.ctx().clone());
    selection::drain(app, &mut tools.selection, response);
    super::eyedropper_tool::drain(app, &mut tools.eyedropper, response);
    crate::vector_ui::host::drain(app, &mut tools.vector, response);
    // A New Window can own the Type press while the document's primary canvas also draws.
    let type_gesture = app.ui.tool.is_type()
        && tools.gesture_on.is_some_and(|(document, owner)| {
            app.session.active().is_some_and(|state| state.doc.id.0 == document) && ToolHost::in_gesture(app.ctx(), owner.canvas_id())
        });
    crate::type_tool::drain(&mut tools.type_tool, type_gesture);
    crate::gradient_ui::tool::drain(&mut tools.gradient, response);
    crate::analysis::canvas::drain(app, &mut tools.analysis, response);
    crate::artboard_tool::drain(app, &mut tools.artboard, &mut tools.mover, host, response);
    crate::frame_tool::drain(app, &mut tools.frame, response);
    crate::slice_ui::drain(app, &mut tools.slice, response);
    retouch::drain(app, &mut tools.retouch, response);
    outline_fill::drain(app, &mut tools.outline_fill, response);
    crate::perspective_crop_ui::drain(app, &mut tools.perspective, response);
    follow_rotation_gesture(app, tools, response);
    // The other views follow the canvas `host` the pass ran on: the main window's canvas or pane showing one view of
    // the document, or a document window.
    let source = host.window.map_or(Source::Main { idx: host.idx, view: host.view }, Source::Window);
    if let Some(pan) = response.pan {
        scroll_all_windows::follow(app, source, pan);
    }
    // Shift chooses it for the Hand's Ctrl and Alt only: with the Zoom tool it zooms the pressed view alone.
    let zoom_all = app.ui.tool_options.zoom_all_windows || tools.hand_zooms_all;
    zoom_all_windows::follow(app, &mut tools.zoom_before, source, response, zoomed_from, zoom_all);
    // PLAN: the sheet sends `response.ignored_press` under Blur Gallery to the momentary Zoom (p01 §2.2 dialog row); the
    // framework gives a press no way to start a momentary tool, so the press stays ignored.
}

/// Applies an explicit Reset View angle without a gesture rollback journal. Typed angle edits and idle Escape
/// stay local. Floating document windows retain their existing per-document behavior until measured.
pub(crate) fn follow_rotation(app: &mut PhotocraftApp, angle: f64) {
    rotate_windows(app, angle, None);
}

/// Follows live drag angles and restores each secondary view's own angle if that gesture is cancelled.
fn follow_rotation_gesture(app: &mut PhotocraftApp, tools: &mut CanvasTools, response: &ToolHostResponse) {
    if response.cancelled || response.gesture == Some(GesturePhase::Cancel) {
        let before = std::mem::take(&mut tools.rotation_before);
        for (document, view) in app.session.documents().iter().zip(app.ui.views.iter_mut()) {
            if let Some(angle) = before.get(&document.doc.id) {
                view.rotation = *angle;
            }
        }
        return;
    }
    if let Some(angle) = response.rotation {
        rotate_windows(app, angle, Some(&mut tools.rotation_before));
    }
    if response.gesture == Some(GesturePhase::Commit) {
        tools.rotation_before.clear();
    }
}

fn rotate_windows(app: &mut PhotocraftApp, angle: f64, mut before: Option<&mut HashMap<photocraft_doc::DocId, f32>>) {
    if !app.ui.tool_options.rotate_all_windows || !angle.is_finite() {
        return;
    }
    let documents = app.session.documents();
    let Some(active) = app.session.active_index().and_then(|index| documents.get(index)) else { return };
    let floating = &app.ui.document_windows.floating;
    let extra_views = &app.ui.extra_views;
    // `app.ui.views` holds each document's front view (#16893): it rotates while that view is docked.
    let is_floating = |document| floating.iter().any(|(group, _)| group.documents.contains(&extra_views.front(document)));
    if is_floating(active.doc.id) {
        return;
    }
    let angle = craft::behavior::geometry::crop::normalized_angle(angle) as f32;
    for (document, view) in documents.iter().zip(app.ui.views.iter_mut()) {
        if !is_floating(document.doc.id) {
            if document.doc.id != active.doc.id
                && let Some(before) = before.as_deref_mut()
            {
                before.entry(document.doc.id).or_insert(view.rotation);
            }
            view.rotation = angle;
        }
    }
}

/// Ends the gesture of the canvas `host` now, without a commit: the tool or the document changed. Call it before the
/// app replaces the tool, with `app.ui.tool` still the selected tool of the gesture's pass. The host is built with the
/// pass's stand-ins and momentary set, so a gesture the ⌘ Move, an Alt stand-in or a held Hand runs is cancelled on
/// that tool. The one cancel path of the canvas tools.
pub(crate) fn tool_changed(app: &mut PhotocraftApp, ctx: &egui::Context, host: CanvasHost) {
    let mut tools = std::mem::take(&mut app.canvas_tools);
    let id = host.canvas_id();
    let primary = host.is_primary(app);
    let response = with_rig(app, ctx, host, &mut tools, primary, BodyShown::default(), |selected, tool_host| {
        tool_host.cancel(ctx, id, selected, CancelReason::HostChanged)
    });
    follow_rotation_gesture(app, &mut tools, &response);
    zoom_all_windows::end_cancelled(app, &mut tools.zoom_before, &response);
    app.canvas_tools = tools;
}

/// Cancels the gesture that belongs to `doc`, using its original canvas even if the document has closed.
pub(crate) fn cancel_document_gesture(app: &mut PhotocraftApp, ctx: &egui::Context, doc: photocraft_doc::DocId) {
    let Some((_, host)) = app.canvas_tools.gesture_on.filter(|(owner, _)| *owner == doc.0) else { return };
    cancel_canvas_gesture(app, ctx, host);
}

/// Cancels the gesture that runs on the canvas `host`, for a view about to close.
pub(crate) fn cancel_canvas_gesture(app: &mut PhotocraftApp, ctx: &egui::Context, host: CanvasHost) {
    if app.canvas_tools.gesture_on.is_none_or(|(_, on)| on != host) {
        return;
    }
    app.canvas_tools.gesture_on = None;
    app.canvas_tools.inactive_eyedropper_from = None;
    if ToolHost::in_gesture(ctx, host.canvas_id()) {
        tool_changed(app, ctx, host);
    }
}

/// Whether a painting stroke is being drawn with its gesture still running, on any canvas. The stroke's record alone can
/// outlive the gesture: after a tool change in mid-stroke the release goes to the new tool (#27470).
pub(crate) fn stroke_held(app: &PhotocraftApp) -> bool {
    app.canvas_tools.paint.stroke.is_some() && gesture_held(app)
}

/// Whether a tool's gesture is running, on any canvas.
pub(crate) fn gesture_held(app: &PhotocraftApp) -> bool {
    app.canvas_tools.gesture_on.is_some_and(|(_, host)| ToolHost::in_gesture(app.ctx(), host.canvas_id()))
}

/// Whether the active document's own canvas has a gesture running, for the readers with no `Context` at hand.
pub(crate) fn in_gesture(app: &PhotocraftApp) -> bool {
    let Some(idx) = app.session.active_index() else { return false };
    ToolHost::in_gesture(app.ctx(), CanvasHost::primary(app, idx).canvas_id())
}
