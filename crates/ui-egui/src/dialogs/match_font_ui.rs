//! Type › Match Font… (#17510): its window, its box on the canvas and the list of similar fonts.
//!
//! The search is `photocraft_text::match_font` (#17511) on a thread of its own, so the canvas keeps
//! drawing while it runs; a new box or Type Option cancels the running one. A row's click previews
//! its face on the selected type layers without touching the document (`type_font_preview`); OK runs
//! `type.matchFont` with the row's name, which sets those layers in one "Set Character Style" state,
//! and makes the face the Type tool's default font. Cancel, Escape and the title bar's × drop the
//! preview. The box takes the canvas's presses while the window is open (`canvas_input`'s
//! `MatchFontBox` pick): a corner drag resizes it with the opposite corner fixed, a side drag moves
//! that side, a drag inside moves it, and every change searches again.

use std::collections::HashMap;

use craft::behavior::kurbo::Point;
use craft::behavior::{Cursor, CursorIcon, IconId};
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::canvas::ToolContext;
use craft::ui::contract::{Bind, Entry, LeastWidth, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::display::Text;
use craft::ui::form::Field;
use craft::ui::pickers::Select;
use craft::ui::primitives::{Draw, PaintShape, StrokeColor, StrokeWidth};
use photocraft_doc::DocId;
use photocraft_engine::type_match_font_cmds as cmds;
use photocraft_text::match_font::{FontMatch, MatchFontError, MatchFontJob, MatchScript};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::theme::Tokens;

pub(crate) const COMMAND: &str = cmds::COMMAND;
pub(crate) const CONTROL_ID: &str = "matchFont";
const TITLE: &str = "Match Font";
/// The narrowest the box gets, in document pixels: a side dragged past the opposite one stops here
/// instead of flipping the box (measured: about 6 px at 100 %).
pub(crate) const MIN_SIDE: f64 = 6.0;
/// How far from a handle a press still takes it, in screen points.
pub(crate) const HANDLE_REACH: f32 = 6.0;
/// The length of a corner bracket's arms and of a side bar, in screen points.
const HANDLE_SIZE: f32 = 10.0;
/// The size the row previews are drawn at, in pixels (measured: about 20 px).
const SAMPLE_PX: f32 = 20.0;
/// The size of the result list and of the instruction pane before the first search.
const PANE: egui::Vec2 = egui::vec2(330.0, 250.0);

/// One result row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    /// "Family Style", the name `type.matchFont` applies.
    pub(crate) name: String,
    pub(crate) family: String,
    pub(crate) style: String,
    pub(crate) favorite: bool,
}

impl Row {
    fn of(m: &FontMatch, favorites: &[String]) -> Self {
        Row { name: cmds::row_name(&m.family, &m.style), family: m.family.clone(), style: m.style.clone(), favorite: favorites.contains(&m.family) }
    }
}

/// The part of the box a press takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Inside,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Part {
    /// Which edges the part moves: (left, top, right, bottom).
    fn edges(self) -> (bool, bool, bool, bool) {
        match self {
            Part::Inside => (true, true, true, true),
            Part::Left => (true, false, false, false),
            Part::Right => (false, false, true, false),
            Part::Top => (false, true, false, false),
            Part::Bottom => (false, false, false, true),
            Part::TopLeft => (true, true, false, false),
            Part::TopRight => (false, true, true, false),
            Part::BottomLeft => (true, false, false, true),
            Part::BottomRight => (false, false, true, true),
        }
    }

    fn cursor(self) -> CursorIcon {
        match self {
            Part::Inside => CursorIcon::Move,
            Part::Left | Part::Right => CursorIcon::ResizeHorizontal,
            Part::Top | Part::Bottom => CursorIcon::ResizeVertical,
            Part::TopLeft | Part::BottomRight => CursorIcon::ResizeNwSe,
            Part::TopRight | Part::BottomLeft => CursorIcon::ResizeNeSw,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BoxDrag {
    part: Part,
    start: [f64; 2],
    from: [f64; 4],
}

/// The open window.
struct Open {
    doc: DocId,
    /// The session's active-document generation when the window opened: a switch to another
    /// document closes the window as Cancel does.
    generation: u64,
    /// The box in document pixels: left, top, right, bottom.
    area: [f64; 4],
    /// The running search.
    job: Option<MatchFontJob>,
    /// The last finished search's rows; `None` before the first one.
    rows: Option<Vec<Row>>,
    /// The highlighted row: the first one after a search, or the one clicked.
    selected: Option<usize>,
    drag: Option<BoxDrag>,
    /// Each row's preview, by row name; `None` when the face draws nothing.
    samples: HashMap<String, Option<egui::TextureHandle>>,
}

/// Match Font's state: the Type Option, kept for the session, and the open window.
#[derive(Default)]
pub(crate) struct MatchFontUi {
    script: MatchScript,
    open: Option<Open>,
}

fn script_label(script: MatchScript) -> &'static str {
    match script {
        MatchScript::Roman => tl!("Roman"),
        MatchScript::Japanese => tl!("Japanese"),
    }
}

/// Whether the command can run now: a document is open and no text is being edited.
pub(crate) fn enabled(app: &PhotocraftApp) -> bool {
    app.ui.text_edit.is_none() && app.session.is_enabled(COMMAND)
}

/// Opens the window with the box at its default place (centred, 80 % × 75 % of the canvas), every
/// time; the Type Option stays as it was left.
pub(crate) fn open(app: &mut PhotocraftApp) -> Result<Value, String> {
    sync(app);
    if !enabled(app) {
        return Err(tl!("Match Font is not available right now").into());
    }
    if app.match_font.open.is_none() {
        let st = app.session.active().ok_or("no document open")?;
        let [x, y, w, h] = cmds::default_box(st.doc.size.width, st.doc.size.height);
        app.match_font.open = Some(Open {
            doc: st.doc.id,
            generation: app.session.active_generation(),
            area: [x, y, x + w, y + h],
            job: None,
            rows: None,
            selected: None,
            drag: None,
            samples: HashMap::new(),
        });
    }
    Ok(json!({"dialog": CONTROL_ID}))
}

/// The window is open over the active document.
pub(crate) fn is_open(app: &PhotocraftApp) -> bool {
    app.match_font.open.as_ref().is_some_and(|open| current(app, open))
}

fn current(app: &PhotocraftApp, open: &Open) -> bool {
    open.generation == app.session.active_generation() && app.session.active().is_some_and(|st| st.doc.id == open.doc)
}

/// Closes a window whose document is no longer the active one, as Cancel does.
fn sync(app: &mut PhotocraftApp) {
    if app.match_font.open.as_ref().is_some_and(|open| !current(app, open)) {
        cancel(app);
    }
}

/// Cancel, Escape or the title bar's ×: the preview is dropped and nothing changes.
pub(crate) fn cancel(app: &mut PhotocraftApp) {
    // Dropping the job cancels the search.
    if app.match_font.open.take().is_some() {
        crate::type_font_preview::clear(app);
    }
}

/// OK: the highlighted row's face on the selected type layers (one "Set Character Style" state)
/// and as the Type tool's default font. With no row (nothing found) the window just closes.
pub(crate) fn confirm(app: &mut PhotocraftApp) -> Result<Value, String> {
    sync(app);
    let open = app.match_font.open.as_ref().ok_or("Match Font is closed")?;
    let rows = open.rows.as_ref().ok_or_else(|| tl!("Search for similar fonts first").to_string())?;
    let row = open.selected.and_then(|i| rows.get(i)).cloned();
    crate::type_font_preview::clear(app);
    let Some(row) = row else {
        cancel(app);
        return Ok(Value::Null);
    };
    let reply = app.run(COMMAND, json!({"font": row.name}));
    if let Ok(reply) = &reply {
        let applied = &reply["applied"];
        crate::type_tool::apply_defaults(app, &json!({"font": applied["family"], "fontStyle": applied["style"]}));
    }
    cancel(app);
    reply
}

/// Starts a search of the box with the Type Option; a running one is cancelled.
fn start_search(app: &mut PhotocraftApp) {
    let script = app.match_font.script;
    let Some(open) = app.match_font.open.as_mut() else { return };
    let Some(st) = app.session.active().filter(|st| st.doc.id == open.doc) else { return };
    let [x0, y0, x1, y1] = open.area;
    let rect = cmds::box_rect([x0, y0, x1 - x0, y1 - y0]);
    let composite = cmds::search_composite(&st.doc, rect);
    open.job = Some(MatchFontJob::spawn(photocraft_text::engine_like_shared, composite, st.doc.bounds(), rect, script));
}

/// Takes the running search's result once it is there. The first row is highlighted, without
/// previewing it: the canvas keeps the preview it had.
fn poll(app: &mut PhotocraftApp) {
    let Some(result) = app.match_font.open.as_ref().and_then(|open| open.job.as_ref()).and_then(MatchFontJob::try_result) else { return };
    finish(app, result);
}

/// Waits for the running search (automation, tests).
fn wait(app: &mut PhotocraftApp) {
    if let Some(job) = app.match_font.open.as_mut().and_then(|open| open.job.take()) {
        let result = job.wait();
        finish(app, result);
    }
}

fn finish(app: &mut PhotocraftApp, result: Result<Vec<FontMatch>, MatchFontError>) {
    let favorites = photocraft_engine::font_library_cmds::favorite_fonts(&app.session);
    let Some(open) = app.match_font.open.as_mut() else { return };
    open.job = None;
    match result {
        Ok(found) => {
            open.rows = Some(found.iter().map(|m| Row::of(m, &favorites)).collect());
            open.selected = (!found.is_empty()).then_some(0);
        }
        // A newer search replaced it.
        Err(MatchFontError::Cancelled) => {}
        Err(error) => {
            open.rows = Some(Vec::new());
            open.selected = None;
            app.ui.status = error.to_string();
            app.ui.status_error = true;
        }
    }
}

/// Highlights row `index` and previews its face on the selected type layers. With no type layer
/// selected nothing visible changes.
pub(crate) fn select(app: &mut PhotocraftApp, index: usize) -> Result<(), String> {
    let open = app.match_font.open.as_mut().ok_or("Match Font is closed")?;
    let row = open.rows.as_ref().and_then(|rows| rows.get(index)).cloned().ok_or("no such result")?;
    open.selected = Some(index);
    let layers = cmds::selected_type_layers(&app.session);
    let face = cmds::resolve_face(&mut photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()), &row.name);
    match face {
        Some(face) if !layers.is_empty() => crate::type_font_preview::set_face(app, layers, face.family, face.props),
        _ => crate::type_font_preview::clear(app),
    }
    Ok(())
}

/// The star of row `index`: the family's favourite (`type.font.favorite`) is toggled, and the row
/// is selected too.
fn toggle_favorite(app: &mut PhotocraftApp, index: usize) -> Result<(), String> {
    let family = app.match_font.open.as_ref().and_then(|open| open.rows.as_ref()?.get(index)).map(|row| row.family.clone()).ok_or("no such result")?;
    let reply = app.run("type.font.favorite", json!({"family": family}))?;
    let on = reply["favorite"].as_bool().unwrap_or(false);
    if let Some(rows) = app.match_font.open.as_mut().and_then(|open| open.rows.as_mut()) {
        for row in rows.iter_mut().filter(|row| row.family == family) {
            row.favorite = on;
        }
    }
    select(app, index)
}

/// A new Type Option: kept for the session, and searched at once once a search has run.
fn set_script(app: &mut PhotocraftApp, script: MatchScript) {
    if app.match_font.script == script {
        return;
    }
    app.match_font.script = script;
    if app.match_font.open.as_ref().is_some_and(|open| open.rows.is_some() || open.job.is_some()) {
        start_search(app);
    }
}

/// A new box (left, top, right, bottom), at least [`MIN_SIDE`] wide and high; any change searches again.
fn set_area(app: &mut PhotocraftApp, area: [f64; 4]) {
    let Some(open) = app.match_font.open.as_mut() else { return };
    let area = [area[0], area[1], area[2].max(area[0] + MIN_SIDE), area[3].max(area[1] + MIN_SIDE)];
    if open.area == area {
        return;
    }
    open.area = area;
    start_search(app);
}

// ------------------------------------------------------------------ the box on the canvas

/// The part of `area` at document point `at`; `reach` is [`HANDLE_REACH`] in document units.
pub(crate) fn part_at(area: [f64; 4], at: [f64; 2], reach: f64) -> Option<Part> {
    let [x0, y0, x1, y1] = area;
    let [x, y] = at;
    let near = |v: f64, edge: f64| (v - edge).abs() <= reach;
    let within = |v: f64, a: f64, b: f64| v >= a - reach && v <= b + reach;
    let (left, right, top, bottom) = (near(x, x0), near(x, x1), near(y, y0), near(y, y1));
    let corner = match (left, right, top, bottom) {
        (true, _, true, _) => Some(Part::TopLeft),
        (_, true, true, _) => Some(Part::TopRight),
        (true, _, _, true) => Some(Part::BottomLeft),
        (_, true, _, true) => Some(Part::BottomRight),
        _ => None,
    };
    if corner.is_some() {
        return corner;
    }
    if within(y, y0, y1) && left {
        return Some(Part::Left);
    }
    if within(y, y0, y1) && right {
        return Some(Part::Right);
    }
    if within(x, x0, x1) && top {
        return Some(Part::Top);
    }
    if within(x, x0, x1) && bottom {
        return Some(Part::Bottom);
    }
    (x > x0 && x < x1 && y > y0 && y < y1).then_some(Part::Inside)
}

/// The box `from` after `part` was dragged by `by` document pixels: the opposite corner or side
/// stays, and a side dragged past the opposite one stops [`MIN_SIDE`] from it (the box never flips).
pub(crate) fn dragged(from: [f64; 4], part: Part, by: [f64; 2]) -> [f64; 4] {
    let [x0, y0, x1, y1] = from;
    let (dx, dy) = (by[0].round(), by[1].round());
    if part == Part::Inside {
        return [x0 + dx, y0 + dy, x1 + dx, y1 + dy];
    }
    let (l, t, r, b) = part.edges();
    let left = if l { (x0 + dx).min(x1 - MIN_SIDE) } else { x0 };
    let right = if r { (x1 + dx).max(x0 + MIN_SIDE) } else { x1 };
    let top = if t { (y0 + dy).min(y1 - MIN_SIDE) } else { y0 };
    let bottom = if b { (y1 + dy).max(y0 + MIN_SIDE) } else { y1 };
    [left, top, right, bottom]
}

/// [`HANDLE_REACH`] in document units around screen point `pos`.
pub(crate) fn reach(cx: &ToolContext<'_>, pos: egui::Pos2) -> f64 {
    cx.space().map_or(f64::from(HANDLE_REACH), |space| {
        let (a, b) = (space.view.to_doc(pos), space.view.to_doc(pos + egui::vec2(HANDLE_REACH, 0.0)));
        (b - a).hypot()
    })
}

/// A press on the canvas at `at`: a handle or the inside starts a drag. Every press is the box's
/// while the window is open (the window is modal), so the tools never see it.
pub(crate) fn press(app: &mut PhotocraftApp, at: [f64; 2], reach: f64) -> bool {
    if let Some(open) = app.match_font.open.as_mut() {
        open.drag = part_at(open.area, at, reach).map(|part| BoxDrag { part, start: at, from: open.area });
    }
    true
}

/// A drag step at `at`: the box follows it.
pub(crate) fn drag(app: &mut PhotocraftApp, at: [f64; 2]) {
    let Some(open) = app.match_font.open.as_mut() else { return };
    let Some(d) = open.drag else { return };
    open.area = dragged(d.from, d.part, [at[0] - d.start[0], at[1] - d.start[1]]);
}

/// The release: a changed box searches again.
pub(crate) fn release(app: &mut PhotocraftApp, at: [f64; 2]) {
    drag(app, at);
    let Some(open) = app.match_font.open.as_mut() else { return };
    if let Some(d) = open.drag.take()
        && d.from != open.area
    {
        start_search(app);
    }
}

/// Ends a drag without a release (the gesture was cancelled): the box goes back.
pub(crate) fn cancel_drag(app: &mut PhotocraftApp) {
    if let Some(open) = app.match_font.open.as_mut()
        && let Some(d) = open.drag.take()
    {
        open.area = d.from;
    }
}

/// The pointer over the box: the resize arrows over a handle, the move cross inside.
pub(crate) fn cursor(app: &PhotocraftApp, at: Option<[f64; 2]>, reach: f64) -> Cursor {
    let Some(open) = app.match_font.open.as_ref() else { return Cursor::System(CursorIcon::Default) };
    let part = open.drag.map(|d| d.part).or_else(|| at.and_then(|at| part_at(open.area, at, reach)));
    Cursor::System(part.map_or(CursorIcon::Default, Part::cursor))
}

/// The veil over everything outside the box, the box's thin frame and its 8 handles (4 corner
/// brackets, 4 side bars; hidden while the box is at its narrowest).
pub(crate) fn paint(app: &PhotocraftApp, draw: &Draw<'_>, cx: &ToolContext<'_>) {
    let Some(open) = app.match_font.open.as_ref() else { return };
    let (Some(space), Some(style)) = (cx.space(), cx.style()) else { return };
    let view = &space.view;
    let screen = |x: f64, y: f64| view.to_screen(Point::new(x, y));
    let [x0, y0, x1, y1] = open.area;
    // The document rectangle the canvas on screen covers (any view rotation), grown to the box.
    let corners = [cx.rect.left_top(), cx.rect.right_top(), cx.rect.right_bottom(), cx.rect.left_bottom()].map(|p| view.to_doc(p));
    let (mut dx0, mut dy0, mut dx1, mut dy1) = corners
        .iter()
        .fold((f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |(a, b, c, d), p| (a.min(p.x), b.min(p.y), c.max(p.x), d.max(p.y)));
    (dx0, dy0, dx1, dy1) = (dx0.min(x0), dy0.min(y0), dx1.max(x1), dy1.max(y1));
    let veil = style.color(style.tokens.color.surface.scrim);
    for [a, b, c, d] in [[dx0, dy0, dx1, y0], [dx0, y1, dx1, dy1], [dx0, y0, x0, y1], [x1, y0, dx1, y1]] {
        if c > a && d > b {
            draw.fill(&PaintShape::Polygon(vec![screen(a, b), screen(c, b), screen(c, d), screen(a, d)]), veil);
        }
    }
    let ink = StrokeColor::Theme(style.color(style.tokens.color.overlay.stroke));
    let halo = StrokeColor::Theme(style.color(style.tokens.color.overlay.halo));
    let frame = PaintShape::Polygon(vec![screen(x0, y0), screen(x1, y0), screen(x1, y1), screen(x0, y1)]);
    draw.stroke(&frame, StrokeWidth::Medium, halo);
    draw.stroke(&frame, StrokeWidth::Hairline, ink);
    if x1 - x0 <= MIN_SIDE || y1 - y0 <= MIN_SIDE {
        return;
    }
    let (tl, tr, br, bl) = (screen(x0, y0), screen(x1, y0), screen(x1, y1), screen(x0, y1));
    let toward = |from: egui::Pos2, to: egui::Pos2| from + (to - from).normalized() * HANDLE_SIZE;
    let mut handles: Vec<Vec<egui::Pos2>> = Vec::new();
    for (corner, along, across) in [(tl, tr, bl), (tr, br, tl), (br, bl, tr), (bl, tl, br)] {
        handles.push(vec![toward(corner, along), corner, toward(corner, across)]);
    }
    for (a, b) in [(tl, tr), (tr, br), (br, bl), (bl, tl)] {
        let mid = a + (b - a) / 2.0;
        handles.push(vec![mid - (b - a).normalized() * HANDLE_SIZE / 2.0, mid + (b - a).normalized() * HANDLE_SIZE / 2.0]);
    }
    for handle in handles {
        draw.stroke(&PaintShape::Path(handle.clone()), StrokeWidth::Thick, halo);
        draw.stroke(&PaintShape::Path(handle), StrokeWidth::Medium, ink);
    }
}

// ------------------------------------------------------------------ the window

/// Escape cancels the window.
pub(crate) fn escape(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    if app.match_font.open.is_some() && app.framework.dialogs.stack().top().is_none() && !egui::Popup::is_any_open(ctx) && crate::window_keys::take_escape(ctx)
    {
        cancel(app);
        return true;
    }
    false
}

/// What the window and the box hold, for `ui.inspect`.
pub(crate) fn inspect(app: &PhotocraftApp) -> Option<Value> {
    let open = app.match_font.open.as_ref().filter(|open| current(app, open))?;
    let [x0, y0, x1, y1] = open.area;
    let rows = open.rows.as_ref();
    let results: Vec<Value> = rows
        .map(|rows| rows.iter().map(|r| json!({"name": r.name, "family": r.family, "style": r.style, "favorite": r.favorite})).collect())
        .unwrap_or_default();
    Some(json!({
        "id": CONTROL_ID,
        "kind": CONTROL_ID,
        "title": TITLE,
        "script": cmds::script_name(app.match_font.script),
        "box": [x0, y0, x1 - x0, y1 - y0],
        "searching": open.job.is_some(),
        "searched": rows.is_some(),
        "found": rows.map(|rows| !rows.is_empty()),
        "results": results,
        "selected": open.selected.and_then(|i| rows?.get(i)).map(|r| r.name.clone()),
        "previewing": crate::type_font_preview::shown_family(app),
        "okEnabled": rows.is_some(),
    }))
}

/// `ui.dialog.set` on the window: `script` ("roman" or "japanese"), `box` ([x, y, width, height]),
/// `font` (selects and previews the result of that name) or `favorite` (a result's name: its star).
pub(crate) fn set_field(app: &mut PhotocraftApp, key: &str, value: Value) -> Result<Value, String> {
    sync(app);
    if app.match_font.open.is_none() {
        return Err("Match Font is closed".into());
    }
    match key {
        "script" => {
            let script = value.as_str().and_then(cmds::script_of).ok_or("`script` must be \"roman\" or \"japanese\"")?;
            set_script(app, script);
        }
        "box" => {
            let [x, y, w, h] = cmds::parse_box(&json!({"box": value})).map_err(|e| e.to_string())?.ok_or("`box` must be [x, y, width, height]")?;
            set_area(app, [x, y, x + w, y + h]);
        }
        "font" | "favorite" => {
            let name = value.as_str().ok_or("pass a result's name")?;
            let index = app
                .match_font
                .open
                .as_ref()
                .and_then(|open| open.rows.as_ref()?.iter().position(|row| row.name == name))
                .ok_or_else(|| format!("no result is named \"{name}\""))?;
            if key == "font" { select(app, index)? } else { toggle_favorite(app, index)? }
        }
        _ => return Err(format!("unknown Match Font field `{key}`")),
    }
    Ok(inspect(app).unwrap_or(Value::Null))
}

/// `ui.dialog.confirm` on the window: `search` runs the search on the box and waits for it (the
/// Match Font button, or a search after a change); `ok` (the default) is OK.
pub(crate) fn command(app: &mut PhotocraftApp, action: &str) -> Result<Value, String> {
    sync(app);
    match action {
        "search" => {
            if app.match_font.open.is_none() {
                return Err("Match Font is closed".into());
            }
            if app.match_font.open.as_ref().is_some_and(|open| open.job.is_none()) {
                start_search(app);
            }
            wait(app);
            Ok(inspect(app).unwrap_or(Value::Null))
        }
        "ok" => confirm(app),
        _ => Err(format!("unknown Match Font action `{action}`")),
    }
}

/// The preview of a row's face: "Sample" (文字もじモジ for a Japanese search) in that face at
/// [`SAMPLE_PX`], in the text colour. `None` while the fonts are still being read.
fn sample(ctx: &egui::Context, row: &Row, script: MatchScript, ink: egui::Color32) -> Option<Option<egui::TextureHandle>> {
    let engine = photocraft_text::try_shared()?;
    let face = cmds::resolve_face(&mut engine.lock().unwrap_or_else(|e| e.into_inner()), &row.name);
    let Some(face) = face else { return Some(None) };
    let text = match script {
        MatchScript::Roman => "Sample",
        MatchScript::Japanese => "文字もじモジ",
    };
    let mut style = photocraft_doc::text::CharStyle { size_pt: SAMPLE_PX, ..Default::default() };
    // Resolving the face takes the engine's lock itself: not held here.
    photocraft_engine::type_cmds::apply_char_props(&mut style, &face.props);
    let layer = photocraft_doc::TextLayer { text: text.into(), runs: vec![photocraft_doc::text::TextRun { len: text.len(), style }], ..Default::default() };
    let (_, rendered) = engine.lock().unwrap_or_else(|e| e.into_inner()).render(&layer, 72.0, photocraft_color::PixelFormat::GRAYA8);
    let r = rendered.rect;
    if r.is_empty() || r.width() > 2048 || r.height() > 512 {
        return Some(None);
    }
    let (w, h) = (r.width() as usize, r.height() as usize);
    let mut px = vec![[0.0f32; 4]; w * h];
    rendered.surface.read_rgba_into(r, &mut px);
    let pixels = px
        .iter()
        .map(|p| {
            let a = if p[3].is_finite() { p[3].clamp(0.0, 1.0) } else { 0.0 };
            egui::Color32::from_rgba_unmultiplied(ink.r(), ink.g(), ink.b(), (a * f32::from(ink.a())).round() as u8)
        })
        .collect();
    let image = egui::ColorImage::new([w, h], pixels);
    Some(Some(ctx.load_texture(format!("match-font-sample:{}", row.name), image, egui::TextureOptions::LINEAR)))
}

/// What a pass of the window asks for.
#[derive(Default)]
struct Asked {
    script: Option<MatchScript>,
    search: bool,
    select: Option<usize>,
    star: Option<usize>,
    ok: bool,
    cancel: bool,
}

/// The window, while it is open.
pub(super) fn show(app: &mut PhotocraftApp, ctx: &egui::Context) {
    sync(app);
    poll(app);
    let script = app.match_font.script;
    let Some(open) = app.match_font.open.as_mut() else { return };
    let t = Tokens::get(ctx);
    if open.job.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    // Each row's preview, made once.
    if let Some(rows) = open.rows.as_ref() {
        for row in rows {
            if !open.samples.contains_key(&row.name)
                && let Some(texture) = sample(ctx, row, script, t.text)
            {
                open.samples.insert(row.name.clone(), texture);
            }
        }
    }
    let ok_enabled = open.rows.is_some();
    let mut asked = Asked::default();
    // OK is the default button: Enter answers it.
    if ok_enabled && !egui::Popup::is_any_open(ctx) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
        asked.ok = true;
    }
    let mut keep_open = true;
    egui::Window::new(tl!(TITLE))
        .id(egui::Id::unique("photocraft.match-font"))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .open(&mut keep_open)
        .default_pos(ctx.content_rect().center() - egui::vec2(PANE.x / 2.0 + 14.0, PANE.y / 2.0 + 60.0))
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.card).inner_margin(egui::Margin::same(14)))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                Text::new(tl!("Results for similar fonts:")).show(ui);
                if open.job.is_none() && open.rows.as_ref().is_some_and(Vec::is_empty) {
                    ui.colored_label(t.warning, "⚠");
                    Text::new(tl!("Couldn't find the text")).show(ui);
                }
            });
            ui.add_space(4.0);
            let entries = [MatchScript::Roman, MatchScript::Japanese].map(|option| Entry::new(option, script_label(option)));
            let label = tl!("Type Option");
            let picked =
                Field::new(label).show(ui, |ui, _| Select::new(label, Bind::given(script), &entries).show(ui).events.committed().copied()).inner.flatten();
            if let Some(chosen) = picked.filter(|chosen| *chosen != script) {
                asked.script = Some(chosen);
            }
            ui.add_space(6.0);
            let (pane, _) = ui.allocate_exact_size(PANE, egui::Sense::hover());
            ui.scope_builder(egui::UiBuilder::new().max_rect(pane), |ui| {
                if open.rows.is_none() && open.job.is_none() {
                    instructions(ui, &t, script, &mut asked);
                } else {
                    results(ui, &t, open, &mut asked);
                }
            });
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if clicked(&Button::new(tl!("OK")).least_width(LeastWidth::DialogButton).enabled(ok_enabled).show(ui)) {
                    asked.ok = true;
                }
                if clicked(&Button::new(tl!("Cancel")).least_width(LeastWidth::DialogButton).show(ui)) {
                    asked.cancel = true;
                }
            });
        });
    if !keep_open {
        asked.cancel = true;
    }
    act(app, asked);
}

fn act(app: &mut PhotocraftApp, asked: Asked) {
    let report = |app: &mut PhotocraftApp, result: Result<(), String>| {
        if let Err(error) = result {
            app.ui.status = error;
            app.ui.status_error = true;
        }
    };
    if asked.cancel {
        cancel(app);
        return;
    }
    if let Some(script) = asked.script {
        set_script(app, script);
    }
    if asked.search {
        start_search(app);
    }
    if let Some(index) = asked.star {
        let r = toggle_favorite(app, index);
        report(app, r);
    } else if let Some(index) = asked.select {
        let r = select(app, index);
        report(app, r);
    }
    if asked.ok {
        let r = confirm(app).map(|_| ());
        report(app, r);
    }
}

/// The pane before the first search: what to do, a picture of a box around three lines of text
/// (for Japanese, horizontal and vertical text), and the Match Font button.
fn instructions(ui: &mut egui::Ui, t: &Tokens, script: MatchScript, asked: &mut Asked) {
    ui.vertical_centered(|ui| {
        ui.add_space(8.0);
        ui.add(egui::Label::new(tl!("Adjust the text selection box to include up to 3 lines of text.")).wrap());
        ui.add_space(8.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(PANE.x - 40.0, 120.0), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        let line = egui::Stroke::new(5.0, t.text_faint);
        let frame = egui::Stroke::new(1.0, t.text_dim);
        let paragraph = |area: egui::Rect, vertical: bool| {
            let lines = 5;
            for i in 0..lines {
                let at = (i as f32 + 0.5) / lines as f32;
                let short = if i == lines - 1 { 0.6 } else { 1.0 };
                let (a, b) = if vertical {
                    let x = area.right() - at * area.width();
                    (egui::pos2(x, area.top() + 6.0), egui::pos2(x, area.top() + 6.0 + (area.height() - 12.0) * short))
                } else {
                    let y = area.top() + at * area.height();
                    (egui::pos2(area.left() + 6.0, y), egui::pos2(area.left() + 6.0 + (area.width() - 12.0) * short, y))
                };
                painter.line_segment([a, b], line);
            }
            // The box around the first three lines.
            let boxed = if vertical {
                egui::Rect::from_min_max(egui::pos2(area.right() - area.width() * 0.6, area.top()), area.right_bottom())
            } else {
                egui::Rect::from_min_max(area.left_top(), egui::pos2(area.right(), area.top() + area.height() * 0.6))
            };
            painter.rect_stroke(boxed, 0.0, frame, egui::StrokeKind::Middle);
        };
        match script {
            MatchScript::Roman => paragraph(rect.shrink2(egui::vec2(40.0, 4.0)), false),
            MatchScript::Japanese => {
                let (left, right) = rect.shrink(4.0).split_left_right_at_fraction(0.5);
                paragraph(left.shrink(6.0), false);
                paragraph(right.shrink(6.0), true);
            }
        }
        ui.add_space(10.0);
        if clicked(&Button::new(tl!("Match Font")).show(ui)) {
            asked.search = true;
        }
    });
}

/// The result list: "Searching fonts..." while a search runs, then each row's star, name, font
/// technology mark and preview.
fn results(ui: &mut egui::Ui, t: &Tokens, open: &Open, asked: &mut Asked) {
    egui::Frame::new().fill(t.field).stroke(egui::Stroke::new(1.0, t.field_border)).show(ui, |ui| {
        ui.set_min_size(PANE - egui::vec2(2.0, 2.0));
        if open.job.is_some() {
            ui.vertical_centered(|ui| {
                ui.add_space(6.0);
                ui.label(tl!("Searching fonts..."));
            });
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (i, row) in open.rows.iter().flatten().enumerate() {
                ui.horizontal(|ui| {
                    let label = format!("{}: {}", tl!("Favorite"), row.name);
                    let icon = if row.favorite { "star_filled" } else { "star" };
                    let star = ToggleButton::new(label.clone(), Bind::given(row.favorite))
                        .id_salt(("favorite", &row.name))
                        .icon(IconId::new(icon))
                        .icon_only()
                        .tooltip(label)
                        .show(ui);
                    if star.value().is_some_and(|&favorite| favorite != row.favorite) {
                        asked.star = Some(i);
                    }
                    if ui.selectable_label(open.selected == Some(i), row.name.as_str()).clicked() {
                        asked.select = Some(i);
                    }
                    // Every face listed is an OpenType font.
                    ui.colored_label(t.text_dim, "O").on_hover_text(tl!("OpenType"));
                    if let Some(Some(texture)) = open.samples.get(&row.name) {
                        let size = texture.size_vec2();
                        ui.image((texture.id(), size * (SAMPLE_PX * 1.4 / size.y.max(1.0)).min(1.0)));
                    }
                });
            }
        });
    });
}

#[cfg(test)]
#[path = "match_font_dialog_tests.rs"]
mod tests;
