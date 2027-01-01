//! Image › Variables (Define… / Data Sets…), the data-driven graphics dialog, hosted on the
//! framework's dialog host as a [`VariablesDialog`]. Image › Apply Data Set… has its own small
//! dialog (`apply_data_set_ui`). All saving drives the
//! headless engine commands (`image.variables.define`, `image.applyDataSet`), so the control
//! channel drives it with `ui.dialog.set` / `confirm` exactly like a human.
//!
//! The dialog's state is [`VariablesState`], serialised in the shape of the engine command params,
//! so [`VariablesState::params`] passes it straight through.

use craft::behavior::{ColumnKey, ColumnWidth, DisplayOrder, IconId, ItemSource, Selection, SelectionChange};
use craft::theme::variant::Tone;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{
    Bind, CollectionEvent, ColumnEvent, ColumnSort, ColumnSpec, Entry, Politeness, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
    announce,
};
use craft::ui::dialog::{Alert, ChildDialog, DialogId, DialogResult, DialogStack, HeldOk, HostedAlert, StackDialog, dialog_id};
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::list::ListRow;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Label, with_env};
use craft::ui::runtime::focus::{FocusRequest, is_focused};
use craft::ui::runtime::measure;
use craft::ui::sections::GroupBox;
use craft::ui::table::{Table, sort_rows};
use craft::ui::tabs::{Tab, TabKind, TabStrip};
use craft::ui::text::TextField;
use egui::{Rect, Stroke, StrokeKind, Vec2, vec2};
use photocraft_engine::variables_cmds::{DATA_SET_NAME_MAX, DataSetNameProblem, data_set_cut_problem, data_set_name};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::PhotocraftApp;

#[cfg(test)]
mod default_name_tests;
#[cfg(test)]
mod name_rules_tests;
#[cfg(test)]
mod value_table_tests;
#[cfg(test)]
#[path = "variables_description_tests.rs"]
mod variables_description_tests;

/// The page of the dialog that shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Page {
    /// The variable definitions.
    #[default]
    Define,
    /// The data sets.
    DataSets,
}

fn fit() -> String {
    "fit".into()
}
fn center() -> String {
    "center".into()
}
fn visibility() -> String {
    "visibility".into()
}

/// One variable definition, shaped as an entry of the `image.variables.define` params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VarDef {
    /// The variable's name.
    pub name: String,
    /// The bound layer's id.
    #[serde(default)]
    pub layer: u64,
    /// `visibility`, `textReplacement` or `pixelReplacement`.
    #[serde(rename = "type", default = "visibility")]
    pub ty: String,
    /// The pixel replacement's fit method.
    #[serde(default = "fit")]
    pub method: String,
    /// The pixel replacement's alignment.
    #[serde(default = "center")]
    pub align: String,
    /// Whether the pixel replacement clips to the layer.
    #[serde(default)]
    pub clip: bool,
}

/// A data set's value for one variable: a flag for visibility, text for the rest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    /// A visibility value.
    Flag(bool),
    /// Replacement text or an image path.
    Text(String),
}

/// One value of a data set, shaped as an entry of a set's `values` in the `image.variables.dataSets` params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetValue {
    /// The variable's name.
    pub variable: String,
    /// `visibility`, `text` or `pixels`.
    pub kind: String,
    /// The value.
    pub value: Cell,
}

/// One data set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataSetRow {
    /// The set's name.
    pub name: String,
    /// One value per variable, in the order the user first showed them.
    #[serde(default)]
    pub values: Vec<SetValue>,
}

impl DataSetRow {
    fn fill_values(&mut self, defs: &[VarDef]) {
        let missing: Vec<_> = {
            let mut present: HashSet<_> = self.values.iter().map(|value| value.variable.as_str()).collect();
            defs.iter()
                .filter(|&def| present.insert(def.name.as_str()))
                .map(|def| {
                    let (kind, value) = match def.ty.as_str() {
                        "visibility" => ("visibility", Cell::Flag(true)),
                        "pixelReplacement" => ("pixels", Cell::Text(String::new())),
                        _ => ("text", Cell::Text(String::new())),
                    };
                    SetValue { variable: def.name.clone(), kind: kind.into(), value }
                })
                .collect()
        };
        self.values.extend(missing);
    }
}

/// What the dialog edits. Its JSON is what `ui.inspect` lists and `ui.dialog.set` takes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariablesState {
    /// The variable definitions.
    pub defs: Vec<VarDef>,
    /// The data sets.
    pub data_sets: Vec<DataSetRow>,
    /// The page that shows.
    pub page: Page,
    /// The data set the Data Sets page shows, always within `data_sets`.
    pub cur: usize,
}

fn method_name(m: &photocraft_doc::PixelMethod) -> &'static str {
    use photocraft_doc::PixelMethod::*;
    match m {
        Fit => "fit",
        Fill => "fill",
        AsIs => "asIs",
        Conform => "conform",
    }
}

fn align_name(a: &photocraft_doc::PixelAlign) -> &'static str {
    use photocraft_doc::PixelAlign::*;
    match a {
        TopLeft => "topLeft",
        TopCenter => "topCenter",
        TopRight => "topRight",
        CenterLeft => "centerLeft",
        Center => "center",
        CenterRight => "centerRight",
        BottomLeft => "bottomLeft",
        BottomCenter => "bottomCenter",
        BottomRight => "bottomRight",
    }
}

impl VariablesState {
    /// The document's variables as dialog state, on `page`, with the active data set selected. A variable the
    /// document still holds for a deleted layer (an older file) is left out, with the data set values that named it,
    /// so OK and Apply never send it back (#26707).
    pub fn from_doc(doc: &photocraft_doc::Document, page: Page) -> Self {
        let v = &doc.variables;
        let (live, stale): (Vec<_>, Vec<_>) = v.defs.iter().partition(|d| doc.layer(d.layer).is_some());
        let live_names: std::collections::HashSet<&str> = live.iter().map(|d| d.name.as_str()).collect();
        let stale: std::collections::HashSet<&str> = stale.iter().map(|d| d.name.as_str()).filter(|name| !live_names.contains(name)).collect();
        let defs = live
            .into_iter()
            .map(|d| {
                let (ty, method, align, clip) = match &d.kind {
                    photocraft_doc::VarKind::Visibility => ("visibility", "fit", "center", false),
                    photocraft_doc::VarKind::TextReplacement => ("textReplacement", "fit", "center", false),
                    photocraft_doc::VarKind::PixelReplacement { method, align, clip } => ("pixelReplacement", method_name(method), align_name(align), *clip),
                };
                VarDef { name: d.name.clone(), layer: d.layer.0, ty: ty.into(), method: method.into(), align: align.into(), clip }
            })
            .collect();
        let data_sets = v
            .data_sets
            .iter()
            .map(|s| DataSetRow {
                name: s.name.clone(),
                values: s
                    .values
                    .iter()
                    .filter(|dv| !stale.contains(&dv.variable.as_str()))
                    .map(|dv| {
                        let (kind, value) = match &dv.value {
                            photocraft_doc::variables::Value::Visibility(b) => ("visibility", Cell::Flag(*b)),
                            photocraft_doc::variables::Value::Text(t) => ("text", Cell::Text(t.clone())),
                            photocraft_doc::variables::Value::Pixels(p) => ("pixels", Cell::Text(p.clone())),
                        };
                        SetValue { variable: dv.variable.clone(), kind: kind.into(), value }
                    })
                    .collect(),
            })
            .collect();
        let mut state = VariablesState { defs, data_sets, page, cur: v.active.unwrap_or(0) };
        state.clamp();
        state
    }

    /// The params of `image.variables.define`: the definitions and the data sets.
    pub fn params(&self) -> Value {
        json!({"defs": self.defs, "dataSets": self.data_sets})
    }

    /// Whether the data sets are those of `document` (the state as the document holds it), not counting the values
    /// the dialog gives every set for a variable of the document.
    fn same_sets_as(&self, document: &VariablesState) -> bool {
        let mut mine = document.clone();
        mine.data_sets.clone_from(&self.data_sets);
        mine.data_sets.iter_mut().for_each(|set| set.fill_values(&mine.defs));
        let mut theirs = document.clone();
        theirs.data_sets.iter_mut().for_each(|set| set.fill_values(&theirs.defs));
        mine.data_sets == theirs.data_sets
    }

    /// Keeps `cur` within the rows.
    fn clamp(&mut self) {
        self.cur = self.cur.min(self.data_sets.len().saturating_sub(1));
    }
}

/// What the dialog answers with at OK.
#[derive(Clone, Debug, PartialEq)]
pub struct VariablesAnswer {
    /// The edited state.
    pub state: VariablesState,
}

/// The Variables dialog, hosted on the framework's dialog host.
pub struct VariablesDialog {
    state: VariablesState,
    table: ValueTable,
    /// Layers available to bind, top to bottom: (id, display name, is-text).
    layers: Vec<(u64, String, bool)>,
    /// The row an Apply click asked for; [`take`] runs it once.
    apply: Option<usize>,
    /// The values the dialog opened with, which Alt+Reset restores; handed to the form on its first pass.
    opening: Option<VariablesState>,
    /// The check of the data set names (#26699).
    names: NameCheck,
    /// The variables and data sets as the document holds them: sets the dialog did not change need no new check.
    stored: VariablesState,
}

/// Where the check of a data set's name stands (#26699): a name is checked when the focus leaves the Name field, and
/// every name at OK and Apply. A refused name opens an alert over the dialog; after it, the Name field has the focus
/// with its text selected.
#[derive(Default)]
struct NameCheck {
    /// The data set whose Name field holds the focus, and its name when the focus arrived.
    held: Option<(usize, String)>,
    /// The message of an alert to open.
    alert: Option<String>,
    /// Whether an alert of the check is open, or about to open.
    alerted: bool,
    /// Whether the Name field is to take the focus.
    refocus: bool,
    /// Why the last OK was refused, for automation: the window shows it in the alert. Gone when the alert closes.
    refused: Option<String>,
}

/// What a drawn pass found before it drew the form, for [`NameCheck::follow`].
struct Before {
    /// The set that showed.
    cur: usize,
    /// Its name.
    name: Option<String>,
    /// Every set, kept only while a rename is held: a refused rename puts them back.
    sets: Option<Vec<DataSetRow>>,
}

/// Why the set at `row` cannot have its name, compared as the names are stored.
fn rename_problem(state: &VariablesState, row: usize) -> Option<DataSetNameProblem> {
    let name = data_set_name(&state.data_sets.get(row)?.name);
    if name.is_empty() {
        Some(DataSetNameProblem::Empty { index: row })
    } else if state.data_sets.iter().enumerate().any(|(at, set)| at != row && data_set_name(&set.name) == name) {
        Some(DataSetNameProblem::InUse { index: row, name: name.to_string() })
    } else {
        None
    }
}

/// The first set of `state` whose name is empty or repeats an earlier set's, compared as the names are stored, when the
/// dialog gave the set that name: a name `stored` (the document's sets) already has as often is the document's own, as
/// an import may leave it, and is not refused. Two different names that only the cut makes equal are always refused,
/// as `image.variables.define` refuses them.
fn changed_name_problem(state: &VariablesState, stored: &VariablesState) -> Option<DataSetNameProblem> {
    use std::collections::{HashMap, hash_map::Entry};
    let mut had: HashMap<&str, usize> = HashMap::new();
    for set in &stored.data_sets {
        *had.entry(set.name.as_str()).or_default() += 1;
    }
    let mut used: HashMap<&str, usize> = HashMap::new();
    let mut first: HashMap<&str, &str> = HashMap::new();
    state.data_sets.iter().enumerate().find_map(|(index, set)| {
        let given = set.name.as_str();
        let count = used.entry(given).or_default();
        *count += 1;
        let added = *count > had.get(given).copied().unwrap_or(0);
        let name = data_set_name(given);
        if name.is_empty() {
            return added.then_some(DataSetNameProblem::Empty { index });
        }
        let earlier = match first.entry(name) {
            Entry::Vacant(slot) => {
                slot.insert(given);
                None
            }
            Entry::Occupied(slot) => Some(*slot.get()),
        };
        earlier.filter(|earlier| *earlier != given || added).map(|_| DataSetNameProblem::InUse { index, name: name.to_string() })
    })
}

impl NameCheck {
    /// Refuses with `problem`: the alert opens, and the Name field takes the focus after it.
    fn refuse(&mut self, problem: &DataSetNameProblem) {
        let message = match problem {
            DataSetNameProblem::Empty { .. } => tl!("Data set names cannot be empty.").to_string(),
            DataSetNameProblem::InUse { name, .. } => {
                crate::i18n::fmt(tl!("The data set name “{name}” is already in use. Please choose a different name."), &[("name", name)])
            }
        };
        self.refused = Some(message.clone());
        self.alert = Some(message);
        self.alerted = true;
        self.held = None;
    }

    /// Checks the names, as OK and Apply do, compared as `image.variables.define` stores them. A refusal shows the
    /// set to rename on the Data Sets page. Sets exactly as the document holds them (`stored`, names and values) are
    /// left as the dialog found them, so an edit of the variables alone is never held back by a name an import
    /// repeated. Otherwise, with a variable, only a name the dialog added is refused (an empty one, or one another
    /// set has, see [`changed_name_problem`]); without a variable the page has no Name field, and any other sets (an
    /// automation client's, or with an edited value) are refused for what the command would refuse, so that OK never
    /// closes the dialog over an edit the command then drops.
    fn check_all(&mut self, state: &mut VariablesState, stored: &VariablesState) -> bool {
        let problem = if state.same_sets_as(stored) {
            None
        } else if !state.defs.is_empty() {
            changed_name_problem(state, stored)
        } else {
            data_set_cut_problem(state.data_sets.iter().map(|set| set.name.as_str()))
        };
        let Some(problem) = problem else { return true };
        state.cur = problem.index();
        state.page = Page::DataSets;
        self.refuse(&problem);
        false
    }

    /// Ends the rename the Name field holds, as the focus leaving the field does: a changed name that is refused
    /// goes back to the old one, in the sets of `restore` when the pass that ends it may have changed them.
    fn settle(&mut self, state: &mut VariablesState, restore: Option<Vec<DataSetRow>>) -> bool {
        let Some((row, old)) = self.held.take() else { return true };
        let changed = state.data_sets.get(row).is_some_and(|set| set.name != old);
        let Some(problem) = rename_problem(state, row).filter(|_| changed) else { return true };
        if let Some(sets) = restore {
            state.data_sets = sets;
        }
        if let Some(set) = state.data_sets.get_mut(row) {
            set.name = old;
        }
        state.cur = row;
        state.page = Page::DataSets;
        self.refuse(&problem);
        false
    }

    /// Follows the Name field's focus through one drawn pass: `focused` says whether the field holds it now, and
    /// `before` is the page as the pass found it. A rename that is refused when the focus leaves puts `before` back
    /// with the set's old name, so whatever took the focus (New, an arrow, Delete) changed nothing.
    fn follow(&mut self, state: &mut VariablesState, mut before: Before, focused: bool) -> bool {
        let Some((row, _)) = self.held else {
            if focused && let Some(name) = before.name {
                self.held = Some((before.cur, name));
            }
            return true;
        };
        // Delete removed the set that was being renamed: its name is judged among the sets as they were, and a
        // refused one puts the set back under its old name instead of being deleted with it.
        if before.sets.as_ref().is_some_and(|sets| state.data_sets.len() < sets.len())
            && let Some(sets) = before.sets.take()
        {
            let after = std::mem::replace(&mut state.data_sets, sets);
            if !self.settle(state, None) {
                return false;
            }
            state.data_sets = after;
            return true;
        }
        if focused && row == state.cur {
            return true;
        }
        // New only adds a set at the end, so the renamed set is still at `row`.
        self.settle(state, before.sets)
    }
}

impl VariablesDialog {
    fn new(state: VariablesState, layers: Vec<(u64, String, bool)>) -> Self {
        let stored = state.clone();
        VariablesDialog { opening: Some(state.clone()), state, layers, apply: None, names: NameCheck::default(), table: ValueTable::default(), stored }
    }
}

const TYPES: &[(&str, &str)] = &[("visibility", "Visibility"), ("textReplacement", "Text Replacement"), ("pixelReplacement", "Pixel Replacement")];
const METHODS: &[(&str, &str)] = &[("fit", "Fit"), ("fill", "Fill"), ("conform", "Conform"), ("asIs", "As Is")];

fn label(text: &str) -> Label {
    Label::from(text.to_string())
}

fn entries(options: &[(&str, &str)]) -> Vec<Entry<String>> {
    options.iter().map(|(key, name)| Entry::new((*key).to_string(), label(crate::i18n::t(name)))).collect()
}

/// The two pages as the tab strip's item source, keyed by position.
struct Pages;

impl DisplayOrder<usize> for Pages {
    fn len(&self) -> usize {
        2
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < 2).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(if at == 0 { tl!("Define") } else { tl!("Data Sets") }))
    }
}

impl ItemSource<usize> for Pages {}

// Use the same wide photo and narrower layer in all four examples.
const PHOTO: Vec2 = vec2(88.0, 44.0);
const FRAME: Vec2 = vec2(48.0, 36.0);
const PICTURE: Vec2 = vec2(96.0, 52.0);

fn method_example(method: &str) -> (&'static str, Vec2) {
    match method {
        "fill" => (tl!("Fill scales the image proportionally to cover the layer. Extra pixels may extend beyond its edges."), PHOTO * (FRAME.y / PHOTO.y)),
        "asIs" => (tl!("As Is keeps the original image size, even if the image extends beyond the layer."), PHOTO),
        "conform" => (tl!("Conform stretches the image to match the layer's width and height exactly."), FRAME),
        _ => (tl!("Fit scales the whole image inside the layer without changing its proportions."), PHOTO * (FRAME.x / PHOTO.x)),
    }
}

/// The sun stretches with the photo. The heavier outline is the layer, including when the photo overflows it.
fn method_picture(ui: &mut egui::Ui, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(PICTURE, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let t = crate::theme::Tokens::get(ui.ctx());
    let frame = Rect::from_center_size(rect.center(), FRAME);
    let photo = Rect::from_center_size(rect.center(), size);
    let at = |x, y| photo.min + vec2(size.x * x, size.y * y);
    painter.rect_filled(frame, 0.0, t.field);
    painter.rect(photo, 0.0, t.accent_soft, Stroke::new(1.0, t.icon), StrokeKind::Inside);
    painter.add(egui::Shape::ellipse_filled(at(0.65, 0.28), vec2(size.x * 0.07, size.y * 0.14), t.icon));
    painter.line(vec![at(0.0, 0.85), at(0.35, 0.3), at(0.6, 0.78), at(0.8, 0.55), at(1.0, 0.85)], Stroke::new(1.5, t.icon));
    painter.rect_stroke(frame, 0.0, Stroke::new(2.0, t.text), StrokeKind::Inside);
}

fn description(ui: &mut egui::Ui, text: &'static str, picture: Option<Vec2>) {
    GroupBox::new(tl!("Description"), None).show(ui, |ui, _| {
        // Reserve the picture height so hovering Method doesn't move the controls in a centred dialog.
        ui.set_min_height(PICTURE.y);
        Row::new().show(ui, |ui, _| {
            if let Some(size) = picture {
                method_picture(ui, size);
            }
            Text::new(text).show(ui);
        });
    });
    if !ui.is_sizing_pass() {
        let key = ui.scope_id().with("variables-description");
        let previous = ui.ctx().data_mut(|data| {
            let previous = data.get_temp::<&'static str>(key);
            data.insert_temp(key, text);
            previous
        });
        if previous.is_some_and(|old| old != text) {
            announce(ui.ctx(), text, Politeness::Polite);
        }
    }
}

fn define_page(ui: &mut egui::Ui, layers: &[(u64, String, bool)], state: &mut VariablesState, table: &mut ValueTable) {
    let mut help = tl!("Variables let each data set control a layer's visibility, text or replacement pixels.");
    let mut picture = None;
    let layer_entries: Vec<Entry<u64>> = layers.iter().map(|(id, name, _)| Entry::new(*id, label(name))).collect();
    let type_entries = entries(TYPES);
    let method_entries = entries(METHODS);
    let mut remove = None;
    for (i, def) in state.defs.iter_mut().enumerate() {
        with_env(
            ui,
            |env| env.id_salt = Some(egui::Id::unique(i)),
            |ui| {
                Row::new().show(ui, |ui, _| {
                    let name = TextField::new(label(tl!("Name")), Bind::bound(&mut def.name)).show(ui);
                    if name.response.container_hovered() {
                        help = tl!("Name a new variable or rename an existing variable. The name links this layer to a value in each data set.");
                    }
                    let layer = Select::new(label(tl!("Layer")), Bind::given(def.layer), &layer_entries).show(ui);
                    if let Some(id) = layer.value() {
                        def.layer = *id;
                    }
                    if layer.response.container_hovered() {
                        help = tl!("Choose the layer you're defining this variable for.");
                    }
                    let ty = Select::new(label(tl!("Type")), Bind::given(def.ty.clone()), &type_entries).show(ui);
                    if let Some(value) = ty.value() {
                        def.ty.clone_from(value);
                    }
                    if ty.response.container_hovered() {
                        help = match def.ty.as_str() {
                            "visibility" => tl!("Visibility uses the value stored in each data set to show or hide the layer."),
                            "pixelReplacement" => tl!("Pixel Replacement loads the image from the file path stored in each data set."),
                            _ => help,
                        };
                    }
                    if def.ty == "pixelReplacement" {
                        let method = Select::new(label(tl!("Method")), Bind::given(def.method.clone()), &method_entries).show(ui);
                        if let Some(value) = method.value() {
                            def.method.clone_from(value);
                        }
                        if method.response.container_hovered() {
                            let (text, size) = method_example(&def.method);
                            help = text;
                            picture = Some(size);
                        }
                    }
                    if IconButton::new(IconId::new("minus")).label(label(tl!("Remove Variable"))).show(ui).clicked() {
                        remove = Some(i);
                    }
                });
            },
        );
    }
    if let Some(i) = remove {
        table.remove_definition(&mut state.defs, i);
    }
    if Button::new(label(tl!("Add Variable"))).show(ui).clicked() {
        let n = state.defs.len() + 1;
        let layer = layers.first().map_or(0, |l| l.0);
        state.defs.push(VarDef { name: format!("var{n}"), layer, ty: visibility(), method: fit(), align: center(), clip: false });
    }
    description(ui, help, picture);
}

/// Keep count-based numbering, skipping names still in use after deletions or renames.
fn default_data_set_name(sets: &[DataSetRow]) -> String {
    let taken: std::collections::HashSet<_> = sets.iter().map(|set| set.name.as_str()).collect();
    let mut n = sets.len() + 1;
    loop {
        let name = format!("Data Set {n}");
        if !taken.contains(name.as_str()) {
            return name;
        }
        n += 1;
    }
}

const NAME: ColumnKey = ColumnKey::new("name");
const VALUE: ColumnKey = ColumnKey::new("value");
const LAYER: ColumnKey = ColumnKey::new("layer");

/// View state belongs to this opening of the dialog, never to the data sent to the engine.
struct ValueTable {
    sort: ColumnSort,
    /// Index in Define order. Names can change or repeat, and sorting only moves displayed rows.
    selected: Option<usize>,
    /// The editor writes through to the form, but the table keeps the pre-edit summary until blur.
    editing: Option<String>,
    /// Missing values are filled once per set of definitions or imported data.
    values_filled: bool,
}

impl Default for ValueTable {
    fn default() -> Self {
        Self { sort: ColumnSort::ascending(NAME), selected: None, editing: None, values_filled: false }
    }
}

fn value_summary(value: &Cell, ty: &str) -> String {
    match value {
        Cell::Flag(true) => tl!("Visible").to_string(),
        Cell::Flag(false) => tl!("Invisible").to_string(),
        Cell::Text(path) if ty == "pixelReplacement" => {
            // Paths in an imported set can use either separator on any platform.
            if let (Some(first), Some(last)) = (path.find(['/', '\\']), path.rfind(['/', '\\']))
                && first < last
            {
                format!("{}...{}", &path[..=first], &path[last..])
            } else {
                path.clone()
            }
        }
        Cell::Text(text) => text.split(['\r', '\n']).next().unwrap_or_default().to_string(),
    }
}

struct ValueRow<'a> {
    index: usize,
    cell: usize,
    def: &'a VarDef,
    value: String,
    layer: &'a str,
}

struct ValueRows<'a>(Vec<ValueRow<'a>>);

impl DisplayOrder<usize> for ValueRows<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn key(&self, at: usize) -> usize {
        self.0[at].index
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        self.0.iter().position(|row| row.index == *key)
    }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|row| Cow::Borrowed(row.def.name.as_str()))
    }
}

impl ItemSource<usize> for ValueRows<'_> {}

impl ValueTable {
    fn remove_definition(&mut self, defs: &mut Vec<VarDef>, index: usize) {
        defs.remove(index);
        self.selected = match self.selected {
            Some(i) if i == index => None,
            Some(i) if i > index => Some(i - 1),
            other => other,
        };
    }

    // Each visit starts in name order. Keep the selected variable, even if its row moves.
    fn page_changed(&mut self, previous: Page, current: Page) {
        if previous != current && current == Page::DataSets {
            self.sort = ColumnSort::ascending(NAME);
            self.values_filled = false;
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, defs: &[VarDef], layers: &[(u64, String, bool)], set: &mut DataSetRow, cur: usize) {
        let previous = self.selected;
        // The first stored entry still wins when an input contains duplicate keys.
        let mut cells = HashMap::with_capacity(set.values.len());
        for (index, value) in set.values.iter().enumerate() {
            cells.entry(value.variable.as_str()).or_insert(index);
        }
        let mut layer_names = HashMap::with_capacity(layers.len());
        for (id, name, _) in layers {
            layer_names.entry(*id).or_insert(name.as_str());
        }
        let mut rows = ValueRows(Vec::with_capacity(defs.len()));
        for (index, def) in defs.iter().enumerate() {
            let Some(&cell) = cells.get(def.name.as_str()) else { continue };
            let layer = layer_names.get(&def.layer).copied().unwrap_or_default();
            let preview = self.editing.as_ref().filter(|_| previous == Some(index));
            let value = preview.cloned().unwrap_or_else(|| value_summary(&set.values[cell].value, &def.ty));
            rows.0.push(ValueRow { index, cell, def, value, layer });
        }
        sort_rows(&mut rows.0, Some(&self.sort), |a, b, column| {
            if *column == VALUE {
                a.value.cmp(&b.value)
            } else if *column == LAYER {
                a.layer.cmp(b.layer)
            } else {
                a.def.name.cmp(&b.def.name)
            }
        });
        let Some(first) = rows.0.first() else { return };
        let mut selected = previous.unwrap_or(first.index);
        let columns = vec![
            ColumnSpec::new(NAME, label(tl!("Name")), ColumnWidth::fill(1.0)).sortable(),
            ColumnSpec::new(VALUE, label(tl!("Value")), ColumnWidth::fill(1.0)).sortable(),
            ColumnSpec::new(LAYER, label(tl!("Layer")), ColumnWidth::fill(1.0)).sortable(),
        ];
        let table = Table::<usize>::new(label(tl!("Data Set Values")), columns)
            .plain_header_menu(true)
            .select(SelectMode::Single)
            .selection(Bind::given(Selection::single(selected)))
            .sort(Some(self.sort.clone()))
            .min_rows(4)
            .max_rows(8)
            .show_items(ui, &rows, &mut |_, cx| {
                let row = &rows.0[cx.at];
                let (icon, kind) = match row.def.ty.as_str() {
                    "visibility" => ("eye", tl!("Visibility")),
                    "pixelReplacement" => ("image", tl!("Pixel Replacement")),
                    _ => ("type", tl!("Text Replacement")),
                };
                ListRow::new(label(&row.def.name))
                    .icon(IconSpec::svg(IconId::new(icon)))
                    .accessible_name(crate::i18n::fmt(tl!("{name}, {kind}"), &[("kind", kind), ("name", &row.def.name)]))
                    .cells(cx.cells())
                    .cell(VALUE, label(&row.value))
                    .cell(LAYER, label(row.layer))
            });
        for event in table.events {
            match event {
                CollectionEvent::Column(ColumnEvent::Sort { key, descending, .. }) => {
                    self.sort = ColumnSort::new(key, descending);
                    ui.ctx().request_repaint();
                }
                CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                    if let Some(key) = keys.last() {
                        selected = *key;
                    }
                }
                CollectionEvent::ContextMenu(request) => selected = request.key,
                CollectionEvent::Activate(key) => selected = key,
                _ => {}
            }
        }
        // Resolve the pick against the rows the user saw before a blur can reorder the Value column.
        let was_editing = self.editing.take().is_some();
        let Some(row) = rows.0.into_iter().find(|r| r.index == selected) else { return };
        self.selected = Some(selected);
        let cell = &mut set.values[row.cell];
        let mut editing = false;
        with_env(
            ui,
            |env| env.id_salt = Some(egui::Id::unique((cur, &row.def.name))),
            |ui| {
                Row::new().show(ui, |ui, _| {
                    Text::new(label(&row.def.name)).show(ui);
                    match &mut cell.value {
                        Cell::Flag(on) => {
                            if Checkbox::new(Bind::bound(on)).label(label(tl!("Visible"))).show(ui).value().is_some() {
                                ui.ctx().request_repaint();
                            }
                        }
                        Cell::Text(text) => {
                            let edit = TextField::new(label(&row.def.name), Bind::bound(text)).show(ui);
                            // The text part holds egui focus for the field, even across Enter or Escape.
                            editing = craft::ui::runtime::focus::is_focused(ui.ctx(), edit.response.id);
                        }
                    }
                });
            },
        );
        self.editing = editing.then_some(row.value);
        if was_editing && !editing {
            ui.ctx().request_repaint();
        }
    }
}

/// Edits one data set; returns the row an Apply click asked for. `refocus` asks the Name field to take the focus with
/// its text selected, until it has; `name_focused` is set to whether the field holds the focus, in a drawn pass.
fn data_sets_page(
    ui: &mut egui::Ui,
    state: &mut VariablesState,
    layers: &[(u64, String, bool)],
    table: &mut ValueTable,
    refocus: &mut bool,
    name_focused: &mut Option<bool>,
) -> Option<usize> {
    if state.defs.is_empty() {
        Text::new(label(tl!("Define at least one variable first."))).show(ui);
        return None;
    }
    if !table.values_filled {
        for set in &mut state.data_sets {
            set.fill_values(&state.defs);
        }
        table.values_filled = true;
    }
    state.clamp();
    let total = state.data_sets.len();
    let previous = state.cur;
    Row::new().show(ui, |ui, _| {
        if IconButton::new(IconId::new("chevron_left")).label(label(tl!("Previous Data Set"))).enabled(state.cur > 0).show(ui).clicked() {
            state.cur -= 1;
        }
        let name = state.data_sets.get(state.cur).map_or_else(|| tl!("(none)").to_string(), |s| s.name.clone());
        let shown = if total == 0 { 0 } else { state.cur + 1 };
        let template = "Data Set: {name}  ({index}/{total})";
        let text = crate::i18n::fmt(tl!(template), &[("name", &name), ("index", &shown.to_string()), ("total", &total.to_string())]);
        Text::new(label(&text)).show(ui);
        if IconButton::new(IconId::new("chevron_right")).label(label(tl!("Next Data Set"))).enabled(state.cur + 1 < total).show(ui).clicked() {
            state.cur += 1;
        }
        if Button::new(label(tl!("New"))).show(ui).clicked() {
            let name = default_data_set_name(&state.data_sets);
            let mut set = DataSetRow { name, values: Vec::new() };
            set.fill_values(&state.defs);
            state.data_sets.push(set);
            state.cur = state.data_sets.len() - 1;
        }
        if total > 0 && Button::new(label(tl!("Delete"))).show(ui).clicked() {
            state.data_sets.remove(state.cur);
            state.clamp();
        }
    });
    let cur = state.cur;
    if previous != cur || total != state.data_sets.len() {
        table.editing = None;
    }
    let set = state.data_sets.get_mut(cur)?;
    // A name holds 255 characters (#26699).
    let field = TextField::new(label(tl!("Name")), Bind::bound(&mut set.name)).limit(DATA_SET_NAME_MAX);
    // A measuring run draws the field too but moves no focus.
    let drawn = !ui.is_sizing_pass() && !measure::active(ui.ctx());
    let take = drawn && *refocus;
    let name = if take { field.request_focus(FocusRequest::Take).select_all(true) } else { field }.show(ui);
    if drawn {
        let focused = is_focused(ui.ctx(), name.response.id);
        *refocus &= !focused;
        *name_focused = Some(focused);
    }
    table.show(ui, &state.defs, layers, set, cur);
    Button::new(label(tl!("Apply"))).show(ui).clicked().then_some(cur)
}

impl StackDialog for VariablesDialog {
    type Result = VariablesAnswer;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.variables")
    }

    /// An Apply click files its row in `apply` for [`take`]. A click is the pass's own input, so a second pass
    /// of the frame does not file it again.
    fn show(&mut self, ui: &mut egui::Ui, stack: &DialogStack) -> Option<DialogResult<VariablesAnswer>> {
        let id = self.id();
        let VariablesDialog { state, layers, apply, opening, names, table, stored } = self;
        // The alert of a refused name closed: the Name field takes the focus back.
        if names.alerted && names.alert.is_none() && stack.is_top(id) {
            names.alerted = false;
            names.refocus = true;
            names.refused = None;
        }
        let before = Before {
            cur: state.cur,
            name: state.data_sets.get(state.cur).map(|set| set.name.clone()),
            sets: names.held.is_some().then(|| state.data_sets.clone()),
        };
        // OK stays open so that a refused name can keep the dialog; an accepted OK closes it below.
        let previous = state.page;
        let mut reset = false;
        let mut form = FormDialog::new(label(tl!("Variables")), Bind::bound(&mut *state)).accept_stays_open(true).on_reset(|_| reset = true);
        if let Some(opening) = opening.take() {
            form = form.opening(opening);
        }
        let mut asked = None;
        let mut name_focused = None;
        let refocus = &mut names.refocus;
        let shown = form.show(ui, |ui, _form, state| {
            let mut page = if state.page == Page::Define { 0 } else { 1 };
            let strip = TabStrip::new(label(tl!("Variables")))
                .kind(TabKind::Text)
                .shown(page)
                .show_items(ui, &Pages, &mut |key, _| Tab::new(label(if *key == 0 { tl!("Define") } else { tl!("Data Sets") })));
            for event in strip.response.events {
                if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                    && let Some(key) = keys.into_iter().last()
                {
                    page = key.min(1);
                }
            }
            state.page = if page == 0 { Page::Define } else { Page::DataSets };
            table.page_changed(previous, state.page);
            if layers.is_empty() {
                Notice::new(Tone::Info, label(tl!("Open a document to define variables."))).layout(NoticeLayout::Centred).show(ui);
            } else if state.page == Page::Define {
                define_page(ui, layers, state, table);
            } else {
                asked = data_sets_page(ui, state, layers, table, refocus, &mut name_focused);
            }
            true
        });
        if reset {
            // Reset restores the opening definitions, so an edited index may now refer to another variable.
            *table = ValueTable::default();
        }
        if reset || asked.is_some() || state.page != Page::DataSets {
            table.editing = None;
        }
        if shown.closed.is_some() {
            return Some(DialogResult::Cancel);
        }
        if reset {
            // Reset put the opening sets back under the Name field: its rename is over, with nothing to check or to
            // put back. The next pass that finds the focus in the field starts a new one.
            names.held = None;
            return None;
        }
        if ui.is_sizing_pass() || measure::active(ui.ctx()) {
            return None;
        }
        // OK and Apply end a rename as the focus leaving the field does, though the field may still hold the focus
        // in the pass of the click. A rename refused in this pass also holds back the OK or Apply.
        let acting = asked.is_some() || shown.picked == Some(0);
        let drawn = state.page;
        let mut answer = None;
        if names.follow(state, before, name_focused.unwrap_or(false) && !acting) {
            if asked.is_some() && names.check_all(state, stored) {
                *apply = asked;
            }
            if shown.picked == Some(0) && names.check_all(state, stored) {
                answer = Some(DialogResult::Ok(VariablesAnswer { state: state.clone() }));
            }
        }
        // A refusal that shows the Data Sets page enters it as a click on its tab does.
        table.page_changed(drawn, state.page);
        answer
    }

    fn take_child(&mut self) -> Option<ChildDialog> {
        let message = self.names.alert.take()?;
        // The tone line names the error icon's inline notice in the accessibility tree.
        Some(ChildDialog::new(HostedAlert::new(Alert::new(tl!("Variables"), message).tone(Tone::Bad, tl!("Error")))))
    }

    /// OK without a click: a refused name opens its alert and gives no answer, as the button does.
    fn confirm(&mut self, _ctx: &egui::Context) -> Option<VariablesAnswer> {
        let shown = self.state.page;
        let accepted = self.names.settle(&mut self.state, None) && self.names.check_all(&mut self.state, &self.stored);
        self.table.page_changed(shown, self.state.page);
        accepted.then(|| VariablesAnswer { state: self.state.clone() })
    }

    /// Why OK was refused, which an automation `confirm` gets as its error.
    fn held_state(&self) -> Option<HeldOk> {
        self.names.refused.clone().map(|reason| HeldOk::Refused(reason.into()))
    }

    fn json_fields(&self) -> Option<Value> {
        serde_json::to_value(&self.state).ok()
    }

    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let bad = |e: serde_json::Error| format!("`{field}` is not valid: {e}");
        let previous_cur = self.state.cur;
        match field {
            "defs" => {
                self.state.defs = serde_json::from_value(value).map_err(bad)?;
                self.table.selected = None;
                self.table.values_filled = false;
            }
            "dataSets" => {
                self.state.data_sets = serde_json::from_value(value).map_err(bad)?;
                self.table.values_filled = false;
                // The list was rewritten under the Name field: its rename is over, and OK checks the new names.
                self.names.held = None;
            }
            "page" => {
                let page = serde_json::from_value(value).map_err(bad)?;
                if self.state.page == page {
                    return Ok(());
                }
                self.table.page_changed(self.state.page, page);
                self.state.page = page;
            }
            "cur" => self.state.cur = usize::try_from(serde_json::from_value::<u64>(value).map_err(bad)?).unwrap_or(usize::MAX),
            _ => return Err(format!("the Variables dialog has no field `{field}`")),
        }
        self.state.clamp();
        // Setting the already displayed Data Set does not blur its value editor.
        if field != "cur" || self.state.cur != previous_cur {
            self.table.editing = None;
        }
        Ok(())
    }
}

/// Layers available to bind, top to bottom: (id, display name, is-text).
fn layer_options(app: &PhotocraftApp) -> Vec<(u64, String, bool)> {
    let Some(st) = app.session.active() else { return Vec::new() };
    st.doc.walk().iter().map(|(_, _, l)| (l.id.0, l.name.clone(), matches!(l.content, photocraft_doc::LayerContent::Text(_)))).collect()
}

/// Menu entry points. Returns None for ids this module doesn't own.
pub fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let has_params = params.as_object().is_some_and(|o| !o.is_empty());
    let page = match id {
        "image.variables.define" if !has_params => Page::Define,
        "image.variables.dataSets" if !has_params => Page::DataSets,
        // No data set named: the Apply Data Set dialog picks one from the list.
        "image.applyDataSet" if !has_params => {
            return Some(Ok(json!({"dialog": crate::panels::apply_data_set_ui::open(app).value().to_string()})));
        }
        _ => return None,
    };
    let state = app.session.active().map(|st| VariablesState::from_doc(&st.doc, page)).unwrap_or(VariablesState { page, ..Default::default() });
    let opened = app.framework.dialogs.open(VariablesDialog::new(state, layer_options(app)));
    Some(Ok(json!({"dialog": opened.value().to_string()})))
}

/// Saves the edited definitions and data sets as one "Edit Variables" history state, then applies
/// `index` when given. OK adds its state even when nothing changed; an Apply that follows no edit
/// adds only its own.
fn save(app: &mut PhotocraftApp, state: &VariablesState, index: Option<usize>) -> Result<(), String> {
    let saved = app.session.active().map(|st| VariablesState::from_doc(&st.doc, state.page));
    let edited = saved.as_ref().is_none_or(|saved| saved.defs != state.defs || saved.data_sets != state.data_sets);
    if index.is_none() || edited {
        // Sets the dialog did not change stay as the document holds them when the command would refuse their names
        // (a document from before names were cut), so the edit of the variables is not lost with them. OK and Apply
        // refuse such names before this when a set was edited, so no edited value is left out.
        let names = || state.data_sets.iter().map(|set| set.name.as_str());
        let sets_kept = saved.as_ref().is_some_and(|saved| state.same_sets_as(saved));
        let kept = sets_kept && data_set_cut_problem(names()).is_some();
        app.run("image.variables.define", if kept { json!({"defs": state.defs}) } else { state.params() })?;
    }
    if let Some(index) = index {
        app.run("image.applyDataSet", json!({"index": index}))?;
    }
    Ok(())
}

/// What OK does: saves the definitions and data sets. It applies nothing; the Data Sets page's
/// Apply and Image › Apply Data Set… do.
fn finish(app: &mut PhotocraftApp, answer: VariablesAnswer) -> Result<(), String> {
    save(app, &answer.state, None)
}

/// The dialog's result pump (a `TAKERS` row): runs a pending Apply, then the result of a closed dialog. Each call
/// runs only the request the dialog filed since the last call, and an answer is taken once.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    let pending = app.framework.dialogs.get_mut::<VariablesDialog>().and_then(|d| d.apply.take().map(|index| (index, d.state.clone())));
    if let Some((index, state)) = pending {
        let saved = save(app, &state, Some(index));
        let applied = app.session.active().map(|st| VariablesState::from_doc(&st.doc, state.page));
        if let (Some(mut fresh), Some(dialog)) = (applied, app.framework.dialogs.get_mut::<VariablesDialog>()) {
            // The definition edit commits before an Apply that then fails, so the sets the document holds are the
            // baseline of the next check either way; only a done Apply takes the document's state into the dialog.
            dialog.stored.clone_from(&fresh);
            if saved.is_ok() {
                fresh.cur = state.cur;
                fresh.clamp();
                dialog.state = fresh;
                dialog.table.values_filled = false;
            }
        }
        if let Err(error) = saved {
            app.ui.status = error;
        }
    }
    if let Some(DialogResult::Ok(answer)) = app.framework.dialogs.take::<VariablesDialog>()
        && let Err(error) = finish(app, answer)
    {
        app.ui.status = error;
    }
}

#[cfg(test)]
#[path = "variables_ui/stale_variable_tests.rs"]
mod stale_variable_tests;
