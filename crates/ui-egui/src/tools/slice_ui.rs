//! Slice tool and Slice Select tool (Crop group, C): the family tool over the framework's `SliceTool`,
//! the slice overlay, both tools' options bars and the Slice Options and Divide Slice dialogs. Every
//! change is an engine command (`slice.new`, `slice.set`, `slice.promote`, `slice.divide`,
//! `slice.delete`); this module only turns the framework's slice events into them.

use craft::behavior::EditEvent;
use craft::behavior::geometry::Constraint;
use craft::behavior::kurbo::Rect as DocRect;
use craft::draw::ui::slice::{
    DivideBy, DivideSlices, DivideSlicesDialog, SliceBackground, SliceBar, SliceCommand, SliceDimensions, SliceEvent, SliceItem, SliceKind, SliceMode,
    SliceOptions, SliceOptionsDialog, SliceOrigin as ItemOrigin, SliceOverlay, SliceRules, SliceTool, SliceToolSettings,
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
    /// The open Slice Options dialog and the slice it is for.
    #[serde(skip)]
    pub options: Option<(DialogId, SliceTarget)>,
    /// Slice Options opened for several stored slices: their ids and the options the dialog opened with, so OK
    /// changes only the fields that were edited.
    #[serde(skip)]
    pub options_many: Option<(Vec<u32>, SliceOptions)>,
    /// The open Divide Slice dialog and the slice it is for.
    #[serde(skip)]
    pub divide: Option<(DialogId, SliceTarget)>,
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

/// The framework's `SliceTool` for this pass, with the app's snapshot set on it.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut SliceTool, _host: CanvasHost) -> FamilyTool<'a> {
    scope.with_app(|app| {
        let mode = if app.ui.tool == Tool::SliceSelect { SliceMode::Select } else { SliceMode::Slice };
        state
            .mode(mode)
            .items(&items(app))
            .selected(app.ui.slices.selected)
            .locked(app.session.file_menu.slices_locked)
            .settings(settings(app))
            .rules(rules())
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
    let events = overlay.show_at(ui, at).events;
    if !own {
        return;
    }
    for event in events {
        apply(app, event);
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
    let n = app.ui.slices.selected?;
    let r = resolved(app, n)?;
    Some(r.id.map_or(SliceTarget::Auto(n), SliceTarget::Stored))
}

fn resolved(app: &PhotocraftApp, number: usize) -> Option<ResolvedSlice> {
    slices::resolve(&app.session.active()?.doc).into_iter().find(|r| r.number == number)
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
    let id = app.framework.dialogs.open(SliceOptionsDialog::new(options).kinds(&kinds));
    app.ui.slices.options = Some((id, target));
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
    app.ui.slices.options = Some((id, SliceTarget::Stored(first_id)));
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
    options.background = v["background"].as_str().and_then(Srgba::from_hex).map_or(SliceBackground::None, SliceBackground::Color);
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
    let Some((id, target)) = app.ui.slices.options else { return };
    if let Some(request) = app.framework.dialogs.get_mut_by_id::<SliceOptionsDialog>(id).and_then(|dialog| dialog.take_color_request()) {
        crate::color_picker_ui::open_for_request(app, id, request);
    }
    if let Some((key, color)) = crate::color_picker_ui::answer_for(app, id)
        && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<SliceOptionsDialog>(id)
    {
        dialog.answer_color(&key, color);
    }
    match app.framework.dialogs.take_by_id::<SliceOptionsDialog>(id) {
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
                Ok(v) => app.ui.slices.selected = v.get("number").and_then(Value::as_u64).map(|n| n as usize),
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

/// The `background` param of `slice.set` for `background`. The engine stores no colour or a colour: Matte (the
/// export's matte) leaves the stored background as it was, so it sends nothing.
fn background_param(background: SliceBackground) -> Option<Value> {
    match background {
        SliceBackground::Color(c) => {
            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            Some(json!(format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))))
        }
        SliceBackground::None => Some(json!("none")),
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

fn take_divide(app: &mut PhotocraftApp) {
    let Some((id, target)) = app.ui.slices.divide else { return };
    match app.framework.dialogs.take_by_id::<DivideSlicesDialog>(id) {
        Some(DialogResult::Ok(divide)) => {
            app.ui.slices.divide = None;
            let mut params = target.params();
            for (by, count, size) in [(divide.rows, "horizontal", "horizontalSize"), (divide.columns, "vertical", "verticalSize")] {
                match by {
                    Some(DivideBy::Count(n)) => params[count] = json!(n),
                    Some(DivideBy::Size(px)) => params[size] = json!(px),
                    _ => {}
                }
            }
            if let Err(e) = app.run("slice.divide", params) {
                report(app, e);
            }
        }
        Some(DialogResult::Cancel) => app.ui.slices.divide = None,
        Some(_) => {}
        None if app.framework.dialogs.get_by_id::<DivideSlicesDialog>(id).is_none() => app.ui.slices.divide = None,
        None => {}
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod multi_select_tests;

#[cfg(test)]
#[path = "slice_auto_slice_overlay_tests.rs"]
mod slice_auto_slice_overlay_tests;
