//! Slice tool and Slice Select tool (Crop group, C): the family tool over the framework's `SliceTool`,
//! the slice overlay, both tools' options bars and the Slice Options and Divide Slice dialogs. Every
//! change is an engine command (`slice.new`, `slice.set`, `slice.promote`, `slice.divide`,
//! `slice.delete`); this module only turns the framework's slice events into them.

use craft::behavior::EditEvent;
use craft::behavior::geometry::Constraint;
use craft::behavior::kurbo::Rect as DocRect;
use craft::draw::ui::slice::{
    DivideBy, DivideSlices, DivideSlicesDialog, SliceBackground, SliceBar, SliceCommand, SliceEvent, SliceItem, SliceKind, SliceMode, SliceOptions,
    SliceOptionsDialog, SliceOrigin as ItemOrigin, SliceOverlay, SliceRules, SliceTool, SliceToolSettings,
};
use craft::theme::Srgba;
use craft::ui::canvas::ToolHostResponse;
use craft::ui::contract::Show as _;
use craft::ui::dialog::{DialogId, DialogResult, StackDialog as _};
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use photocraft_doc::SliceOrigin;
use photocraft_doc::slices::{self, ResolvedSlice};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::canvas::tools::{FamilyTool, ToolScope};
use crate::state::Tool;

/// Slice tool state (serde: readable through the control channel; only the selection and Hide Auto
/// Slices are saved).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SliceUi {
    /// The selected slice's display number (Slice Select tool).
    pub selected: Option<usize>,
    /// Display numbers change with the layout. Keep the identity out of the saved UI state.
    #[serde(skip)]
    selection: Option<Selection>,
    /// Slice Select options bar › Hide Auto Slices.
    pub hide_auto: bool,
    /// The slice a Move or Resize gesture is dragging, with its proposed rectangle: the overlay paints
    /// the items it is given, so the gesture's value is fed back until it ends.
    #[serde(skip)]
    pub preview: Option<(usize, DocRect)>,
    /// The open Slice Options dialog, the slice it is for and the options it opened with.
    #[serde(skip)]
    pub options: Option<(DialogId, SliceTarget, SliceOptions)>,
    /// The open Divide Slice dialog and the slice it is for.
    #[serde(skip)]
    pub divide: Option<(DialogId, SliceTarget)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Selection {
    activation: u64,
    source: u64,
    piece: SelectedPiece,
}

#[derive(Clone, Debug, PartialEq)]
enum SelectedPiece {
    Stored {
        id: u32,
        instance: std::sync::Arc<()>,
    },
    /// Auto slices only have a number within the layout that produced them.
    Auto {
        bounds: photocraft_geom::Rect,
        layout: Vec<(u32, photocraft_geom::Rect)>,
    },
}

fn layout(doc: &photocraft_doc::Document) -> impl Iterator<Item = (u32, photocraft_geom::Rect)> + '_ {
    doc.slices.list.iter().take(slices::MAX_RESOLVED_SLICES).map(|s| (s.id, s.rect))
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

/// The framework's `SliceTool` for this pass, with the app's snapshot set on it.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut SliceTool, _host: CanvasHost) -> FamilyTool<'a> {
    scope.with_app(|app| {
        let mode = if app.ui.tool == Tool::SliceSelect { SliceMode::Select } else { SliceMode::Slice };
        state
            .mode(mode)
            .items(&items(app))
            .selected(selected_number(app))
            .locked(app.session.file_menu.slices_locked)
            .settings(settings(app))
            .rules(SliceRules::PHOTOSHOP)
            .color(Some(slice_color(app)));
    });
    Box::new(state)
}

/// Takes the events the tool reported in the pass.
pub(crate) fn drain(app: &mut PhotocraftApp, state: &mut SliceTool, _response: &ToolHostResponse) {
    for event in state.take_events() {
        apply(app, event);
    }
}

// ---------- the overlay ----------

/// Slice outlines and numbered badges (View › Show › Slices; always while a slice tool is on) over
/// document `idx`, shown at `at`, with that document's own View › Show › Slices. Its events, and in
/// Select mode its picks, moves and resizes, go to [`apply`]; they act on the active document, so only
/// its canvas takes them. Another document on screen (a tiled pane, a floating window) shows its own
/// slices, passively.
pub(crate) fn canvas_controls(ui: &mut egui::Ui, app: &mut PhotocraftApp, at: egui::Rect, idx: usize) {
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
    let mut overlay = SliceOverlay::new("Slices", &items)
        .pick(tool_on && tool == Tool::SliceSelect)
        // In the passive overlay, show the whole-canvas auto slice only when no stored slices exist.
        .hide_auto(if tool_on { app.ui.slices.hide_auto } else { has_slices })
        .numbers(settings.show_slice_numbers)
        .color(color)
        .dotted_user_lines(true)
        .selected_user_color(inverse(color))
        .locked(app.session.file_menu.slices_locked)
        .rules(SliceRules::PHOTOSHOP);
    if let Some(n) = selected_number(app).filter(|_| tool_on) {
        overlay = overlay.selected_slice(n);
    }
    let shown = overlay.show_at(ui, at);
    if !own {
        return;
    }
    if tool_on && tool == Tool::SliceSelect && !app.session.file_menu.slices_locked {
        let precise_preference = app.session.prefs().cursors.other == photocraft_engine::prefs::OtherCursor::Precise;
        select_cursor(ui, shown.response.id, selected_number(app), precise_preference);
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
        SliceEvent::Select { number, .. } => select_number(app, number),
        SliceEvent::Command(command) => run_command(app, command),
        SliceEvent::Refused(_) => {
            select_number(app, None);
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
        Ok(v) => select_number(app, v.get("number").and_then(Value::as_u64).map(|n| n as usize)),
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
        Ok(_) => select_stored(app, Some(u64::from(id))),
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

// ---------- selection ----------

fn set_selection(app: &mut PhotocraftApp, number: Option<usize>, id: Option<u32>) {
    app.ui.slices.selected = number;
    app.ui.slices.selection = number.and_then(|_| {
        let st = app.session.active_tracked()?;
        let piece = match id {
            Some(id) => SelectedPiece::Stored { id, instance: st.doc.slices.get(id)?.instance.clone() },
            None => SelectedPiece::Auto { bounds: st.doc.bounds(), layout: layout(&st.doc).collect() },
        };
        Some(Selection { activation: app.session.active_generation(), source: st.source(), piece })
    });
    app.canvas_tools.slice.selected(number);
}

fn select_number(app: &mut PhotocraftApp, number: Option<usize>) {
    let piece = number.and_then(|n| resolved(app, n));
    set_selection(app, piece.as_ref().map(|r| r.number), piece.and_then(|r| r.id));
}

/// A tab can activate another document before the next view sync.
fn selected_number(app: &PhotocraftApp) -> Option<usize> {
    let ui = &app.ui.slices;
    ui.selected.filter(|_| {
        ui.selection
            .as_ref()
            .is_none_or(|s| s.activation == app.session.active_generation() && app.session.active_tracked().is_some_and(|st| st.source() == s.source))
    })
}

/// Follow the same stored slice through edits, including Undo and Redo. An auto slice
/// belongs only to the layout that produced it, even if its number is reused.
pub(crate) fn sync_selection(app: &mut PhotocraftApp, same_document: bool) {
    let Some(selection) = &app.ui.slices.selection else {
        if !same_document {
            app.ui.slices.preview = None;
            set_selection(app, None, None);
        }
        return;
    };
    let Some(number) = selected_number(app) else {
        app.ui.slices.preview = None;
        set_selection(app, None, None);
        return;
    };
    let Some(st) = app.session.active() else { return };
    let previous = app.path_document.as_ref().and_then(|(_, _, source)| source.upgrade());
    if previous.as_ref().is_some_and(|old| std::sync::Arc::ptr_eq(old, &st.doc)) {
        return;
    }
    // Scripts and Slices From Guides can replace a slice between syncs, even with
    // one identical in every saved field. Check its identity before comparing content.
    if let SelectedPiece::Stored { id, instance } = &selection.piece
        && !st.doc.slices.get(*id).is_some_and(|slice| std::sync::Arc::ptr_eq(&slice.instance, instance))
    {
        app.ui.slices.preview = None;
        set_selection(app, None, None);
        return;
    }
    if previous.is_some_and(|old| old.bounds() == st.doc.bounds() && old.slices == st.doc.slices) {
        return;
    }
    match &selection.piece {
        SelectedPiece::Auto { bounds, layout: old } => {
            if *bounds != st.doc.bounds() || layout(&st.doc).ne(old.iter().copied()) {
                app.ui.slices.preview = None;
                set_selection(app, None, None);
            }
        }
        SelectedPiece::Stored { id, .. } => {
            let id = *id;
            let pieces = slices::resolve(&st.doc);
            let mut matches = pieces.iter().filter(|r| r.id == Some(id));
            // Several visible pieces can belong to the same stored slice.
            let next = matches.next().map(|first| matches.find(|r| r.number == number).unwrap_or(first).number);
            app.ui.slices.preview = None;
            set_selection(app, next, Some(id));
        }
    }
}

// ---------- commands ----------

/// The selected slice as a command target.
fn selected_target(app: &PhotocraftApp) -> Option<SliceTarget> {
    target_of(app, selected_number(app)?)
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
    let rect = resolved(app, selected_number(app)?)?.rect;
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
    let Some(piece) = resolved(app, n) else { return false };
    set_selection(app, Some(n), piece.id);
    true
}

/// Selects the stored slice `id` by the first number it resolves to now; nothing for `None` or a slice that shows nowhere.
pub(crate) fn select_stored(app: &mut PhotocraftApp, id: Option<u64>) {
    let id = id.and_then(|id| u32::try_from(id).ok());
    let number = id.and_then(|id| number_of(app, id));
    set_selection(app, number, id);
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
        SliceCommand::Delete => match selected_target(app) {
            Some(SliceTarget::Stored(id)) => app.run("slice.delete", json!({"slice": id})).map(|_| select_number(app, None)),
            // An auto slice is made from the user slices around it: it goes when they do.
            _ => Ok(()),
        },
        SliceCommand::Promote => match selected_target(app) {
            Some(target) => app.run("slice.promote", target.params()).map(|v| select_stored(app, v.get("slice").and_then(Value::as_u64))),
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
    let origin = selected_number(app).and_then(|n| resolved(app, n)).map(|r| origin_of(r.origin));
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
    let facts = StatesFacts { doc: app.session.active_tracked(), selected: selected_number(app), locked: app.session.file_menu.slices_locked };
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

/// Opens Slice Options for the selected slice (an auto slice is promoted on OK). A refusal is the
/// `Err` text.
pub(crate) fn open_options(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let n = selected_number(app).ok_or("select a slice with the Slice Select tool")?;
    let st = app.session.active().ok_or("no document")?;
    let r = slices::resolve(&st.doc).into_iter().find(|r| r.number == n).ok_or("no such slice")?;
    let v = photocraft_engine::slice_cmds::resolved_json(&st.doc, &r);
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
    let target = r.id.map_or(SliceTarget::Auto(n), SliceTarget::Stored);
    // HTML Text is offered only for a Table slice, so its value shows.
    let mut kinds = vec![SliceKind::Image, SliceKind::NoImage];
    if kind == SliceKind::HtmlText {
        kinds.push(SliceKind::HtmlText);
    }
    let id = app.framework.dialogs.open(SliceOptionsDialog::new(options.clone()).kinds(&kinds));
    app.ui.slices.options = Some((id, target, options));
    Ok(id)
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
        }
        Some(DialogResult::Ok(options)) => {
            app.ui.slices.options = None;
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
            match options.background {
                SliceBackground::Color(c) => {
                    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    params["background"] = json!(format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b)));
                }
                SliceBackground::None => params["background"] = json!("none"),
                SliceBackground::Matte => params["background"] = json!("matte"),
                _ => {}
            }
            match app.run("slice.set", params) {
                Ok(v) => select_number(app, v.get("number").and_then(Value::as_u64).map(|n| n as usize)),
                Err(e) => report(app, e),
            }
        }
        Some(DialogResult::Cancel) => app.ui.slices.options = None,
        Some(_) => {}
        None if app.framework.dialogs.get_by_id::<SliceOptionsDialog>(id).is_none() => app.ui.slices.options = None,
        None => {}
    }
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
                Ok(_) => select_number(app, None),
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
