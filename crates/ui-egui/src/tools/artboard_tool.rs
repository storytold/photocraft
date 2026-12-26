//! Artboard tool (Move group, V / ⇧V cycles with the Move tool): drag on an empty spot to draw a
//! new artboard, click a board to select it, drag it to move it with its contents, and drag the
//! selected board's edge and corner handles to resize it (⇧ on a corner keeps its proportions).
//! A board moves by its name label or its content; a press on an empty part of a board selects the
//! Move tool, which takes that drag (#19827). With the Move tool, a press on a board's name label selects the board and
//! this tool, which takes the press's drag (#25451).
//! Several selected boards move together and show no handles and no "+" buttons (#33193).
//! The "+" buttons beside the selected board's sides add a board of the same size there (⌥: a copy
//! with its contents). The options bar sets the selected board's size and switches on Add New
//! Artboard's placing mode (a click puts a board of the bar's size at the click).
//!
//! The boards, the handles and the "+" buttons are the framework's [`ArtboardOverlay`] and
//! [`AddBesideHandles`]; the pasteboard gestures are the framework's [`ArtboardTool`]. Both report
//! [`ArtboardEvent`]s, which [`apply`] turns into engine commands, so each gesture is one undo step.

// PLAN: the `craft::draw::ui::{artboard, add_beside}`, `craft::keymap::CommandRef` and
// `craft::ui::runtime::commands::CommandState` facade paths are assumed from the other `craft::` paths in this crate.

use craft::behavior::kurbo::{Rect as DocRect, Size, Vec2 as DocVec};
use craft::behavior::{Cursor, CursorIcon, EditEvent, GesturePhase, PaintedCursor, PointerGlyph};
use craft::draw::ui::add_beside::{AddBesideHandles, AddSide};
use craft::draw::ui::artboard::{ArtboardBackground as Shown, ArtboardCommand, ArtboardEvent, ArtboardItem, ArtboardOverlay, ArtboardRules, ArtboardTool};
use craft::keymap::CommandRef;
use craft::theme::Srgba;
use craft::ui::canvas::{ReadoutCorner, ShowReadouts, ToolHostResponse};
use craft::ui::contract::{Show as _, ghost};

use craft::ui::runtime::commands::CommandState;
use craft::ui::runtime::env::{Env, Label};
use photocraft_doc::{ArtboardBackground, Layer, LayerContent, LayerId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::canvas::tools::move_tool::MoveTool;
use crate::canvas::tools::{FamilyTool, ToolScope};
use crate::state::Tool;

pub(crate) mod bar;

/// Artboard tool state (serde: readable through the control channel). Every field but `adding` is
/// an option of the tool, which Reset Tool puts back to [`ArtboardToolUi::default`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtboardToolUi {
    /// Add New Artboard's placing mode: a click on empty canvas puts one board there and ends
    /// the mode (#11386, #33160).
    pub adding: bool,
    /// The size of the next board, with no board selected.
    pub width: u32,
    pub height: u32,
    /// The background of a board the tool draws: `white`, `black`, `transparent` or `custom`.
    pub background: String,
    /// `#rrggbb` of the `custom` background.
    pub background_color: String,
    /// The gear menu's four entries.
    pub auto_nest: bool,
    pub auto_size_canvas: bool,
    pub keep_relative_position: bool,
    pub shrinkwrap_on_save: bool,
}

impl Default for ArtboardToolUi {
    fn default() -> Self {
        let (_, width, height) = bar::DEFAULT_SIZE;
        Self {
            adding: false,
            width,
            height,
            background: "white".to_string(),
            background_color: "#ffffff".to_string(),
            auto_nest: true,
            auto_size_canvas: true,
            keep_relative_position: true,
            shrinkwrap_on_save: true,
        }
    }
}

fn edges(r: photocraft_geom::Rect) -> [i64; 4] {
    [i64::from(r.x0), i64::from(r.y0), i64::from(r.x1), i64::from(r.y1)]
}

/// `[x, y, width, height]` for the engine's `rect` param.
fn xywh(r: [i64; 4]) -> [i64; 4] {
    [r[0], r[1], r[2].saturating_sub(r[0]), r[3].saturating_sub(r[1])]
}

/// A framework pixel rect as `[x0, y0, x1, y1]`.
fn pixel_edges(r: DocRect) -> [i64; 4] {
    [r.x0.round() as i64, r.y0.round() as i64, r.x1.round() as i64, r.y1.round() as i64]
}

/// The selected board: the active layer's artboard, with its edges.
fn active_board(app: &PhotocraftApp) -> Option<(LayerId, [i64; 4])> {
    let st = app.session.active()?;
    let id = st.doc.artboard_of(st.active_layer?)?;
    Some((id, edges(st.doc.layer(id).and_then(Layer::artboard)?.rect)))
}

/// Whether layers inside board `id` are selected and nothing outside it: a click on the board's name then selects the
/// board itself (#25453). A selection that reaches outside the board stays as it is: not measured.
fn selected_inside(app: &PhotocraftApp, id: LayerId) -> bool {
    app.session.active().is_some_and(|st| {
        let selected = st.selected_layers();
        selected != [id] && selected.iter().all(|&layer| st.doc.artboard_of(layer) == Some(id))
    })
}

fn report(app: &mut PhotocraftApp, r: Result<Value, String>) {
    if let Err(e) = r {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The document's boards as the framework sees them in one pass.
#[derive(Default)]
pub(crate) struct Boards {
    /// Every board, in document order.
    pub(crate) items: Vec<ArtboardItem>,
    /// The selected boards' indices, the active board first when it is one of them.
    pub(crate) selected: Vec<usize>,
    /// The layer of each item.
    pub(crate) ids: Vec<LayerId>,
}

/// The framework's background of a document board.
fn shown_of(b: ArtboardBackground) -> Shown {
    match b {
        ArtboardBackground::Black => Shown::Black,
        ArtboardBackground::Transparent => Shown::Transparent,
        ArtboardBackground::Custom(c) => {
            let [r, g, b, a] = c.to_rgba8();
            Shown::Custom(Srgba::new(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, f32::from(a) / 255.0))
        }
        _ => Shown::White,
    }
}

/// The boards, rebuilt from the document each pass.
pub(crate) fn items(app: &PhotocraftApp) -> Boards {
    let mut out = Boards::default();
    let Some(st) = app.session.active() else { return out };
    let active = active_board(app).map(|b| b.0);
    // With several boards selected in the Layers panel all of them are, else the active layer's board alone (#33193).
    let picked: Vec<LayerId> = st.selected_layers().iter().copied().filter(|&id| st.doc.layer(id).and_then(Layer::artboard).is_some()).collect();
    let several = picked.len() > 1;
    for b in st.doc.artboards().iter() {
        let id = b.0;
        let r = b.2.rect;
        let name = st.doc.layer(id).map(|l| l.name.clone()).unwrap_or_default();
        let rect = DocRect::new(f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1));
        let mut item = ArtboardItem::new(name, rect);
        item.background = shown_of(b.2.background);
        item.content = content_rects(&st.doc, id);
        if Some(id) == active && (!several || picked.contains(&id)) {
            out.selected.insert(0, out.items.len());
        } else if several && picked.contains(&id) {
            out.selected.push(out.items.len());
        }
        out.items.push(item);
        out.ids.push(id);
    }
    out
}

/// Where board `id` has content: the whole bounds of each visible layer in it, whatever a pixel selection holds of it,
/// a group by its layers, in document pixels. A Fill layer without bounds of its own fills the whole board, unless a
/// Hide All mask hides it. A press there moves the board; a press on the rest of the board goes to the Move tool.
fn content_rects(doc: &photocraft_doc::Document, id: LayerId) -> Vec<DocRect> {
    let mut out = Vec::new();
    let board = doc.layer(id).and_then(Layer::artboard).map(|a| a.rect);
    let mut stack: Vec<&Layer> = doc.layer(id).and_then(Layer::children).unwrap_or_default().iter().collect();
    while let Some(layer) = stack.pop() {
        if !layer.visible {
            continue;
        }
        if let Some(children) = layer.children() {
            stack.extend(children);
        } else if let Some([x0, y0, x1, y1]) = photocraft_engine::snap::target_rect_of(doc, layer) {
            out.push(DocRect::new(x0, y0, x1, y1));
        } else if !hidden_by_mask(layer)
            && let (LayerContent::Fill(_), Some(r)) = (&layer.content, board)
        {
            out.push(DocRect::new(f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)));
        }
    }
    out
}

/// An enabled layer mask hides `layer` wherever nothing is painted on it: a Hide All mask at full density shows it
/// nowhere. The untouched pixels' value counts the density as `LayerMask::value` does, so a Hide All mask at density
/// 0 hides nothing, and a Reveal All mask shows it everywhere.
fn hidden_by_mask(layer: &Layer) -> bool {
    layer.mask.as_ref().is_some_and(|m| {
        let untouched = m.surface.default_pixel().first().copied().unwrap_or(0.0);
        m.enabled && 1.0 - m.density * (1.0 - untouched) <= 0.0
    })
}

/// The size a click places while Add New Artboard's mode is on.
fn placing_size(app: &PhotocraftApp) -> Option<Size> {
    app.ui.artboard_tool.adding.then(|| {
        let [w, h] = bar::bar_size(app);
        Size::new(w as f64, h as f64)
    })
}

fn configure(state: &mut ArtboardTool, boards: &Boards, placing: Option<Size>) {
    state.items(&boards.items).selected(&boards.selected).rules(ArtboardRules::PHOTOSHOP).placing(placing);
}

/// The Artboard family's tool for this pass. The borrowed state is a `CanvasTool` through the framework's
/// `impl CanvasTool for &mut T`.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut ArtboardTool, _host: CanvasHost) -> FamilyTool<'a> {
    let (boards, placing) = scope.with_app(|app| (items(app), placing_size(app)));
    configure(state, &boards, placing);
    Box::new(state)
}

/// Takes the tool's events after the host ran. A press on an empty part of a board selects the Move tool and hands it
/// the press: the host keeps the press open, so the Move tool takes its drag from the next pass (#19827). A press the
/// host already ended in the same pass (a quick click) leaves the Move tool nothing to take. The events go in the order
/// they came: those before a hand-off are applied before the Move tool is selected, which ends Add New Artboard's mode
/// (a click that placed a board in a slow pass still counts).
pub(crate) fn drain(app: &mut PhotocraftApp, state: &mut ArtboardTool, mover: &mut MoveTool, response: &ToolHostResponse) {
    let ended = matches!(response.gesture, Some(GesturePhase::Commit | GesturePhase::Cancel));
    let mut before = Vec::new();
    for event in state.take_events() {
        match event {
            ArtboardEvent::HandOff { at, mods, .. } => {
                apply(app, std::mem::take(&mut before));
                crate::tool_memory::select(app, Tool::Move);
                if !ended {
                    mover.take_over([at.x, at.y], mods);
                }
            }
            other => before.push(other),
        }
    }
    apply(app, before);
}

/// The overlay over the boards and the "+" buttons over the selected one, shown in the Canvas body before the tool
/// runs. Its events are applied here; a "+" answer goes to the tool, which reports it with the tool's own events, and
/// so do the snap lines of a board being moved, which the tool host draws as smart guides (#19826). The overlay
/// outlines the boards a move lines up with in the Smart Guides colour.
///
/// With the Move tool only the name labels take a press, on the active document's `own_canvas`: the press selects the
/// board and the Artboard tool, and goes on as that tool's (#25451).
pub(crate) fn show_overlay(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: egui::Rect, own_canvas: bool) {
    let move_labels = if own_canvas { move_label_cursor(app, ui.ctx()) } else { None };
    if (app.ui.tool != Tool::Artboard && move_labels.is_none()) || app.session.active().is_none() {
        return;
    }
    let boards = if move_labels.is_some() { move_label_boards(app) } else { items(app) };
    // ⌥ on a label drag copies the board (#25457); the tool's own drags keep `PHOTOSHOP`'s rules.
    let mut rules = ArtboardRules::PHOTOSHOP;
    rules.alt_copies = true;
    let mut overlay = ArtboardOverlay::new(tl!("Artboards"), &boards.items, &boards.selected).rules(rules);
    if let Some(color) = crate::canvas::snap_ui::smart_guide_color(app) {
        overlay = overlay.smart_guide_color(color);
    }
    if let Some(cursor) = move_labels {
        let shown = overlay.labels_only(cursor).show_at(ui, rect);
        show_move_distance(ui, &shown.events, shown.dragging);
        take_label_press(app, &boards, shown.events);
        return;
    }
    let overlay = overlay.show_at(ui, rect);
    show_move_distance(ui, &overlay.events, overlay.dragging);
    app.canvas_tools.artboard.overlay_snapped(overlay.snapped);
    // Several selected boards have no "+" buttons, as they have no handles (#33193).
    let one = if let [index] = boards.selected[..] { boards.items.get(index) } else { None };
    let added = one.filter(|_| !overlay.dragging).and_then(|item| {
        let shown = AddBesideHandles::new(tl!("Add artboard"), item.rect.abs()).show_at(ui, rect);
        shown.added.map(|side| (side, shown.copy))
    });
    if let Some((side, copy)) = added {
        // The tool names the board the button belongs to from its own snapshot, so give it this pass's.
        let placing = placing_size(app);
        configure(&mut app.canvas_tools.artboard, &boards, placing);
        app.canvas_tools.artboard.add_beside(side, copy);
    }
    apply(app, overlay.events);
}

/// While a board is dragged, the distance it has moved beside the pointer, as the Move tool shows it: the snapped offset,
/// so 0 px when the board snaps back (#25458). Show Transformation Values hides or places it like every value readout.
///
/// The overlay reports the offset only when it changes, so the canvas keeps the last one for the passes in between.
fn show_move_distance(ui: &egui::Ui, events: &[ArtboardEvent], dragging: bool) {
    let key = ui.scope_id().with("artboard-move-distance");
    if !dragging {
        ui.data_mut(|data| data.remove::<DocVec>(key));
        return;
    }
    let reported = events.iter().rev().find_map(|event| match event {
        ArtboardEvent::Move { event: EditEvent::Update { value, .. }, .. } => Some(*value),
        _ => None,
    });
    if let Some(by) = reported {
        ui.data_mut(|data| data.insert_temp(key, by));
    }
    // A resize drags without a move: no distance.
    let Some(by) = reported.or_else(|| ui.data(|data| data.get_temp::<DocVec>(key))) else { return };
    let Some(at) = craft::ui::runtime::pointer::frame(ui.ctx()).pos else { return };
    let root = Env::of_root(ui.ctx());
    if !root.view().get::<ShowReadouts>().0 {
        return;
    }
    let rows = crate::canvas::cam_preview::drag_readout([by.x.round() as i32, by.y.round() as i32]).map(|(arrow, value)| (Label::from(arrow), value));
    ghost::readout_at(ui.ctx(), &Env::of(ui).view(), at, &rows, root.view().get::<ReadoutCorner>());
}

/// The cursor the boards' name labels show while the Move tool takes presses on them, or `None` while it does not: with
/// another tool, with the names hidden, and where the press is something else's (a transform, a dialog, a type edit, the
/// held Space, selected pixels, which move from anywhere). ⇧ and ⌘ presses keep the Move tool's own meaning: not
/// measured. ⌥ copies the board, as with the Artboard tool.
fn move_label_cursor(app: &PhotocraftApp, ctx: &egui::Context) -> Option<Cursor> {
    let mods = craft::ui::runtime::pointer::mods(ctx);
    let taken = app.ui.tool != Tool::Move
        || !app.ui.view.shows(!app.session.prefs().artboard_names_hidden)
        || app.ui.transform.is_some()
        || app.ui.text_edit.is_some()
        || app.dialog_open()
        || crate::dialogs::canvas_input::armed(app).is_some()
        || app.canvas_tools.mover.has_active_press()
        || app.canvas_tools.momentary.held().is_some()
        || crate::move_ui::moves_selected_pixels_with(app, Tool::Move)
        || mods.cmd
        || mods.shift;
    if taken {
        return None;
    }
    Some(if mods.alt {
        Cursor::System(CursorIcon::Copy)
    } else {
        Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move)))
    })
}

/// [`items`] for the Move tool's label presses: a board that is hidden, locked or one of several selected ones has no
/// name, so no label to press (not measured: the Move tool keeps those presses).
fn move_label_boards(app: &PhotocraftApp) -> Boards {
    let mut boards = items(app);
    let Some(st) = app.session.active() else { return boards };
    let selected = |id: &LayerId| st.selected_layers().contains(id);
    let several = boards.ids.iter().filter(|id| selected(id)).count() > 1;
    for (item, id) in boards.items.iter_mut().zip(&boards.ids) {
        let pressable = st.doc.layer(*id).is_some_and(|l| l.visible && !(l.locks.all || l.locks.position || l.locks.artboard));
        if !pressable || (several && selected(id)) {
            item.name.clear();
        }
    }
    boards
}

/// Takes what the labels reported with the Move tool: the pressed board becomes the only selected layer and the
/// Artboard tool the current one. The overlay keeps the press, so its drag moves the board from the next pass on; events
/// after the press (a whole gesture in one pass) are applied here (#25451).
fn take_label_press(app: &mut PhotocraftApp, boards: &Boards, mut events: Vec<ArtboardEvent>) {
    let Some(at) = events.iter().position(|event| matches!(event, ArtboardEvent::Select { .. })) else { return };
    let ArtboardEvent::Select { indices, .. } = events.remove(at) else { return };
    let Some(id) = indices.first().and_then(|&i| boards.ids.get(i)).copied() else { return };
    if app.session.active().is_some_and(|st| st.selected_layers() != [id]) {
        let selected = app.run("layer.select", json!({"layer": id.0}));
        report(app, selected);
    }
    crate::tool_memory::select(app, Tool::Artboard);
    apply(app, events);
}

/// The `layer.artboard.addBeside` name of a side.
fn side_name(side: AddSide) -> &'static str {
    match side {
        AddSide::Top => "top",
        AddSide::Right => "right",
        AddSide::Bottom => "bottom",
        AddSide::Left | _ => "left",
    }
}

/// The value a finished edit ends with: a commit, or a value that arrived whole. Begin, Update and Cancel change
/// nothing (the overlay shows the drag).
fn finished<T: Copy>(event: &EditEvent<T>) -> Option<T> {
    match event {
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(*after),
        _ => None,
    }
}

/// The alerts of a resize, a drag and an arrow-key nudge of a board with Lock All (#33171), in our own words.
const RESIZE_LOCKED: &str = "Could not resize the artboard because it is locked.";
const MOVE_LOCKED: &str = "Could not move the artboard because it is locked.";
const NUDGE_LOCKED: &str = "Could not nudge the artboard because it is locked.";

/// Lock All is on for board `id`. Only the position locked is not measured: the tool still changes such a board.
fn board_locked(app: &PhotocraftApp, id: LayerId) -> bool {
    app.session.active().and_then(|st| st.doc.layer(id)).is_some_and(|l| l.locks.all)
}

/// Turns the framework's events into engine commands, one undo step each.
pub(crate) fn apply(app: &mut PhotocraftApp, events: Vec<ArtboardEvent>) {
    for event in events {
        let boards = items(app);
        let id_of = |i: usize| boards.ids.get(i).copied();
        let result = match event {
            ArtboardEvent::Draw(edit) => {
                let Some(rect) = finished(&edit).map(pixel_edges).filter(|r| r[2] > r[0] && r[3] > r[1]) else { continue };
                let mut params = bar::with_background(app, json!({"rect": xywh(rect)}));
                params["takeBackground"] = json!(true);
                // The tool's boards keep the canvas's exact growth (#14565: not measured for the tool).
                params["exactFit"] = json!(true);
                app.run("layer.new.artboard", params)
            }
            ArtboardEvent::Place { rect, .. } => {
                // A slow pass can bring a double click's two clicks at once; the first one ended the mode.
                if !app.ui.artboard_tool.adding {
                    continue;
                }
                let Some(st) = app.session.active() else { continue };
                let r = xywh(pixel_edges(rect));
                let mut params = json!({"rect": r, "exactFit": true});
                // The first board takes the Background in, as a drawn one does (#33188). Only then: a recorded step with
                // the param does not export as an action, and would convert the Background of the document it plays in.
                if st.doc.artboards().is_empty() && st.doc.background().is_some() {
                    params["takeBackground"] = json!(true);
                }
                // With no board selected the size is the tool option's, so the board keeps its preset name (the engine
                // stores it, and with an explicit `rect` the rect still decides the size).
                let preset = bar::preset_name(r[2], r[3]);
                if !preset.is_empty() && active_board(app).is_none() {
                    params["preset"] = json!(preset);
                }
                let placed = app.run("layer.new.artboard", bar::with_background(app, params));
                if placed.is_ok() {
                    app.ui.artboard_tool.adding = false;
                }
                placed
            }
            ArtboardEvent::Move { indices, event, copy, .. } => {
                let Some(by) = finished(&event) else { continue };
                let (dx, dy) = (by.x.round() as i64, by.y.round() as i64);
                if (dx, dy) == (0, 0) {
                    continue;
                }
                // An arrow key arrives as one `Set`, a drag as a gesture. An ⌥-drag leaves the originals where they are.
                if !copy && indices.iter().filter_map(|&i| id_of(i)).any(|id| board_locked(app, id)) {
                    let message = if matches!(event, EditEvent::Set { .. }) { tl!(NUDGE_LOCKED) } else { tl!(MOVE_LOCKED) };
                    crate::dialogs::alerts::alert(app, message);
                    continue;
                }
                // Several boards are selected layers: the whole layer selection moves, in one "Move" step that keeps
                // it (#33193).
                let [index] = indices[..] else {
                    let moved = if copy { copy_boards(app, None, dx, dy) } else { move_selected(app, dx, dy) };
                    report(app, moved);
                    continue;
                };
                let (Some(id), Some(item)) = (id_of(index), boards.items.get(index)) else { continue };
                let at = pixel_edges(item.rect);
                // ⌥ on a board's label drops a copy where the drag ends (#25457).
                if copy {
                    copy_boards(app, Some((id, at)), dx, dy)
                } else {
                    app.run("layer.artboard.set", json!({"layer": id.0, "x": at[0].saturating_add(dx), "y": at[1].saturating_add(dy), "historyName": "Move"}))
                }
            }
            ArtboardEvent::Resize { index, event, .. } => {
                let (Some(id), Some(rect)) = (id_of(index), finished(&event).map(pixel_edges)) else { continue };
                if board_locked(app, id) {
                    // A handle dragged back to where it was asks for no change, so it says nothing.
                    if boards.items.get(index).is_some_and(|item| pixel_edges(item.rect) != rect) {
                        crate::dialogs::alerts::alert(app, tl!(RESIZE_LOCKED));
                    }
                    continue;
                }
                // Resizing leaves the contents where they are, as in Photoshop.
                app.run("layer.artboard.set", json!({"layer": id.0, "rect": xywh(rect), "moveContents": false}))
            }
            ArtboardEvent::AddBeside { index, side, copy, .. } => {
                let Some(id) = id_of(index) else { continue };
                app.run("layer.artboard.addBeside", json!({"layer": id.0, "side": side_name(side), "duplicate": copy}))
            }
            ArtboardEvent::Select { indices, .. } => {
                let Some(&index) = indices.first() else { continue };
                let Some(id) = id_of(index) else { continue };
                // A click on a selected board keeps the selection, also with several selected (#33193).
                if boards.selected.contains(&index) && !selected_inside(app, id) {
                    continue;
                }
                app.run("layer.select", json!({"layer": id.0}))
            }
            // PLAN: assumed `ArtboardEvent::Delete { indices, .. }` (the tool's Delete key, S-T5).
            ArtboardEvent::Delete { indices, .. } => {
                let Some(id) = indices.first().copied().and_then(id_of) else { continue };
                app.run("layer.delete", json!({"layer": id.0}))
            }
            _ => continue,
        };
        report(app, result);
    }
}

/// Moves the selected layers and those linked to them whole, whatever mask is targeted, in one "Move" step.
fn move_selected(app: &mut PhotocraftApp, dx: i64, dy: i64) -> Result<Value, String> {
    // Naming `nest` marks a move by hand: Smart Objects in the boards keep their pixels.
    app.run("layer.translate", json!({"dx": dx, "dy": dy, "target": "layer", "nest": false}))
}

/// An ⌥-drag of a board's label by `dx`, `dy`: a copy of the board `one` (its id and edges) and its contents lands at the
/// dropped place, above the original, which stays where it was; with `None` a copy of every selected layer and those linked to one (#33193). The
/// copies are selected, and the copy and its move are one history state named "Move", as with the Move tool's ⌥-drag
/// (#25457).
fn copy_boards(app: &mut PhotocraftApp, one: Option<(LayerId, [i64; 4])>, dx: i64, dy: i64) -> Result<Value, String> {
    let Some(st) = app.session.active_mut() else { return Ok(json!({})) };
    // The copy's state is the one the fold keeps: with the history full the move's step would drop it with the oldest
    // state (and with a limit of two the fold would then leave no state to undo to). One more state is held until
    // the fold has left the two steps as one, which leaves the history within its limit.
    let limit = st.history.max_states;
    st.history.max_states = limit.saturating_add(1);
    let result = copy_and_move(app, one, dx, dy);
    if let Some(st) = app.session.active_mut() {
        st.history.max_states = limit;
    }
    result
}

/// [`copy_boards`] without the history's limit: the copy, its move, and the fold of both into the one "Move" state.
fn copy_and_move(app: &mut PhotocraftApp, one: Option<(LayerId, [i64; 4])>, dx: i64, dy: i64) -> Result<Value, String> {
    // Layers that can't move are refused before the copy: the copy's step would discard the Redo states, and taking
    // it back does not bring them back. The move runs on the copies, so the refusal is the engine's for them: the
    // copy of the Background is an ordinary layer without locks, so the Background does not block the drag, while
    // the copies of the other layers keep their locks.
    if one.is_none()
        && let Some(st) = app.session.active()
        && let Some(layer) = photocraft_engine::layer_multi_cmds::move_targets(&st.doc, st.selected_layers())
            .into_iter()
            .filter(|&id| !st.doc.is_background(id))
            .filter_map(|id| st.doc.layer(id))
            .find(|layer| photocraft_engine::layer_multi_cmds::locked_for_move(&st.doc, layer.id))
    {
        return Err(format!("layer \"{}\" is position-locked", layer.name));
    }
    let journal = app.session.journal.len();
    let copied = match one {
        Some((id, _)) => app.run("layer.duplicate", json!({"layer": id.0, "inPlace": true})),
        None => app.run("layer.duplicate", json!({"inPlace": true, "withLinks": true})),
    }?;
    // The copy's state, by its id: the move's step takes it as its past state. A count of steps would not do, as at
    // the history's limit a new step drops the oldest and the count stays, and in non-linear history the copy's step
    // also moved the later states in front of it.
    let copy_state = app.session.active().and_then(|st| st.history.row_id(st.history.past_len()));
    let Some(copy) = copied["layer"].as_u64() else { return Ok(copied) };
    let moved = match one {
        Some((_, at)) => app.run("layer.artboard.set", json!({"layer": copy, "x": at[0].saturating_add(dx), "y": at[1].saturating_add(dy)})),
        None => move_selected(app, dx, dy),
    };
    if moved.is_err() {
        // No copies left on top of the originals, and no Duplicate left for an Action being recorded.
        app.session.rollback();
        app.session.journal.truncate(journal);
        return moved;
    }
    if let Some(st) = app.session.active_mut() {
        let past = st.history.past_len();
        if past > 0 && st.history.row_id(past - 1) == copy_state {
            st.history.purge_last();
        }
        st.history.set_current_label(tl!("Move"));
    }
    moved
}

/// The states of the Artboard tool's commands: Add New Artboard is checked while the placing mode is on.
pub(crate) fn command_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    // PLAN: assumed `From<ArtboardCommand> for CommandRef` (the command derive).
    let state = CommandState::new().enabled(app.session.active().is_some()).checked(app.ui.artboard_tool.adding);
    vec![(ArtboardCommand::AddNew.into(), state)]
}

/// [`command_states`], derived from what it reads: whether a document is open, and the placing mode.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = (app.session.active().is_some(), app.ui.artboard_tool.adding);
    crate::app::framework::derived_states(app, name, &facts, || command_states(app))
}

/// Runs a fired Artboard command: Add New Artboard flips the placing mode and adds no board. `ctx` is the shape every
/// command source takes.
pub(crate) fn run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    let add_new: CommandRef = ArtboardCommand::AddNew.into();
    if *command != add_new {
        return false;
    }
    app.ui.artboard_tool.adding = !app.ui.artboard_tool.adding;
    true
}

/// The Artboard tool's options bar: the bar's members, then the gear menu. Add New Artboard and the Align menu are
/// members of the framework bar.
pub fn options_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) -> bool {
    if tool != Tool::Artboard {
        return false;
    }
    bar::show(app, ui);
    bar::gear(app, ui);
    true
}

#[cfg(test)]
#[path = "artboard_label_alt_copy_tests.rs"]
mod artboard_label_alt_copy_tests;
#[cfg(test)]
#[path = "artboard_label_click_selects_board_tests.rs"]
mod artboard_label_click_selects_board_tests;
#[cfg(test)]
#[path = "artboard_label_drag_history_tests.rs"]
mod artboard_label_drag_history_tests;
#[cfg(test)]
#[path = "artboard_label_shift_constrain_tests.rs"]
mod artboard_label_shift_constrain_tests;
#[cfg(test)]
#[path = "artboard_locked_tests.rs"]
mod artboard_locked_tests;
#[cfg(test)]
#[path = "artboard_move_readout_tests.rs"]
mod artboard_move_readout_tests;
#[cfg(test)]
#[path = "artboard_press_inside_tests.rs"]
mod artboard_press_inside_tests;
#[cfg(test)]
#[path = "artboard_smart_guides_tests.rs"]
mod smart_guides_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{ToolEvent, tool_event};

    fn app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.sync_views();
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        app.ui.tool = Tool::Artboard;
        app
    }

    fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
        let m = egui::Modifiers::NONE;
        tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
        tool_event(app, ToolEvent::Move { x: (from[0] + to[0]) / 2.0, y: (from[1] + to[1]) / 2.0, pressure: 1.0 }, m);
        tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
        tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
    }

    fn boards(app: &PhotocraftApp) -> Vec<photocraft_geom::Rect> {
        app.session.active().unwrap().doc.artboards().iter().map(|b| b.2.rect).collect()
    }

    fn steps(app: &PhotocraftApp) -> usize {
        app.session.active().unwrap().history.past_len()
    }

    /// Drawing on empty canvas makes a board; its right-edge handle resizes it in one undo step;
    /// dragging it from inside, on its content, moves it in one.
    #[test]
    fn artboard_tool_draws_resizes_and_moves_boards() {
        let mut app = app();
        let s0 = steps(&app);
        drag(&mut app, [20.0, 30.0], [120.0, 110.0]);
        assert_eq!(boards(&app), vec![photocraft_geom::Rect::new(20, 30, 120, 110)]);
        assert_eq!(steps(&app), s0 + 1);
        let st = app.session.active().unwrap();
        assert_eq!(st.active_layer, Some(st.doc.artboards()[0].0));
        // The right edge's handle.
        drag(&mut app, [120.0, 70.0], [160.0, 75.0]);
        assert_eq!(boards(&app), vec![photocraft_geom::Rect::new(20, 30, 160, 110)]);
        assert_eq!(steps(&app), s0 + 2);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(boards(&app), vec![photocraft_geom::Rect::new(20, 30, 120, 110)]);
        // From inside, on its content (the white background the board took in): the board moves. A press on an empty
        // part of a board goes to the Move tool (`artboard_press_inside_tests`, #19827).
        drag(&mut app, [60.0, 60.0], [70.0, 50.0]);
        assert_eq!(boards(&app), vec![photocraft_geom::Rect::new(30, 20, 130, 100)]);
        // A click on empty canvas draws nothing.
        drag(&mut app, [300.0, 250.0], [300.0, 250.0]);
        assert_eq!(boards(&app).len(), 1);
    }

    /// A "+" answer gives `layer.artboard.addBeside` for the side, in one undo step.
    #[test]
    fn a_plus_answer_adds_a_board_beside_the_selected_one() {
        let mut app = app();
        drag(&mut app, [20.0, 30.0], [120.0, 80.0]);
        let b = items(&app);
        configure(&mut app.canvas_tools.artboard, &b, None);
        app.canvas_tools.artboard.add_beside(AddSide::Right, false);
        let events = app.canvas_tools.artboard.take_events();
        let s0 = steps(&app);
        apply(&mut app, events);
        assert_eq!(boards(&app), vec![photocraft_geom::Rect::new(20, 30, 120, 80), photocraft_geom::Rect::new(220, 30, 320, 80)]);
        assert_eq!(steps(&app), s0 + 1);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(boards(&app).len(), 1);
    }
}
