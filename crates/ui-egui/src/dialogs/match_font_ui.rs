//! Type › Match Font… (#17510): a box on the canvas and a window that lists the fonts that look
//! like the text inside it.
//!
//! The window opens with the box centred at 80 % of the document's width by 75 % of its height
//! (reset at every opening) and everything outside it veiled. Before the first search it shows how
//! to place the box and a Match Font button; after that every change of the box or of the Type
//! Option searches again by itself. The search is `photocraft_text::match_font` (#17511) on a
//! thread of its own ([`MatchFontJob`]), fed the visible composite of the box
//! (`type_match_font_cmds::sample`), so the canvas never waits for it.
//!
//! A clicked row previews its face on the selected type layers through the canvas preview
//! (`type_font_preview::set_layers`): the document is not touched, so there is no history state,
//! and Cancel, Escape or the title-bar × only drop the preview. OK runs `type.matchFont` with the
//! row's name, which gives every selected type layer the face as one "Set Character Style" state,
//! and makes the face the Type tool's default (with a pixel layer only that default changes). OK
//! with no row selected closes the window and changes nothing. The star of a row is the font
//! menu's favourite (`type.font.favorite`).
//!
//! The reference application's checkbox for an online font service is left out: PhotoCraft has no
//! such service, and a box that did nothing would be a setting that does nothing.

use craft::behavior::kurbo::Point;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, LeastWidth, Show as _, clicked};
use craft::ui::pickers::ComboBox;
use photocraft_doc::{DocId, LayerContent, LayerId};
use photocraft_engine::type_match_font_cmds::{self as cmds, COMMAND, MIN_BOX_SIDE};
use photocraft_text::match_font::{FontMatch, MatchFontError, MatchFontJob, MatchScript};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::theme::Tokens;

/// The id the control channel and `ui.inspect` name the window by.
pub(crate) const CONTROL_ID: &str = "matchFont";
const TITLE: &str = "Match Font";
/// The Type Option chosen last, kept for the session (egui's temporary memory: not saved).
const SCRIPT_MEMORY: &str = "photocraft.match-font.script";
/// The side of a box handle on screen, in points.
const HANDLE: f32 = 8.0;
/// The box's handles hide once it is this small on screen.
const HANDLES_FROM: f32 = 3.0 * HANDLE;
/// The height of a result row and the size of its preview, in points.
const ROW_HEIGHT: f32 = 30.0;
const PREVIEW_PX: f32 = 20.0;
const LIST_HEIGHT: f32 = 8.0 * ROW_HEIGHT;
const WIDTH: f32 = 420.0;

/// Which part of the box a drag holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grip {
    Move,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Grip {
    /// Which sides the grip moves: (left, right, top, bottom).
    fn sides(self) -> (bool, bool, bool, bool) {
        match self {
            Grip::Move => (true, true, true, true),
            Grip::Left => (true, false, false, false),
            Grip::Right => (false, true, false, false),
            Grip::Top => (false, false, true, false),
            Grip::Bottom => (false, false, false, true),
            Grip::TopLeft => (true, false, true, false),
            Grip::TopRight => (false, true, true, false),
            Grip::BottomLeft => (true, false, false, true),
            Grip::BottomRight => (false, true, false, true),
        }
    }

    fn cursor(self) -> egui::CursorIcon {
        match self {
            Grip::Move => egui::CursorIcon::Move,
            Grip::Left | Grip::Right => egui::CursorIcon::ResizeHorizontal,
            Grip::Top | Grip::Bottom => egui::CursorIcon::ResizeVertical,
            Grip::TopLeft | Grip::BottomRight => egui::CursorIcon::ResizeNwSe,
            Grip::TopRight | Grip::BottomLeft => egui::CursorIcon::ResizeNeSw,
        }
    }
}

/// The box `start` (`[x, y, w, h]`, document pixels) after a drag of `grip` by (`dx`, `dy`): a
/// move shifts it, a side moves that side only, a corner moves its two sides with the opposite
/// corner fixed. A side dragged past the opposite one stops [`MIN_BOX_SIDE`] from it: the box never
/// flips. The box may reach past the canvas.
pub(crate) fn dragged(start: [f64; 4], grip: Grip, dx: f64, dy: f64) -> [f64; 4] {
    let [x, y, w, h] = start;
    if grip == Grip::Move {
        return [x + dx, y + dy, w, h];
    }
    let (left, right, top, bottom) = grip.sides();
    let (mut x0, mut x1, mut y0, mut y1) = (x, x + w, y, y + h);
    if left {
        x0 = (x0 + dx).min(x1 - MIN_BOX_SIDE);
    }
    if right {
        x1 = (x1 + dx).max(x0 + MIN_BOX_SIDE);
    }
    if top {
        y0 = (y0 + dy).min(y1 - MIN_BOX_SIDE);
    }
    if bottom {
        y1 = (y1 + dy).max(y0 + MIN_BOX_SIDE);
    }
    [x0, y0, x1 - x0, y1 - y0]
}

/// A drag of the box: the grip, the box when it started and the document point it started at.
#[derive(Clone, Copy, Debug)]
struct Drag {
    grip: Grip,
    start: [f64; 4],
    from: Point,
}

/// The open window.
pub(crate) struct MatchFont {
    doc: DocId,
    generation: u64,
    /// The box, `[x, y, w, h]` in document pixels.
    pub(crate) area: [f64; 4],
    pub(crate) script: MatchScript,
    /// The last search's fonts, best first; `None` before the first search.
    pub(crate) results: Option<Vec<FontMatch>>,
    pub(crate) searching: bool,
    /// The highlighted row. A new search highlights its first row without previewing it.
    pub(crate) selected: Option<usize>,
    job: Option<MatchFontJob>,
    drag: Option<Drag>,
    /// Each row's "Sample" drawn in its face, made once per search.
    samples: Vec<Option<egui::TextureHandle>>,
}

fn remembered_script(ctx: &egui::Context) -> MatchScript {
    let japanese = ctx.data(|d| d.get_temp::<bool>(egui::Id::new(SCRIPT_MEMORY))).unwrap_or(false);
    if japanese { MatchScript::Japanese } else { MatchScript::Roman }
}

fn remember_script(ctx: &egui::Context, script: MatchScript) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(SCRIPT_MEMORY), script == MatchScript::Japanese));
}

/// Type › Match Font… from the menu: opens the window with the box at its default place. Refused
/// without a document and while type is being edited, as the menu greys it.
pub(crate) fn open(app: &mut PhotocraftApp) -> Result<Value, String> {
    if app.ui.text_edit.is_some() {
        return Err(tl!("Match Font is not available while type is being edited").into());
    }
    if !app.session.is_enabled(COMMAND) {
        return Err(tl!("Match Font is not available right now").into());
    }
    if app.match_font.is_none() {
        let st = app.session.active().ok_or("no document open")?;
        let (doc, area) = (st.doc.id, cmds::default_box(st.doc.size.width, st.doc.size.height));
        let generation = app.session.active_generation();
        let script = remembered_script(app.ctx());
        app.match_font =
            Some(MatchFont { doc, generation, area, script, results: None, searching: false, selected: None, job: None, drag: None, samples: Vec::new() });
    }
    Ok(json!({"dialog": CONTROL_ID}))
}

/// The engine for the background search: the fonts the font menus list. Like the shared engine,
/// the installed fonts are left out on the web and in tests.
fn search_engine() -> photocraft_text::TextEngine {
    let bundled_only =
        cfg!(any(test, target_arch = "wasm32")) || std::env::var_os("PHOTOCRAFT_NO_SYSTEM_FONTS").is_some() || std::env::var_os("NEXTEST").is_some();
    if bundled_only { photocraft_text::TextEngine::new() } else { photocraft_text::TextEngine::with_system_fonts() }
}

/// Starts a search on the box as it stands; a search still running is replaced.
pub(crate) fn search(app: &mut PhotocraftApp) {
    let Some(doc) = app.session.active().map(|st| st.doc.clone()) else { return };
    let Some(m) = app.match_font.as_mut() else { return };
    let area = cmds::box_rect(m.area);
    let composite = cmds::sample(&doc, area);
    let canvas = doc.bounds();
    match m.job.as_mut() {
        Some(job) => job.restart(composite, canvas, area, m.script),
        None => m.job = Some(MatchFontJob::spawn(search_engine, composite, canvas, area, m.script)),
    }
    m.searching = true;
}

/// Takes a finished search: its fonts replace the list and the first row is highlighted, without
/// a preview (the canvas keeps the one it shows).
fn poll(app: &mut PhotocraftApp) {
    let Some(m) = app.match_font.as_mut() else { return };
    let Some(result) = m.job.as_ref().and_then(MatchFontJob::try_result) else { return };
    let found = match result {
        Ok(found) => found,
        // A cancelled search has been replaced by a newer one, which is still running.
        Err(MatchFontError::Cancelled) => return,
        Err(error) => {
            app.ui.status = error.to_string();
            app.ui.status_error = true;
            Vec::new()
        }
    };
    m.searching = false;
    m.selected = (!found.is_empty()).then_some(0);
    m.samples = vec![None; found.len()];
    m.results = Some(found);
}

/// The selected type layers of the active document (the layers OK formats and the preview shows).
fn selected_type_layers(app: &PhotocraftApp) -> Vec<LayerId> {
    let Some(st) = app.session.active() else { return Vec::new() };
    st.selected_layers().iter().copied().filter(|id| matches!(st.doc.layer(*id).map(|l| &l.content), Some(LayerContent::Text(_)))).collect()
}

/// A click on row `index`: highlights it and previews its face on the selected type layers.
pub(crate) fn choose(app: &mut PhotocraftApp, index: usize) {
    let Some(row) = app.match_font.as_ref().and_then(|m| m.results.as_ref()?.get(index)).cloned() else { return };
    if let Some(m) = app.match_font.as_mut() {
        m.selected = Some(index);
    }
    let layers = selected_type_layers(app);
    crate::type_font_preview::set_layers(app, &layers, row.family, Some(row.style));
}

/// Runs `type.matchFont` and makes an applied face the Type tool's default font (family and
/// style), from the dialog's OK or the control channel.
pub(crate) fn run(app: &mut PhotocraftApp, params: Value) -> Result<Value, String> {
    let reply = app.run(COMMAND, params)?;
    if let Some(applied) = reply.get("applied") {
        if let Some(family) = applied.get("family").and_then(Value::as_str) {
            app.ui.tool_options.type_font = family.to_owned();
        }
        if let Some(style) = applied.get("style").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            app.ui.tool_options.type_style = style.to_owned();
        }
    }
    Ok(reply)
}

/// OK (or Enter): applies the highlighted row and closes the window. With no row nothing changes.
/// Greyed until the first search has run.
pub(crate) fn confirm(app: &mut PhotocraftApp) -> Result<Value, String> {
    let Some(m) = app.match_font.as_ref() else { return Ok(Value::Null) };
    if m.results.is_none() {
        return Err(tl!("Run a search first").into());
    }
    let row = m.selected.and_then(|i| m.results.as_ref()?.get(i)).map(cmds::row_name);
    close(app);
    match row {
        Some(name) => run(app, json!({"font": name})),
        None => Ok(Value::Null),
    }
}

/// Cancel, Escape or the title-bar ×: closes the window and drops the preview. Nothing changes.
pub(crate) fn close(app: &mut PhotocraftApp) {
    // Dropping the job cancels a running search and ends its thread.
    app.match_font = None;
    crate::type_font_preview::clear(app);
}

pub(crate) fn is_open(app: &PhotocraftApp) -> bool {
    app.match_font.is_some()
}

/// Escape closes the window as Cancel does, once nothing above it takes the key.
pub(crate) fn escape(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    if is_open(app)
        && app.discard.is_none()
        && app.framework.dialogs.stack().top().is_none()
        && !egui::Popup::is_any_open(ctx)
        && crate::window_keys::take_escape(ctx)
    {
        close(app);
        return true;
    }
    false
}

/// The window's state for `ui.inspect`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn inspect(app: &PhotocraftApp) -> Option<Value> {
    let m = app.match_font.as_ref()?;
    let rows: Vec<Value> = m.results.iter().flatten().map(|r| json!({"name": cmds::row_name(r), "family": r.family, "style": r.style})).collect();
    Some(json!({
        "id": CONTROL_ID,
        "title": TITLE,
        "box": m.area,
        "script": cmds::script_name(m.script),
        "searched": m.results.is_some(),
        "searching": m.searching,
        "results": rows,
        "selected": m.selected,
    }))
}

/// Each frame while the window is open: takes a finished search, draws the box and the window and
/// does what they were asked.
pub(super) fn show(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.match_font.is_none() {
        return;
    }
    // Another document (or the same one closed and reopened) ends the window as Cancel does.
    let current = app.session.active().map(|st| st.doc.id) == app.match_font.as_ref().map(|m| m.doc)
        && app.match_font.as_ref().is_some_and(|m| m.generation == app.session.active_generation());
    if !current || app.ui.text_edit.is_some() {
        close(app);
        return;
    }
    poll(app);
    if app.match_font.as_ref().is_some_and(|m| m.searching) {
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
    }
    if box_overlay(app, ctx) {
        search(app);
    }
    let Some(action) = window(app, ctx) else { return };
    let outcome = match action {
        Action::Search => {
            search(app);
            Ok(Value::Null)
        }
        Action::Script(script) => {
            remember_script(ctx, script);
            let searched = app.match_font.as_mut().map(|m| {
                m.script = script;
                m.results.is_some() || m.searching
            });
            if searched == Some(true) {
                search(app);
            }
            Ok(Value::Null)
        }
        Action::Choose(index) => {
            choose(app, index);
            Ok(Value::Null)
        }
        Action::Star(index) => {
            choose(app, index);
            let family = app.match_font.as_ref().and_then(|m| m.results.as_ref()?.get(index)).map(|r| r.family.clone());
            match family {
                Some(family) => app.run("type.font.favorite", json!({"family": family})),
                None => Ok(Value::Null),
            }
        }
        Action::Ok => confirm(app),
        Action::Cancel => {
            close(app);
            Ok(Value::Null)
        }
    };
    if let Err(error) = outcome {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Search,
    Script(MatchScript),
    Choose(usize),
    Star(usize),
    Ok,
    Cancel,
}

/// The grip under the screen point `pos` of the box `on_screen`: a handle (only while the box is
/// big enough to show them), else the inside.
fn grip_at(on_screen: egui::Rect, pos: egui::Pos2) -> Option<Grip> {
    let handles = on_screen.width() >= HANDLES_FROM && on_screen.height() >= HANDLES_FROM;
    if handles {
        let near = |a: f32, b: f32| (a - b).abs() <= HANDLE;
        let (l, r, t, b) = (near(pos.x, on_screen.left()), near(pos.x, on_screen.right()), near(pos.y, on_screen.top()), near(pos.y, on_screen.bottom()));
        let inside_x = pos.x >= on_screen.left() - HANDLE && pos.x <= on_screen.right() + HANDLE;
        let inside_y = pos.y >= on_screen.top() - HANDLE && pos.y <= on_screen.bottom() + HANDLE;
        let grip = match (l, r, t, b) {
            (true, _, true, _) => Some(Grip::TopLeft),
            (_, true, true, _) => Some(Grip::TopRight),
            (true, _, _, true) => Some(Grip::BottomLeft),
            (_, true, _, true) => Some(Grip::BottomRight),
            (true, _, _, _) if inside_y => Some(Grip::Left),
            (_, true, _, _) if inside_y => Some(Grip::Right),
            (_, _, true, _) if inside_x => Some(Grip::Top),
            (_, _, _, true) if inside_x => Some(Grip::Bottom),
            _ => None,
        };
        if grip.is_some() {
            return grip;
        }
    }
    on_screen.contains(pos).then_some(Grip::Move)
}

/// The veil, the box and its handles over the active canvas, and the drags on them. Returns
/// whether a drag ended with the box changed (the caller searches again).
fn box_overlay(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    let Some(view) = crate::canvas::active_view(app) else { return false };
    let Some(area) = app.match_font.as_ref().map(|m| m.area) else { return false };
    let t = Tokens::get(ctx);
    let [x, y, w, h] = area;
    let on_screen = egui::Rect::from_two_pos(view.to_screen(Point::new(x, y)), view.to_screen(Point::new(x + w, y + h)));
    let canvas = view.rect;
    let mut changed = false;
    egui::Area::new(egui::Id::new("photocraft.match-font.box")).order(egui::Order::Middle).fixed_pos(canvas.min).interactable(true).show(ctx, |ui| {
        let response = ui.allocate_rect(canvas, egui::Sense::drag());
        let painter = ui.painter().with_clip_rect(canvas);
        // Everything outside the box is veiled.
        let veil = [
            egui::Rect::from_min_max(canvas.min, egui::pos2(canvas.max.x, on_screen.top())),
            egui::Rect::from_min_max(egui::pos2(canvas.min.x, on_screen.bottom()), canvas.max),
            egui::Rect::from_min_max(egui::pos2(canvas.min.x, on_screen.top()), egui::pos2(on_screen.left(), on_screen.bottom())),
            egui::Rect::from_min_max(egui::pos2(on_screen.right(), on_screen.top()), egui::pos2(canvas.max.x, on_screen.bottom())),
        ];
        for r in veil {
            let r = r.intersect(canvas);
            if r.is_positive() {
                painter.rect_filled(r, 0.0, t.scrim);
            }
        }
        painter.rect_stroke(on_screen, 0.0, egui::Stroke::new(1.0, t.text_dim), egui::StrokeKind::Middle);
        if on_screen.width() >= HANDLES_FROM && on_screen.height() >= HANDLES_FROM {
            let stroke = egui::Stroke::new(2.0, t.text_dim);
            let (l, r, tp, b) = (on_screen.left(), on_screen.right(), on_screen.top(), on_screen.bottom());
            let c = on_screen.center();
            // Four corner brackets and four side bars.
            for (corner, sx, sy) in
                [(egui::pos2(l, tp), 1.0, 1.0), (egui::pos2(r, tp), -1.0, 1.0), (egui::pos2(l, b), 1.0, -1.0), (egui::pos2(r, b), -1.0, -1.0)]
            {
                painter.line_segment([corner, corner + egui::vec2(sx * HANDLE, 0.0)], stroke);
                painter.line_segment([corner, corner + egui::vec2(0.0, sy * HANDLE)], stroke);
            }
            for (from, to) in [
                (egui::pos2(c.x - HANDLE / 2.0, tp), egui::pos2(c.x + HANDLE / 2.0, tp)),
                (egui::pos2(c.x - HANDLE / 2.0, b), egui::pos2(c.x + HANDLE / 2.0, b)),
                (egui::pos2(l, c.y - HANDLE / 2.0), egui::pos2(l, c.y + HANDLE / 2.0)),
                (egui::pos2(r, c.y - HANDLE / 2.0), egui::pos2(r, c.y + HANDLE / 2.0)),
            ] {
                painter.line_segment([from, to], stroke);
            }
        }
        let held = app.match_font.as_ref().and_then(|m| m.drag).map(|d| d.grip);
        if let Some(grip) = held.or_else(|| response.hover_pos().and_then(|pos| grip_at(on_screen, pos))) {
            ctx.set_cursor_icon(grip.cursor());
        }
        if response.drag_started()
            && let Some(pos) = response.interact_pointer_pos()
            && let Some(grip) = grip_at(on_screen, pos)
            && let Some(m) = app.match_font.as_mut()
        {
            m.drag = Some(Drag { grip, start: m.area, from: view.to_doc(pos) });
        }
        if response.dragged()
            && let Some(pos) = response.interact_pointer_pos()
            && let Some(m) = app.match_font.as_mut()
            && let Some(drag) = m.drag
        {
            let at = view.to_doc(pos);
            m.area = dragged(drag.start, drag.grip, at.x - drag.from.x, at.y - drag.from.y);
        }
        if response.drag_stopped()
            && let Some(m) = app.match_font.as_mut()
            && let Some(drag) = m.drag.take()
        {
            changed = m.area != drag.start;
        }
    });
    changed
}

/// The face's "Sample" (Japanese text for a Japanese search) as a texture, tinted with `ink`.
/// `None` while the shared text engine is busy (the next frame tries again).
fn sample_texture(ctx: &egui::Context, row: &FontMatch, script: MatchScript, ink: egui::Color32) -> Option<egui::TextureHandle> {
    use photocraft_doc::TextLayer;
    use photocraft_doc::text::{CharStyle, TextRun};
    let text = match script {
        MatchScript::Roman => "Sample",
        MatchScript::Japanese => "文字もじモジ",
    };
    let style = CharStyle {
        font_family: row.family.clone(),
        font_style: row.style.clone(),
        postscript_name: row.postscript_name.clone(),
        size_pt: PREVIEW_PX,
        ..Default::default()
    };
    let layer = TextLayer {
        text: text.into(),
        runs: vec![TextRun { len: text.len(), style }],
        transform: photocraft_geom::Affine::translate(2.0, f64::from(PREVIEW_PX)),
        ..Default::default()
    };
    let engine = photocraft_text::try_shared()?;
    let mut engine = engine.try_lock().ok()?;
    let (_, rendered) = engine.render(&layer, 72.0, photocraft_color::PixelFormat::RGBA8);
    drop(engine);
    let r = rendered.rect;
    if r.is_empty() {
        return None;
    }
    let (w, h) = (r.width() as usize, r.height() as usize);
    let mut pixels = Vec::with_capacity(w * h);
    for py in r.y0..r.y1 {
        for px in r.x0..r.x1 {
            let a = rendered.surface.rgba(px, py)[3].clamp(0.0, 1.0);
            pixels.push(egui::Color32::from_rgba_unmultiplied(ink.r(), ink.g(), ink.b(), (a * 255.0).round() as u8));
        }
    }
    let image = egui::ColorImage::new([w, h], pixels);
    Some(ctx.load_texture(format!("photocraft/match-font/{}/{}", row.family, row.style), image, egui::TextureOptions::LINEAR))
}

/// The window; returns what its controls asked for.
fn window(app: &mut PhotocraftApp, ctx: &egui::Context) -> Option<Action> {
    let t = Tokens::get(ctx);
    let favorites = photocraft_engine::font_library_cmds::favorite_fonts(&app.session);
    let m = app.match_font.as_mut()?;
    let mut action = None;
    let mut keep_open = true;
    let searched = m.results.is_some();
    let found_nothing = m.results.as_ref().is_some_and(Vec::is_empty) && !m.searching;
    egui::Window::new(tl!(TITLE))
        .id(egui::Id::new("photocraft.match-font"))
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .open(&mut keep_open)
        .default_pos(ctx.content_rect().center() - egui::vec2(WIDTH / 2.0, LIST_HEIGHT / 2.0))
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.card).inner_margin(egui::Margin::same(14)))
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.horizontal(|ui| {
                ui.label(tl!("Results for similar fonts:"));
                if found_nothing {
                    // A sign and the words, so colour is not the only signal.
                    ui.colored_label(t.warning, "⚠");
                    ui.colored_label(t.warning, tl!("Couldn't find the text"));
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let options = vec![Entry::new("roman".to_owned(), tl!("Roman").to_owned()), Entry::new("japanese".to_owned(), tl!("Japanese").to_owned())];
                let mut chosen = cmds::script_name(m.script).to_owned();
                let before = chosen.clone();
                ComboBox::new(tl!("Type Option:").to_owned(), Bind::bound(&mut chosen), &options).show(ui);
                if chosen != before {
                    action = Some(Action::Script(if chosen == "japanese" { MatchScript::Japanese } else { MatchScript::Roman }));
                }
            });
            ui.add_space(6.0);
            let (pane, _) = ui.allocate_exact_size(egui::vec2(WIDTH, LIST_HEIGHT), egui::Sense::hover());
            ui.painter().rect_filled(pane, t.radius_sm, t.field);
            ui.painter().rect_stroke(pane, t.radius_sm, egui::Stroke::new(1.0, t.field_border), egui::StrokeKind::Inside);
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(pane.shrink(4.0)));
            if !searched && !m.searching {
                instructions(&mut inner, &t, m.script, &mut action);
            } else {
                if m.searching {
                    inner.vertical_centered(|ui| ui.label(tl!("Searching fonts...")));
                }
                rows(&mut inner, ctx, &t, m, &favorites, &mut action);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok = Button::new(tl!("OK")).least_width(LeastWidth::DialogSideButton).enabled(searched).show(ui);
                    if clicked(&ok) {
                        action = Some(Action::Ok);
                    }
                    let cancel = Button::new(tl!("Cancel")).least_width(LeastWidth::DialogSideButton).show(ui);
                    if clicked(&cancel) {
                        action = Some(Action::Cancel);
                    }
                });
            });
        });
    if !keep_open {
        action = Some(Action::Cancel);
    }
    // Enter is the default button, once a search has run and no popup holds the key.
    if action.is_none() && searched && !egui::Popup::is_any_open(ctx) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
        action = Some(Action::Ok);
    }
    action
}

/// The pane before the first search: how to place the box, a picture of it, and Match Font.
fn instructions(ui: &mut egui::Ui, t: &Tokens, script: MatchScript, action: &mut Option<Action>) {
    ui.vertical_centered(|ui| {
        ui.add_space(8.0);
        ui.label(tl!("Adjust the text selection box to include up to 3 lines of text."));
        ui.add_space(8.0);
        // Grey lines of text with the box around the first three (one picture per writing direction).
        let pictures: &[bool] = match script {
            MatchScript::Roman => &[false],
            MatchScript::Japanese => &[false, true],
        };
        ui.horizontal(|ui| {
            for vertical in pictures {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(120.0, 90.0), egui::Sense::hover());
                let painter = ui.painter();
                for line in 0..5 {
                    let o = 12.0 + line as f32 * 14.0;
                    let bar = if *vertical {
                        egui::Rect::from_min_size(egui::pos2(rect.right() - o - 6.0, rect.top() + 8.0), egui::vec2(6.0, rect.height() - 16.0))
                    } else {
                        egui::Rect::from_min_size(egui::pos2(rect.left() + 8.0, rect.top() + o), egui::vec2(rect.width() - 16.0, 6.0))
                    };
                    painter.rect_filled(bar, 1.0, t.text_faint);
                }
                let framed = if *vertical {
                    egui::Rect::from_min_max(
                        egui::pos2(rect.right() - 12.0 - 2.0 * 14.0 - 10.0, rect.top() + 4.0),
                        egui::pos2(rect.right() - 4.0, rect.bottom() - 4.0),
                    )
                } else {
                    egui::Rect::from_min_max(
                        egui::pos2(rect.left() + 4.0, rect.top() + 6.0),
                        egui::pos2(rect.right() - 4.0, rect.top() + 12.0 + 2.0 * 14.0 + 10.0),
                    )
                };
                painter.rect_stroke(framed, 0.0, egui::Stroke::new(1.0, t.text_dim), egui::StrokeKind::Middle);
            }
        });
        ui.add_space(8.0);
        let go = Button::new(tl!("Match Font")).show(ui);
        if clicked(&go) {
            *action = Some(Action::Search);
        }
    });
}

/// The result rows: star, "Family Style", the font's kind and a sample in the face.
fn rows(ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens, m: &mut MatchFont, favorites: &[String], action: &mut Option<Action>) {
    let Some(results) = m.results.as_ref() else { return };
    let script = m.script;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for (index, row) in results.iter().enumerate() {
            let name = cmds::row_name(row);
            let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_HEIGHT), egui::Sense::click());
            let selected = m.selected == Some(index);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &name));
            if selected {
                ui.painter().rect_filled(rect, 0.0, t.row_selected);
            }
            let favorite = favorites.contains(&row.family);
            let star = egui::Rect::from_min_size(rect.min, egui::vec2(ROW_HEIGHT, ROW_HEIGHT));
            let star_response = ui.interact(star, ui.id().with(("match-font-star", index)), egui::Sense::click());
            star_response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, favorite, format!("{} {name}", tl!("Favorite"))));
            let font = egui::FontId::proportional(13.0);
            ui.painter().text(star.center(), egui::Align2::CENTER_CENTER, if favorite { "★" } else { "☆" }, font.clone(), t.text);
            ui.painter().text(egui::pos2(star.right() + 4.0, rect.center().y), egui::Align2::LEFT_CENTER, &name, font.clone(), t.text);
            // Every face the engine lists is an OpenType (or TrueType) font.
            ui.painter().text(egui::pos2(rect.center().x + 50.0, rect.center().y), egui::Align2::CENTER_CENTER, "O", egui::FontId::monospace(11.0), t.text_dim);
            if m.samples.get(index).is_some_and(Option::is_none)
                && let Some(texture) = sample_texture(ctx, row, script, t.text)
                && let Some(slot) = m.samples.get_mut(index)
            {
                *slot = Some(texture);
            }
            if let Some(Some(texture)) = m.samples.get(index) {
                let size = texture.size_vec2();
                let at = egui::pos2(rect.center().x + 70.0, rect.center().y - size.y / 2.0);
                let shown = egui::Rect::from_min_size(at, size).intersect(rect);
                ui.painter().image(texture.id(), shown, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
            }
            if star_response.clicked() {
                *action = Some(Action::Star(index));
            } else if response.clicked() {
                *action = Some(Action::Choose(index));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;

    fn app_with_type(family: &str) -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 1000, "height": 500, "background": "white"})).unwrap();
        let dpi = f64::from(app.session.active().unwrap().doc.resolution_dpi);
        app.run("type.create", json!({"text": "Handgloves Quiz 2048", "font": family, "size": 72.0 * 72.0 / dpi, "x": 120, "y": 260})).unwrap();
        app
    }

    fn wait(app: &mut PhotocraftApp) {
        let found = app.match_font.as_ref().and_then(|m| m.job.as_ref()).map(MatchFontJob::wait).expect("a search ran");
        let m = app.match_font.as_mut().unwrap();
        m.searching = false;
        m.selected = found.as_ref().ok().filter(|f| !f.is_empty()).map(|_| 0);
        m.results = Some(found.unwrap_or_default());
    }

    fn families(app: &PhotocraftApp) -> Vec<String> {
        let st = app.session.active().unwrap();
        st.doc
            .walk()
            .iter()
            .filter_map(|(_, _, l)| match &l.content {
                LayerContent::Text(t) => Some(t.runs.iter().map(|r| r.style.font_family.clone()).collect::<Vec<_>>()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn a_corner_drag_keeps_the_opposite_corner_and_a_side_drag_moves_one_side() {
        let start = [100.0, 50.0, 200.0, 100.0];
        let [x, y, w, h] = dragged(start, Grip::BottomRight, 30.0, 20.0);
        assert_eq!((x, y), (100.0, 50.0), "the top-left corner stays");
        assert!(w > 200.0 && h > 100.0);
        let [x, y, w, h] = dragged(start, Grip::Left, -40.0, 999.0);
        assert!(x < 100.0 && x + w == 300.0, "only the left side moved");
        assert_eq!((y, h), (50.0, 100.0), "a side drag ignores the other axis");
        let moved = dragged(start, Grip::Move, 10.0, -10.0);
        assert_eq!((moved[2], moved[3]), (200.0, 100.0), "a move keeps the size");
    }

    #[test]
    fn a_side_dragged_past_the_other_stops_without_flipping() {
        let start = [100.0, 50.0, 200.0, 100.0];
        let [x, _, w, _] = dragged(start, Grip::Right, -500.0, 0.0);
        assert_eq!(x, 100.0, "the left side stays");
        assert!(w > 0.0 && w <= MIN_BOX_SIDE, "{w}");
        let [_, y, _, h] = dragged(start, Grip::TopLeft, 0.0, 500.0);
        assert!(y < 150.0 && h > 0.0, "the top stops above the bottom: {y} {h}");
    }

    #[test]
    fn opening_puts_the_box_at_its_default_and_waits_for_a_search() {
        let mut app = app_with_type("JetBrains Mono");
        open(&mut app).unwrap();
        let m = app.match_font.as_mut().unwrap();
        let [x, y, w, h] = m.area;
        assert!((x + w / 2.0 - 500.0).abs() < 1.0 && (y + h / 2.0 - 250.0).abs() < 1.0, "centred: {:?}", m.area);
        assert_eq!(m.script, MatchScript::Roman);
        assert!(m.results.is_none(), "no search before Match Font or a box change");
        // A moved box is reset at the next opening.
        m.area = [0.0, 0.0, 10.0, 10.0];
        close(&mut app);
        open(&mut app).unwrap();
        assert_ne!(app.match_font.as_ref().unwrap().area, [0.0, 0.0, 10.0, 10.0]);
        // OK is refused until the first search has run.
        assert!(confirm(&mut app).is_err());
    }

    #[test]
    fn a_row_previews_without_a_state_and_cancel_restores() {
        let mut app = app_with_type("Inter");
        let states = app.session.active().unwrap().history.entries().len();
        open(&mut app).unwrap();
        search(&mut app);
        wait(&mut app);
        let index = app.match_font.as_ref().unwrap().results.as_ref().unwrap().iter().position(|r| r.family != "Inter").expect("another family is listed");
        choose(&mut app, index);
        assert!(crate::type_font_preview::canvas_key(&app).is_some(), "the canvas previews the row");
        assert_eq!(app.session.active().unwrap().history.entries().len(), states, "a preview adds no state");
        close(&mut app);
        assert!(crate::type_font_preview::canvas_key(&app).is_none(), "Cancel drops the preview");
        assert!(families(&app).iter().all(|f| f == "Inter"));
    }

    #[test]
    fn ok_applies_the_row_as_one_state_and_sets_the_type_tool_default() {
        let mut app = app_with_type("Inter");
        let states = app.session.active().unwrap().history.entries().len();
        open(&mut app).unwrap();
        search(&mut app);
        wait(&mut app);
        let index =
            app.match_font.as_ref().unwrap().results.as_ref().unwrap().iter().position(|r| r.family == "JetBrains Mono").expect("JetBrains Mono is listed");
        choose(&mut app, index);
        confirm(&mut app).unwrap();
        assert!(app.match_font.is_none(), "OK closes the window");
        assert_eq!(app.session.active().unwrap().history.entries().len(), states + 1);
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some(photocraft_engine::type_match_font_cmds::HISTORY_LABEL));
        assert!(families(&app).iter().all(|f| f == "JetBrains Mono"), "{:?}", families(&app));
        assert_eq!(app.ui.tool_options.type_font, "JetBrains Mono", "the Type tool's default font follows");
    }

    #[test]
    fn ok_with_no_row_changes_nothing() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        let states = app.session.active().unwrap().history.entries().len();
        let font = app.ui.tool_options.type_font.clone();
        open(&mut app).unwrap();
        search(&mut app);
        wait(&mut app);
        assert!(app.match_font.as_ref().unwrap().results.as_ref().unwrap().is_empty(), "a blank page has no text");
        assert_eq!(confirm(&mut app).unwrap(), Value::Null);
        assert!(app.match_font.is_none());
        assert_eq!(app.session.active().unwrap().history.entries().len(), states);
        assert_eq!(app.ui.tool_options.type_font, font);
    }
}
