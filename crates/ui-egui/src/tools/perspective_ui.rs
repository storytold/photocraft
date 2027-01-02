//! Edit › Perspective Warp on the canvas.
//!
//! **Layout** mode: drag on the image to draw a plane, drag its corners onto the image's perspective lines; a
//! corner dropped near another plane's corner snaps to it, which links the planes along that edge. **Warp** mode:
//! drag corners (linked corners move together) and the image follows; the options bar straightens near-vertical /
//! near-horizontal edges. The framework's `PerspectiveWarp` takes the pointer and keys in the canvas body,
//! `PerspectiveBar` is the options bar, and `PerspectiveSession` holds the planes, the mode and the session's undo
//! steps. ↩ / Commit runs `edit.perspectiveWarp` with the planes. The preview is the layer texture on a grid pushed
//! through the same piecewise-homography map the engine uses.

use std::sync::Arc;

use craft::behavior::kurbo::{Point, Rect as DocRect};
use craft::imaging::ui::transform_preview::{PreviewPixels, PreviewTextures};
use craft::imaging::ui::warp::perspective::{PerspectiveBar, PerspectiveEdit, PerspectiveSession, PerspectiveWarp, Plane, PlaneMode, Straighten};
use craft::imaging::ui::{PreviewMap, PreviewQuality, TransformPreview};
use craft::theme::variant::Tone;
use craft::ui::contract::{Bind, Politeness, Props as _, Show as _};
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus::{FocusRequest, focus_in_run};
use craft::ui::runtime::keys::{Intent, with_canvas_window_intents};
use craft::ui::runtime::measure;
use craft::ui::sections::DialogRole;
use photocraft_algo::perspective::{PerspectiveMap, Plane as AlgoPlane, Straighten as AlgoStraighten};
use photocraft_doc::{DocId, Document, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

/// Dialog preference key remembering that the user closed the Warp step hint.
const WARP_HINT_PREF: &str = "perspectiveWarp.warpHint";
/// Minimum inner canvas width and height needed to display the on-canvas step hint without pushing the card or its
/// Dismiss button outside the canvas.
const MIN_HINT_WIDTH: f32 = 200.0;
const MIN_HINT_HEIGHT: f32 = 120.0;

/// The three on-canvas step hints shown one at a time during Perspective Warp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HintKind {
    /// Step 1 of 2: session opened in Layout with no planes yet.
    LayoutStart,
    /// Still in Layout with at least one plane drawn and before visiting Warp.
    LayoutReady,
    /// Step 2 of 2: Warp mode entered.
    WarpStart,
}

impl HintKind {
    fn copy(self) -> (&'static str, &'static str) {
        match self {
            HintKind::LayoutStart => {
                (tl!("Step 1 of 2: Define Planes"), tl!("Drag on the image to draw planes along its surfaces. Snap plane edges together to form corners."))
            }
            HintKind::LayoutReady => (tl!("Ready to Warp"), tl!("Draw more planes if needed, then select Warp in the options bar to adjust the perspective.")),
            HintKind::WarpStart => (
                tl!("Step 2 of 2: Adjust Perspective"),
                tl!("Drag the corner pins to reshape the perspective, or use the straighten buttons in the options bar."),
            ),
        }
    }

    fn salt(self) -> &'static str {
        match self {
            HintKind::LayoutStart => "layout-start",
            HintKind::LayoutReady => "layout-ready",
            HintKind::WarpStart => "warp-start",
        }
    }
}

fn status_for_mode(mode: PlaneMode) -> &'static str {
    match mode {
        PlaneMode::Layout => tl!("Perspective Warp: draw planes along the image's perspective, then switch to Warp"),
        PlaneMode::Warp => tl!("Perspective Warp: drag the pins to adjust the perspective, then press Enter to commit"),
        _ => tl!("Perspective Warp: draw planes along the image's perspective, then switch to Warp"),
    }
}

fn point(v: [f64; 2]) -> Point {
    Point::new(v[0], v[1])
}

fn xy(p: Point) -> [f64; 2] {
    [p.x, p.y]
}

/// The engine's planes for the framework's: `source` is `src`, `target` is `dst`, corners clockwise from the top left
/// in both.
fn to_algo(planes: &[Plane]) -> Vec<AlgoPlane> {
    planes.iter().map(|p| AlgoPlane { src: p.source.map(xy), dst: p.target.map(xy) }).collect()
}

fn from_algo(planes: &[AlgoPlane]) -> Vec<Plane> {
    planes.iter().map(|p| Plane::new(p.src.map(point), p.dst.map(point))).collect()
}

/// The framework's straightening for the engine's: the engine's `Auto` is Both.
fn straighten_of(how: AlgoStraighten) -> Straighten {
    match how {
        AlgoStraighten::Horizontal => Straighten::Horizontal,
        AlgoStraighten::Vertical => Straighten::Vertical,
        AlgoStraighten::Auto => Straighten::Both,
    }
}

/// An open Perspective Warp.
pub struct PerspSession {
    /// Names the session's textures.
    pub key: u64,
    /// Document this session belongs to (#5115).
    pub document: DocId,
    /// The layer being warped.
    pub layer: LayerId,
    /// Command to commit with (`edit.perspectiveWarp` or `layer.smartObjects.perspectiveWarp`).
    command: String,
    /// The document without the layer: what the canvas shows under the preview.
    pub preview_doc: Arc<Document>,
    /// The layer's opacity times its fill.
    opacity: f32,
    /// The layer's content bounds: the preview's source frame.
    bounds: Rect,
    /// The options bar's control that had the focus when the bar was last drawn. A hidden bar isn't drawn, so compare it
    /// with the focus of now.
    bar_focus: Option<egui::Id>,
    /// The planes, the mode and the undo steps.
    pub warp: PerspectiveSession,
    textures: PreviewTextures,
    /// Mode last written to the status bar, so any switch (bar, control, keyboard, undo) updates it.
    last_status_mode: PlaneMode,
    /// Whether the session has entered Warp mode at least once.
    visited_warp: bool,
    /// Per-session dismissal flags for the three hints.
    dismissed_layout_start: bool,
    dismissed_layout_ready: bool,
    dismissed_warp_start: bool,
    /// True for one pass after a hint closes so `PerspectiveWarp` takes keyboard focus back.
    refocus_warp: bool,
}

impl PerspSession {
    /// The session's state for `ui.inspect` and the control channel.
    pub fn describe(&self) -> Value {
        let mode = if self.warp.mode() == PlaneMode::Warp { "warp" } else { "layout" };
        json!({"document": self.document.0, "layer": self.layer.0, "mode": mode, "planes": to_algo(self.warp.planes())})
    }
}

fn doc_rect(b: Rect) -> DocRect {
    DocRect::new(f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1))
}

/// Keeps the status bar line and `visited_warp` in sync with the session's current mode.
fn sync_mode_status(app: &mut PhotocraftApp) {
    let Some(s) = app.distort.perspective.as_mut() else { return };
    let mode = s.warp.mode();
    if mode == PlaneMode::Warp {
        s.visited_warp = true;
    }
    if mode != s.last_status_mode {
        s.last_status_mode = mode;
        app.ui.status = status_for_mode(mode).into();
        app.ui.status_error = false;
    }
}

/// Which on-canvas hint, if any, should be shown right now.
fn active_hint(app: &PhotocraftApp) -> Option<HintKind> {
    let s = app.distort.perspective.as_ref()?;
    match s.warp.mode() {
        PlaneMode::Layout => {
            if s.warp.planes().is_empty() {
                (!s.dismissed_layout_start).then_some(HintKind::LayoutStart)
            } else {
                (!s.visited_warp && !s.dismissed_layout_ready).then_some(HintKind::LayoutReady)
            }
        }
        PlaneMode::Warp => (!s.dismissed_warp_start && !crate::dialogs::alerts::dismissed(app, WARP_HINT_PREF)).then_some(HintKind::WarpStart),
        _ => None,
    }
}

/// Starts Perspective Warp on the active layer.
pub fn begin(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &str) -> Result<(), String> {
    if let Some(why) = app.session.disabled_reason(command) {
        return Err(why);
    }
    if app.ui.transform.is_some() {
        return Err("finish Free Transform first".into());
    }
    let (layer, surface, _) = crate::distort_ui::active_pixels(app)?;
    let st = app.session.active().ok_or("no document")?;
    let l = st.doc.layer(layer).ok_or("no layer")?;
    let bounds = surface.content_bounds();
    if bounds.is_empty() {
        return Err("Could not use Perspective Warp: the layer is empty".into());
    }
    let opacity = l.opacity * l.fill_opacity;
    let preview_doc = crate::distort_ui::without_layer(&st.doc, layer);
    let image = crate::distort_ui::surface_image(&surface, bounds, 2048);
    let document = st.doc.id;
    let key = app.ui.alloc_id();
    let textures = PreviewTextures::new(&mut app.texture_serials, format!("persp-{key}"), PreviewPixels::new(image, [1.0, 1.0]));
    app.distort.perspective = Some(PerspSession {
        key,
        document,
        layer,
        command: command.to_string(),
        preview_doc,
        opacity,
        bounds,
        bar_focus: None,
        warp: PerspectiveSession::new(doc_rect(bounds)),
        textures,
        last_status_mode: PlaneMode::Layout,
        visited_warp: false,
        dismissed_layout_start: false,
        dismissed_layout_ready: false,
        dismissed_warp_start: false,
        refocus_warp: false,
    });
    app.ui.status = status_for_mode(PlaneMode::Layout).into();
    app.ui.status_error = false;
    Ok(())
}

fn clear_mode_status(app: &mut PhotocraftApp) {
    if !app.ui.status_error && (app.ui.status == status_for_mode(PlaneMode::Layout) || app.ui.status == status_for_mode(PlaneMode::Warp)) {
        app.ui.status.clear();
    }
}

/// Drops an open Perspective Warp session and clears its mode status line.
pub(crate) fn cancel(app: &mut PhotocraftApp) {
    if app.distort.perspective.take().is_some() {
        clear_mode_status(app);
    }
}

/// Commits the session: one `edit.perspectiveWarp` step. No planes, or planes that all map onto themselves, run no
/// command.
pub fn commit(app: &mut PhotocraftApp) {
    let _ = try_commit(app);
}

fn try_commit(app: &mut PhotocraftApp) -> Result<(), String> {
    let Some(s) = app.distort.perspective.take() else { return Ok(()) };
    if let Some(planes) = s.warp.result()
        && let Err(error) = app.run(&s.command, json!({"planes": to_algo(planes), "layer": s.layer.0}))
    {
        app.distort.perspective = Some(s);
        return Err(error);
    }
    clear_mode_status(app);
    Ok(())
}

struct ApplyWarp {
    key: u64,
    revision: u64,
    tool: Option<Tool>,
}

/// Whether an open Perspective Warp keeps the tool letter `letter` for itself: L, W and H switch no tool and ask
/// nothing while it is open, whichever tool holds them.
pub(crate) fn keeps_letter(app: &PhotocraftApp, letter: char) -> bool {
    app.distort.perspective.is_some() && is_warp_letter(letter)
}

/// Whether `letter` is one of the tool letters (L, W, H) an open Perspective Warp keeps.
pub(crate) fn is_warp_letter(letter: char) -> bool {
    matches!(letter.to_ascii_uppercase(), 'L' | 'W' | 'H')
}

/// A tool key waits for the answer. An unclaimed arrow asks without picking a tool.
pub(crate) fn ask(app: &mut PhotocraftApp, tool: Option<Tool>) -> bool {
    let Some(s) = app.distort.perspective.as_ref() else { return false };
    let Some(st) = app.session.active().filter(|st| st.doc.id == s.document) else { return true };
    if !app.dialog_open() && !s.warp.dragging() {
        let prompt = StandardPrompt::custom(tl!("Apply the Perspective Warp?").to_owned())
            .title(tl!("PhotoCraft").to_owned())
            .button(PromptChoice::Proceed, tl!("Apply").to_owned())
            .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
            .button(PromptChoice::Alternate, tl!("Don't Apply").to_owned())
            .alternate_role(DialogRole::Other)
            .preserve_button_order(true)
            .tag(ApplyWarp { key: s.key, revision: st.revision, tool });
        let _ = crate::dialogs::alerts::open_prompt(app, prompt);
    }
    true
}

pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ApplyWarp { key, revision, tool }) = answer.take_tag::<ApplyWarp>() else { return false };
    if answer.choice == PromptChoice::Cancel {
        return true;
    }
    if !app
        .distort
        .perspective
        .as_ref()
        .is_some_and(|s| s.key == key && app.session.active().is_some_and(|st| st.doc.id == s.document && st.revision == revision))
    {
        crate::dialogs::alerts::report_error(app, tl!("The Perspective Warp or its document has changed."));
        return true;
    }
    if answer.choice == PromptChoice::Proceed {
        if let Err(error) = try_commit(app) {
            crate::dialogs::alerts::report_error(app, error);
            return true;
        }
    } else {
        cancel(app);
    }
    if let Some(tool) = tool {
        crate::tool_memory::select(app, tool);
    }
    true
}

/// Control channel: `edit.perspectiveWarp {"ui": {...}}` while the mode is active.
pub fn control(app: &mut PhotocraftApp, ui: &Value) -> Result<Value, String> {
    if ui.get("commit").and_then(Value::as_bool) == Some(true) {
        try_commit(app)?;
        return Ok(json!({"committed": true}));
    }
    if ui.get("cancel").and_then(Value::as_bool) == Some(true) {
        cancel(app);
        return Ok(json!({"cancelled": true}));
    }
    let s = app.distort.perspective.as_mut().ok_or(tl!("Perspective Warp is not active"))?;
    if let Some(m) = ui.get("mode").and_then(Value::as_str) {
        s.warp.apply(PerspectiveEdit::Mode(if m == "warp" { PlaneMode::Warp } else { PlaneMode::Layout }));
    }
    if let Some(p) = ui.get("planes") {
        let planes: Vec<AlgoPlane> = serde_json::from_value(p.clone()).map_err(|e| format!("bad planes: {e}"))?;
        // The session ends a corner drag it holds indices of (#952).
        s.warp.replace(from_algo(&planes));
    }
    if let Some(st) = ui.get("straighten").and_then(Value::as_str) {
        let how = AlgoStraighten::parse(st).ok_or("straighten: horizontal|vertical|auto")?;
        s.warp.apply(PerspectiveEdit::Straighten(straighten_of(how)));
    }
    let described = s.describe();
    sync_mode_status(app);
    Ok(described)
}

/// Returns keyboard focus to the Perspective Warp overlay (when planes exist) or the active canvas after a hint closes.
fn return_canvas_focus(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let has_planes = app.distort.perspective.as_ref().is_some_and(|s| !s.warp.planes().is_empty());
    if has_planes {
        if let Some(s) = app.distort.perspective.as_mut() {
            s.refocus_warp = true;
        }
        ctx.request_repaint();
    } else if let Some(idx) = app.session.active_index() {
        let id = crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id();
        ctx.memory_mut(|m| m.request_focus(id));
    }
}

/// Shows the active on-canvas step hint in a foreground area over `at` so clicks and drags on the box do not reach
/// pins underneath while drags beside it remain unobstructed. Suppresses the card when the canvas is too narrow or
/// short to contain it and its Dismiss button.
fn show_hint(app: &mut PhotocraftApp, ui: &mut egui::Ui, at: egui::Rect) {
    let Some(hint) = active_hint(app) else { return };
    let Some(key) = app.distort.perspective.as_ref().map(|s| s.key) else { return };
    let inset = {
        let env = Env::of(ui);
        env.tokens.tokens().space.pad.regular
    };
    let available_w = at.width() - 2.0 * inset;
    let available_h = at.height() - 2.0 * inset;
    if available_w < MIN_HINT_WIDTH || available_h < MIN_HINT_HEIGHT {
        return;
    }
    let (title, body) = hint.copy();
    let origin = at.min + egui::vec2(inset, inset);
    let mut dismissed = false;
    egui::Area::new(egui::Id::unique(("perspective-warp-hint", key))).order(egui::Order::Foreground).fixed_pos(origin).constrain_to(at).show(ui.ctx(), |ui| {
        ui.set_max_width(available_w);
        ui.set_max_height(available_h);
        egui::ScrollArea::vertical().id_salt(("perspective-warp-hint-scroll", key)).max_height(available_h).auto_shrink([true, true]).show(ui, |ui| {
            let out =
                Notice::new(Tone::Info, body).title(title).layout(NoticeLayout::Card).dismiss().announce(Politeness::Polite).id_salt(hint.salt()).show(ui);
            dismissed = out.dismissed;
        });
    });
    if dismissed {
        if let Some(s) = app.distort.perspective.as_mut() {
            match hint {
                HintKind::LayoutStart => s.dismissed_layout_start = true,
                HintKind::LayoutReady => s.dismissed_layout_ready = true,
                HintKind::WarpStart => s.dismissed_warp_start = true,
            }
        }
        if hint == HintKind::WarpStart {
            crate::dialogs::alerts::remember_skip(app, WARP_HINT_PREF);
        }
        return_canvas_focus(app, ui.ctx());
    }
}

/// The warped pixels and the planes, in the canvas body at `at`. Each pass applies only the edits its own pointer and
/// key input produced, so a second pass in one frame applies nothing the first did; Enter commits and Escape with no
/// drag cancels.
pub fn canvas(app: &mut PhotocraftApp, ui: &mut egui::Ui, at: egui::Rect, primary: bool) {
    let Some(size) = app.session.active().map(|st| [st.doc.size.width, st.doc.size.height]) else { return };
    sync_mode_status(app);
    let Some(s) = app.distort.perspective.as_ref() else { return };
    // Layout leaves the picture where it is; Warp pushes it through the engine's map of the planes.
    let algo = to_algo(s.warp.planes());
    let map = (s.warp.mode() == PlaneMode::Warp).then(|| PerspectiveMap::new(&algo)).flatten();
    let through = |p: Point| match &map {
        Some(m) => {
            let (x, y) = m.map(p.x, p.y);
            Point::new(x, y)
        }
        None => p,
    };
    TransformPreview::new("Moving layer", &s.textures)
        .map(PreviewMap::function(doc_rect(s.bounds), PreviewQuality::PLANE_CELLS, &through))
        .opacity(s.opacity)
        .clip(size)
        .show_at(ui, at);
    let mut warp = PerspectiveWarp::new("Planes", Bind::given(s.warp.planes().to_vec()), s.warp.mode(), s.warp.generation());
    if primary && s.refocus_warp && !s.warp.planes().is_empty() {
        warp = warp.request_focus(FocusRequest::Take);
    }
    let output = warp.show_at(ui, at);
    if primary
        && !measure::active(ui.ctx())
        && let Some(s) = app.distort.perspective.as_mut()
    {
        s.refocus_warp = false;
    }
    if let Some(s) = app.distort.perspective.as_mut() {
        for edit in output.edits() {
            s.warp.apply(edit);
        }
    }
    let (enter, escape) = keys_without_a_corner(app, ui.ctx());
    if output.apply || enter {
        commit(app);
        return;
    }
    if output.discard || escape {
        cancel(app);
        return;
    }
    if output.planes.events.is_empty() && arrow_without_corner(ui.ctx()) {
        ask(app, None);
    }
    sync_mode_status(app);
    if primary {
        show_hint(app, ui, at);
    }
}

/// A focused corner gets first refusal through the warp overlay's nudge edit.
fn arrow_without_corner(ctx: &egui::Context) -> bool {
    use craft::ui::runtime::{focus, keys};
    use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp};
    if egui::Popup::is_any_open(ctx) || focus::keyboard_in_menu(ctx) || (focus::focused_rec(ctx).is_some() && !focus::document_focused(ctx)) {
        return false;
    }
    keys::pass_events(ctx).iter().any(|(_, e)| {
        matches!(e, egui::Event::Key { key: ArrowLeft | ArrowRight | ArrowUp | ArrowDown, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none())
    })
}

/// This pass's Enter and Escape that reach no corner: the planes hear them only while one of their corners has the focus,
/// which none has right after opening or after a plane was drawn (#31072). A dialog, a menu, an open list or a field keeps
/// its keys, a focused control its Enter, the options bar both, and Escape during a drag ends the drag alone.
fn keys_without_a_corner(app: &PhotocraftApp, ctx: &egui::Context) -> (bool, bool) {
    let popup_open = ctx.any_popup_open() || !craft::ui::runtime::overlay::open_popups(ctx).is_empty();
    if popup_open || app.dialog_open() || app.ui.palette.open || app.ui.canvas_tool_menu.is_some() || ctx.input(|i| i.pointer.any_down()) {
        return (false, false);
    }
    // The direction is for arrows only.
    let enter = with_canvas_window_intents(ctx, false, |intents| intents.take(Intent::Submit));
    let bar_focus = app.distort.perspective.as_ref().and_then(|session| session.bar_focus);
    let in_bar = bar_focus.is_some() && bar_focus == ctx.memory(|m| m.focused());
    (enter, !in_bar && crate::window_keys::take_escape(ctx))
}

/// What the options bar shows of the open session: the mode and the plane count. A plane drawn on the canvas changes
/// them without a command, so the options bar's content version holds them.
pub(crate) fn bar_key(app: &PhotocraftApp) -> Option<(PlaneMode, usize)> {
    app.distort.perspective.as_ref().map(|s| (s.warp.mode(), s.warp.planes().len()))
}

/// The options bar: the Layout and Warp tabs, the plane count and Remove Planes or the straighten buttons, commit and
/// cancel.
pub fn options_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(s) = app.distort.perspective.as_mut() else { return };
    let ctx = ui.ctx().clone();
    let (output, focused) = focus_in_run(&ctx, || PerspectiveBar::new(&s.warp).show(ui));
    s.bar_focus = focused.and_then(|_| ctx.memory(|m| m.focused()));
    for edit in output.edits {
        s.warp.apply(edit);
    }
    if output.apply {
        commit(app);
    } else if output.discard {
        cancel(app);
    } else {
        sync_mode_status(app);
    }
}

#[cfg(test)]
#[path = "../perspective_warp_enter_escape_tests.rs"]
mod enter_escape_tests;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn perspective_app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.execute("file.new", json!({"width": 200, "height": 120, "depth": 8})).unwrap();
        app.session.execute("layer.new.layer", json!({})).unwrap();
        app.session
            .edit("paint", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 190, 110), &[0.2, 0.6, 0.9, 1.0]);
                Ok(())
            })
            .unwrap();
        app.sync_views();
        let ctx = app.ctx().clone();
        crate::distort_ui::menu(&mut app, &ctx, "edit.perspectiveWarp", &json!({})).unwrap().unwrap();
        app
    }

    fn past_len(app: &PhotocraftApp) -> usize {
        app.session.active().unwrap().history.past_len()
    }

    const TWO_PLANES: fn() -> Value = || {
        let left = json!([[20.0, 20.0], [100.0, 20.0], [100.0, 100.0], [20.0, 100.0]]);
        let right = json!([[100.0, 20.0], [180.0, 20.0], [180.0, 100.0], [100.0, 100.0]]);
        json!([{"src": left, "dst": left}, {"src": right, "dst": right}])
    };

    #[test]
    fn linked_planes_warp_together_and_commit_in_clockwise_order() {
        let mut app = perspective_app();
        control(&mut app, &json!({"planes": TWO_PLANES()})).unwrap();
        control(&mut app, &json!({"mode": "warp"})).unwrap();
        let s = app.distort.perspective.as_ref().unwrap();
        assert_eq!(s.warp.mode(), PlaneMode::Warp);
        // Dragging the shared top corner moves both planes: the session edit the canvas's corner drag reports.
        let before = s.warp.planes().to_vec();
        let mut after = before.clone();
        after[0].target[1] = Point::new(100.0, 5.0);
        after[1].target[0] = Point::new(100.0, 5.0);
        let s = app.distort.perspective.as_mut().unwrap();
        s.warp.apply(PerspectiveEdit::replace(&before, after, "Move Corner"));
        let planes = s.describe()["planes"].clone();
        assert_eq!(planes[0]["dst"][1], json!([100.0, 5.0]));
        assert_eq!(planes[1]["dst"][0], json!([100.0, 5.0]));
        assert_eq!(planes[0]["src"][1], json!([100.0, 20.0]), "warp mode keeps the layout");
        assert_eq!(planes[1]["src"][3], json!([100.0, 100.0]), "corners run clockwise from the top left");
        let past = past_len(&app);
        commit(&mut app);
        assert!(app.distort.perspective.is_none());
        assert_eq!(past_len(&app), past + 1);
    }

    #[test]
    fn planes_that_map_onto_themselves_commit_nothing() {
        let mut app = perspective_app();
        control(&mut app, &json!({"planes": TWO_PLANES()})).unwrap();
        let past = past_len(&app);
        commit(&mut app);
        assert!(app.distort.perspective.is_none());
        assert_eq!(past_len(&app), past);
    }
}

#[cfg(test)]
#[path = "../perspective_warp_apply_prompt_tests.rs"]
mod perspective_warp_apply_prompt_tests;
