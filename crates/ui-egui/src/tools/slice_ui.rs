//! Slice tool and Slice Select tool (Crop group, C): the family tool over the framework's `SliceTool`,
//! the slice overlay, both tools' options bars and the Slice Options and Divide Slice dialogs. Every
//! change is an engine command (`slice.new`, `slice.set`, `slice.promote`, `slice.divide`,
//! `slice.delete`); this module only turns the framework's slice events into them.

use craft::behavior::geometry::Constraint;
use craft::behavior::kurbo::{Point, Rect as DocRect};
use craft::behavior::{CancelReason, Cursor, EditEvent, PointerButton, Wheel};
use craft::draw::ui::slice::{
    DivideBy, DivideSlices, DivideSlicesDialog, SliceBackground, SliceBar, SliceCommand, SliceDimensions, SliceEvent, SliceItem, SliceKind, SliceMode,
    SliceOptions, SliceOptionsDialog, SliceOrigin as ItemOrigin, SliceOverlay, SliceRefusal, SliceRules, SliceTool, SliceToolSettings,
};
use craft::keymap::Mods;
use craft::theme::Srgba;
use craft::ui::canvas::{CanvasTool, ToolAccess, ToolAction, ToolClaims, ToolContext, ToolHostResponse, ToolKey, ToolPath, ToolPointer, ToolRegion};
use craft::ui::contract::Show as _;
use craft::ui::dialog::{DialogId, DialogResult, StackDialog as _};
use craft::ui::primitives::Draw;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use craft::ui::runtime::env::Env;
use photocraft_doc::SliceOrigin;
use photocraft_doc::slices::{self, ResolvedSlice};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::cursor_policy::{slice_knife_layer_locked, slice_tool_cursor};
use crate::canvas::document_display::CanvasHost;
use crate::canvas::tools::{FamilyTool, ToolScope};
use crate::state::Tool;

/// Slice tool state (serde: readable through the control channel; only the selection and Hide Auto
/// Slices are saved).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SliceUi {
    /// The selected slice's display number (Slice Select tool); with several selected, the first picked.
    pub selected: Option<usize>,
    /// The other selected slices' display numbers, in the order Shift+click added them.
    pub also_selected: Vec<usize>,
    /// Slice Select options bar › Hide Auto Slices.
    pub hide_auto: bool,
    /// The slice a Move or Resize gesture is dragging, with its proposed rectangle: the overlay paints
    /// the items it is given, so the gesture's value is fed back until it ends.
    #[serde(skip)]
    pub preview: Option<(usize, DocRect)>,
    /// The open Slice Options dialog, the slice it is for and the options it opened with.
    #[serde(skip)]
    pub options: Option<(DialogId, SliceTarget, SliceOptions)>,
    /// Slice Options opened for several stored slices: their ids and the options the dialog opened with, so OK
    /// changes only the fields that were edited.
    #[serde(skip)]
    pub options_many: Option<(Vec<u32>, SliceOptions)>,
    /// The open Divide Slice dialog and the slice it is for.
    #[serde(skip)]
    pub divide: Option<(DialogId, SliceTarget)>,
    /// The Slice tool's gesture as the pointer made it, from its press until [`drain`] takes its release.
    #[serde(skip)]
    pub pointer: Option<SlicePointer>,
}

/// The Slice tool's own gesture in document pixels before snapping. The shared tool snaps every point, so that the
/// slice it draws lands on a guide or another slice's edge; whether the gesture was a click, and which slice the click
/// is on, is the pointer's own business (#26602), until the shared tool keeps the unsnapped points itself
/// (storytold/craft-libs#12236).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlicePointer {
    /// Where the button went down.
    press: [f64; 2],
    /// Whether the pointer went past the click slop since.
    moved: bool,
    /// Where the button came up, and the press count of the click run (2 for a double click).
    release: Option<([f64; 2], u32)>,
}

/// How far a press may drift and still be a click, in document pixels: the shared Slice tool's own slop.
const CLICK_SLOP: f64 = 2.0;

impl SlicePointer {
    /// Follows the pointer to `at`, on whole pixels as the drawn slice is.
    fn follow(&mut self, at: [f64; 2]) {
        let far = |axis: usize| (at[axis].round() - self.press[axis].round()).abs() > CLICK_SLOP;
        self.moved |= far(0) || far(1);
    }
}

/// What a dialog's command addresses: a stored slice by id, or an auto slice by its number (the
/// engine promotes it inside the same step).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SliceTarget {
    /// A stored (user or layer) slice's id.
    Stored(u32),
    /// An auto slice's display number.
    Auto(usize),
}

impl SliceTarget {
    /// The engine params that address the slice.
    fn params(self) -> Value {
        match self {
            SliceTarget::Stored(id) => json!({"slice": id}),
            SliceTarget::Auto(n) => json!({"number": n}),
        }
    }
}

/// The rules of the tool and the overlay: the reference application's, where Shift+click adds a slice to the
/// selection or removes it.
fn rules() -> SliceRules {
    let mut rules = SliceRules::PHOTOSHOP;
    rules.multi_select = true;
    rules
}

/// The selected slices' display numbers, the first picked first.
pub(crate) fn selected_numbers(app: &PhotocraftApp) -> Vec<usize> {
    app.ui.slices.selected.into_iter().chain(app.ui.slices.also_selected.iter().copied()).collect()
}

/// The Slice Select selection for `ui.inspect`: the selected slices' display numbers, the first picked first.
pub(crate) fn inspect(app: &PhotocraftApp) -> Value {
    json!({"selected": selected_numbers(app), "hideAuto": app.ui.slices.hide_auto})
}

fn clear_selection(app: &mut PhotocraftApp) {
    app.ui.slices.selected = None;
    app.ui.slices.also_selected.clear();
}

/// A pick: a plain click selects `number` alone (`None`: nothing); a Shift+click (`add`) adds it to the selection, or
/// removes it when it is selected.
fn select(app: &mut PhotocraftApp, number: Option<usize>, add: bool) {
    let s = &mut app.ui.slices;
    match number.filter(|_| add) {
        None => {
            s.selected = number;
            s.also_selected.clear();
        }
        Some(n) if s.selected == Some(n) => s.selected = if s.also_selected.is_empty() { None } else { Some(s.also_selected.remove(0)) },
        Some(n) if s.also_selected.contains(&n) => s.also_selected.retain(|&m| m != n),
        Some(n) if s.selected.is_none() => s.selected = Some(n),
        Some(n) => s.also_selected.push(n),
    }
}

/// The selected stored slices' ids, each once (two pieces of one covered slice are one slice), the first picked first.
/// With `all`, empty unless every selected slice is stored.
fn selected_stored(app: &PhotocraftApp, all: bool) -> Vec<u32> {
    let Some(st) = app.session.active() else { return Vec::new() };
    let resolved = slices::resolve(&st.doc);
    let mut ids = Vec::new();
    for n in selected_numbers(app) {
        match resolved.iter().find(|r| r.number == n).and_then(|r| r.id) {
            Some(id) if !ids.contains(&id) => ids.push(id),
            Some(_) => {}
            None if all => return Vec::new(),
            None => {}
        }
    }
    ids
}

/// Selects the stored slices `ids` again after a change renumbered the slices, the first one first.
fn reselect(app: &mut PhotocraftApp, ids: &[u32]) {
    let numbers: Vec<usize> = ids.iter().filter_map(|&id| number_of(app, id)).collect();
    app.ui.slices.selected = numbers.first().copied();
    app.ui.slices.also_selected = numbers.into_iter().skip(1).collect();
}

fn is_slice_tool(t: Tool) -> bool {
    matches!(t, Tool::Slice | Tool::SliceSelect)
}

fn to_doc_rect(r: photocraft_geom::Rect) -> DocRect {
    DocRect::new(f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1))
}

fn origin_of(origin: SliceOrigin) -> ItemOrigin {
    match origin {
        SliceOrigin::User => ItemOrigin::User,
        SliceOrigin::Auto => ItemOrigin::Auto,
        SliceOrigin::Layer => ItemOrigin::Layer,
    }
}

/// The resolved slices of the active document, with the dragged slice at its proposed rectangle.
fn items(app: &PhotocraftApp) -> Vec<SliceItem> {
    let Some(st) = app.session.active() else { return Vec::new() };
    items_of(&st.doc, app.ui.slices.preview)
}

/// The resolved slices of `doc`, with the slice of `preview` at its proposed rectangle.
fn items_of(doc: &photocraft_doc::Document, preview: Option<(usize, DocRect)>) -> Vec<SliceItem> {
    slices::resolve(doc)
        .iter()
        .map(|r| {
            let rect = match preview {
                Some((n, rect)) if n == r.number => rect,
                _ => to_doc_rect(r.rect),
            };
            SliceItem::new(r.number, r.id, rect, origin_of(r.origin))
        })
        .collect()
}

/// The Style, Width and Height of the options bar as the marquee's constraint, with Hide Auto Slices.
fn settings(app: &PhotocraftApp) -> SliceToolSettings {
    let o = &app.ui.tool_options;
    let (w, h) = (f64::from(o.slice_width), f64::from(o.slice_height));
    let style = match o.slice_style.as_str() {
        "fixedRatio" => Constraint::Ratio(w, h),
        "fixedSize" => Constraint::Size(w, h),
        _ => Constraint::Free,
    };
    let mut s = SliceToolSettings::new(style);
    s.hide_auto = app.ui.slices.hide_auto;
    s
}

/// Writes the bar's settings back to the stored keys (`tool_options.slice_*`, `slices.hide_auto`).
fn store(app: &mut PhotocraftApp, s: SliceToolSettings) {
    let o = &mut app.ui.tool_options;
    match s.style {
        Constraint::Ratio(w, h) => (o.slice_style, o.slice_width, o.slice_height) = ("fixedRatio".into(), w as f32, h as f32),
        Constraint::Size(w, h) => (o.slice_style, o.slice_width, o.slice_height) = ("fixedSize".into(), w as f32, h as f32),
        _ => o.slice_style = "normal".into(),
    }
    app.ui.slices.hide_auto = s.hide_auto;
}

/// The slice colour from Preferences › Guides, Grid & Slices.
pub fn slice_color(app: &PhotocraftApp) -> Srgba {
    let preview = crate::prefs_ui::overlay_preview(app);
    let settings = preview.as_ref().unwrap_or(&app.session.prefs().guides_grid_and_slices);
    outline_color(&settings.slice_color)
}

fn outline_color(color: &str) -> Srgba {
    hex(color, Srgba::rgb(f32::from(0x4a_u8) / 255.0, f32::from(0x84_u8) / 255.0, 1.0))
}

/// The inverse of a slice colour, (255-r, 255-g, 255-b); the selected user slice's frame is drawn in it.
fn inverse(c: Srgba) -> Srgba {
    Srgba::rgb(1.0 - c.r, 1.0 - c.g, 1.0 - c.b)
}

fn hex(s: &str, fallback: Srgba) -> Srgba {
    let s = s.trim_start_matches('#');
    let b = |i: usize| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).map(|v| f32::from(v) / 255.0);
    match (s.len(), b(0), b(2), b(4)) {
        (6, Some(r), Some(g), Some(bl)) => Srgba::rgb(r, g, bl),
        _ => fallback,
    }
}

// ---------- the tool ----------

/// The framework's `SliceTool` for this pass, with the app's snapshot set on it, under the app's pointer
/// ([`SlicePass`]) and arrow keys.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut SliceTool, host: CanvasHost) -> FamilyTool<'a> {
    let knife = scope.with_app(|app| {
        let mode = if app.ui.tool == Tool::SliceSelect { SliceMode::Select } else { SliceMode::Slice };
        let locked = app.session.file_menu.slices_locked;
        state
            .mode(mode)
            .items(&items(app))
            .selected(app.ui.slices.selected)
            .locked(locked)
            .settings(settings(app))
            .rules(rules())
            .color(Some(slice_color(app)));
        mode == SliceMode::Slice && !locked && !slice_knife_layer_locked(app)
    });
    Box::new(SlicePass { inner: state, knife, scope, host })
}

/// The pixels an arrow key moves the selected slice, and with Shift held.
const NUDGE: f64 = 1.0;
const NUDGE_FAR: f64 = 10.0;

const ARROWS: [egui::Key; 4] = [egui::Key::ArrowLeft, egui::Key::ArrowRight, egui::Key::ArrowUp, egui::Key::ArrowDown];

#[derive(Clone, Copy, Default)]
struct Arrow {
    down: bool,
    /// The framework's name for the physical key that put it down, when the platform reports one.
    physical: Option<craft::keymap::Key>,
    /// Pressed in the pass, and only while already down.
    repeated: bool,
}

/// The arrow keys of one window after a pass, in the order of [`ARROWS`].
#[derive(Clone, Copy, Default)]
struct Arrows {
    pass: Option<u64>,
    keys: [Arrow; 4],
}

impl Arrows {
    /// Whether the arrow toward `(x, y)` on screen was only repeated in the pass.
    fn repeats(&self, x: f32, y: f32) -> bool {
        let toward = if x < 0.0 {
            egui::Key::ArrowLeft
        } else if x > 0.0 {
            egui::Key::ArrowRight
        } else if y < 0.0 {
            egui::Key::ArrowUp
        } else {
            egui::Key::ArrowDown
        };
        ARROWS.into_iter().zip(self.keys).any(|(key, arrow)| key == toward && arrow.repeated)
    }
}

/// Follows the arrow keys of this window through the pass, once a pass however often it is asked. A tool key says
/// nothing of auto-repeat, and the window reports a repeat as a plain press, so a press of an arrow that is already
/// down is what tells one.
fn follow_arrows(ctx: &egui::Context) -> Arrows {
    use craft::keymap::Key;
    use craft::ui::runtime::keys;
    let id = egui::Id::unique(("photocraft.slice_arrows", ctx.viewport_id()));
    let pass = ctx.cumulative_pass_nr();
    let mut arrows: Arrows = ctx.data(|data| data.get_temp(id)).unwrap_or_default();
    if arrows.pass == Some(pass) {
        return arrows;
    }
    arrows.pass = Some(pass);
    let events = keys::pass_events(ctx);
    for (key, arrow) in ARROWS.into_iter().zip(&mut arrows.keys) {
        let (mut seen, mut fresh, mut again) = (false, false, false);
        for (_, event) in &events {
            let egui::Event::Key { key: of, physical_key, pressed, .. } = event else { continue };
            if *of != key {
                continue;
            }
            if *pressed && arrow.down {
                again = true;
            } else if *pressed {
                fresh = true;
                arrow.physical = physical_key.and_then(Key::from_egui);
            }
            arrow.down = *pressed;
            seen = true;
        }
        arrow.repeated = again && !fresh;
        // With no event of its own, as the framework holds it: a release can go to another window, and a press can
        // come while no canvas is shown.
        if !seen {
            arrow.down = arrow.physical.or_else(|| Key::from_egui(key)).is_some_and(|name| keys::key_down(ctx, name));
        }
    }
    ctx.data_mut(|data| data.insert_temp(id, arrows));
    arrows
}

/// An arrow key of the Slice tool: moves the selected user slice by `(dx, dy)` document pixels through `slice.set`,
/// one history step a press. Whether the key was used: with no slice selected, an auto or layer-based slice selected
/// (not measured) or Lock Slices on, the arrows stay what they were.
fn nudge(app: &mut PhotocraftApp, dx: f64, dy: f64) -> bool {
    if app.ui.tool != Tool::Slice || app.session.file_menu.slices_locked {
        return false;
    }
    let Some(number) = app.ui.slices.selected else { return false };
    let Some(piece) = resolved(app, number).filter(|piece| piece.origin == SliceOrigin::User) else { return false };
    // A move that an edge cannot follow (the slice ends at the last representable pixel) would change the slice's
    // size, so it moves nothing; the key is still the slice's.
    let stored = piece.id.and_then(|id| app.session.active()?.doc.slices.get(id)).map(|slice| slice.rect);
    let fits = |edge: i32, by: f64| edge.checked_add(by as i32).is_some();
    if stored.is_none_or(|r| !(fits(r.x0, dx) && fits(r.x1, dx) && fits(r.y0, dy) && fits(r.y1, dy))) {
        return true;
    }
    let before = to_doc_rect(piece.rect);
    commit_slice(app, number, Some(before), before + craft::behavior::kurbo::Vec2::new(dx, dy));
    true
}

/// The framework's slice tool with PhotoCraft's pointer: the Slice tool's knife (#26608). Everything else is the
/// framework tool's own, but for the Slice tool's arrow keys (#26605): the framework moves a slice by the arrows only
/// where the overlay gives it the keyboard focus, which is Slice Select. A held arrow moves the slice once.
struct SlicePass<'a> {
    scope: &'a ToolScope<'a>,
    /// The canvas this pass is for: the arrows move the active document's slice, so only its canvas takes them.
    host: CanvasHost,
    inner: &'a mut SliceTool,
    /// The Slice tool with slices unlocked and no Lock All on the active layer: the cases whose pointer is the knife.
    /// Slice Select, View › Lock Slices and a locked layer keep the framework's pointer.
    knife: bool,
}

impl SlicePass<'_> {
    /// The document point under `pointer`, not snapped.
    fn at(pointer: &ToolPointer, cx: &ToolContext<'_>) -> Option<[f64; 2]> {
        let Point { x, y } = cx.space()?.view.to_doc(pointer.pos);
        Some([x, y])
    }

    /// Follows the gesture to `pointer`; `released` with the button up.
    fn follow(&self, pointer: &ToolPointer, cx: &ToolContext<'_>, released: bool) {
        let Some(at) = Self::at(pointer, cx) else { return };
        self.scope.with_app(|app| {
            if let Some(gesture) = app.ui.slices.pointer.as_mut() {
                gesture.follow(at);
                gesture.release = released.then_some((at, pointer.clicks));
            }
        });
    }
}

impl CanvasTool for SlicePass<'_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.inner.each_pass(cx);
    }

    fn each_pass_lent(&mut self, cx: &mut ToolContext<'_>) {
        self.inner.each_pass_lent(cx);
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let action = self.inner.press(pointer, cx);
        // Only the Slice tool's drawing claims the press.
        let press = Self::at(pointer, cx).filter(|_| action == ToolAction::Claimed);
        self.scope.with_app(|app| app.ui.slices.pointer = press.map(|press| SlicePointer { press, moved: false, release: None }));
        action
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.follow(pointer, cx, false);
        self.inner.drag(pointer, cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.follow(pointer, cx, true);
        self.inner.release(pointer, cx);
    }

    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.inner.hover(pointer, cx);
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.scope.with_app(|app| app.ui.slices.pointer = None);
        self.inner.cancel(reason, cx);
    }

    fn claims(&self) -> ToolClaims {
        self.inner.claims()
    }

    fn regions(&self) -> Vec<ToolRegion> {
        self.inner.regions()
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        if self.inner.key(key, cx) {
            return true;
        }
        let ToolKey::Nudge { direction, mods, .. } = key else { return false };
        // Only the plain and the Shift arrow were measured: a chord with Alt, Ctrl or Cmd stays what it was.
        if mods.alt || mods.cmd || mods.ctrl {
            return false;
        }
        // A drag in progress keeps the arrows as they were (not measured).
        if cx.gesture_id().is_some() {
            return false;
        }
        // So do the repeats of a held arrow (not measured).
        if follow_arrows(self.scope.ctx()).repeats(direction.x, direction.y) {
            return false;
        }
        // Another document on screen (a tiled pane, a floating window) leaves the arrow to the active document's
        // canvas, which has the view and the gesture the move goes by. With nothing focused every canvas is offered
        // the arrow, so of the active document's views only its own canvas (the front view) takes it; another view
        // takes the arrow routed to it, which is while it has the focus.
        let focused = craft::ui::runtime::focus::has(self.scope.ctx(), self.host.canvas_id());
        if self.scope.with_app(|app| app.session.active_index() != Some(self.host.idx) || !(focused || self.host.is_primary(app))) {
            return false;
        }
        let Some(space) = cx.space() else { return false };
        let doc = space.view.unmap_vec(*direction);
        let step = if mods.shift { NUDGE_FAR } else { NUDGE } / doc.hypot().max(f64::EPSILON);
        self.scope.with_app(|app| nudge(app, (doc.x * step).round(), (doc.y * step).round()))
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.inner.paint(draw, cx);
    }

    /// The knife while the button is up. From press to release, also on a click that does not move, the tool holds a
    /// drag (it reports it through `access`); its pointer was not measured and keeps the framework's.
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        let knife = if self.knife && self.inner.access(cx).is_none() { slice_tool_cursor(cx.mods, cx.precise()) } else { None };
        knife.unwrap_or_else(|| self.inner.cursor(cx))
    }

    fn wheel(&mut self, wheel: &Wheel, pointer: egui::Pos2, cx: &mut ToolContext<'_>) -> bool {
        self.inner.wheel(wheel, pointer, cx)
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        self.inner.takes(button, mods)
    }

    fn takes_over(&self, button: PointerButton, mods: Mods) -> bool {
        self.inner.takes_over(button, mods)
    }

    fn secondary_navigates(&self, mods: Mods) -> bool {
        self.inner.secondary_navigates(mods)
    }

    fn lends(&self, cx: &ToolContext<'_>) -> bool {
        self.inner.lends(cx)
    }

    fn autoscrolls(&self) -> bool {
        self.inner.autoscrolls()
    }

    fn pointer_autoscroll_area(&self, view: egui::Rect, env: &Env) -> Option<egui::Rect> {
        self.inner.pointer_autoscroll_area(view, env)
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

/// Takes the events the tool reported in the pass. A Slice Select press while View › Lock Slices is on (a click, or the
/// start of a drag: the shared tool refuses at the press, before a drag can be told from a click) reports
/// `Select { number: None }` then `Refused(Locked)`: as in the reference, it opens the locked alert and keeps the
/// selection (#26589). Only that pair is skipped; the Delete key's refusal and the Slice tool's locked press keep the
/// status message.
///
/// The tool decides from its snapped points whether a release was a click and which slice it selects, so a click beside
/// a snap target would pick the slice the target lies on, or draw a sliver. A finished gesture of the Slice tool is
/// judged by the pointer's own points instead: a press that stayed within the click slop selects the slice under the
/// pointer (and a double click opens its options), and a selection after a longer drag is that slice too. Fixed Size
/// draws by a click, so its click stays a drawn slice.
pub(crate) fn drain(app: &mut PhotocraftApp, state: &mut SliceTool, _response: &ToolHostResponse) {
    let events = state.take_events();
    let locked_press = (app.ui.tool == Tool::SliceSelect)
        .then(|| events.windows(2).position(|pair| matches!(pair, [SliceEvent::Select { number: None, .. }, SliceEvent::Refused(SliceRefusal::Locked)])))
        .flatten();
    let gesture = app.ui.slices.pointer.and_then(|p| p.release.map(|(at, clicks)| (p.moved, at, clicks)));
    if gesture.is_some() {
        app.ui.slices.pointer = None;
    }
    let clicked = gesture.is_some_and(|(moved, ..)| !moved) && !matches!(settings(app).style, Constraint::Size(..));
    for (i, event) in events.into_iter().enumerate() {
        if locked_press.is_some_and(|at| i == at || i == at + 1) {
            continue;
        }
        match (event, gesture) {
            (SliceEvent::Select { .. }, Some((_, at, _))) if !clicked => select_at(app, at),
            // The click's own selection follows the other events.
            (SliceEvent::Select { .. } | SliceEvent::Draw(EditEvent::Commit { .. }) | SliceEvent::Command(SliceCommand::Options), _) if clicked => {}
            (event, _) => apply(app, event),
        }
    }
    if let Some((_, at, clicks)) = gesture.filter(|_| clicked) {
        select_at(app, at);
        if clicks == 2 && app.ui.slices.selected.is_some() {
            run_command(app, SliceCommand::Options);
        }
    }
    if locked_press.is_some() {
        locked_alert(app);
    }
}

/// Selects the slice under the document point `at`, or none.
fn select_at(app: &mut PhotocraftApp, at: [f64; 2]) {
    let number = slice_at(app, at).and_then(|number| usize::try_from(number).ok());
    select(app, number, false);
}

/// The alert a press on the slices opens while View › Lock Slices is on: OK only, and nothing changes (#26589). One
/// alert is open at a time, so each press after OK opens it again.
pub(crate) fn locked_alert(app: &mut PhotocraftApp) {
    let _ = crate::dialogs::alerts::alert(app, tl!("Slices are locked. To unlock them, turn off View › Lock Slices."));
}

// ---------- the overlay ----------

/// Slice outlines and numbered badges (View › Show › Slices; always while a slice tool is on) over
/// document `idx`, shown at `at`, with that document's own View › Show › Slices. Its events, and in
/// Select mode its picks, moves and resizes, go to [`apply`]; they act on the active document, so only
/// its canvas takes them. Another document on screen (a tiled pane, a floating window) shows its own
/// slices, passively.
pub(crate) fn canvas_controls(ui: &mut egui::Ui, app: &mut PhotocraftApp, at: egui::Rect, idx: usize) {
    // Every pass whatever the tool, so an arrow already held when the Slice tool takes over is known to be held.
    follow_arrows(ui.ctx());
    let Some(id) = app.session.documents().get(idx).map(|st| st.doc.id) else { return };
    if !(is_slice_tool(app.ui.tool) || app.ui.view.shows(app.document_show(Some(id)).slices)) {
        return;
    }
    let Some(doc) = app.session.documents().get(idx).map(|st| st.doc.clone()) else { return };
    let own = app.session.active_index() == Some(idx);
    let tool = app.ui.tool;
    let tool_on = own && is_slice_tool(tool);
    let has_slices = !doc.slices.is_empty();
    let items = items_of(&doc, app.ui.slices.preview.filter(|_| own));
    let preview = crate::prefs_ui::overlay_preview(app);
    let settings = preview.as_ref().unwrap_or(&app.session.prefs().guides_grid_and_slices);
    let color = outline_color(&settings.slice_color);
    let also: Vec<usize> = if tool_on { app.ui.slices.also_selected.clone() } else { Vec::new() };
    let mut overlay = SliceOverlay::new("Slices", &items)
        .pick(tool_on && tool == Tool::SliceSelect)
        // In the passive overlay, show the whole-canvas auto slice only when no stored slices exist.
        .hide_auto(if tool_on { app.ui.slices.hide_auto } else { has_slices })
        .numbers(settings.show_slice_numbers)
        .color(color)
        .dotted_user_lines(true)
        .selected_user_color(inverse(color))
        .locked(app.session.file_menu.slices_locked)
        .rules(rules())
        .also_selected(&also);
    if let Some(n) = app.ui.slices.selected.filter(|_| tool_on) {
        overlay = overlay.selected_slice(n);
    }
    let shown = overlay.show_at(ui, at);
    if !own {
        return;
    }
    if tool_on && tool == Tool::SliceSelect && !app.session.file_menu.slices_locked {
        let precise_preference = app.session.prefs().cursors.other == photocraft_engine::prefs::OtherCursor::Precise;
        select_cursor(ui, shown.response.id, app.ui.slices.selected, precise_preference);
    }
    for event in shown.events {
        apply(app, event);
    }
}

/// Slice Select's arrow and knife (#26587), asked for after the overlay so it wins over the overlay's own pointer on a
/// slice (the same part priority, asked later) and over the tool's arrow elsewhere on the canvas (hover priority, which
/// a part's pointer still beats). A handle of the selected user slice keeps its resize arrows: the pointer follows the
/// part a press would grab there, and while a press that went down on a handle is held. Only the canvas itself (its
/// background part, or nothing) takes the hover-priority arrow and knife; the scroll bars and other canvas controls
/// keep their own pointers. Alt over the selected slice adds the "+". Space (the Hand), Ctrl and Precise Other
/// Cursors or Caps Lock keep today's pointers: the reference was not measured with them here, and Ctrl is the Slice
/// tool's (#26586).
fn select_cursor(ui: &egui::Ui, overlay: egui::Id, selected: Option<usize>, precise_preference: bool) {
    use craft::behavior::CursorPriority;
    use craft::ui::canvas::canvas_space;
    use craft::ui::runtime::{cursor, env::Env, pointer};

    let env = Env::of(ui);
    let Some(space) = canvas_space(&env.view()) else { return };
    // The space's precise flag is the preference toggled by Caps Lock, so it is off when both are on: the preference
    // itself keeps today's pointers too.
    if space.space_held() || space.precise() || precise_preference {
        return;
    }
    let mods = pointer::mods(ui.ctx());
    if mods.cmd || mods.ctrl {
        return;
    }
    // A handle drag keeps the overlay's resize arrow, wherever the pointer runs ahead of the handle.
    if pointer::held_press_in(ui.ctx(), overlay).and_then(|held| held.part).is_some_and(|part| part.key.name() == "handle") {
        return;
    }
    let Some(at) = ui
        .input(|input| input.pointer.hover_pos())
        .filter(|at| space.view.rect.contains(*at) && ui.ctx().layer_id_at(*at).is_none_or(|layer| layer == ui.layer_id()))
    else {
        return;
    };
    // The overlay's parts: `slice` (one per shown slice, indexed by its number) and `handle`; the canvas's own surface
    // is its `background` part.
    let part = pointer::press_winner_at(ui.ctx(), at).and_then(|(_, part)| part);
    match part.map(|part| (part.key.name(), part.index)) {
        Some(("slice", index)) => {
            let plus = mods.alt && index.is_some() && index == selected.map(|number| number as u64);
            cursor::request(ui.ctx(), crate::canvas::cursor_policy::slice_select_cursor(plus), CursorPriority::Part);
        }
        None | Some(("background", _)) => {
            cursor::request(ui.ctx(), crate::canvas::cursor_policy::slice_select_cursor(false), CursorPriority::Hover);
        }
        Some(_) => {}
    }
}

// ---------- events ----------

/// Carries out one event of the tool or the overlay.
pub(crate) fn apply(app: &mut PhotocraftApp, event: SliceEvent) {
    match event {
        SliceEvent::Draw(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => draw(app, after),
        SliceEvent::Draw(_) => {}
        SliceEvent::Move { number, event, .. } | SliceEvent::Resize { number, event, .. } => edit_slice(app, number, event),
        SliceEvent::Select { number, add, .. } => select(app, number, add),
        SliceEvent::Command(command) => run_command(app, command),
        SliceEvent::Refused(_) => {
            clear_selection(app);
            app.ui.status = tl!("Slices are locked (View › Lock Slices)").to_string();
            app.ui.status_error = true;
        }
        _ => {}
    }
}

/// A new slice drawn to `rect`.
fn draw(app: &mut PhotocraftApp, rect: DocRect) {
    let (x, y) = (rect.x0.round(), rect.y0.round());
    let (w, h) = ((rect.x1 - rect.x0).round(), (rect.y1 - rect.y0).round());
    match app.run("slice.new", json!({"rect": [x, y, w, h]})) {
        Ok(v) => {
            app.ui.slices.selected = v.get("number").and_then(Value::as_u64).map(|n| n as usize);
            app.ui.slices.also_selected.clear();
        }
        Err(e) => report(app, e),
    }
}

/// One step of a Move or Resize of the slice `number`. The gesture's value is shown as the preview;
/// its end moves each edge of the stored slice by what the piece's edge moved.
fn edit_slice(app: &mut PhotocraftApp, number: usize, event: EditEvent<DocRect>) {
    match event {
        EditEvent::Begin { .. } => {}
        EditEvent::Update { value, .. } => app.ui.slices.preview = Some((number, value)),
        EditEvent::Cancel { .. } => app.ui.slices.preview = None,
        EditEvent::Commit { before, after, .. } | EditEvent::Set { before, after, .. } => {
            app.ui.slices.preview = None;
            commit_slice(app, number, before.same().copied(), after);
        }
        _ => {}
    }
}

/// Moves the stored slice that owns piece `number` by the change from `before` to `after`; a gesture
/// that moved no edge changes nothing.
fn commit_slice(app: &mut PhotocraftApp, number: usize, before: Option<DocRect>, after: DocRect) {
    let Some(doc) = app.session.active().map(|d| d.doc.clone()) else { return };
    let Some(piece) = slices::resolve(&doc).into_iter().find(|r| r.number == number) else { return };
    let Some(stored) = piece.id.and_then(|id| doc.slices.get(id)) else { return };
    let before = before.unwrap_or_else(|| to_doc_rect(piece.rect));
    let delta = |a: f64, b: f64| (a - b).round() as i32;
    let r = stored.rect;
    let moved = photocraft_geom::Rect::new(
        r.x0.saturating_add(delta(after.x0, before.x0)),
        r.y0.saturating_add(delta(after.y0, before.y0)),
        r.x1.saturating_add(delta(after.x1, before.x1)),
        r.y1.saturating_add(delta(after.y1, before.y1)),
    );
    if moved == r {
        return;
    }
    let id = stored.id;
    match app.run("slice.set", json!({"slice": id, "rect": [moved.x0, moved.y0, moved.width(), moved.height()]})) {
        Ok(_) => reselect(app, &[id]),
        Err(e) => report(app, e),
    }
}

/// The display number of the first piece of stored slice `id`.
fn number_of(app: &PhotocraftApp, id: u32) -> Option<usize> {
    let st = app.session.active()?;
    slices::resolve(&st.doc).into_iter().find(|r| r.id == Some(id)).map(|r| r.number)
}

fn report(app: &mut PhotocraftApp, error: String) {
    app.ui.status = error;
    app.ui.status_error = true;
}

// ---------- commands ----------

/// The selected slice as a command target.
fn selected_target(app: &PhotocraftApp) -> Option<SliceTarget> {
    target_of(app, app.ui.slices.selected?)
}

/// The command target for display number `n`: a stored slice by id, or an auto slice by its number.
fn target_of(app: &PhotocraftApp, n: usize) -> Option<SliceTarget> {
    let r = resolved(app, n)?;
    Some(r.id.map_or(SliceTarget::Auto(n), SliceTarget::Stored))
}

fn resolved(app: &PhotocraftApp, number: usize) -> Option<ResolvedSlice> {
    slices::resolve(&app.session.active()?.doc).into_iter().find(|r| r.number == number)
}

/// The display number of the slice under document point `at`: the topmost stored slice, else the topmost auto slice.
/// Edges are inclusive on the low side and exclusive on the high side, as the Slice tool picks. `None` off the canvas,
/// for a point that is not finite, or on an auto slice while Hide Auto Slices is on.
pub(crate) fn slice_at(app: &PhotocraftApp, at: [f64; 2]) -> Option<u32> {
    if !at.iter().all(|v| v.is_finite()) {
        return None;
    }
    let doc = &app.session.active()?.doc;
    let resolved = slices::resolve(doc);
    let contains = |r: &ResolvedSlice| {
        let rect = r.rect;
        f64::from(rect.x0) <= at[0] && at[0] < f64::from(rect.x1) && f64::from(rect.y0) <= at[1] && at[1] < f64::from(rect.y1)
    };
    let stored = resolved.iter().rev().filter(|r| r.origin != SliceOrigin::Auto).find(|r| contains(r));
    let hit = stored.or_else(|| resolved.iter().rev().find(|r| contains(r)))?;
    if app.ui.slices.hide_auto && hit.origin == SliceOrigin::Auto {
        return None;
    }
    u32::try_from(hit.number).ok()
}

/// The centre of the selected slice's resolved rectangle, in document pixels. `None` with no slice selected or when the
/// selected number no longer resolves. Resolved pieces do not overlap, so [`slice_at`] finds the selected slice there.
pub(crate) fn selected_center(app: &PhotocraftApp) -> Option<[f64; 2]> {
    let rect = resolved(app, app.ui.slices.selected?)?.rect;
    Some([(f64::from(rect.x0) + f64::from(rect.x1)) / 2.0, (f64::from(rect.y0) + f64::from(rect.y1)) / 2.0])
}

/// Is display number `number` a layer-based slice? The slice menu does not open on those: the reference application's
/// states there were not measured (#26582).
pub(crate) fn is_layer_slice(app: &PhotocraftApp, number: u32) -> bool {
    usize::try_from(number).ok().and_then(|n| resolved(app, n)).is_some_and(|r| r.origin == SliceOrigin::Layer)
}

/// Selects display number `number` for the Slice tools: the options bar's selection and the framework `SliceTool`.
/// `false` when that number does not resolve, and the selection is left as it was.
pub(crate) fn select_for_menu(app: &mut PhotocraftApp, number: u32) -> bool {
    let Ok(n) = usize::try_from(number) else { return false };
    if resolved(app, n).is_none() {
        return false;
    }
    let s = &mut app.ui.slices;
    if let Some(i) = s.also_selected.iter().position(|&other| other == n) {
        s.also_selected.remove(i);
        if let Some(first) = s.selected.replace(n).filter(|&first| first != n) {
            s.also_selected.insert(0, first);
        }
    } else if s.selected != Some(n) {
        select(app, Some(n), false);
    }
    app.canvas_tools.slice.selected(Some(n));
    true
}

/// Selects the stored slice `id` by the first number it resolves to now; nothing for `None` or a slice that shows nowhere.
pub(crate) fn select_stored(app: &mut PhotocraftApp, id: Option<u64>) {
    let number =
        app.session.active().and_then(|st| slices::resolve(&st.doc).into_iter().find(|r| r.id.is_some() && r.id.map(u64::from) == id)).map(|r| r.number);
    select(app, number, false);
    app.canvas_tools.slice.selected(number);
}

/// The engine command and params a slice-menu row runs on display number `number`, which goes by its stored id, or as
/// `{"number": n}` for an auto slice.
pub(crate) fn menu_call(app: &PhotocraftApp, number: u32, row: &str) -> (String, Value) {
    let target = usize::try_from(number).ok().and_then(|n| target_of(app, n));
    if row == "slice.combine" {
        // The slice tools select one slice at a time, so the engine's check greys the row.
        let ids: Vec<u32> = target.into_iter().filter_map(|t| if let SliceTarget::Stored(id) = t { Some(id) } else { None }).collect();
        return (row.into(), json!({"slices": ids}));
    }
    let mut params = target.map_or_else(|| json!({}), SliceTarget::params);
    let Some(direction) = crate::canvas_tool_menu::slice_direction(row) else { return (row.into(), params) };
    params["direction"] = json!(direction);
    ("slice.arrange".into(), params)
}

/// Whether a slice-menu row is live for display number `number`, by the options bar's predicate: Promote for an auto
/// or layer-based slice, Delete for a stored slice, Options and Divide whenever one is selected. Combine Slices asks the
/// engine about the selected slice, and a stacking row is live for a user slice with another one on that side. Lock Slices
/// greys every row. A number that does not resolve, or a command this menu does not offer, is off.
pub(crate) fn row_enabled(app: &PhotocraftApp, number: Option<u32>, row: &str) -> bool {
    let Some(number) = number else { return false };
    let Some(slice) = usize::try_from(number).ok().and_then(|n| resolved(app, n)) else { return false };
    let locked = app.session.file_menu.slices_locked;
    if let Some(direction) = crate::canvas_tool_menu::slice_direction(row) {
        let up = matches!(direction, "front" | "forward");
        let users = app.session.active().into_iter().flat_map(|st| &st.doc.slices.list).filter(|sl| sl.origin == SliceOrigin::User);
        let end = if up { users.last() } else { users.into_iter().next() };
        return !locked && slice.origin == SliceOrigin::User && end.is_some_and(|sl| Some(sl.id) != slice.id);
    }
    let command = match row {
        "slice.combine" => {
            let (id, params) = menu_call(app, number, row);
            return app.session.is_enabled_with(&id, &params);
        }
        "slice.promote" => SliceCommand::Promote,
        "slice.divide" => SliceCommand::Divide,
        "slice.set" => SliceCommand::Options,
        "slice.delete" => SliceCommand::Delete,
        _ => return false,
    };
    command.enabled(Some(origin_of(slice.origin)), locked, app.session.active().is_some())
}

/// Runs a slice command of the bar, the keyboard or a double click.
fn run_command(app: &mut PhotocraftApp, command: SliceCommand) {
    let result: Result<(), String> = match command {
        SliceCommand::Delete => {
            // An auto slice is made from the user slices around it: it goes when they do.
            let ids = selected_stored(app, false);
            let params = match ids.as_slice() {
                [] => None,
                [id] => Some(json!({"slice": id})),
                _ => Some(json!({"slices": ids})),
            };
            match params {
                Some(params) => app.run("slice.delete", params).map(|_| clear_selection(app)),
                None => Ok(()),
            }
        }
        SliceCommand::Promote => match selected_target(app) {
            Some(target) => app.run("slice.promote", target.params()).map(|_| ()),
            None => Ok(()),
        },
        SliceCommand::Divide => open_divide(app).map(|_| ()),
        SliceCommand::Options => open_options(app).map(|_| ()),
        SliceCommand::FromGuides => app.run("slice.fromGuides", json!({})).map(|_| ()),
        _ => Ok(()),
    };
    if let Err(e) = result {
        report(app, e);
    }
}

/// The state of each slice command: gated by the selected slice's origin, the lock and the document.
pub(crate) fn command_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    let origin = app.ui.slices.selected.and_then(|n| resolved(app, n)).map(|r| origin_of(r.origin));
    let locked = app.session.file_menu.slices_locked;
    let has_doc = app.session.active().is_some();
    [SliceCommand::Delete, SliceCommand::Options, SliceCommand::Promote, SliceCommand::Divide, SliceCommand::FromGuides]
        .into_iter()
        .map(|c| (CommandRef::from(c), CommandState::new().enabled(c.enabled(origin, locked, has_doc))))
        .collect()
}

/// What [`command_states`] reads: the active document (the selected slice resolves from its slices), the selected
/// slice's number and the lock.
#[derive(craft::ui::contract::MemoProps)]
struct StatesFacts<'a> {
    doc: Option<&'a craft::ui::contract::Tracked<photocraft_engine::DocState>>,
    selected: Option<usize>,
    locked: bool,
}

/// [`command_states`], derived from [`StatesFacts`].
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = StatesFacts { doc: app.session.active_tracked(), selected: app.ui.slices.selected, locked: app.session.file_menu.slices_locked };
    crate::app::framework::derived_states(app, name, &facts, || command_states(app))
}

/// Runs a fired slice command; whether it was one.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(command) = SliceCommand::from_ref(command) else { return false };
    run_command(app, command);
    true
}

// ---------- the options bar ----------

/// Options bars of the Slice and Slice Select tools; false for another tool.
pub fn options_bar(ui: &mut egui::Ui, app: &mut PhotocraftApp, tool: Tool) -> bool {
    if !is_slice_tool(tool) {
        return false;
    }
    let mode = if tool == Tool::SliceSelect { SliceMode::Select } else { SliceMode::Slice };
    let mut current = settings(app);
    let out = SliceBar::new(mode, &mut current).locked(app.session.file_menu.slices_locked).show(ui);
    if out.settings_changed {
        store(app, current);
    }
    true
}

// ---------- dialogs ----------

fn kind_id(kind: SliceKind) -> &'static str {
    match kind {
        SliceKind::Image => "image",
        SliceKind::NoImage => "noImage",
        SliceKind::HtmlText => "table",
        _ => "image",
    }
}

/// Opens Slice Options for the selected slice (an auto slice is promoted on OK), or for every selected slice when
/// several stored slices are selected. A refusal is the `Err` text.
pub(crate) fn open_options(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let several = selected_stored(app, true);
    if several.len() > 1 {
        return open_options_for_several(app, several);
    }
    let n = app.ui.slices.selected.ok_or("select a slice with the Slice Select tool")?;
    let st = app.session.active().ok_or("no document")?;
    let r = slices::resolve(&st.doc).into_iter().find(|r| r.number == n).ok_or("no such slice")?;
    let v = photocraft_engine::slice_cmds::resolved_json(&st.doc, &r);
    let options = options_from(&v);
    let kinds = kinds_for(options.kind);
    let target = r.id.map_or(SliceTarget::Auto(n), SliceTarget::Stored);
    let id = app.framework.dialogs.open(SliceOptionsDialog::new(options.clone()).kinds(&kinds));
    app.ui.slices.options = Some((id, target, options));
    app.ui.slices.options_many = None;
    Ok(id)
}

/// Slice Options for the stored slices `ids`: a field shows its value when every slice has the same one and is empty
/// otherwise; X, Y, W and H show the stored rectangles. OK changes only the fields that were edited.
fn open_options_for_several(app: &mut PhotocraftApp, ids: Vec<u32>) -> Result<DialogId, String> {
    let st = app.session.active().ok_or("no document")?;
    let resolved = slices::resolve(&st.doc);
    let mut each = Vec::new();
    for id in &ids {
        let r = resolved.iter().find(|r| r.id == Some(*id)).ok_or("no such slice")?;
        let rect = st.doc.slices.get(*id).map(|sl| sl.rect).ok_or("no such slice")?;
        each.push((options_from(&photocraft_engine::slice_cmds::resolved_json(&st.doc, r)), rect));
    }
    let (Some(&first_id), Some((first, rect))) = (ids.first(), each.first().cloned()) else {
        return Err("select a slice with the Slice Select tool".into());
    };
    let mut options = first.clone();
    let same = |field: fn(&SliceOptions) -> &String| each.iter().all(|(o, _)| field(o) == field(&first));
    for (field, value) in [
        (same(|o| &o.name), &mut options.name),
        (same(|o| &o.url), &mut options.url),
        (same(|o| &o.target), &mut options.target),
        (same(|o| &o.message), &mut options.message),
        (same(|o| &o.alt), &mut options.alt),
        (same(|o| &o.cell_text), &mut options.cell_text),
    ] {
        if !field {
            value.clear();
        }
    }
    if !each.iter().all(|(o, _)| o.background == first.background) {
        options.background = SliceBackground::None;
    }
    let shared = |edge: fn(&photocraft_geom::Rect) -> f64| each.iter().all(|(_, r)| edge(r) == edge(&rect)).then_some(edge(&rect));
    options.dimensions = Some(SliceDimensions::new(
        shared(|r| f64::from(r.x0)),
        shared(|r| f64::from(r.y0)),
        shared(|r| f64::from(r.width())),
        shared(|r| f64::from(r.height())),
    ));
    let id = app.framework.dialogs.open(SliceOptionsDialog::new(options.clone()).kinds(&kinds_for(options.kind)));
    app.ui.slices.options = Some((id, SliceTarget::Stored(first_id), options.clone()));
    app.ui.slices.options_many = Some((ids, options));
    Ok(id)
}

/// The kinds Slice Options offers for a slice of `kind`: HTML Text only for a Table slice, so its value shows.
fn kinds_for(kind: SliceKind) -> Vec<SliceKind> {
    let mut kinds = vec![SliceKind::Image, SliceKind::NoImage];
    if kind == SliceKind::HtmlText {
        kinds.push(SliceKind::HtmlText);
    }
    kinds
}

/// The dialog's options for a slice, from its `slice.list` JSON.
fn options_from(v: &Value) -> SliceOptions {
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let kind = match v["kind"].as_str() {
        Some("noImage") => SliceKind::NoImage,
        Some("table") => SliceKind::HtmlText,
        _ => SliceKind::Image,
    };
    // `SliceOptions` is non-exhaustive: start from its default and set every field.
    let mut options = SliceOptions::default();
    options.kind = kind;
    options.name = text("name");
    options.url = text("url");
    options.target = text("target");
    options.message = text("message");
    options.alt = text("alt");
    options.cell_text = text("cellText");
    options.background = match v["background"].as_str() {
        Some("matte") => SliceBackground::Matte,
        color => color.and_then(Srgba::from_hex).map_or(SliceBackground::None, SliceBackground::Color),
    };
    options
}

/// Opens Divide Slice for the selected slice. A refusal is the `Err` text.
pub(crate) fn open_divide(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let target = selected_target(app).ok_or("select a slice first")?;
    let id = app.framework.dialogs.open(DivideSlicesDialog::new(DivideSlices::new(Some(DivideBy::Count(2)), None)));
    app.ui.slices.divide = Some((id, target));
    Ok(id)
}

/// The result pump of the two dialogs: the Background colour request goes to the picker and its answer
/// back, and a finished dialog runs its engine command.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    take_options(app);
    take_divide(app);
}

fn take_options(app: &mut PhotocraftApp) {
    let Some(&(id, target, _)) = app.ui.slices.options.as_ref() else { return };
    if let Some(request) = app.framework.dialogs.get_mut_by_id::<SliceOptionsDialog>(id).and_then(|dialog| dialog.take_color_request()) {
        crate::color_picker_ui::open_for_request(app, id, request);
    }
    if let Some((key, color)) = crate::color_picker_ui::answer_for(app, id)
        && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<SliceOptionsDialog>(id)
    {
        dialog.answer_color(&key, color);
    }
    match app.framework.dialogs.take_by_id::<SliceOptionsDialog>(id) {
        // OK with nothing changed is no edit: no history step, and an auto slice stays one.
        Some(DialogResult::Ok(options)) if app.ui.slices.options.as_ref().is_some_and(|(_, _, opened)| *opened == options) => {
            app.ui.slices.options = None;
            app.ui.slices.options_many = None;
        }
        Some(DialogResult::Ok(options)) => {
            app.ui.slices.options = None;
            if let Some((ids, opened)) = app.ui.slices.options_many.take() {
                apply_to_several(app, &ids, &opened, &options);
                return;
            }
            let mut params = target.params();
            params["kind"] = json!(kind_id(options.kind));
            for (k, v) in [
                ("name", &options.name),
                ("url", &options.url),
                ("target", &options.target),
                ("message", &options.message),
                ("alt", &options.alt),
                ("cellText", &options.cell_text),
            ] {
                params[k] = json!(v);
            }
            if let Some(background) = background_param(options.background) {
                params["background"] = background;
            }
            match app.run("slice.set", params) {
                Ok(v) => select(app, v.get("number").and_then(Value::as_u64).map(|n| n as usize), false),
                Err(e) => report(app, e),
            }
        }
        Some(DialogResult::Cancel) => {
            app.ui.slices.options = None;
            app.ui.slices.options_many = None;
        }
        Some(_) => {}
        None if app.framework.dialogs.get_by_id::<SliceOptionsDialog>(id).is_none() => {
            app.ui.slices.options = None;
            app.ui.slices.options_many = None;
        }
        None => {}
    }
}

/// The `background` param of `slice.set` for `background`: no colour, a colour or the export's matte.
fn background_param(background: SliceBackground) -> Option<Value> {
    match background {
        SliceBackground::Color(c) => {
            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            Some(json!(format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))))
        }
        SliceBackground::None => Some(json!("none")),
        SliceBackground::Matte => Some(json!("matte")),
        _ => None,
    }
}

/// OK in Slice Options opened for the stored slices `ids`: each field changed from what the dialog `opened` with goes
/// to every one of them; a field left as it was, or left empty, changes nothing. Each slice is one `slice.set`.
fn apply_to_several(app: &mut PhotocraftApp, ids: &[u32], opened: &SliceOptions, options: &SliceOptions) {
    let mut changed = serde_json::Map::new();
    if options.kind != opened.kind {
        changed.insert("kind".into(), json!(kind_id(options.kind)));
    }
    for (key, now, was) in [
        ("name", &options.name, &opened.name),
        ("url", &options.url, &opened.url),
        ("target", &options.target, &opened.target),
        ("message", &options.message, &opened.message),
        ("alt", &options.alt, &opened.alt),
        ("cellText", &options.cell_text, &opened.cell_text),
    ] {
        if now != was {
            changed.insert(key.into(), json!(now));
        }
    }
    if options.background != opened.background
        && let Some(background) = background_param(options.background)
    {
        changed.insert("background".into(), background);
    }
    let (now, was) = (options.dimensions.unwrap_or_default(), opened.dimensions.unwrap_or_default());
    let edited = |now: Option<f64>, was: Option<f64>| now.filter(|_| now != was);
    let (x, y, width, height) = (edited(now.x, was.x), edited(now.y, was.y), edited(now.width, was.width), edited(now.height, was.height));
    for &id in ids {
        let mut params = changed.clone();
        if x.is_some() || y.is_some() || width.is_some() || height.is_some() {
            let Some(r) = app.session.active().and_then(|st| st.doc.slices.get(id)).map(|sl| sl.rect) else { continue };
            let or = |value: Option<f64>, stored: f64| value.unwrap_or(stored).round();
            params.insert(
                "rect".into(),
                json!([or(x, f64::from(r.x0)), or(y, f64::from(r.y0)), or(width, f64::from(r.width())), or(height, f64::from(r.height()))]),
            );
        }
        if params.is_empty() {
            continue;
        }
        params.insert("slice".into(), json!(id));
        if let Err(e) = app.run("slice.set", Value::Object(params)) {
            report(app, e);
            break;
        }
    }
    reselect(app, ids);
}

/// The width and height `slice.divide` cuts for `target`: a stored slice's own rectangle, which its visible pieces can
/// be smaller than, or an auto slice's resolved one (the stored one when its number now names a stored slice). No limit for a slice that is gone, which the command reports.
fn target_size(app: &PhotocraftApp, target: SliceTarget) -> (u32, u32) {
    let rect = match target {
        SliceTarget::Stored(id) => app.session.active().and_then(|st| st.doc.slices.get(id)).map(|slice| slice.rect),
        // A number can name a piece of a stored slice by the time the dialog closes: the command cuts the stored rectangle.
        SliceTarget::Auto(n) => resolved(app, n).and_then(|slice| match slice.id {
            Some(id) => app.session.active().and_then(|st| st.doc.slices.get(id)).map(|stored| stored.rect),
            None => Some(slice.rect),
        }),
    };
    rect.map_or((u32::MAX, u32::MAX), |rect| (rect.width(), rect.height()))
}

fn take_divide(app: &mut PhotocraftApp) {
    let Some((id, target)) = app.ui.slices.divide else { return };
    match app.framework.dialogs.take_by_id::<DivideSlicesDialog>(id) {
        Some(DialogResult::Ok(divide)) => {
            app.ui.slices.divide = None;
            let mut params = target.params();
            let (width, height) = target_size(app, target);
            for (by, count, size, length) in [(divide.rows, "horizontal", "horizontalSize", height), (divide.columns, "vertical", "verticalSize", width)] {
                match by {
                    // The command refuses more parts than the slice has pixels: ask for 1 px parts at most.
                    Some(DivideBy::Count(n)) => params[count] = json!(n.min(length)),
                    Some(DivideBy::Size(px)) => params[size] = json!(px),
                    _ => {}
                }
            }
            match app.run("slice.divide", params) {
                // The first piece takes over the divided slice's number: leave none of the pieces selected.
                Ok(_) => clear_selection(app),
                Err(e) => report(app, e),
            }
        }
        Some(DialogResult::Cancel) => app.ui.slices.divide = None,
        Some(_) => {}
        None if app.framework.dialogs.get_by_id::<DivideSlicesDialog>(id).is_none() => app.ui.slices.divide = None,
        None => {}
    }
}

impl PhotocraftApp {
    /// Turns hidden slices back on in the active document after a command made one (#30830): with only one of View ›
    /// Show › Slices and View › Extras off, both are on. With both off nothing changes (not measured).
    pub(crate) fn reveal_slices(&mut self) {
        self.sync_document_show();
        let view = &mut self.ui.view;
        if view.extras != view.show.slices {
            view.extras = true;
            view.show.slices = true;
        }
    }
}

#[cfg(test)]
mod divide_selection_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod multi_select_tests;

#[cfg(test)]
mod select_context_menu_tests;

#[cfg(test)]
mod divide_cap_tests;

#[cfg(test)]
#[path = "slice_auto_slice_overlay_tests.rs"]
mod slice_auto_slice_overlay_tests;

#[cfg(test)]
mod options_unchanged_tests;

#[cfg(test)]
mod layer_slice_shows_slices_tests;

#[cfg(test)]
mod snap_tests;

#[cfg(test)]
#[path = "slice_ui/select_locked_alert_tests.rs"]
mod select_locked_alert_tests;

#[cfg(test)]
mod nudge_tests;
