//! Image › Variables (Define… / Data Sets…), the data-driven graphics dialog, hosted on the
//! framework's dialog host as a [`VariablesDialog`]. Image › Apply Data Set… has its own small
//! dialog (`apply_data_set_ui`). All saving drives the
//! headless engine commands (`image.variables.define`, `image.applyDataSet`), so the control
//! channel drives it with `ui.dialog.set` / `confirm` exactly like a human.
//!
//! The dialog's state is [`VariablesState`], serialised in the shape of the engine command params,
//! so [`VariablesState::params`] passes it straight through.
//!
//! The Data Sets page's Preview box (#26705, the `preview` field) shows the current set in the document while the
//! page is up, as edited and before any OK: no history state, and a clean document stays clean. Each set is built
//! on the document as it was, and a pixel value left empty keeps what the layer shows. Unticking it, leaving the page,
//! OK and Cancel put the document back; OK keeps the box for the next open. The shown document is held by
//! `apply_data_set_ui`, whose dialog has the same box.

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
use std::sync::Arc;

use crate::PhotocraftApp;
use crate::panels::apply_data_set_ui as shown_set;

#[cfg(test)]
mod default_name_tests;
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

    /// Keeps `cur` within the rows.
    fn clamp(&mut self) {
        self.cur = self.cur.min(self.data_sets.len().saturating_sub(1));
    }
}

/// What Preview shows: the definitions and the current data set's values as the dialog holds them. The set's name
/// is not part of it: it changes nothing in the document, so typing one builds no new preview.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Previewed {
    defs: Vec<VarDef>,
    values: Vec<SetValue>,
}

impl Previewed {
    /// The definitions and the set as document variables, the set alone in them. A pixel value left empty is
    /// left out: it replaces nothing, so the layer keeps the pixels it shows. A definition or a value that OK
    /// would refuse (`image.variables.define`, on `doc`, the document before any preview) is an error here too,
    /// in that command's words, never left out silently: a layer the document does not have, a name used twice.
    /// What that command drops goes here as well: a definition `doc` still holds for a deleted layer, with the
    /// values of its name.
    fn variables(&self, doc: &photocraft_doc::Document) -> Result<photocraft_doc::Variables, String> {
        use photocraft_doc::variables::Value as V;
        use photocraft_engine::EngineError;
        let mut defs: Vec<photocraft_doc::VariableDef> = Vec::with_capacity(self.defs.len());
        for d in &self.defs {
            let layer = photocraft_doc::LayerId(d.layer);
            if doc.layer(layer).is_none() {
                if doc.variables.defs.iter().any(|held| held.layer == layer) {
                    continue;
                }
                return Err(EngineError::NoLayer(layer).to_string());
            }
            let kind = kind_of(d).ok_or_else(|| tl!("A variable needs a valid type.").to_string())?;
            if defs.iter().any(|def| def.name == d.name) {
                let msg = format!("duplicate variable `{}`", d.name);
                return Err(EngineError::BadParams { cmd: "image.variables.define".into(), msg }.to_string());
            }
            defs.push(photocraft_doc::VariableDef { name: d.name.clone(), layer, kind });
        }
        // As the command: a name a definition here still has keeps its values.
        let stale =
            |name: &str| doc.variables.defs.iter().any(|held| held.name == name && doc.layer(held.layer).is_none()) && !defs.iter().any(|def| def.name == name);
        let mut values = Vec::with_capacity(self.values.len());
        for v in &self.values {
            // Every value is checked, then a stale name's dropped, in the command's order: a value OK would
            // refuse is an error here even under a name that goes.
            let value = match (v.kind.as_str(), &v.value) {
                ("visibility", Cell::Flag(on)) => V::Visibility(*on),
                ("text", Cell::Text(text)) => V::Text(text.clone()),
                ("pixels", Cell::Text(path)) if path.trim().is_empty() => continue,
                ("pixels", Cell::Text(path)) => V::Pixels(path.clone()),
                _ => return Err(tl!("A data set value needs a valid kind and value.").to_string()),
            };
            if stale(&v.variable) {
                continue;
            }
            values.push(photocraft_doc::variables::DataValue { variable: v.variable.clone(), value });
        }
        let set = photocraft_doc::variables::DataSet { name: String::new(), values };
        Ok(photocraft_doc::Variables { defs, data_sets: vec![set], ..Default::default() })
    }

    /// The image files the set's pixel values name, which building the preview reads.
    fn paths(&self) -> impl Iterator<Item = &str> {
        self.values.iter().filter_map(|v| match (v.kind.as_str(), &v.value) {
            ("pixels", Cell::Text(path)) if !path.trim().is_empty() => Some(path.as_str()),
            _ => None,
        })
    }
}

/// A definition's kind as the document holds it, read as `image.variables.define` reads it at OK: the short type
/// names count, and a method or alignment it does not know is Fit or Center. `None` for a type it refuses.
fn kind_of(def: &VarDef) -> Option<photocraft_doc::VarKind> {
    use photocraft_doc::{PixelAlign, PixelMethod, VarKind};
    Some(match def.ty.as_str() {
        "visibility" => VarKind::Visibility,
        "textReplacement" | "text" => VarKind::TextReplacement,
        "pixelReplacement" | "pixel" => {
            let method =
                [PixelMethod::Fill, PixelMethod::AsIs, PixelMethod::Conform].into_iter().find(|m| method_name(m) == def.method).unwrap_or(PixelMethod::Fit);
            let align = [
                PixelAlign::TopLeft,
                PixelAlign::TopCenter,
                PixelAlign::TopRight,
                PixelAlign::CenterLeft,
                PixelAlign::CenterRight,
                PixelAlign::BottomLeft,
                PixelAlign::BottomCenter,
                PixelAlign::BottomRight,
            ]
            .into_iter()
            .find(|a| align_name(a) == def.align)
            .unwrap_or(PixelAlign::Center);
            VarKind::PixelReplacement { method, align, clip: def.clip }
        }
        _ => return None,
    })
}

/// A preview that could not be built: the document and revision it was tried on and the set, so it is not
/// tried again each frame, and the reason the page shows.
struct PreviewFailure {
    owner: Option<crate::automation_preview::PreviewOwner>,
    doc: photocraft_doc::DocId,
    revision: u64,
    wanted: Previewed,
    message: String,
}

/// What the dialog answers with at OK.
#[derive(Clone, Debug, PartialEq)]
pub struct VariablesAnswer {
    /// The edited state.
    pub state: VariablesState,
    /// The Data Sets page's Preview box, kept for the next open.
    pub preview: bool,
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
    /// The Data Sets page's Preview box.
    preview: bool,
    /// The current set's preview that could not be built.
    preview_failure: Option<PreviewFailure>,
}

impl VariablesDialog {
    fn new(state: VariablesState, layers: Vec<(u64, String, bool)>, preview: bool) -> Self {
        VariablesDialog { opening: Some(state.clone()), state, layers, apply: None, preview, preview_failure: None, table: ValueTable::default() }
    }

    /// What Preview should show now: the current set, while the box is ticked and the Data Sets page is up with
    /// its box (the page draws none without a variable).
    fn previewed(&self) -> Option<Previewed> {
        if !self.preview || self.state.page != Page::DataSets || self.layers.is_empty() || self.state.defs.is_empty() {
            return None;
        }
        let values = self.state.data_sets.get(self.state.cur)?.values.clone();
        Some(Previewed { defs: self.state.defs.clone(), values })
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

/// Edits one data set; returns the row an Apply click asked for. `preview` is the Preview box, shown with no
/// data set too, and `problem` why the current set's preview could not be built.
fn data_sets_page(
    ui: &mut egui::Ui,
    state: &mut VariablesState,
    layers: &[(u64, String, bool)],
    table: &mut ValueTable,
    preview: &mut bool,
    problem: Option<&str>,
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
    let asked = current_set(ui, state, layers, table, previous, total);
    Checkbox::new(Bind::bound(preview)).label(label(tl!("Preview"))).show(ui);
    if let Some(problem) = problem.filter(|_| *preview) {
        Notice::new(Tone::Bad, label(problem)).layout(NoticeLayout::Inline).announce(Politeness::Polite).show(ui);
    }
    asked
}

/// The current data set's name, values and Apply; returns the row an Apply click asked for. `previous` and `total`:
/// the current row and the number of sets before the page's buttons ran, which end the table's edit when they change.
fn current_set(
    ui: &mut egui::Ui,
    state: &mut VariablesState,
    layers: &[(u64, String, bool)],
    table: &mut ValueTable,
    previous: usize,
    total: usize,
) -> Option<usize> {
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
        let VariablesDialog { state, layers, apply, opening, preview, preview_failure, table } = self;
        let problem = preview_failure.as_ref().map(|failure| failure.message.as_str());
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
                define_page(ui, layers, state, table);
            } else {
                asked = data_sets_page(ui, state, layers, table, preview, problem);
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
        if asked.is_some() {
            *apply = asked;
        }
        match (shown.accepted, shown.closed) {
            (Some(state), _) => Some(DialogResult::Ok(VariablesAnswer { state, preview: *preview })),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<VariablesAnswer> {
        Some(VariablesAnswer { state: self.state.clone(), preview: self.preview })
    }

    fn json_fields(&self) -> Option<Value> {
        let mut fields = serde_json::to_value(&self.state).ok()?;
        if let Some(fields) = fields.as_object_mut() {
            fields.insert("preview".into(), json!(self.preview));
            fields.insert("previewError".into(), json!(self.preview_failure.as_ref().map(|failure| &failure.message)));
        }
        Some(fields)
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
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
            "preview" => self.preview = value.as_bool().ok_or_else(|| format!("field `preview` takes true or false, got {value}"))?,
            _ => return Err(format!("the Variables dialog has no field `{field}`")),
        }
        self.state.clamp();
        // Setting the already displayed Data Set does not blur its value editor.
        if field != "cur" || self.state.cur != previous_cur {
            self.table.editing = None;
        }
        ctx.request_repaint();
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
    let preview = app.data_set_preview.data_sets_page;
    let opened = app.framework.dialogs.open(VariablesDialog::new(state, layer_options(app), preview));
    Some(Ok(json!({"dialog": opened.value().to_string()})))
}

/// Saves the edited definitions and data sets as one "Edit Variables" history state, then applies
/// `index` when given. OK adds its state even when nothing changed; an Apply that follows no edit
/// adds only its own.
fn save(app: &mut PhotocraftApp, state: &VariablesState, index: Option<usize>) -> Result<(), String> {
    // The document itself is compared and changed, never the preview.
    shown_set::end_edited(app);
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
                let applied = app.session.active().map(|st| VariablesState::from_doc(&st.doc, state.page));
                if let (Some(mut fresh), Some(dialog)) = (applied, app.framework.dialogs.get_mut::<VariablesDialog>()) {
                    fresh.cur = state.cur;
                    fresh.clamp();
                    dialog.state = fresh;
                    dialog.table.values_filled = false;
                }
            }
            Err(error) => app.ui.status = error,
        }
    }
    match app.framework.dialogs.take::<VariablesDialog>() {
        Some(DialogResult::Ok(answer)) => {
            shown_set::end_edited(app);
            app.data_set_preview.data_sets_page = answer.preview;
            if let Err(error) = finish(app, answer) {
                app.ui.status = error;
            }
        }
        // Cancel, Escape, the close box: the document goes back and the box is off on the next open.
        Some(_) => {
            shown_set::end_edited(app);
            app.data_set_preview.data_sets_page = false;
        }
        None => sync_preview(app),
    }
}

/// Keeps the document in step with the Preview box, the page and the current set as edited; with the dialog
/// closed or the box off, the document is itself again.
fn sync_preview(app: &mut PhotocraftApp) {
    let wanted = app.framework.dialogs.get::<VariablesDialog>().and_then(VariablesDialog::previewed);
    let Some(wanted) = wanted else {
        shown_set::end_edited(app);
        if let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>() {
            dialog.preview_failure = None;
        }
        return;
    };
    let dialog = dialog_id("photocraft.variables");
    let owner = shown_set::begin_preview(app, dialog);
    let tried = |app: &PhotocraftApp| app.session.active().map(|st| (st.doc.id, st.revision));
    // A dialog automation opened or edited reads no file its policy refuses, asked on every pass: the dialog can
    // become automation's own while a preview shows, and a click or a key changes the set outside any request.
    if let Some(message) = shown_set::refused(app, dialog, wanted.paths()) {
        shown_set::end_edited(app);
        let failure = tried(app).map(|(doc, revision)| PreviewFailure { owner, doc, revision, wanted, message });
        if let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>() {
            dialog.preview_failure = failure;
        }
        return;
    }
    if shown_set::shows_edited(app, &wanted) {
        return;
    }
    let failed_here = |app: &PhotocraftApp, wanted: &Previewed| {
        let failure = app.framework.dialogs.get::<VariablesDialog>().and_then(|dialog| dialog.preview_failure.as_ref());
        failure.is_some_and(|f| owner.is_some() && f.owner == owner && Some((f.doc, f.revision)) == tried(app) && f.wanted == *wanted)
    };
    if failed_here(app, &wanted) {
        return;
    }
    let failure = match build_preview(app, &wanted) {
        Ok(previewed) => {
            shown_set::show(app, previewed, shown_set::Source::Edited(Box::new(wanted)), owner);
            None
        }
        // Nothing of a set that cannot be applied is shown: the document as it was, and the reason in the page.
        Err(message) => {
            shown_set::revert(app);
            tried(app).map(|(doc, revision)| PreviewFailure { owner, doc, revision, wanted, message })
        }
    };
    if let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>() {
        dialog.preview_failure = failure;
    }
}

/// The active document as it was before any preview with `wanted` applied, by the code `image.applyDataSet`
/// runs, so a value shows as Apply leaves it. One case differs from that command as it is today: a pixel value
/// left empty replaces nothing (the command refuses it until #26703), and its layer keeps what it shows now,
/// the image an earlier preview put there included, as measured for this page.
/// The command's code reads the set from the document's variables, so for the length of the call the document
/// carries the edited ones; the result keeps the document's own, so nothing reads an unsaved edit from it.
fn build_preview(app: &mut PhotocraftApp, wanted: &Previewed) -> Result<photocraft_doc::Document, String> {
    use photocraft_doc::VarKind;
    use photocraft_doc::variables::Value as V;
    let no_document = || tl!("Open a document to define variables.").to_string();
    let original = shown_set::before_edited(app);
    let st = app.session.active_mut().ok_or_else(no_document)?;
    let showing = st.doc.clone();
    let mut edited = (*original.unwrap_or_else(|| showing.clone())).clone();
    let variables = wanted.variables(&edited)?;
    let pixels = |def: &&photocraft_doc::VariableDef| matches!(def.kind, VarKind::PixelReplacement { .. });
    // Both looked up once for the whole set, so a large set costs one pass over its values and definitions.
    let named: std::collections::HashSet<&str> =
        variables.data_sets.iter().flat_map(|set| &set.values).filter(|v| matches!(v.value, V::Pixels(_))).map(|v| v.variable.as_str()).collect();
    // By layer, not by variable: a layer another variable of the set puts an image in takes it in its own bounds.
    let replaced: std::collections::HashSet<photocraft_doc::LayerId> =
        variables.defs.iter().filter(pixels).filter(|def| named.contains(def.name.as_str())).map(|def| def.layer).collect();
    for def in variables.defs.iter().filter(pixels).filter(|def| !replaced.contains(&def.layer)) {
        // The layer keeps the image it shows, not what else an earlier preview changed on it: its visibility is
        // the document's own, which a visibility value of this set then decides as on a first preview. Only a
        // layer an image can replace has one to keep: a type layer's text is the document's own too.
        use photocraft_doc::LayerContent as C;
        let takes_image = |layer: &photocraft_doc::Layer| matches!(layer.content, C::Raster(_) | C::Smart(_));
        if let (Some(kept), Some(shown)) = (edited.layer_mut(def.layer), showing.layer(def.layer))
            && takes_image(kept)
        {
            let visible = kept.visible;
            *kept = shown.clone();
            kept.visible = visible;
        }
    }
    edited.variables = variables;
    *st.doc_mut() = Arc::new(edited);
    let built = shown_set::engine_preview(app, dialog_id("photocraft.variables"), 0);
    if let Some(st) = app.session.active_mut() {
        *st.doc_mut() = showing.clone();
    }
    let mut previewed = built.map_err(|error| preview_problem(&error.to_string()))?;
    previewed.variables = showing.variables.clone();
    Ok(previewed)
}

/// Why a preview could not be built, in the interface language where the engine's refusal has a translation.
pub(crate) fn preview_problem(error: &str) -> String {
    let known = [photocraft_engine::DATA_SET_LAYER_LOCKED, photocraft_engine::DATA_SET_FILE_MISSING];
    match known.into_iter().find(|known| error.starts_with(known)) {
        Some(known) => error.replacen(known, tl!(known), 1),
        None => error.to_string(),
    }
}

#[cfg(test)]
#[path = "variables_ui/stale_variable_tests.rs"]
mod stale_variable_tests;
