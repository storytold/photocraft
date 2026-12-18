//! A ScriptUI window on the app's dialog stack ([`ScriptWindow`]), and a palette beside it
//! ([`palette`]).
//!
//! A ScriptUI dialog stays one dialog on the stack for its whole life, between its events too:
//! the user's click or change is put in its outbox for the run ([`ScriptWindow::take_event`]),
//! and the dialog stays shown, its controls disabled, while the script's handler runs. The script
//! then sends the window as it left it when it waits again ([`ScriptWindow::wait`]), or hides
//! it. So the dialog gate, the keyboard and automation (`ui.dialog.*`)
//! handle it as any other dialog, and it does not flicker between events.
//!
//! The controls arrive as the script host's JSON (see `photocraft_script_js::scriptui`): a tree
//! of `{id, type, text, value, children, …}`.

use std::collections::BTreeMap;

use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::sections::{DialogRole, FooterButton};
use egui::{RichText, Ui};
use serde_json::{Value, json};

/// Deepest nesting drawn (the script side allows 16; a deeper tree is refused before it gets
/// here, so this only guards the drawing).
const MAX_DRAW_DEPTH: usize = 32;
/// Rows of a list box laid out whole; a longer list lays out only the rows in view.
const ALL_ROWS: usize = 1000;

/// What the dialog answers when it closes: only Stop Script closes it from inside. Every other
/// input is an event for the run, and the dialog stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StopScript;

/// One ScriptUI dialog of a run.
pub(crate) struct ScriptWindow {
    id: DialogId,
    /// The window's id among the run's windows.
    window: u32,
    /// The title: always that a script opened it, then the window's own.
    title: String,
    tree: Value,
    /// Values the user changed since the script last sent the window.
    edits: BTreeMap<u32, Value>,
    /// The run waits for the user's event; otherwise its handler runs and the controls are off.
    live: bool,
    /// The user's event, for the run: its name and the control it is on. The values the user
    /// changed are added when it is taken (`{"event", "id", "values"}`), so a change made after
    /// the event in the same pass still goes with it.
    pending: Option<(String, u32)>,
    /// The dialog's open state, put back each pass: Escape and the close box are events.
    open: bool,
    /// Stop Script was asked for from outside a pass (tests that can't reach a lower dialog's
    /// footer): answered on the next pass.
    #[cfg(test)]
    stop: bool,
}

impl ScriptWindow {
    /// The dialog for window `window` of run `token`, waiting for the user.
    pub(crate) fn new(token: u64, window: u32, title: String, tree: Value) -> Self {
        let id = dialog_id(format!("photocraft.script.window.{token}.{window}"));
        ScriptWindow {
            id,
            window,
            title,
            tree,
            edits: BTreeMap::new(),
            live: true,
            pending: None,
            open: true,
            #[cfg(test)]
            stop: false,
        }
    }

    /// The run waits at the window again, with `tree` and `title` as its handlers left them.
    pub(crate) fn wait(&mut self, tree: Value, title: String) {
        self.tree = tree;
        self.title = title;
        self.edits.clear();
        self.pending = None;
        self.live = true;
    }

    /// The user's event, once: the run goes on with it and the controls are off until it waits
    /// again.
    pub(crate) fn take_event(&mut self) -> Option<Value> {
        let (name, target) = self.pending.take()?;
        self.live = false;
        let values: Vec<Value> = self.edits.iter().map(|(k, v)| json!({ "id": k, "value": v })).collect();
        Some(json!({ "event": name, "id": target, "values": values }))
    }

    /// File `name` on control `target`, with the values the user changed, while the run waits.
    /// The first event of a pass is kept, except that a click outranks a `change` before it: an
    /// edit field loses focus to the button clicked, and the edit travels with the click's values.
    fn fire(&mut self, name: &str, target: u32) {
        if self.can_fire(name) {
            self.pending = Some((name.to_owned(), target));
        }
    }

    /// Whether event `name` can be the window's event now: it waits, and no other event owns it
    /// (a click may still replace a change, which goes with it in the values).
    fn can_fire(&self, name: &str) -> bool {
        self.live && self.pending.as_ref().is_none_or(|(p, _)| name == "click" && p == "change")
    }

    /// A click of the window's default button while the run waits, for automation's confirm.
    ///
    /// # Errors
    /// The script is busy, or the window has no enabled default button.
    pub(crate) fn click_default(&mut self) -> Result<(), String> {
        if !self.live {
            return Err("the script is busy: its window takes input once it waits again".into());
        }
        let d = find_flag(&self.tree, "default", 0).ok_or("the script window has no enabled default button: click one with `ui.dialog.set` and `click`")?;
        self.fire("click", d);
        Ok(())
    }

    /// Stop Script as its button would answer it, for tests that can't reach a lower dialog's
    /// footer.
    #[cfg(test)]
    pub(crate) fn stop_for_test(&mut self) {
        self.stop = true;
    }

    /// Escape: the window's cancel button, or a close of the window.
    fn escape(&mut self) {
        match find_flag(&self.tree, "cancel", 0) {
            Some(c) => self.fire("click", c),
            None => self.fire("close", self.window),
        }
    }

    /// A control of the window that takes a value, by id.
    fn control(&self, id: u32) -> Option<&Value> {
        find(&self.tree, id, 0)
    }
}

impl StackDialog for ScriptWindow {
    type Result = StopScript;

    fn id(&self) -> DialogId {
        self.id
    }

    /// Each window is its own dialog: a second ScriptUI dialog (one a handler opens) goes over
    /// the first, not in its place.
    fn instance(&self) -> Option<DialogId> {
        Some(self.id)
    }

    fn show(&mut self, ui: &mut Ui, stack: &DialogStack) -> Option<DialogResult<StopScript>> {
        let mut st = Draw { edits: std::mem::take(&mut self.edits), event: None, live: self.live, multiline_focus: false };
        let tree = std::mem::take(&mut self.tree);
        let stop = FooterButton::new(tl!(super::STOP_SCRIPT).to_string(), DialogRole::Other);
        self.open = true;
        let shown = Dialog::new(self.title.clone()).id_salt(("script-window", self.id.value())).opened(Bind::bound(&mut self.open)).buttons([stop]).show(
            ui,
            |ui, _| {
                if !st.live {
                    // The script's handler runs: shown as it left it, not answered.
                    ui.disable();
                }
                node(ui, &tree, &mut st, 0, &[], None);
            },
        );
        self.tree = tree;
        self.edits = std::mem::take(&mut st.edits);
        if let Some((name, target)) = st.event {
            self.fire(name, target);
        }
        #[cfg(test)]
        let stopped = std::mem::take(&mut self.stop);
        #[cfg(not(test))]
        let stopped = false;
        if shown.output.picked == Some(0) || stopped {
            return Some(DialogResult::Ok(StopScript));
        }
        if shown.output.closed.is_some() {
            // Escape or the close box: an event for the script, which decides whether it closes.
            self.open = true;
            self.escape();
        } else if self.live
            && !st.multiline_focus
            // Enter is for the top dialog only: one opened over this window takes it.
            && stack.top() == Some(self.id)
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
            && let Some(d) = find_flag(&self.tree, "default", 0)
        {
            self.fire("click", d);
        }
        None
    }

    /// Enter's answer: a click of the window's default button, filed for the run. The dialog stays
    /// open, as the script decides when it closes, so there is no answer here
    /// ([`ScriptWindow::click_default`] is what automation's confirm uses).
    fn confirm(&mut self, _ctx: &egui::Context) -> Option<StopScript> {
        let _ = self.click_default();
        None
    }

    fn cancelled(&mut self, _ctx: &egui::Context) {
        self.pending = None;
    }

    /// The window's controls that take a value, by id, and whether it waits for the user. A
    /// password field's text is not listed: its id is, under `hidden`, so it can still be set.
    fn json_fields(&self) -> Option<Value> {
        let mut values = serde_json::Map::new();
        let mut hidden = Vec::new();
        collect_values(&self.tree, &self.edits, &mut values, &mut hidden, 0);
        Some(json!({ "window": self.window, "waiting": self.live, "values": values, "hidden": hidden }))
    }

    /// A control's value by its id (`"3"`), as the user setting it would; `click` with a button,
    /// checkbox or radio button's id clicks it.
    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if !self.live {
            return Err("the script is busy: its window takes input once it waits again".into());
        }
        if field == "click" {
            let target = value.as_u64().and_then(|i| u32::try_from(i).ok()).ok_or("`click` takes a control's id")?;
            let n = self.control(target).ok_or_else(|| format!("the window has no control {target}"))?;
            if !matches!(n["type"].as_str(), Some("button" | "checkbox" | "radiobutton")) || !enabled(&self.tree, target) {
                return Err(format!("control {target} is not an enabled button, checkbox or radio button"));
            }
            // Refused before any value changes: another event's handler would see it changed,
            // and this control's never run.
            if !self.can_fire("click") {
                return Err("the window already has an event for the script: try again once it waits again".into());
            }
            match n["type"].as_str() {
                Some("checkbox") => {
                    let on = self.edits.get(&target).and_then(Value::as_bool).unwrap_or(n["value"] == true);
                    self.edits.insert(target, json!(!on));
                }
                Some("radiobutton") => {
                    for other in radio_group(&self.tree, target) {
                        self.edits.insert(other, json!(other == target));
                    }
                }
                _ => {}
            }
            self.fire("click", target);
            ctx.request_repaint();
            return Ok(());
        }
        let target = field.parse::<u32>().map_err(|_| format!("the script window has no field `{field}`: a control's id, or `click`"))?;
        let n = self.control(target).ok_or_else(|| format!("the window has no control {target}"))?.clone();
        if !enabled(&self.tree, target) {
            return Err(format!("control {target} is disabled"));
        }
        let value = match n["type"].as_str() {
            Some("edittext") if n["readonly"] != true => Value::String(value.as_str().ok_or("an edit field takes text")?.to_owned()),
            Some("checkbox") => json!(value.as_bool().ok_or("a checkbox takes true or false")?),
            Some("slider") => {
                let v = value.as_f64().filter(|v| v.is_finite()).ok_or("a slider takes a number")?;
                let (lo, hi) = range(&n);
                json!(v.clamp(lo, hi))
            }
            Some("dropdownlist" | "listbox") => {
                let i = value.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or("a list takes an item's index")?;
                if !n["items"].as_array().is_some_and(|items| items.get(i).is_some_and(Value::is_string)) {
                    return Err(format!("control {target} has no item {i}"));
                }
                json!(i)
            }
            _ => return Err(format!("control {target} takes no value")),
        };
        self.edits.insert(target, value);
        // A list's or a slider's change is its event, as the user's would be; an edit field's
        // comes when it would lose focus, which a click does.
        if matches!(n["type"].as_str(), Some("dropdownlist" | "listbox" | "slider")) {
            self.fire("change", target);
        }
        ctx.request_repaint();
        Ok(())
    }
}

/// Draw a palette (a window that does not wait) as a tool window over the canvas, titled
/// `title`: shown, not answered. Its text and progress read as they are; its input controls
/// take no input.
pub(crate) fn palette(ctx: &egui::Context, window: u32, tree: &Value, title: String) {
    egui::Window::new(title).id(egui::Id::unique(("script-palette", window))).collapsible(false).resizable(false).show(ctx, |ui| {
        let mut st = Draw { edits: BTreeMap::new(), event: None, live: false, multiline_focus: false };
        node(ui, tree, &mut st, 0, &[], None);
    });
}

/// One pass's drawing state.
struct Draw {
    edits: BTreeMap<u32, Value>,
    /// The user's event this pass: (`click` | `change`, control).
    event: Option<(&'static str, u32)>,
    /// The run waits: controls take input.
    live: bool,
    /// A multi-line edit field has the focus: Enter types a line there, it clicks nothing.
    multiline_focus: bool,
}

impl Draw {
    fn fire(&mut self, name: &'static str, id: u32) {
        if self.live && (self.event.is_none() || (name == "click" && self.event.is_some_and(|(n, _)| n == "change"))) {
            self.event = Some((name, id));
        }
    }
}

fn id_of(n: &Value) -> Option<u32> {
    n["id"].as_u64().and_then(|i| u32::try_from(i).ok())
}

fn width_of(n: &Value) -> Option<f32> {
    n["width"].as_f64().filter(|w| w.is_finite()).map(|w| w.clamp(8.0, 2000.0) as f32)
}

fn range(n: &Value) -> (f64, f64) {
    let (min, max) = (n["min"].as_f64().unwrap_or(0.0), n["max"].as_f64().unwrap_or(100.0));
    if max >= min { (min, max) } else { (max, min) }
}

/// Control `id` in `n`.
fn find(n: &Value, id: u32, depth: usize) -> Option<&Value> {
    if depth > MAX_DRAW_DEPTH {
        return None;
    }
    if id_of(n) == Some(id) {
        return Some(n);
    }
    n["children"].as_array()?.iter().find_map(|c| find(c, id, depth + 1))
}

/// Whether control `id` is shown and enabled, with every group around it.
fn enabled(n: &Value, id: u32) -> bool {
    fn walk(n: &Value, id: u32, depth: usize) -> Option<bool> {
        if depth > MAX_DRAW_DEPTH {
            return None;
        }
        let here = n["visible"] != false && n["enabled"] != false;
        if id_of(n) == Some(id) {
            return Some(here);
        }
        n["children"].as_array()?.iter().find_map(|c| walk(c, id, depth + 1)).map(|inner| inner && here)
    }
    walk(n, id, 0).unwrap_or(false)
}

/// The radio buttons beside radio button `id` (it included).
fn radio_group(n: &Value, id: u32) -> Vec<u32> {
    fn walk(n: &Value, id: u32, depth: usize) -> Option<Vec<u32>> {
        if depth > MAX_DRAW_DEPTH {
            return None;
        }
        let kids = n["children"].as_array()?;
        if kids.iter().any(|k| id_of(k) == Some(id)) {
            return Some(kids.iter().filter(|k| k["type"] == "radiobutton").filter_map(id_of).collect());
        }
        kids.iter().find_map(|k| walk(k, id, depth + 1))
    }
    walk(n, id, 0).unwrap_or_else(|| vec![id])
}

/// The enabled, shown button marked `flag` (`"default"` or `"cancel"`).
fn find_flag(n: &Value, flag: &str, depth: usize) -> Option<u32> {
    if depth > MAX_DRAW_DEPTH || n["visible"] == false || n["enabled"] == false {
        return None;
    }
    if n[flag] == true {
        return id_of(n);
    }
    n["children"].as_array()?.iter().find_map(|c| find_flag(c, flag, depth + 1))
}

/// The values of the controls that take one, by id, with the user's edits; the ids of password
/// fields go to `hidden` instead, as their text is not shown.
fn collect_values(n: &Value, edits: &BTreeMap<u32, Value>, out: &mut serde_json::Map<String, Value>, hidden: &mut Vec<u32>, depth: usize) {
    if depth > MAX_DRAW_DEPTH {
        return;
    }
    if let Some(id) = id_of(n) {
        let own = match n["type"].as_str() {
            Some("edittext") if n["noecho"] == true => {
                hidden.push(id);
                None
            }
            Some("edittext") => Some(n["text"].clone()),
            Some("checkbox" | "radiobutton" | "slider") => Some(n["value"].clone()),
            Some("dropdownlist" | "listbox") => Some(n["selection"].clone()),
            _ => None,
        };
        if let Some(own) = own {
            out.insert(id.to_string(), edits.get(&id).cloned().unwrap_or(own));
        }
    }
    for c in n["children"].as_array().into_iter().flatten() {
        collect_values(c, edits, out, hidden, depth + 1);
    }
}

/// Draw control `n`; `radios` are the ids of the radio buttons beside it, and `label` the static
/// text just before it, which names an edit field or a list for a screen reader.
fn node(ui: &mut Ui, n: &Value, st: &mut Draw, depth: usize, radios: &[u32], label: Option<(egui::Id, &str)>) -> Option<egui::Response> {
    if depth > MAX_DRAW_DEPTH || n["visible"] == false {
        return None;
    }
    let id = id_of(n)?;
    // Input controls take input only while the run waits for it; a palette's are shown only.
    let enabled = n["enabled"] != false && st.live && ui.is_enabled();
    let text = n["text"].as_str().unwrap_or_default();
    let tip = n["helpTip"].as_str().filter(|t| !t.is_empty());
    let named = |r: egui::Response| match label {
        Some((l, _)) => r.labelled_by(l),
        None => r,
    };
    let response = match n["type"].as_str().unwrap_or_default() {
        "window" | "group" => {
            children(ui, n, st, depth);
            None
        }
        "panel" => {
            let r = ui.group(|ui| {
                if !text.is_empty() {
                    ui.label(RichText::new(text).strong());
                }
                children(ui, n, st, depth);
            });
            Some(r.response)
        }
        "statictext" => Some(ui.label(text)),
        "button" => {
            let mut b = egui::Button::new(text);
            if let Some(w) = width_of(n) {
                b = b.min_size(egui::vec2(w, 0.0));
            }
            let r = ui.add_enabled(enabled, b);
            if r.clicked() {
                st.fire("click", id);
            }
            Some(r)
        }
        "checkbox" => {
            let mut v = st.edits.get(&id).and_then(Value::as_bool).unwrap_or(n["value"] == true);
            let r = ui.add_enabled(enabled, egui::Checkbox::new(&mut v, text));
            if r.changed() {
                st.edits.insert(id, json!(v));
                st.fire("click", id);
            }
            Some(r)
        }
        "radiobutton" => {
            let on = st.edits.get(&id).and_then(Value::as_bool).unwrap_or(n["value"] == true);
            let r = ui.add_enabled(enabled, egui::RadioButton::new(on, text));
            if r.clicked() && !on {
                for other in radios {
                    st.edits.insert(*other, json!(*other == id));
                }
                st.fire("click", id);
            }
            Some(r)
        }
        "edittext" => {
            let original = text.to_owned();
            let mut t = st.edits.get(&id).and_then(Value::as_str).map_or_else(|| original.clone(), str::to_owned);
            let multiline = n["multiline"] == true;
            let width =
                width_of(n).or_else(|| n["characters"].as_f64().filter(|c| c.is_finite()).map(|c| (c as f32 * 7.5 + 8.0).clamp(24.0, 2000.0))).unwrap_or(160.0);
            let edit = if multiline { egui::TextEdit::multiline(&mut t).desired_rows(4) } else { egui::TextEdit::singleline(&mut t) };
            let edit = edit.desired_width(width).password(n["noecho"] == true).interactive(n["readonly"] != true);
            let r = named(ui.add_enabled(enabled, edit));
            if r.changed() {
                st.edits.insert(id, json!(t));
            }
            if multiline && r.has_focus() {
                st.multiline_focus = true;
            }
            if r.lost_focus() && st.edits.get(&id).and_then(Value::as_str).is_some_and(|v| v != original) {
                st.fire("change", id);
            }
            Some(r)
        }
        "dropdownlist" => {
            let items = n["items"].as_array().cloned().unwrap_or_default();
            let current = st.edits.get(&id).and_then(Value::as_u64).or_else(|| n["selection"].as_u64()).and_then(|i| usize::try_from(i).ok());
            // Separators (non-text items) are not choices.
            let entries: Vec<craft::ui::contract::Entry<usize>> =
                items.iter().enumerate().filter_map(|(i, item)| item.as_str().map(|t| craft::ui::contract::Entry::new(i, t.to_owned()))).collect();
            // Named by its own text, else by the static text before it, as a screen reader reads it.
            let name = match (text, label) {
                ("", Some((_, l))) if !l.is_empty() => l.to_owned(),
                ("", _) => tl!("List").to_string(),
                (own, _) => own.to_owned(),
            };
            let picked =
                ui.add_enabled_ui(enabled, |ui| craft::ui::pickers::Select::new(name, Bind::given(current.unwrap_or(usize::MAX)), &entries).show(ui)).inner;
            if let Some(&i) = picked.events.committed().filter(|i| Some(**i) != current) {
                st.edits.insert(id, json!(i));
                st.fire("change", id);
            }
            Some(picked.response)
        }
        "listbox" => {
            let items: &[Value] = n["items"].as_array().map_or(&[], Vec::as_slice);
            let current = st.edits.get(&id).and_then(Value::as_u64).or_else(|| n["selection"].as_u64()).and_then(|i| usize::try_from(i).ok());
            let mut chosen = None;
            let height = n["height"].as_f64().filter(|h| h.is_finite()).map_or(120.0, |h| h.clamp(24.0, 2000.0) as f32);
            let r = ui.add_enabled_ui(enabled, |ui| {
                ui.group(|ui| {
                    if let Some(w) = width_of(n) {
                        ui.set_min_width(w);
                    }
                    // Each row one row high (a separator too), its text cut to fit, and keeping its
                    // index among the items. A list of up to `ALL_ROWS` lays out every row, so the
                    // keyboard and a screen reader reach each one; a longer one lays out only the
                    // rows in view, so it costs what it shows.
                    // The arrow keys, Page Up and Down, Home and End move the keyboard focus
                    // from row to row (Space or Enter chooses), here rather than by egui's
                    // nearest-widget move: a long list's next row may not be laid out yet. The
                    // row to focus is scrolled into view and focused as it is drawn.
                    let row = ui.spacing().interact_size.y;
                    let nav = ui.make_persistent_id(("script-list-nav", id));
                    let pending: Option<usize> = ui.data(|d| d.get_temp(nav));
                    let page = ((height / (row + ui.spacing().item_spacing.y)) as usize).max(1);
                    let mut focus_next = None;
                    let mut draw = |ui: &mut egui::Ui, rows: std::ops::Range<usize>| {
                        for i in rows {
                            match items[i].as_str() {
                                Some(t) => {
                                    // Its own id, so focus stays with the row as rows scroll.
                                    let label = ui
                                        .push_id(("script-list-row", i), |ui| {
                                            ui.add_sized([ui.available_width(), row], egui::Button::selectable(current == Some(i), t).truncate())
                                        })
                                        .inner;
                                    if label.clicked() {
                                        chosen = Some(i);
                                        // Enter that chose a row is the list's: not the default
                                        // button's click as well, which would replace the change.
                                        if current != Some(i) {
                                            ui.input_mut(|input| {
                                                input.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, .. }));
                                            });
                                        }
                                    }
                                    let filter = egui::EventFilter { vertical_arrows: true, ..Default::default() };
                                    if pending == Some(i) {
                                        // With the filter at once: the next arrow is the list's,
                                        // not egui's move to the nearest widget (out of the list
                                        // at its ends).
                                        ui.memory_mut(|m| m.request_focus_with_filter(label.id, filter));
                                        label.scroll_to_me(None);
                                        // Painted before it took the focus: shown focused next frame.
                                        ui.ctx().request_repaint();
                                    }
                                    if label.has_focus() {
                                        ui.memory_mut(|m| m.set_focus_lock_filter(label.id, filter));
                                        focus_next = list_key(ui).and_then(|key| row_after(items, i, key, page)).or(focus_next);
                                    }
                                }
                                None => {
                                    ui.add_sized([ui.available_width(), row], egui::Separator::default());
                                }
                            }
                        }
                    };
                    let mut area = egui::ScrollArea::vertical().id_salt(("script-list", id)).max_height(height);
                    // A row out of a long list's laid-out rows: scrolled to first, so it is drawn.
                    if let Some(i) = pending.filter(|_| items.len() > ALL_ROWS) {
                        let step = row + ui.spacing().item_spacing.y;
                        area = area.vertical_scroll_offset((i as f32 * step - height / 2.0).max(0.0));
                    }
                    if items.len() <= ALL_ROWS {
                        area.show(ui, |ui| draw(ui, 0..items.len()));
                    } else {
                        area.show_rows(ui, row, items.len(), draw);
                    }
                    ui.data_mut(|d| match focus_next {
                        Some(i) => {
                            d.insert_temp(nav, i);
                        }
                        None => d.remove::<usize>(nav),
                    });
                })
            });
            if let Some(i) = chosen.filter(|i| Some(*i) != current) {
                st.edits.insert(id, json!(i));
                st.fire("change", id);
            }
            Some(named(r.response))
        }
        "progressbar" => {
            let (min, max) = range(n);
            let v = n["value"].as_f64().filter(|v| v.is_finite()).unwrap_or(min);
            let span = max - min;
            let fraction = if span > 0.0 { ((v - min) / span).clamp(0.0, 1.0) } else { 0.0 };
            // Ranges too wide to divide (a hostile host's) show as empty.
            let fraction = if fraction.is_finite() { fraction } else { 0.0 };
            Some(named(ui.add(egui::ProgressBar::new(fraction as f32).desired_width(width_of(n).unwrap_or(200.0)))))
        }
        "slider" => {
            let (min, max) = range(n);
            let mut v = st.edits.get(&id).and_then(Value::as_f64).or_else(|| n["value"].as_f64()).filter(|v| v.is_finite()).unwrap_or(min);
            let r = named(ui.add_enabled(enabled, egui::Slider::new(&mut v, min..=max)));
            if r.changed() {
                st.edits.insert(id, json!(v));
            }
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                st.fire("change", id);
            }
            Some(r)
        }
        _ => None,
    };
    match (response, tip) {
        (Some(r), Some(tip)) => Some(r.on_hover_text(tip)),
        (r, _) => r,
    }
}

/// A key that moves the focus in a list, taken from the input so nothing else acts on it too.
#[derive(Clone, Copy)]
enum ListKey {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

fn list_key(ui: &Ui) -> Option<ListKey> {
    use egui::{Key, Modifiers};
    ui.input_mut(|i| {
        [
            (Key::ArrowUp, ListKey::Up),
            (Key::ArrowDown, ListKey::Down),
            (Key::PageUp, ListKey::PageUp),
            (Key::PageDown, ListKey::PageDown),
            (Key::Home, ListKey::Home),
            (Key::End, ListKey::End),
        ]
        .into_iter()
        .find_map(|(key, to)| i.consume_key(Modifiers::NONE, key).then_some(to))
    })
}

/// The row `key` moves the focus to from row `from` of `items`, skipping separators (non-text
/// items); `page` rows for Page Up and Down. `None` when there is no such row.
fn row_after(items: &[Value], from: usize, key: ListKey, page: usize) -> Option<usize> {
    let text = |i: &usize| items.get(*i).is_some_and(Value::is_string);
    let last = items.len().checked_sub(1)?;
    match key {
        ListKey::Down => (from + 1..=last).find(text),
        ListKey::Up => (0..from).rev().find(text),
        ListKey::PageDown => (from.saturating_add(page).min(last)..=last).find(text).or_else(|| (from + 1..=last).rev().find(text)),
        ListKey::PageUp => (0..=from.saturating_sub(page)).rev().find(text).or_else(|| (0..from).find(text)),
        ListKey::Home => (0..=last).find(text),
        ListKey::End => (0..=last).rev().find(text),
    }
    .filter(|i| *i != from)
}

fn children(ui: &mut Ui, n: &Value, st: &mut Draw, depth: usize) {
    let Some(kids) = n["children"].as_array() else { return };
    let radios: Vec<u32> = kids.iter().filter(|k| k["type"] == "radiobutton").filter_map(id_of).collect();
    // A disabled group or panel disables everything in it, as the script side counts it.
    let disabled = n["enabled"] == false;
    let draw = |ui: &mut Ui, st: &mut Draw| {
        if disabled {
            ui.disable();
        }
        let mut label = None;
        for k in kids {
            let r = node(ui, k, st, depth + 1, &radios, label);
            // Static text names the control after it.
            label = (k["type"] == "statictext").then(|| r.map(|r| (r.id, k["text"].as_str().unwrap_or_default()))).flatten();
        }
    };
    if n["orientation"] == "row" {
        ui.horizontal(|ui| draw(ui, st));
    } else {
        ui.vertical(|ui| draw(ui, st));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> ScriptWindow {
        let tree = json!({"id": 0, "type": "window", "text": "Pick", "children": [
            {"id": 1, "type": "edittext", "text": "a"},
            {"id": 2, "type": "checkbox", "text": "Flag", "value": false},
            {"id": 3, "type": "group", "orientation": "row", "children": [
                {"id": 4, "type": "radiobutton", "text": "A", "value": true},
                {"id": 5, "type": "radiobutton", "text": "B", "value": false}
            ]},
            {"id": 6, "type": "listbox", "items": ["x", "y"], "selection": 0},
            {"id": 7, "type": "button", "text": "OK", "default": true},
            {"id": 8, "type": "button", "text": "Cancel", "cancel": true},
            {"id": 9, "type": "button", "text": "Off", "enabled": false}
        ]});
        ScriptWindow::new(1, 0, "Script: t".into(), tree)
    }

    /// A click that can't be the window's event (another click is waiting for the script) is
    /// refused before it changes anything: the waiting event's values stay as they were.
    #[test]
    fn a_click_refused_for_a_waiting_event_changes_nothing() {
        let ctx = egui::Context::default();
        let mut w = window();
        w.set_json_field(&ctx, "click", json!(7)).unwrap();
        assert!(w.set_json_field(&ctx, "click", json!(2)).is_err(), "the checkbox's click is refused");
        let event = w.take_event().unwrap();
        assert_eq!(event["id"], 7);
        assert_eq!(event["values"], json!([]), "the checkbox didn't change: {event}");
    }

    /// Automation sets values and clicks as the user would, and the run gets one event with the
    /// values changed; while the script is busy the window takes nothing.
    #[test]
    fn automation_sets_and_clicks_as_the_user_would() {
        let ctx = egui::Context::default();
        let mut w = window();
        w.set_json_field(&ctx, "1", json!("typed")).unwrap();
        w.set_json_field(&ctx, "click", json!(5)).unwrap();
        let event = w.take_event().unwrap();
        assert_eq!((&event["event"], &event["id"]), (&json!("click"), &json!(5)));
        let values: BTreeMap<u64, Value> = event["values"].as_array().unwrap().iter().map(|v| (v["id"].as_u64().unwrap(), v["value"].clone())).collect();
        assert_eq!(values.get(&1), Some(&json!("typed")));
        assert_eq!((values.get(&4), values.get(&5)), (Some(&json!(false)), Some(&json!(true))), "the radio buttons beside it turn off");
        assert!(w.set_json_field(&ctx, "click", json!(7)).is_err(), "busy: no input until it waits again");
        assert!(!w.json_fields().unwrap()["waiting"].as_bool().unwrap());
    }

    /// An edit made after the pass's event, before the run takes it, goes with the event: its
    /// values are the ones changed by the time it is taken.
    #[test]
    fn an_edit_after_the_event_goes_with_it() {
        let ctx = egui::Context::default();
        let mut w = window();
        w.set_json_field(&ctx, "6", json!(1)).unwrap();
        w.set_json_field(&ctx, "1", json!("typed after")).unwrap();
        let event = w.take_event().unwrap();
        assert_eq!((&event["event"], &event["id"]), (&json!("change"), &json!(6)));
        let values: BTreeMap<u64, Value> = event["values"].as_array().unwrap().iter().map(|v| (v["id"].as_u64().unwrap(), v["value"].clone())).collect();
        assert_eq!((values.get(&6), values.get(&1)), (Some(&json!(1)), Some(&json!("typed after"))));
    }

    /// Only controls that are there and enabled take input, and each takes only its kind of value.
    #[test]
    fn automation_input_is_checked_against_the_window() {
        let ctx = egui::Context::default();
        let mut w = window();
        assert!(w.set_json_field(&ctx, "click", json!(9)).is_err(), "disabled");
        assert!(w.set_json_field(&ctx, "click", json!(1)).is_err(), "an edit field is not clicked");
        assert!(w.set_json_field(&ctx, "42", json!(1)).is_err(), "no such control");
        assert!(w.set_json_field(&ctx, "2", json!("yes")).is_err(), "a checkbox takes true or false");
        assert!(w.set_json_field(&ctx, "6", json!(5)).is_err(), "no such item");
        assert!(w.take_event().is_none(), "nothing was filed");
        w.set_json_field(&ctx, "6", json!(1)).unwrap();
        assert_eq!(w.take_event().unwrap()["event"], "change", "a list's change is its event");
    }

    /// Enter is the default button and Escape the cancel button; without one, Escape closes the
    /// window, which the script decides on.
    #[test]
    fn enter_and_escape_click_the_default_and_cancel_buttons() {
        let ctx = egui::Context::default();
        let mut w = window();
        assert_eq!(w.confirm(&ctx), None, "the dialog stays: the script closes it");
        assert_eq!(w.take_event().unwrap()["id"], 7);
        w.wait(w.tree.clone(), w.title.clone());
        w.escape();
        assert_eq!(w.take_event().unwrap()["id"], 8);
        let mut bare = ScriptWindow::new(1, 3, "Script: t".into(), json!({"id": 3, "type": "window", "children": []}));
        bare.escape();
        let close = bare.take_event().unwrap();
        assert_eq!((&close["event"], &close["id"]), (&json!("close"), &json!(3)));
    }

    /// The values automation lists are the window's, with what the user changed.
    #[test]
    fn the_listed_values_follow_the_users_edits() {
        let ctx = egui::Context::default();
        let mut w = window();
        w.set_json_field(&ctx, "2", json!(true)).unwrap();
        let values = &w.json_fields().unwrap()["values"];
        assert_eq!((&values["1"], &values["2"], &values["6"]), (&json!("a"), &json!(true), &json!(0)));
        assert!(values.get("7").is_none(), "a button has no value");
    }

    /// What was typed into a password field is not listed, neither the script's text nor the
    /// user's; the field is named as hidden, and can still be set.
    #[test]
    fn a_password_fields_text_is_not_listed() {
        let ctx = egui::Context::default();
        let tree = json!({"id": 0, "type": "window", "text": "Sign in", "children": [
            {"id": 1, "type": "edittext", "text": "user"},
            {"id": 2, "type": "edittext", "text": "hunter2", "noecho": true}
        ]});
        let mut w = ScriptWindow::new(1, 0, "Script: t".into(), tree);
        w.set_json_field(&ctx, "2", json!("typed secret")).unwrap();
        let fields = w.json_fields().unwrap();
        assert_eq!(fields["values"]["1"], json!("user"));
        assert!(fields["values"].get("2").is_none(), "{fields}");
        assert_eq!(fields["hidden"], json!([2]));
        let shown = fields.to_string();
        assert!(!shown.contains("hunter2") && !shown.contains("typed secret"), "{shown}");
    }
}
