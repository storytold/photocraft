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
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::list::ListRow;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Label, with_env};
use craft::ui::sections::GroupBox;
use craft::ui::table::{Table, sort_rows};
use craft::ui::tabs::{Tab, TabKind, TabStrip};
use craft::ui::text::TextField;
use egui::{Rect, Stroke, StrokeKind, Vec2, vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::PhotocraftApp;

#[cfg(test)]
mod default_name_tests;
#[cfg(test)]
#[path = "variables_ui/new_set_values_tests.rs"]
mod new_set_values_tests;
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
    /// Whether the dialog gave this value as a start and the user has not changed it since. Only such a value starts
    /// again when its variable moves to another layer; one the user chose stays, whatever it equals. The fixed
    /// default shown for a sparse saved set is not marked, so it stays too, unless it is an empty path.
    #[serde(skip)]
    pub untouched: bool,
}

impl SetValue {
    /// An empty path the dialog filled in and the user never chose. Neither OK nor Apply saves it: no value
    /// replaces nothing, where Apply refuses a set that holds an empty path.
    fn is_unchosen_path(&self) -> bool {
        self.untouched && self.kind == "pixels" && matches!(&self.value, Cell::Text(path) if path.is_empty())
    }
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
    /// Whether New made this set in this opening of the dialog. A value it lacks (its name was shared) is then read
    /// from the document, not taken for one a sparse saved set lacks.
    #[serde(skip)]
    pub made: bool,
}

/// Carries the dialog's marks over to data sets a client wrote back: a value written back as the dialog lists it is
/// still the start the dialog gave, not a chosen one, and a set New made stays one. A set pairs with the old set of
/// its name; sets that share a name pair in order while as many share it as before. A set without a pair keeps its
/// values as chosen ones.
fn keep_marks(old: &[DataSetRow], new: &mut [DataSetRow]) {
    let mut named: HashMap<&str, Vec<&DataSetRow>> = HashMap::new();
    for set in old {
        named.entry(&set.name).or_default().push(set);
    }
    let mut incoming: HashMap<String, usize> = HashMap::new();
    for set in new.iter() {
        *incoming.entry(set.name.clone()).or_default() += 1;
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    for set in new {
        let nth = seen.entry(set.name.clone()).or_default();
        let pair = named.get(set.name.as_str()).filter(|old| incoming.get(&set.name) == Some(&old.len())).and_then(|old| old.get(*nth));
        *nth += 1;
        let Some(pair) = pair else { continue };
        set.made = pair.made;
        for v in &mut set.values {
            v.untouched = pair.values.iter().any(|o| o.untouched && o.variable == v.variable && o.kind == v.kind && o.value == v.value);
        }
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
                        SetValue { variable: dv.variable.clone(), kind: kind.into(), value, untouched: false }
                    })
                    .collect(),
                made: false,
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

    /// Keeps `cur` within the rows.
    fn clamp(&mut self) {
        self.cur = self.cur.min(self.data_sets.len().saturating_sub(1));
    }

    /// What OK saves, so OK without a visit to the Data Sets page keeps the document's values: a variable added in
    /// the dialog (not in `saved`) gets the document's value in every set, and so does a value left from before its
    /// variable's type changed. A saved set that lacks a value stays without it, and a Pixel Replacement gets none:
    /// no value replaces nothing, where Apply refuses a set that holds an empty path. An empty path the Data Sets
    /// page filled in earlier is left out by [`save`].
    fn fill_new(&mut self, now: &HashMap<u64, LayerNow>, saved: &HashSet<String>) {
        self.fill(now, saved, true);
    }

    /// Gives every data set one value per variable, of the kind the variable's type has now. A missing value, or one
    /// left from before the type changed, starts from the bound layer's current state in `now` (see
    /// [`layer_states`]): its visibility, or its text for a Text Replacement on a text layer. Anything else, a layer
    /// `now` doesn't list, and a value missing for a variable named in `saved` (one the document already had when
    /// the dialog opened, so a sparse set keeps showing the fixed default) in a set New did not make gets the fixed
    /// default: Visible, empty text, no file.
    fn fill_values(&mut self, now: &HashMap<u64, LayerNow>, saved: &HashSet<String>) {
        self.fill(now, saved, false);
    }

    /// [`fill_values`](Self::fill_values), or with `ok_only` what [`fill_new`](Self::fill_new) saves. A name two
    /// definitions share is left alone: the document refuses it, and which definition a value under it belongs to is
    /// open until the user renames or removes one.
    fn fill(&mut self, now: &HashMap<u64, LayerNow>, saved: &HashSet<String>, ok_only: bool) {
        let shared = |name: &str| self.defs.iter().filter(|d| d.name == name).nth(1).is_some();
        for set in &mut self.data_sets {
            for def in self.defs.iter().filter(|d| !shared(&d.name)) {
                let kind = value_kind(&def.ty);
                let stale = set.values.iter().position(|v| v.variable == def.name);
                let found = set.values.iter().any(|v| v.variable == def.name && v.kind == kind);
                // The value Apply uses stays. Every entry of another kind (Apply skips it) goes, so it is neither
                // shown in its place nor turned into a second value that would override it.
                set.values.retain(|v| v.variable != def.name || v.kind == kind);
                let sparse = !set.made && stale.is_none() && saved.contains(&def.name);
                if found || (ok_only && (sparse || kind == "pixels")) {
                    continue;
                }
                let layer = if sparse { None } else { now.get(&def.layer) };
                // An empty path is marked in a sparse set too, so that no save writes it.
                let untouched = !sparse || kind == "pixels";
                let value = SetValue { variable: def.name.clone(), kind: kind.into(), value: start_value(&def.ty, layer), untouched };
                // In the place of the first entry it replaces, so the set keeps its order.
                match stale.filter(|i| *i <= set.values.len()) {
                    Some(i) => set.values.insert(i, value),
                    None => set.values.push(value),
                }
            }
        }
    }
}

/// The value a variable of type `ty` starts from on `layer`; the fixed default (Visible, empty text) without one.
fn start_value(ty: &str, layer: Option<&LayerNow>) -> Cell {
    match ty {
        "visibility" => Cell::Flag(layer.is_none_or(|l| l.visible)),
        "pixelReplacement" => Cell::Text(String::new()),
        _ => Cell::Text(layer.map(|l| l.text.clone()).unwrap_or_default()),
    }
}

/// A layer's state a new data set value starts from.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerNow {
    /// Whether the layer shows.
    pub visible: bool,
    /// The layer's text, line breaks kept; empty for a layer that isn't a text layer.
    pub text: String,
}

/// Every layer's current state by layer id: what a new data set's values start from, read through the engine's
/// [`current_value`](photocraft_engine::variables_cmds::current_value) so the dialog and its tests read one
/// rule.
pub fn layer_states(doc: &photocraft_doc::Document) -> HashMap<u64, LayerNow> {
    use photocraft_doc::variables::Value as V;
    use photocraft_engine::variables_cmds::current_value;
    doc.walk()
        .iter()
        .map(|(_, _, l)| {
            let visible = !matches!(current_value(doc, l.id, &photocraft_doc::VarKind::Visibility), V::Visibility(false));
            let text = match current_value(doc, l.id, &photocraft_doc::VarKind::TextReplacement) {
                V::Text(text) => text,
                _ => String::new(),
            };
            (l.id.0, LayerNow { visible, text })
        })
        .collect()
}

/// The `kind` a data set value has for a variable of type `ty`.
fn value_kind(ty: &str) -> &'static str {
    match ty {
        "visibility" => "visibility",
        "pixelReplacement" => "pixels",
        _ => "text",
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
    /// The document's layers as they were when the dialog opened, for a new data set's starting values.
    now: HashMap<u64, LayerNow>,
    /// The names of the variables the document held when the dialog opened, less the ones removed in the dialog: a
    /// variable added under such a name is a new one.
    saved: HashSet<String>,
    /// `saved` as the dialog opened, which Alt+Reset restores with the values.
    opened: HashSet<String>,
}

impl VariablesDialog {
    fn new(state: VariablesState, layers: Vec<(u64, String, bool)>, now: HashMap<u64, LayerNow>) -> Self {
        let saved: HashSet<String> = state.defs.iter().map(|d| d.name.clone()).collect();
        VariablesDialog { opening: Some(state.clone()), state, layers, apply: None, now, opened: saved.clone(), saved, table: ValueTable::default() }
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

/// What a Layer change of the variable `name` does to its values: the starting values the user left untouched go, and
/// the name leaves `saved`, so the next fill reads the new layer, also for a variable the document already had. An
/// empty path is the same on every layer, so it stays.
fn restart_values(sets: &mut [DataSetRow], name: &str, saved: &mut HashSet<String>) {
    let mut dropped = false;
    for set in sets {
        let held = set.values.len();
        set.values.retain(|v| v.variable != name || !v.untouched || v.is_unchosen_path());
        dropped |= set.values.len() != held;
    }
    if dropped {
        saved.remove(name);
    }
}

/// Edits the definitions. A variable removed here takes its values out of every data set and its name out of `saved`,
/// and a variable that moves to another layer drops the starting values the user left untouched (its name then leaves
/// `saved` too), so both start from the document again.
fn define_page(ui: &mut egui::Ui, layers: &[(u64, String, bool)], state: &mut VariablesState, saved: &mut HashSet<String>) {
    let mut help = tl!("Variables let each data set control a layer's visibility, text or replacement pixels.");
    let mut picture = None;
    let layer_entries: Vec<Entry<u64>> = layers.iter().map(|(id, name, _)| Entry::new(*id, label(name))).collect();
    let type_entries = entries(TYPES);
    let method_entries = entries(METHODS);
    let mut remove = None;
    let mut rebound = None;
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
                    if let Some(id) = layer.value()
                        && *id != def.layer
                    {
                        rebound = Some(def.name.clone());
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
    if let Some(name) = rebound {
        restart_values(&mut state.data_sets, &name, saved);
    }
    if let Some(i) = remove.filter(|i| *i < state.defs.len()) {
        let gone = state.defs.remove(i).name;
        if !state.defs.iter().any(|d| d.name == gone) {
            for set in &mut state.data_sets {
                set.values.retain(|v| v.variable != gone);
            }
            saved.remove(&gone);
        }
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
    /// The same key the data set uses, even after Define removes an earlier variable.
    selected: Option<String>,
    /// The editor writes through to the form, but the table keeps the pre-edit summary until blur.
    editing: Option<String>,
}

impl Default for ValueTable {
    fn default() -> Self {
        Self { sort: ColumnSort::ascending(NAME), selected: None, editing: None }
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
    // Each visit, and each Reset, starts in name order. Keep the selected variable, even if its row moves.
    fn page_changed(&mut self, previous: Page, current: Page) {
        if previous != current && current == Page::DataSets {
            self.sort = ColumnSort::ascending(NAME);
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, defs: &[VarDef], layers: &[(u64, String, bool)], set: &mut DataSetRow, cur: usize) {
        let previous = self.selected.as_deref().and_then(|name| defs.iter().position(|def| def.name == name));
        let mut rows = ValueRows(Vec::with_capacity(defs.len()));
        for (index, def) in defs.iter().enumerate() {
            let Some(cell) = set.values.iter().find(|v| v.variable == def.name) else { continue };
            let layer = layers.iter().find(|l| l.0 == def.layer).map_or("", |l| l.1.as_str());
            let preview = self.editing.as_ref().filter(|_| previous == Some(index));
            let value = preview.cloned().unwrap_or_else(|| value_summary(&cell.value, &def.ty));
            rows.0.push(ValueRow { index, def, value, layer });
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
        if previous != Some(selected) {
            self.selected = Some(row.def.name.clone());
        }
        let Some(cell) = set.values.iter_mut().find(|v| v.variable == row.def.name) else { return };
        let mut editing = false;
        let before = cell.untouched.then(|| cell.value.clone());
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
                            // A value starts as the layer's whole text: the field's default limit would cut it at an edit.
                            let edit = TextField::new(label(&row.def.name), Bind::bound(text)).limit(None).show(ui);
                            // The text part holds egui focus for the field, even across Enter or Escape.
                            editing = craft::ui::runtime::focus::is_focused(ui.ctx(), edit.response.id);
                        }
                    }
                });
            },
        );
        if before.is_some_and(|before| before != cell.value) {
            cell.untouched = false;
        }
        self.editing = editing.then_some(row.value);
        if was_editing && !editing {
            ui.ctx().request_repaint();
        }
    }
}

/// Edits one data set; returns the row an Apply click asked for.
fn data_sets_page(
    ui: &mut egui::Ui,
    state: &mut VariablesState,
    layers: &[(u64, String, bool)],
    table: &mut ValueTable,
    now: &HashMap<u64, LayerNow>,
    saved: &HashSet<String>,
) -> Option<usize> {
    if state.defs.is_empty() {
        Text::new(label(tl!("Define at least one variable first."))).show(ui);
        return None;
    }
    state.fill_values(now, saved);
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
            // The first set starts from the document; a later one copies the current set. A value left from before
            // its variable's type changed is not copied, so the new set gets one of the type the variable has now.
            let values = state
                .data_sets
                .get(state.cur)
                .map(|set| set.values.iter().filter(|v| state.defs.iter().any(|d| d.name == v.variable && value_kind(&d.ty) == v.kind)).cloned().collect())
                .unwrap_or_default();
            state.data_sets.push(DataSetRow { name, values, made: true });
            state.cur = state.data_sets.len() - 1;
            state.fill_values(now, saved);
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
    TextField::new(label(tl!("Name")), Bind::bound(&mut set.name)).show(ui);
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
    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<VariablesAnswer>> {
        let VariablesDialog { state, layers, apply, opening, now, saved, opened, table } = self;
        let previous = state.page;
        let mut reset = false;
        let mut form = FormDialog::new(label(tl!("Variables")), Bind::bound(state)).on_reset(|_| reset = true);
        if let Some(opening) = opening.take() {
            form = form.opening(opening);
        }
        let mut asked = None;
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
                define_page(ui, layers, state, saved);
            } else {
                asked = data_sets_page(ui, state, layers, table, now, saved);
            }
            true
        });
        if reset {
            // Reset can return to Data Sets from another page without a page change on the next pass.
            table.sort = ColumnSort::ascending(NAME);
        }
        if reset || asked.is_some() || state.page != Page::DataSets {
            table.editing = None;
        }
        if asked.is_some() {
            *apply = asked;
        }
        if reset {
            saved.clone_from(opened);
        }
        match (shown.accepted, shown.closed) {
            (Some(mut state), _) => {
                state.fill_new(now, saved);
                Some(DialogResult::Ok(VariablesAnswer { state }))
            }
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<VariablesAnswer> {
        let mut state = self.state.clone();
        state.fill_new(&self.now, &self.saved);
        Some(VariablesAnswer { state })
    }

    fn json_fields(&self) -> Option<Value> {
        serde_json::to_value(&self.state).ok()
    }

    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let bad = |e: serde_json::Error| format!("`{field}` is not valid: {e}");
        match field {
            "defs" => {
                let mut defs: Vec<VarDef> = serde_json::from_value(value).map_err(bad)?;
                // The define command also takes short type names; the dialog compares with the long ones.
                for def in &mut defs {
                    match def.ty.as_str() {
                        "text" => def.ty = "textReplacement".into(),
                        "pixel" => def.ty = "pixelReplacement".into(),
                        _ => {}
                    }
                }
                // A variable written back on another layer moved, as through the Layer control. A second definition
                // of a name is not a move.
                for def in &defs {
                    let mut old = self.state.defs.iter().filter(|o| o.name == def.name).peekable();
                    if old.peek().is_some() && old.all(|o| o.layer != def.layer) && defs.iter().filter(|d| d.name == def.name).count() == 1 {
                        restart_values(&mut self.state.data_sets, &def.name, &mut self.saved);
                    }
                }
                self.state.defs = defs;
            }
            "dataSets" => {
                let mut sets: Vec<DataSetRow> = serde_json::from_value(value).map_err(bad)?;
                keep_marks(&self.state.data_sets, &mut sets);
                self.state.data_sets = sets;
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
        self.table.editing = None;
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
    let opened =
        app.framework.dialogs.open(VariablesDialog::new(state, layer_options(app), app.session.active().map(|st| layer_states(&st.doc)).unwrap_or_default()));
    Some(Ok(json!({"dialog": opened.value().to_string()})))
}

/// Saves the edited definitions and data sets as one "Edit Variables" history state, then applies
/// `index` when given. OK adds its state even when nothing changed; an Apply that follows no edit
/// adds only its own. An empty path the user never chose is not written.
fn save(app: &mut PhotocraftApp, state: &VariablesState, index: Option<usize>) -> Result<(), String> {
    let mut state = state.clone();
    for set in &mut state.data_sets {
        set.values.retain(|v| !v.is_unchosen_path());
    }
    let saved = app.session.active().map(|st| VariablesState::from_doc(&st.doc, state.page));
    let edited = saved.is_none_or(|saved| saved.defs != state.defs || saved.data_sets != state.data_sets);
    if index.is_none() || edited {
        app.run("image.variables.define", state.params())?;
    }
    if let Some(index) = index {
        app.run("image.applyDataSet", json!({"index": index}))?;
    }
    Ok(())
}

/// Whether `a` and `b` are the same variables as the document saves them. The fit options count only for a Pixel
/// Replacement: the dialog keeps them through a Type change, the document drops them.
fn same_variables(a: &[VarDef], b: &[VarDef]) -> bool {
    let fit = |d: &VarDef| (d.ty == "pixelReplacement").then(|| (d.method.clone(), d.align.clone(), d.clip));
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.name == b.name && a.layer == b.layer && a.ty == b.ty && fit(a) == fit(b))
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
        match save(app, &state, Some(index)) {
            Ok(()) => {
                let applied = app.session.active().map(|st| (VariablesState::from_doc(&st.doc, state.page), layer_states(&st.doc)));
                if let (Some((mut fresh, now)), Some(dialog)) = (applied, app.framework.dialogs.get_mut::<VariablesDialog>()) {
                    fresh.cur = state.cur;
                    fresh.clamp();
                    // The document holds every variable now, as after a reopen: one added before this Apply keeps its
                    // values when its Layer changes, though they equal what the set just wrote into the layers.
                    dialog.saved = fresh.defs.iter().map(|d| d.name.clone()).collect();
                    dialog.state = fresh;
                    // The set changed the layers: a variable added from here on starts from what they are now.
                    dialog.now = now;
                }
            }
            Err(error) => {
                // A set that was refused comes after the save: when the document holds the dialog's variables, they
                // are saved ones as above, though the dialog keeps its state.
                let held = app.session.active().map(|st| VariablesState::from_doc(&st.doc, state.page).defs).filter(|defs| same_variables(defs, &state.defs));
                if let (Some(held), Some(dialog)) = (held, app.framework.dialogs.get_mut::<VariablesDialog>()) {
                    dialog.saved = held.into_iter().map(|d| d.name).collect();
                    for set in &mut dialog.state.data_sets {
                        set.made = false;
                        // The save left an unchosen path out, so it stays unchosen.
                        set.values.iter_mut().filter(|v| !v.is_unchosen_path()).for_each(|v| v.untouched = false);
                    }
                }
                app.ui.status = error;
            }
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
