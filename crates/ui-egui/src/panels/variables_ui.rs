//! Image › Variables (Define… / Data Sets…), the data-driven graphics dialog, hosted on the
//! framework's dialog host as a [`VariablesDialog`]. Image › Apply Data Set… has its own small
//! dialog (`apply_data_set_ui`). All saving drives the
//! headless engine commands (`image.variables.define`, `image.applyDataSet`), so the control
//! channel drives it with `ui.dialog.set` / `confirm` exactly like a human.
//!
//! The dialog's state is [`VariablesState`], serialised in the shape of the engine command params,
//! so [`VariablesState::params`] passes it straight through.

use craft::behavior::{Anchor9, ColumnKey, ColumnWidth, DisplayOrder, IconId, ItemSource, Selection, SelectionChange};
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
use craft::ui::pickers::{ReferencePoint, Select};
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
mod value_table_tests;
#[cfg(test)]
#[path = "variables_define_layer_page_tests.rs"]
mod variables_define_layer_page_tests;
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

/// An unnamed variable of type `ty` on `layer` with the default pixel settings: what an unticked type shows.
fn blank(layer: u64, ty: &str) -> VarDef {
    VarDef { name: String::new(), layer, ty: ty.into(), method: fit(), align: center(), clip: false }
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
    /// The layer the Define page shows. A layer the page does not list shows the top one.
    #[serde(default)]
    pub layer: u64,
    /// The definitions whose checkbox was turned off again: the page keeps their name and pixel settings, greyed,
    /// and OK does not send them.
    #[serde(default)]
    pub parked: Vec<VarDef>,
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
        let mut state = VariablesState { defs, data_sets, page, cur: v.active.unwrap_or(0), ..Default::default() };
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

    /// The definition of type `ty` on `layer`, as a position in `defs`.
    fn def_at(&self, layer: u64, ty: &str) -> Option<usize> {
        self.defs.iter().position(|d| d.layer == layer && d.ty == ty)
    }

    /// The definitions of type `ty` on `layer`, as positions in `defs`. An older document can hold several.
    fn defs_at<'a>(&'a self, layer: u64, ty: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.defs.iter().enumerate().filter(move |(_, d)| d.layer == layer && d.ty == ty).map(|(at, _)| at)
    }

    /// What the page shows for type `ty` on `layer`, one entry per set of fields: the definitions, else the ones
    /// parked when the checkbox was turned off, else an unnamed one with the default pixel settings.
    fn drafts(&self, layer: u64, ty: &str) -> Vec<VarDef> {
        let of = |list: &[VarDef]| list.iter().filter(|d| d.layer == layer && d.ty == ty).cloned().collect::<Vec<_>>();
        let mut shown = of(&self.defs);
        if shown.is_empty() {
            shown = of(&self.parked);
        }
        if shown.is_empty() {
            shown.push(blank(layer, ty));
        }
        shown
    }

    /// The first of [`Self::drafts`], which the flat automation fields address.
    fn draft(&self, layer: u64, ty: &str) -> VarDef {
        self.drafts(layer, ty).into_iter().next().unwrap_or_else(|| blank(layer, ty))
    }

    /// The name a new variable gets: `var<N>` by count, skipping the names the definitions and the parked ones hold
    /// and the names data set values still go by, whose values the new variable would take over.
    fn default_variable_name(&self) -> String {
        let held = self.defs.iter().chain(&self.parked).map(|d| d.name.as_str());
        let taken: std::collections::HashSet<_> = held.chain(self.data_sets.iter().flat_map(|set| set.values.iter().map(|v| v.variable.as_str()))).collect();
        let mut n = self.defs.len() + 1;
        loop {
            let name = format!("var{n}");
            if !taken.contains(name.as_str()) {
                return name;
            }
            n += 1;
        }
    }

    /// Turns the checkbox of type `ty` on `layer` on or off. Off parks every definition of that type on the layer
    /// (an older document can hold several) with its name and pixel settings; on brings the parked ones back, or
    /// adds a new variable under the default name. A parked name another definition took meanwhile is replaced by
    /// the default name, as the engine refuses the whole list for a duplicate.
    fn set_on(&mut self, layer: u64, ty: &str, on: bool, table: &mut ValueTable) {
        let here = |d: &VarDef| d.layer == layer && d.ty == ty;
        match (self.def_at(layer, ty).is_some(), on) {
            (true, false) => {
                self.parked.retain(|d| !here(d));
                let selected = table.selected.take();
                for (at, def) in std::mem::take(&mut self.defs).into_iter().enumerate() {
                    if here(&def) {
                        self.parked.push(def);
                    } else {
                        if selected == Some(at) {
                            table.selected = Some(self.defs.len());
                        }
                        self.defs.push(def);
                    }
                }
            }
            (false, true) => {
                let (back, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.parked).into_iter().partition(here);
                self.parked = kept;
                if back.is_empty() {
                    let def = VarDef { name: self.default_variable_name(), ..self.draft(layer, ty) };
                    self.defs.push(def);
                }
                // All of them go back first, so a new name skips the names the others return under.
                let before = self.defs.len();
                self.defs.extend(back);
                for at in before..self.defs.len() {
                    let taken = self.defs.get(at).is_some_and(|def| self.defs.iter().take(before).any(|d| d.name == def.name));
                    if taken {
                        let name = self.default_variable_name();
                        if let Some(def) = self.defs.get_mut(at) {
                            def.name = name;
                        }
                    }
                }
            }
            _ => return,
        }
        table.values_filled = false;
    }
}

/// What the dialog answers with at OK.
#[derive(Clone, Debug, PartialEq)]
pub struct VariablesAnswer {
    /// The edited state.
    pub state: VariablesState,
}

/// One layer of the document, with the variable types the Define page shows for it. In [`layer_options`] those
/// are the types the layer's kind takes; in [`listed`] also the types the dialog holds a variable of for it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LayerRow {
    id: u64,
    name: String,
    /// The page shows Visibility: every layer but the Background, and a Background that holds such a variable.
    visibility: bool,
    /// The page shows Pixel Replacement: pixel, shape and fill layers, and a layer that holds such a variable.
    pixel: bool,
    /// The page shows Text Replacement: text layers, and a layer that holds such a variable.
    text: bool,
}

impl LayerRow {
    /// The variable types the page shows for the layer, in the page's order.
    fn types(&self) -> impl Iterator<Item = &'static str> {
        [("visibility", self.visibility), ("pixelReplacement", self.pixel), ("textReplacement", self.text)]
            .into_iter()
            .filter_map(|(ty, shown)| shown.then_some(ty))
    }
}

/// The layers the Define page lists, top to bottom, with the types it shows for each: those the layer's kind
/// takes and those `state` holds a variable of for it, ticked or parked, so a variable stored before the layer
/// changed kind, on the Background, or handed in through `defs` can still be renamed and removed. A layer with no
/// type to show, which is a Background without a variable, is not listed.
fn listed(layers: &[LayerRow], state: &VariablesState) -> Vec<LayerRow> {
    let rows = layers.iter().map(|l| {
        let holds = |ty: &str| state.defs.iter().chain(&state.parked).any(|d| d.layer == l.id && d.ty == ty);
        LayerRow {
            visibility: l.visibility || holds("visibility"),
            pixel: l.pixel || holds("pixelReplacement"),
            text: l.text || holds("textReplacement"),
            ..l.clone()
        }
    });
    rows.filter(|row| row.types().next().is_some()).collect()
}

/// The position in `layers` of the layer the Define page shows: `layer`, else the top one.
fn shown_layer(layers: &[LayerRow], layer: u64) -> Option<usize> {
    layers.iter().position(|l| l.id == layer).or(if layers.is_empty() { None } else { Some(0) })
}

/// The Variables dialog, hosted on the framework's dialog host.
pub struct VariablesDialog {
    state: VariablesState,
    table: ValueTable,
    /// Whether a document is open.
    open: bool,
    /// The document's layers, top to bottom, with the types each one's kind takes; [`listed`] makes the page's list.
    layers: Vec<LayerRow>,
    /// The row an Apply click asked for; [`take`] runs it once.
    apply: Option<usize>,
    /// The values the dialog opened with, which Alt+Reset restores; handed to the form on its first pass.
    opening: Option<VariablesState>,
}

impl VariablesDialog {
    fn new(state: VariablesState, open: bool, layers: Vec<LayerRow>) -> Self {
        VariablesDialog { opening: Some(state.clone()), state, open, layers, apply: None, table: ValueTable::default() }
    }

    /// The layer the Define page shows, when it lists `ty` for it; else why a field of that type takes no value.
    fn layer_taking(&self, ty: &str) -> Result<u64, String> {
        let layers = listed(&self.layers, &self.state);
        let row = shown_layer(&layers, self.state.layer).and_then(|at| layers.get(at)).ok_or("the Define page lists no layer")?;
        if row.types().any(|t| t == ty) { Ok(row.id) } else { Err(format!("layer {} takes no `{ty}` variable", row.id)) }
    }

    /// The position in `defs` of the shown layer's definition of type `ty`; an error while its checkbox is off.
    fn ticked(&self, ty: &str) -> Result<usize, String> {
        let layer = self.layer_taking(ty)?;
        self.state.def_at(layer, ty).ok_or_else(|| format!("`{ty}` is off for layer {layer}; turn it on first"))
    }

    /// The shown layer's Pixel Replacement definition, for a field that is live only for some methods.
    fn pixel_def(&mut self, field: &str, live: fn(&str) -> bool) -> Result<&mut VarDef, String> {
        let at = self.ticked("pixelReplacement")?;
        let def = self.state.defs.get_mut(at).ok_or("no such definition")?;
        if live(&def.method) { Ok(def) } else { Err(format!("`{field}` takes no value while the method is `{}`", def.method)) }
    }
}

const METHODS: &[(&str, &str)] = &[("fit", "Fit"), ("fill", "Fill"), ("asIs", "As Is"), ("conform", "Conform")];
/// The alignment names of the command params, in the order of [`Anchor9::ALL`]: row by row from the top left.
const ALIGNS: [&str; 9] = ["topLeft", "topCenter", "topRight", "centerLeft", "center", "centerRight", "bottomLeft", "bottomCenter", "bottomRight"];

/// Alignment applies to Fit, Fill and As Is; Conform fills the layer's bounds whatever it is.
fn aligns(method: &str) -> bool {
    method != "conform"
}

/// Clip to Bounding Box applies to the two methods that can leave pixels outside the layer's bounds.
fn clips(method: &str) -> bool {
    matches!(method, "fill" | "asIs")
}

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

/// The Name field and, for Pixel Replacement, the placement controls of one variable. They are greyed while its
/// type's checkbox is off and keep what they showed.
fn def_fields(ui: &mut egui::Ui, draft: &mut VarDef, title: &'static str, on: bool, help: &mut &'static str, picture: &mut Option<Vec2>) {
    // The page has a Name field per type: the type is each one's accessible description, which tells them apart.
    let name = TextField::new(label(tl!("Name")), Bind::bound(&mut draft.name)).description(title).enabled(on).show(ui);
    if name.response.container_hovered() {
        *help = tl!("Name a new variable or rename an existing variable. The name links this layer to a value in each data set.");
    }
    if draft.ty == "pixelReplacement" {
        let method = Select::new(label(tl!("Method")), Bind::given(draft.method.clone()), &entries(METHODS)).enabled(on).show(ui);
        if let Some(value) = method.value() {
            draft.method.clone_from(value);
        }
        if method.response.container_hovered() {
            let (text, size) = method_example(&draft.method);
            *help = text;
            *picture = Some(size);
        }
        let mut point = ALIGNS.iter().position(|a| *a == draft.align).and_then(|at| Anchor9::ALL.get(at).copied());
        ReferencePoint::new(label(tl!("Alignment")), Bind::bound(&mut point)).enabled(on && aligns(&draft.method)).show(ui);
        if let Some(name) = point.and_then(|point| Anchor9::ALL.iter().position(|p| *p == point)).and_then(|at| ALIGNS.get(at)) {
            draft.align = (*name).into();
        }
        Checkbox::new(Bind::bound(&mut draft.clip)).label(label(tl!("Clip to Bounding Box"))).enabled(on && clips(&draft.method)).show(ui);
    }
}

/// The checkbox of type `ty` on `layer` and the fields of its variable. A layer that holds several variables of the
/// type (an older document can) shows the fields of each, so every one can be renamed; the checkbox is for all,
/// and each has a Remove Variable button, so one can go while the others stay.
fn type_controls(
    ui: &mut egui::Ui,
    state: &mut VariablesState,
    table: &mut ValueTable,
    layer: u64,
    ty: &'static str,
    help: &mut &'static str,
    picture: &mut Option<Vec2>,
) {
    let was = state.def_at(layer, ty).is_some();
    let mut on = was;
    let title = match ty {
        "visibility" => tl!("Visibility"),
        "pixelReplacement" => tl!("Pixel Replacement"),
        _ => tl!("Text Replacement"),
    };
    let check = Checkbox::new(Bind::bound(&mut on)).label(label(title)).show(ui);
    if check.response.container_hovered() {
        *help = match ty {
            "visibility" => tl!("Visibility uses the value stored in each data set to show or hide the layer."),
            "pixelReplacement" => tl!("Pixel Replacement loads the image from the file path stored in each data set."),
            _ => *help,
        };
    }
    if on != was {
        state.set_on(layer, ty, on, table);
    }
    let drafts = state.drafts(layer, ty);
    let several = drafts.len() > 1;
    let mut remove = None;
    for (n, shown) in drafts.into_iter().enumerate() {
        let mut draft = shown.clone();
        let at = state.defs_at(layer, ty).nth(n);
        {
            let mut fields = |ui: &mut egui::Ui| {
                def_fields(ui, &mut draft, title, on, help, picture);
                if several && IconButton::new(IconId::new("minus")).label(label(tl!("Remove Variable"))).enabled(on).show(ui).clicked() {
                    remove = at;
                }
            };
            if n == 0 {
                fields(ui);
            } else {
                with_env(ui, |env| env.id_salt = Some(egui::Id::unique((layer, ty, n))), |ui| fields(ui));
            }
        }
        if draft != shown
            && let Some(def) = at.and_then(|at| state.defs.get_mut(at))
        {
            *def = draft;
        }
    }
    if let Some(at) = remove.filter(|at| *at < state.defs.len()) {
        table.remove_definition(&mut state.defs, at);
    }
}

fn define_page(ui: &mut egui::Ui, layers: &[LayerRow], state: &mut VariablesState, table: &mut ValueTable) {
    let mut help = tl!("Variables let each data set control a layer's visibility, text or replacement pixels.");
    let mut picture = None;
    let layers = &listed(layers, state);
    let Some((at, row)) = shown_layer(layers, state.layer).and_then(|at| Some((at, layers.get(at)?))) else {
        Notice::new(Tone::Info, label(tl!("This document has no layer that can take a variable."))).layout(NoticeLayout::Centred).show(ui);
        return;
    };
    let layer_entries: Vec<Entry<u64>> = layers
        .iter()
        .map(|l| {
            // A layer that has a variable is marked, as the list of the reference application marks it.
            let mark = if state.defs.iter().any(|d| d.layer == l.id) { " *" } else { "" };
            Entry::new(l.id, label(&format!("{}{mark}", l.name)))
        })
        .collect();
    // Previous and Next walk the list and wrap around at its ends.
    let step = |by: usize| layers.get((at + by) % layers.len()).map_or(row.id, |l| l.id);
    let mut stepped = None;
    Row::new().show(ui, |ui, _| {
        let layer = Select::new(label(tl!("Layer")), Bind::given(row.id), &layer_entries).show(ui);
        if let Some(id) = layer.value() {
            state.layer = *id;
        }
        if layer.response.container_hovered() {
            help = tl!("Choose the layer you're defining this variable for.");
        }
        if IconButton::new(IconId::new("chevron_left")).label(label(tl!("Previous Layer"))).show(ui).clicked() {
            stepped = Some(step(layers.len() - 1));
        }
        if IconButton::new(IconId::new("chevron_right")).label(label(tl!("Next Layer"))).show(ui).clicked() {
            stepped = Some(step(1));
        }
    });
    // Focus stays on the arrow, whose name does not change, so the layer it moved to is announced.
    if let Some(id) = stepped {
        state.layer = id;
        if let Some(to) = layers.iter().find(|l| l.id == id) {
            announce(ui.ctx(), to.name.as_str(), Politeness::Polite);
        }
    }
    // The list or an arrow may have moved to another layer: its controls show in this same pass.
    let row = shown_layer(layers, state.layer).and_then(|at| layers.get(at)).unwrap_or(row);
    GroupBox::new(tl!("Variable Type"), None).show(ui, |ui, _| {
        for (i, ty) in row.types().enumerate() {
            with_env(
                ui,
                |env| env.id_salt = Some(egui::Id::unique((row.id, i))),
                |ui| type_controls(ui, state, table, row.id, ty, &mut help, &mut picture),
            );
        }
    });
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

    fn show(&mut self, ui: &mut egui::Ui, defs: &[VarDef], layers: &[LayerRow], set: &mut DataSetRow, cur: usize) {
        let previous = self.selected;
        // The first stored entry still wins when an input contains duplicate keys.
        let mut cells = HashMap::with_capacity(set.values.len());
        for (index, value) in set.values.iter().enumerate() {
            cells.entry(value.variable.as_str()).or_insert(index);
        }
        let mut layer_names = HashMap::with_capacity(layers.len());
        for layer in layers {
            layer_names.entry(layer.id).or_insert(layer.name.as_str());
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

/// Edits one data set; returns the row an Apply click asked for.
fn data_sets_page(ui: &mut egui::Ui, state: &mut VariablesState, layers: &[LayerRow], table: &mut ValueTable) -> Option<usize> {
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
        let VariablesDialog { state, open, layers, apply, opening, table } = self;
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
            if !*open {
                Notice::new(Tone::Info, label(tl!("Open a document to define variables."))).layout(NoticeLayout::Centred).show(ui);
            } else if state.page == Page::Define {
                define_page(ui, layers, state, table);
            } else {
                asked = data_sets_page(ui, state, layers, table);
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
            (Some(state), _) => Some(DialogResult::Ok(VariablesAnswer { state })),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<VariablesAnswer> {
        Some(VariablesAnswer { state: self.state.clone() })
    }

    /// The state, the layers the Define page lists and, flat, the controls of the layer it shows: a flag and a name
    /// per variable type that layer takes, and the Pixel Replacement placement. `set_json_field` takes the same names.
    /// Where a layer holds several variables of one type, the name and placement are the first one's; `defs` has all.
    fn json_fields(&self) -> Option<Value> {
        let mut fields = serde_json::to_value(&self.state).ok()?;
        let map = fields.as_object_mut()?;
        let layers = listed(&self.layers, &self.state);
        map.insert("layers".into(), layers.iter().map(|l| json!({"id": l.id, "name": l.name})).collect());
        // The stored layer is only where the page last stood: with no layer listed, none is the shown one.
        map.remove("layer");
        if let Some(row) = shown_layer(&layers, self.state.layer).and_then(|at| layers.get(at)) {
            map.insert("layer".into(), json!(row.id));
            for ty in row.types() {
                let draft = self.state.draft(row.id, ty);
                map.insert(ty.into(), json!(self.state.def_at(row.id, ty).is_some()));
                map.insert(format!("{ty}Name"), json!(draft.name));
                if ty == "pixelReplacement" {
                    map.insert("method".into(), json!(draft.method));
                    map.insert("align".into(), json!(draft.align));
                    map.insert("clip".into(), json!(draft.clip));
                }
            }
        }
        Some(fields)
    }

    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let bad = |e: serde_json::Error| format!("`{field}` is not valid: {e}");
        let previous_cur = self.state.cur;
        match field {
            "defs" => {
                // The engine takes two spellings of two types; the page knows one. A type or a layer it could not
                // show would be saved, or refused at OK, with no control to change it: the list is refused here.
                let mut defs: Vec<VarDef> = serde_json::from_value(value).map_err(bad)?;
                for def in &mut defs {
                    let ty = match def.ty.as_str() {
                        "visibility" => "visibility",
                        "textReplacement" | "text" => "textReplacement",
                        "pixelReplacement" | "pixel" => "pixelReplacement",
                        other => return Err(format!("`{other}` is not a variable type")),
                    };
                    def.ty = ty.into();
                    if !self.layers.iter().any(|l| l.id == def.layer) {
                        return Err(format!("the document has no layer {}", def.layer));
                    }
                }
                self.state.defs = defs;
                // A parked definition is the greyed text of an unticked type: one the new list defines has none.
                let defs = &self.state.defs;
                self.state.parked.retain(|p| !defs.iter().any(|d| d.layer == p.layer && d.ty == p.ty));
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
            "layer" => {
                let layer: u64 = serde_json::from_value(value).map_err(bad)?;
                if !listed(&self.layers, &self.state).iter().any(|l| l.id == layer) {
                    return Err(format!("the Define page does not list layer {layer}"));
                }
                self.state.layer = layer;
            }
            "visibility" | "pixelReplacement" | "textReplacement" => {
                let layer = self.layer_taking(field)?;
                self.state.set_on(layer, field, serde_json::from_value(value).map_err(bad)?, &mut self.table);
            }
            "visibilityName" | "pixelReplacementName" | "textReplacementName" => {
                let at = self.ticked(field.trim_end_matches("Name"))?;
                let name: String = serde_json::from_value(value).map_err(bad)?;
                let def = self.state.defs.get_mut(at).ok_or("no such definition")?;
                if def.name != name {
                    def.name = name;
                    self.table.values_filled = false;
                }
            }
            "method" => {
                let method: String = serde_json::from_value(value).map_err(bad)?;
                if !METHODS.iter().any(|(key, _)| *key == method) {
                    return Err(format!("`{method}` is not a method"));
                }
                self.pixel_def(field, |_| true)?.method = method;
            }
            "align" => {
                let align: String = serde_json::from_value(value).map_err(bad)?;
                if !ALIGNS.contains(&align.as_str()) {
                    return Err(format!("`{align}` is not an alignment"));
                }
                self.pixel_def(field, aligns)?.align = align;
            }
            "clip" => self.pixel_def(field, clips)?.clip = serde_json::from_value(value).map_err(bad)?,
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

/// The document's layers, top to bottom as the Layers panel shows them, a group before its layers and none
/// indented, each with the variable types its kind takes: a new variable goes only there. The Background takes
/// none. [`listed`] adds the types a layer already holds a variable of.
fn layer_options(doc: &photocraft_doc::Document) -> Vec<LayerRow> {
    use photocraft_doc::LayerContent::{Fill, Raster, Shape, Text};
    fn rec(doc: &photocraft_doc::Document, layers: &[photocraft_doc::Layer], out: &mut Vec<LayerRow>) {
        for l in layers.iter().rev() {
            let free = !doc.is_background(l.id);
            out.push(LayerRow {
                id: l.id.0,
                name: l.name.clone(),
                visibility: free,
                pixel: free && matches!(l.content, Raster(_) | Fill(_) | Shape(_)),
                text: free && matches!(l.content, Text(_)),
            });
            if let Some(children) = l.children() {
                rec(doc, children, out);
            }
        }
    }
    let mut out = Vec::new();
    rec(doc, &doc.layers, &mut out);
    out
}

/// The layer the Define page opens on: the active layer, which with several layers selected is the one selected
/// last (a range is stored top to bottom, whichever end was clicked, so its order does not tell). The Background,
/// listed or not, gives 0: the top layer.
fn opening_layer(st: &photocraft_engine::DocState, layers: &[LayerRow]) -> u64 {
    let picked = st.active_layer.filter(|id| !st.doc.is_background(*id));
    picked.map(|id| id.0).filter(|id| layers.iter().any(|l| l.id == *id)).unwrap_or(0)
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
    let layers = app.session.active().map(|st| layer_options(&st.doc)).unwrap_or_default();
    let state = match app.session.active() {
        Some(st) => {
            let state = VariablesState::from_doc(&st.doc, page);
            VariablesState { layer: opening_layer(st, &listed(&layers, &state)), ..state }
        }
        None => VariablesState { page, ..Default::default() },
    };
    let opened = app.framework.dialogs.open(VariablesDialog::new(state, app.session.active().is_some(), layers));
    Some(Ok(json!({"dialog": opened.value().to_string()})))
}

/// Where [`take`] keeps the open dialog's [`Step`] (in the framework's captured values), so the Cancel that follows
/// can find the state its Apply clicks made.
const STEP: &str = "photocraft.variables.step";

/// Where [`cancel`] notes why it took nothing back, for the reply of `ui.dialog.cancel` ([`take_control_refusal`]).
const REFUSAL: &str = "photocraft.variables.refusal";

/// The name of the dialog's one history state, as `image.variables.define` names its step.
const STATE_LABEL: &str = "Edit Variables";

/// What an open dialog's Apply clicks left for its OK and its Cancel.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Step {
    /// The `coalesce` key every Apply of the dialog and its OK pass, so they share one history state.
    key: String,
    /// The document the first Apply changed.
    doc: u64,
    /// That document's revision as the dialog's latest command left it, without the changes that leave the document as
    /// it is (`DocState::document_revision`: a layer selection, a type layer redrawn for its font). Another revision
    /// is a change that was not the dialog's, also one that made no history state (a new timeline, Content Credentials).
    revision: u64,
    /// That document's saved revision while the dialog has made no unsaved change in a document that had none: Cancel
    /// leaves it saved again, unless a save moved the revision since.
    saved: Option<u64>,
    /// How often the document's own file had been written at the first Apply.
    writes: u64,
    /// That file and how it looked then, which also shows a write no save or copy counted (an export over it).
    path: Option<String>,
    stamp: Option<String>,
    /// Another change (an edit, an undo, a redo, another document) came between two Apply clicks: the dialog's changes
    /// are no longer one state, so Cancel takes none of them back.
    split: bool,
}

/// The open dialog's step, when it has applied a data set.
fn session_step(app: &PhotocraftApp) -> Option<Step> {
    app.framework.captured.get(STEP).and_then(|step| serde_json::from_value(step.clone()).ok())
}

/// The document of `step`, when it is the active one.
fn step_doc<'a>(app: &'a PhotocraftApp, step: &Step) -> Option<&'a photocraft_engine::DocState> {
    app.session.active().filter(|st| st.doc.id.0 == step.doc)
}

/// Whether the dialog's one state is still the active document's last one, and nothing else changed the document.
fn is_last(app: &PhotocraftApp, step: &Step) -> bool {
    step_doc(app, step).is_some_and(|st| st.document_revision() == step.revision && st.coalesce.as_deref() == Some(step.key.as_str()))
}

/// The saved revision of `step`'s document, when it is the active one.
fn saved_at(app: &PhotocraftApp, step: &Step) -> Option<u64> {
    step_doc(app, step).map(|st| st.saved_revision)
}

/// What the file at `path` looks like now; `None` without one, or when it can't be read.
fn file_stamp(app: &PhotocraftApp, path: Option<&str>) -> Option<String> {
    let stamp = app.services.file_stamp.as_ref()?(path?)?;
    Some(format!("{stamp:?}"))
}

/// A `coalesce` key no earlier state has: the document's revision only grows.
fn new_key(st: &photocraft_engine::DocState) -> String {
    format!("{}{}:{}", photocraft_engine::variables_cmds::DIALOG_KEY, st.doc.id.0, st.revision)
}

/// The open dialog's step, ready for another command: after another change, the dialog's next one starts a state of
/// its own, so that undoing it leaves that change in place.
fn resumed_step(app: &PhotocraftApp) -> Option<Step> {
    let mut step = session_step(app)?;
    if !is_last(app, &step)
        && let Some(st) = app.session.active()
    {
        step.split = true;
        step.key = new_key(st);
        if st.doc.id.0 == step.doc {
            step.revision = st.document_revision();
        }
    }
    Some(step)
}

/// Runs one of the dialog's commands. Neither of them saves the file, so a move of the saved revision while one runs
/// is the engine keeping a document with no unsaved change saved over a state that changes nothing: the definitions
/// saved unchanged, a set that already matches the document, an Apply that fails. `step` follows that move and the
/// revision the command reached, error or not, so Cancel takes neither for another's change.
fn run_keyed(app: &mut PhotocraftApp, id: &str, mut params: Value, step: Option<&mut Step>) -> Result<(), String> {
    let Some(step) = step else { return app.run(id, params).map(drop) };
    params["coalesce"] = json!(step.key);
    let unsaved_since = step.saved.is_some() && saved_at(app, step) == step.saved;
    let ran = app.run(id, params).map(drop);
    if let Some(revision) = step_doc(app, step).map(|st| st.document_revision()) {
        step.revision = revision;
    }
    if unsaved_since && let Some(saved) = saved_at(app, step) {
        step.saved = Some(saved);
    }
    ran
}

/// The step of the Apply about to run: the dialog's, or a new one for its first Apply.
fn next_step(app: &PhotocraftApp) -> Option<Step> {
    if let Some(step) = resumed_step(app) {
        return Some(step);
    }
    let st = app.session.active()?;
    Some(Step {
        key: new_key(st),
        doc: st.doc.id.0,
        revision: st.document_revision(),
        saved: st.at_saved_revision().then_some(st.saved_revision),
        writes: st.own_file_writes,
        path: st.path.clone(),
        stamp: file_stamp(app, st.path.as_deref()),
        split: false,
    })
}

/// Saves the edited definitions and data sets, then applies `index` when given. OK saves, and adds its "Edit
/// Variables" state, even when nothing changed; an Apply saves only pending edits, so a recorded action holds no
/// definitions the user did not change. Every Apply of one dialog and the OK that follows share one "Edit Variables"
/// state through `step`, whose key is their `coalesce` key (#26701); `None` is an OK with no Apply before it.
fn save(app: &mut PhotocraftApp, state: &VariablesState, index: Option<usize>, mut step: Option<&mut Step>) -> Result<(), String> {
    let edited = index.is_none()
        || app.session.active().is_none_or(|st| {
            let saved = VariablesState::from_doc(&st.doc, state.page);
            saved.defs != state.defs || saved.data_sets != state.data_sets
        });
    if edited {
        run_keyed(app, "image.variables.define", state.params(), step.as_deref_mut())?;
    }
    let Some(index) = index else { return Ok(()) };
    let applied = run_keyed(app, "image.applyDataSet", json!({"index": index}), step.as_deref_mut());
    if let Some(step) = step.as_deref() {
        let made = app.session.active().is_some_and(|st| st.coalesce.as_deref() == Some(step.key.as_str()));
        // The apply started the state when the dialog had nothing to save first: it is the dialog's "Edit Variables",
        // not "Apply Data Set". An Apply that failed there is one too, which Cancel also takes back.
        if made && let Some(st) = app.session.active_mut() {
            st.history.set_current_label(STATE_LABEL);
        }
        // A first Apply that made no state leaves nothing for Cancel.
        if made || app.framework.captured.contains_key(STEP) {
            app.framework.captured.insert(STEP.to_owned(), json!(step));
        }
    }
    applied
}

/// What OK does: saves the definitions and data sets, in the state the dialog's Apply clicks made when
/// there were any. It applies nothing; the Data Sets page's Apply and Image › Apply Data Set… do.
fn finish(app: &mut PhotocraftApp, answer: VariablesAnswer) -> Result<(), String> {
    let mut step = resumed_step(app);
    app.framework.captured.remove(STEP);
    save(app, &answer.state, None, step.as_mut())
}

/// What Cancel and Escape do: take back the state the dialog's Apply clicks made, so the document, its variables and
/// its data sets are as they were when the dialog opened, and a document with no unsaved change has none again, unless
/// its file was written since. That state is the dialog's only one, and the last one, only while nothing else changed
/// the document after or between the Apply clicks; otherwise all of it stays (taking back only the last part would
/// leave the rest). The status bar shows that as an error, as it does when the state could not be taken back (a job is
/// running on the document), and so does the reply of `ui.dialog.cancel`.
fn cancel(app: &mut PhotocraftApp) {
    let Some(step) = session_step(app) else { return };
    app.framework.captured.remove(STEP);
    if step.split || !is_last(app, &step) {
        refuse(app, tl!("Cancel could not take back the applied data set: other changes came after it."));
        return;
    }
    let stamp = file_stamp(app, step.path.as_deref());
    if !app.session.rollback() {
        refuse(app, tl!("Cancel could not take back the applied data set."));
        return;
    }
    // A save, or a copy or other write over the file, since the first Apply put the applied set there: the document
    // then differs from its file and stays modified.
    if let Some(st) = app.session.active_mut()
        && step.saved == Some(st.saved_revision)
        && st.own_file_writes == step.writes
        && stamp == step.stamp
    {
        st.saved_revision = st.revision;
    }
}

/// Reports a Cancel that left the applied data set in the document.
fn refuse(app: &mut PhotocraftApp, why: &str) {
    app.ui.status = why.into();
    app.ui.status_error = true;
    app.framework.captured.insert(REFUSAL.to_owned(), json!(why));
}

/// The refusal of the latest [`cancel`] that had one, taken once: `ui.dialog.cancel` replies with it.
pub(crate) fn take_control_refusal(app: &mut PhotocraftApp) -> Option<String> {
    app.framework.captured.remove(REFUSAL)?.as_str().map(str::to_owned)
}

/// The dialog's result pump (a `TAKERS` row): runs a pending Apply, then the result of a closed dialog. Each call
/// runs only the request the dialog filed since the last call, and an answer is taken once.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    let pending = app.framework.dialogs.get_mut::<VariablesDialog>().and_then(|d| d.apply.take().map(|index| (index, d.state.clone())));
    if let Some((index, state)) = pending {
        let mut step = next_step(app);
        match save(app, &state, Some(index), step.as_mut()) {
            Ok(()) => {
                let applied = app.session.active().map(|st| VariablesState::from_doc(&st.doc, state.page));
                if let (Some(mut fresh), Some(dialog)) = (applied, app.framework.dialogs.get_mut::<VariablesDialog>()) {
                    fresh.cur = state.cur;
                    fresh.layer = state.layer;
                    // A parked variable of a type its layer's kind does not take was shown so it could be removed:
                    // the removal is saved now, and the page offers that type no longer.
                    let takes = |d: &VarDef| dialog.layers.iter().any(|l| l.id == d.layer && l.types().any(|ty| ty == d.ty));
                    fresh.parked = state.parked.iter().filter(|d| takes(d)).cloned().collect();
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
            if let Err(error) = finish(app, answer) {
                app.ui.status = error;
            }
        }
        Some(DialogResult::Cancel) => cancel(app),
        _ => {}
    }
}

#[cfg(test)]
#[path = "variables_ui/stale_variable_tests.rs"]
mod stale_variable_tests;
