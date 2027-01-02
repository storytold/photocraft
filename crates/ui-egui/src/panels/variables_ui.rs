//! Image › Variables (Define… / Data Sets…), the data-driven graphics dialog, hosted on the
//! framework's dialog host as a [`VariablesDialog`]. Image › Apply Data Set… has its own small
//! dialog (`apply_data_set_ui`). All saving drives the
//! headless engine commands (`image.variables.define`, `image.applyDataSet`), so the control
//! channel drives it with `ui.dialog.set` / `confirm` exactly like a human.
//!
//! The dialog's state is [`VariablesState`], serialised in the shape of the engine command params,
//! so [`VariablesState::params`] passes it straight through.

use craft::behavior::{ColumnKey, ColumnWidth, DisplayOrder, EditEvent, IconId, ItemSource, Mixed, PartKey, Selection, SelectionChange};
use craft::theme::variant::Tone;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{
    Bind, CollectionEvent, ColumnEvent, ColumnSort, ColumnSpec, Entry, Politeness, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
    announce,
};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, PromptAnswer, PromptChoice, StackDialog, StandardPrompt, dialog_id};
use craft::ui::display::{Icon, Text};
use craft::ui::layout_components::Row;
use craft::ui::list::ListRow;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::pickers::{ComboBox, Select};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Label, with_env};
use craft::ui::runtime::overlay::CloseReason;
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

/// A name typed on the Define page that a variable of the same type on another layer already has: the row keeps its
/// name until the question whether to use that variable is answered (#26719).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UseExisting {
    /// The row of `defs` the name was typed on.
    pub row: usize,
    /// That row's layer, so an answer never lands on another row.
    pub layer: u64,
    /// The existing variable's name.
    pub name: String,
    /// Whether the question is on screen.
    #[serde(default)]
    pub asked: bool,
}

impl DataSetRow {
    fn fill_values(&mut self, defs: &[VarDef]) {
        let missing: Vec<_> = {
            // A value of the name with another kind is one no definition reads (the engine pairs a value with its
            // definition by name and kind), so the variable still needs its own.
            let mut present: HashSet<_> = self.values.iter().map(|value| (value.variable.as_str(), value.kind.as_str())).collect();
            defs.iter()
                .filter(|&def| present.insert((def.name.as_str(), VariablesState::value_kind(&def.ty))))
                .map(|def| {
                    let kind = VariablesState::value_kind(&def.ty);
                    let value = if kind == "visibility" { Cell::Flag(true) } else { Cell::Text(String::new()) };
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
    /// The typed name waiting for its Use Variable / Cancel answer; OK waits for it too. Not part of the JSON: the
    /// question is a prompt of its own, and `ui.dialog.set` takes every field `ui.inspect` lists.
    #[serde(skip)]
    pub use_existing: Option<UseExisting>,
    /// The row whose Name field takes the focus at the next pass: where Cancel of that question returns to.
    #[serde(skip)]
    focus_name: Option<usize>,
    /// The row whose Name takes the focus again has its whole name selected after as many passes as are left, so typing
    /// replaces the name: the field places its caret a pass after the focus arrives.
    #[serde(skip)]
    select_name: Option<(usize, u8)>,
    /// The row whose Name is being typed and the name it had when the edit began. The field writes its draft into `defs`
    /// as it is typed, but the Name lists and the link labels read this committed name until the edit ends. A page
    /// change or OK while the edit runs ends it for the field ([`settle_editing`](Self::settle_editing)).
    #[serde(skip)]
    editing: Option<(usize, String)>,
    /// Whether the keys of the open Name list moved its highlight during that edit: the name it ends on is a pick.
    #[serde(skip)]
    keyed: bool,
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

    /// The rows of the variable that row `at` belongs to, itself left out: the same name and type on other layers.
    fn linked(defs: &[VarDef], at: usize) -> impl Iterator<Item = (usize, &VarDef)> {
        let own = defs.get(at);
        defs.iter().enumerate().filter(move |(i, d)| *i != at && own.is_some_and(|own| d.name == own.name && d.ty == own.ty && d.layer != own.layer))
    }

    /// Whether another row on row `at`'s layer already has `name`. Linking the row to that name would give the layer
    /// the variable twice, which `image.variables.define` refuses.
    fn on_own_layer(defs: &[VarDef], at: usize, name: &str) -> bool {
        defs.get(at).is_some_and(|own| defs.iter().enumerate().any(|(i, d)| i != at && d.layer == own.layer && d.name == name))
    }

    /// The data set value kind of a variable type.
    fn value_kind(ty: &str) -> &'static str {
        match ty {
            "visibility" => "visibility",
            "pixelReplacement" => "pixels",
            _ => "text",
        }
    }

    /// Removes the values of the variable `name` of value kind `kind` from every data set, unless a definition still
    /// reads them: the variable's last definition has left the name.
    fn retire_values(&mut self, name: &str, kind: &str) {
        if self.defs.iter().any(|d| d.name == name && Self::value_kind(&d.ty) == kind) {
            return;
        }
        for set in &mut self.data_sets {
            set.values.retain(|v| !(v.variable == name && v.kind == kind));
        }
    }

    /// Row `row` has just taken the name of a variable other layers have, and had `before`: the one operation of a
    /// list pick and of Use Variable. The values of `before` go when no definition has the name any more, so a later
    /// rename of the shared variable never meets them. The row joins after the variable's other layers, in `defs` too,
    /// which is the order `variables.list` and a saved file keep. Returns the row's place now.
    fn link(&mut self, row: usize, before: &str) -> usize {
        let Some(own) = self.defs.get(row) else { return row };
        self.retire_values(before, Self::value_kind(&own.ty));
        match Self::linked(&self.defs, row).map(|(i, _)| i).max() {
            Some(last) if last > row => {
                let def = self.defs.remove(row);
                self.defs.insert(last, def);
                last
            }
            _ => row,
        }
    }

    /// Whether row `at` has the name of another row that `image.variables.define` refuses with it: on its own layer,
    /// or of another type.
    fn clashes(defs: &[VarDef], at: usize) -> bool {
        defs.get(at).is_some_and(|own| defs.iter().enumerate().any(|(i, d)| i != at && d.name == own.name && (d.layer == own.layer || d.ty != own.ty)))
    }

    /// Row `at`'s Layer or Type just changed (`was_clashing` says whether its name clashed before). A row whose new
    /// layer or type no longer fits the variable of its name leaves that variable for a free name, so OK never sends
    /// definitions that `image.variables.define` refuses. Returns the name it left.
    fn leave_clashing_variable(&mut self, at: usize, was_clashing: bool) -> Option<String> {
        if was_clashing || !Self::clashes(&self.defs, at) {
            return None;
        }
        let free = self.default_name();
        let def = self.defs.get_mut(at)?;
        Some(std::mem::replace(&mut def.name, free))
    }

    /// Row `row`'s Name went from `before` to its present text. A name picked from the list links the row to that
    /// variable. A typed name that a variable of the same type on another layer has is put back and asked about
    /// (`use_existing`); any other typed name renames the variable on every layer linked to it, and the data sets'
    /// values go with it (#26719). A name the row's own layer already has is a duplicate, not a link, so it is not
    /// asked about.
    fn name_committed(&mut self, row: usize, before: &str, typed: bool) -> NameChange {
        let Some(own) = self.defs.get(row).cloned() else { return NameChange::None };
        if own.name == before {
            return NameChange::None;
        }
        let links = Self::linked(&self.defs, row).next().is_some() && !Self::on_own_layer(&self.defs, row, &own.name);
        if !typed {
            return if links { NameChange::Linked(self.link(row, before)) } else { NameChange::None };
        }
        if links {
            self.use_existing = Some(UseExisting { row, layer: own.layer, name: own.name, asked: false });
            if let Some(def) = self.defs.get_mut(row) {
                def.name = before.to_owned();
            }
            return NameChange::None;
        }
        let kind = Self::value_kind(&own.ty);
        // Whether a definition other than the renamed ones reads the new name: its values are the live ones.
        let destination_live = self.defs.iter().enumerate().any(|(i, d)| i != row && d.name == own.name && Self::value_kind(&d.ty) == kind);
        let mut renamed = 0;
        for def in self.defs.iter_mut().filter(|d| d.name == before && d.ty == own.ty && d.layer != own.layer) {
            def.name.clone_from(&own.name);
            renamed += 1;
        }
        // The values stay with the variable. A value the new name already has is left alone when a definition reads it,
        // and one another row still reads under the old name is left alone too. A value under the new name that no
        // definition reads is obsolete: it gives way to the variable's own.
        if !self.defs.iter().any(|d| d.name == before && Self::value_kind(&d.ty) == kind) {
            for set in &mut self.data_sets {
                let has_before = set.values.iter().any(|v| v.variable == before && v.kind == kind);
                let has_destination = set.values.iter().any(|v| v.variable == own.name && v.kind == kind);
                if has_destination && (destination_live || !has_before) {
                    continue;
                }
                if has_destination {
                    set.values.retain(|v| !(v.variable == own.name && v.kind == kind));
                }
                for value in set.values.iter_mut().filter(|v| v.variable == before && v.kind == kind) {
                    value.variable.clone_from(&own.name);
                }
            }
        }
        if renamed > 0 { NameChange::Renamed } else { NameChange::None }
    }

    /// The rows as committed: a Name still being typed has the name it had before the edit.
    fn committed_defs(&self) -> Vec<VarDef> {
        let mut defs = self.defs.clone();
        if let Some((row, before)) = &self.editing
            && let Some(def) = defs.get_mut(*row)
        {
            def.name.clone_from(before);
        }
        defs
    }

    /// Ends a Name edit still running in its field as if the field had been left (Tab, a click elsewhere, Enter): the
    /// draft, which the row holds, is committed. Returns the row and what the commit did to the other rows.
    fn settle_editing(&mut self) -> Option<(usize, NameChange)> {
        let (row, before) = self.editing.take()?;
        self.keyed = false;
        Some((row, self.name_committed(row, &before, true)))
    }

    /// What to say after a committed Name changed row `row`'s variable: its other rows changed away from the focus.
    fn change_text(&self, row: usize, change: NameChange, layers: &[(u64, String, bool)]) -> Option<String> {
        match change {
            NameChange::Renamed => {
                self.defs.get(row).map(|def| crate::i18n::fmt(tl!("Renamed to “{name}” on every layer this variable controls."), &[("name", &def.name)]))
            }
            NameChange::Linked(row) => self.linked_announcement(row, layers),
            NameChange::None => None,
        }
    }

    /// What to say after row `row` joined a variable other layers have: their rows changed away from the focus.
    fn linked_announcement(&self, row: usize, layers: &[(u64, String, bool)]) -> Option<String> {
        let def = self.defs.get(row)?;
        let links = Links::new(&self.defs, layers);
        let others = links.others(&self.defs, row);
        (!others.is_empty()).then(|| {
            crate::i18n::fmt(tl!("This layer now shares the variable “{name}” with: {layers}"), &[("name", &def.name), ("layers", &others.join(", "))])
        })
    }

    /// The name Add Variable gives a new row: numbered by the row count, skipping names in use, so a new row never
    /// joins an existing variable.
    fn default_name(&self) -> String {
        let taken: std::collections::HashSet<&str> = self.defs.iter().map(|d| d.name.as_str()).collect();
        let mut n = self.defs.len() + 1;
        loop {
            let name = format!("var{n}");
            if !taken.contains(name.as_str()) {
                return name;
            }
            n += 1;
        }
    }
}

/// What a committed Name did to the other rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NameChange {
    /// Nothing another row shows.
    None,
    /// The variable was renamed on the other layers linked to it.
    Renamed,
    /// The row joined a variable other layers have, and is now this row of `defs`.
    Linked(usize),
}

/// What one pass over the Define page reads across its rows, built once: the layers' names, the rows of each variable
/// and the names each Name list offers.
struct Links<'a> {
    /// A layer's name by id.
    names: std::collections::HashMap<u64, &'a str>,
    /// The rows of each variable (name and type), in `defs` order, which is the order the layers joined.
    groups: std::collections::HashMap<(&'a str, &'a str), Vec<usize>>,
    /// The names a row of this type on this layer is offered: the other variables of the type, each once, in the order
    /// they were defined. A name the row's own layer already has is left out.
    offered: std::collections::HashMap<(&'a str, u64), Vec<String>>,
}

impl<'a> Links<'a> {
    fn new(rows: &'a [VarDef], layers: &'a [(u64, String, bool)]) -> Self {
        use std::collections::{HashMap, HashSet};
        let mut names = HashMap::with_capacity(layers.len());
        for (id, name, _) in layers {
            names.entry(*id).or_insert(name.as_str());
        }
        let mut groups: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
        let mut here: HashMap<u64, HashSet<&str>> = HashMap::new();
        let mut by_type: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut seen: HashSet<(&str, &str)> = HashSet::new();
        for (i, d) in rows.iter().enumerate() {
            groups.entry((d.name.as_str(), d.ty.as_str())).or_default().push(i);
            here.entry(d.layer).or_default().insert(d.name.as_str());
            if seen.insert((d.ty.as_str(), d.name.as_str())) {
                by_type.entry(d.ty.as_str()).or_default().push(d.name.as_str());
            }
        }
        let mut offered: HashMap<(&str, u64), Vec<String>> = HashMap::new();
        for d in rows {
            offered.entry((d.ty.as_str(), d.layer)).or_insert_with(|| {
                let own = &here[&d.layer];
                by_type[d.ty.as_str()].iter().filter(|name| !own.contains(*name)).map(|name| (*name).to_owned()).collect()
            });
        }
        Links { names, groups, offered }
    }

    /// The names of the other layers of the variable row `at` belongs to, in the order they joined.
    fn others(&self, rows: &[VarDef], at: usize) -> Vec<&'a str> {
        let Some(own) = rows.get(at) else { return Vec::new() };
        let Some(group) = self.groups.get(&(own.name.as_str(), own.ty.as_str())) else { return Vec::new() };
        group
            .iter()
            .filter(|i| **i != at)
            .filter_map(|i| rows.get(*i))
            .filter(|d| d.layer != own.layer)
            .map(|d| self.names.get(&d.layer).copied().unwrap_or(""))
            .collect()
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
}

impl VariablesDialog {
    fn new(state: VariablesState, layers: Vec<(u64, String, bool)>) -> Self {
        VariablesDialog { opening: Some(state.clone()), state, layers, apply: None, table: ValueTable::default() }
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

/// Selects the whole text of the Name combo box `combo`, so typing replaces it. The shared control offers no call for
/// this, so the text widget inside it is addressed as the control does: the combo box's text part, a child of its id.
fn select_whole(ctx: &egui::Context, combo: egui::Id, chars: usize) {
    use egui::text::{CCursor, CCursorRange};
    let widget = craft::ui::runtime::memory::sub(combo, ("text", PartKey::new("text")));
    let mut edit = egui::text_edit::TextEditState::load(ctx, widget).unwrap_or_default();
    edit.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(chars))));
    edit.store(ctx, widget);
}

/// What a pass's events on a Name field made of its edit.
#[derive(Debug, PartialEq)]
struct NameEdit {
    /// The name the row had when the edit that is still running began.
    editing: Option<String>,
    /// The name the row had before an edit that ended, and whether it was typed (else picked).
    ended: Option<(String, bool)>,
}

/// Reads the `events` of one pass of a Name field. `editing` is the committed name of an edit begun in an earlier
/// pass, `keyed` says the list took the name: its keys moved the highlight or the pointer clicked a row, `left` that
/// Enter or leaving the field ended the typing. An edit that ends with the typing (a commit, or the list taking the
/// text that was typed) is typed, so a name another layer has is asked about; a name picked from the list with the
/// pointer or after the keys moved the highlight, or set in one step, is a pick. The name before is the committed one, not what the field held.
fn name_edit<'a>(events: impl Iterator<Item = &'a EditEvent<String>>, editing: Option<&str>, keyed: bool, left: bool) -> NameEdit {
    let mut edit = NameEdit { editing: editing.map(str::to_owned), ended: None };
    let same = |before: &Mixed<String>| match before {
        Mixed::Same(before) => Some(before.clone()),
        _ => None,
    };
    for event in events {
        match event {
            EditEvent::Begin { before, .. } => edit.editing = same(before).or_else(|| edit.editing.take()),
            EditEvent::Commit { before, .. } => edit.ended = edit.editing.take().or_else(|| same(before)).map(|before| (before, true)),
            EditEvent::Set { before, .. } => {
                let typed = left || (edit.editing.is_some() && !keyed);
                edit.ended = edit.editing.take().or_else(|| same(before)).map(|before| (before, typed));
            }
            EditEvent::Cancel { .. } => edit.editing = None,
            _ => {}
        }
    }
    edit
}

fn define_page(ui: &mut egui::Ui, layers: &[(u64, String, bool)], state: &mut VariablesState, table: &mut ValueTable) {
    let mut help = tl!("Variables let each data set control a layer's visibility, text or replacement pixels.");
    let mut picture = None;
    let layer_entries: Vec<Entry<u64>> = layers.iter().map(|(id, name, _)| Entry::new(*id, label(name))).collect();
    let type_entries = entries(TYPES);
    let method_entries = entries(METHODS);
    let mut remove = None;
    // The rows as the pass found them: what each Name list offers and each link label names. They hold the committed
    // names only: a Name being typed is a draft of its field until the edit ends.
    let rows = state.committed_defs();
    let links = Links::new(&rows, layers);
    let offered: std::collections::HashMap<(&str, u64), Vec<Entry<String>>> =
        links.offered.iter().map(|(key, names)| (*key, names.iter().map(|name| Entry::new(name.clone(), label(name))).collect())).collect();
    // A click on the open list (a layer above the page) picks a row of it, typed before or not; a click elsewhere
    // leaves the field, which is a typed commit.
    let click_at = ui.input(|input| (input.pointer.primary_pressed() || input.pointer.primary_released()).then(|| input.pointer.interact_pos()).flatten());
    let over_list = click_at.is_some_and(|pos| ui.ctx().layer_id_at(pos).is_some_and(|layer| layer != ui.layer_id()));
    let mut renamed = None;
    let mut rebound = None;
    let mut editing = None;
    let mut keyed = None;
    let editing_before = state.editing.clone();
    let keyed_before = state.keyed;
    let focus = state.focus_name.take();
    let mut selecting = state.select_name.take();
    for (i, def) in state.defs.iter_mut().enumerate() {
        with_env(
            ui,
            |env| env.id_salt = Some(egui::Id::unique(i)),
            |ui| {
                Row::new().show(ui, |ui, _| {
                    // The arrow lists the other variables of this type; it is greyed while there are none (#26719).
                    let others: &[Entry<String>] = offered.get(&(def.ty.as_str(), def.layer)).map_or(&[], Vec::as_slice);
                    let name = ComboBox::new(label(tl!("Name")), Bind::bound(&mut def.name), others).show(ui);
                    if focus == Some(i) {
                        name.edit.response.request_focus();
                        selecting = Some((i, 3));
                    } else if let Some((row, left)) = selecting.filter(|(row, _)| *row == i) {
                        // The field places the caret a pass after the focus arrives: the whole name is selected after
                        // that, if the focus is there.
                        selecting = (left > 1).then_some((row, left - 1));
                        if selecting.is_none() && craft::ui::runtime::focus::is_focused(ui.ctx(), name.edit.response.id) {
                            select_whole(ui.ctx(), name.edit.response.id, def.name.chars().count());
                        }
                    }
                    if name.edit.response.container_hovered() {
                        help = tl!(
                            "Type a new name, or choose an existing variable of this type to link this layer to it. The other layers a variable controls are listed to the right of its name, after the link icon."
                        );
                    }
                    // Up and Down in the open list move its highlight; the name the edit ends on is then a pick.
                    let in_field = craft::ui::runtime::focus::is_focused(ui.ctx(), name.edit.response.id);
                    let moved = in_field && ui.input(|input| input.key_pressed(egui::Key::ArrowDown) || input.key_pressed(egui::Key::ArrowUp));
                    let own_editing = editing_before.as_ref().filter(|(row, _)| *row == i).map(|(_, before)| before.as_str());
                    // Enter and leaving the field end typing; a row of the list is picked with the focus still in the field.
                    let left = name.edit.submitted || name.edit.text_lost_focus;
                    let edit = name_edit(name.edit.events.iter(), own_editing, keyed_before || moved || over_list, left);
                    if let Some((before, typed)) = edit.ended {
                        renamed = Some((i, before, typed));
                        editing = Some(None);
                        keyed = Some(false);
                    } else if edit.editing.is_some() || own_editing.is_some() {
                        keyed = Some(edit.editing.is_some() && (keyed_before || moved));
                        editing = Some(edit.editing.map(|before| (i, before)));
                    }
                    let shared = links.others(&rows, i);
                    if !shared.is_empty() {
                        let names = shared.join(", ");
                        Icon::new(IconSpec::svg(IconId::new("link"))).label(crate::i18n::fmt(tl!("Also controls: {layers}"), &[("layers", &names)])).show(ui);
                        Text::new(label(&names)).show(ui);
                    }
                    let layer = Select::new(label(tl!("Layer")), Bind::given(def.layer), &layer_entries).show(ui);
                    if let Some(id) = layer.value() {
                        def.layer = *id;
                        rebound = Some(i);
                    }
                    if layer.response.container_hovered() {
                        help = tl!("Choose the layer you're defining this variable for.");
                    }
                    let ty = Select::new(label(tl!("Type")), Bind::given(def.ty.clone()), &type_entries).show(ui);
                    if let Some(value) = ty.value() {
                        def.ty.clone_from(value);
                        rebound = Some(i);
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
    state.select_name = selecting;
    if let Some(editing) = editing {
        state.editing = editing;
    }
    if let Some(keyed) = keyed {
        state.keyed = keyed;
    }
    if let Some((row, before, typed)) = renamed {
        // The other rows of the variable changed away from the focus.
        let change = state.name_committed(row, &before, typed);
        if let NameChange::Linked(moved) = change
            && moved != row
        {
            // The row joined after the variable's other layers: the focus goes with it.
            state.focus_name = Some(moved);
        }
        if let Some(text) = state.change_text(row, change, layers) {
            announce(ui.ctx(), text, Politeness::Polite);
        }
    }
    if let Some(i) = rebound
        && let Some(old) = state.leave_clashing_variable(i, VariablesState::clashes(&rows, i))
        && let Some(def) = state.defs.get(i)
    {
        // The row no longer fits the variable its name belongs to.
        announce(
            ui.ctx(),
            crate::i18n::fmt(
                tl!("This layer’s variable is now “{name}”: “{old}” cannot have this layer or type twice."),
                &[("name", &def.name), ("old", &old)],
            ),
            Politeness::Polite,
        );
    }
    if let Some(i) = remove {
        // Its layers away from the focus lose or keep the link: say which.
        let linked = Links::new(&state.defs, layers);
        let left: Vec<String> = linked.others(&state.defs, i).into_iter().map(str::to_owned).collect();
        let name = state.defs.get(i).map(|def| def.name.clone()).unwrap_or_default();
        table.remove_definition(&mut state.defs, i);
        // The rows moved: a question about one of them no longer names its row, nor does a name being typed.
        state.use_existing = None;
        state.editing = None;
        state.keyed = false;
        state.focus_name = None;
        state.select_name = None;
        if !left.is_empty() {
            let layers = left.join(", ");
            let text = if left.len() == 1 {
                crate::i18n::fmt(tl!("The variable “{name}” is no longer shared: it now controls only {layers}."), &[("name", &name), ("layers", &layers)])
            } else {
                crate::i18n::fmt(tl!("A layer no longer uses the variable “{name}”. It still controls: {layers}"), &[("name", &name), ("layers", &layers)])
            };
            announce(ui.ctx(), text, Politeness::Polite);
        }
    }
    if Button::new(label(tl!("Add Variable"))).show(ui).clicked() {
        let name = state.default_name();
        let layer = layers.first().map_or(0, |l| l.0);
        state.defs.push(VarDef { name, layer, ty: visibility(), method: fit(), align: center(), clip: false });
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
            cells.entry((value.variable.as_str(), value.kind.as_str())).or_insert(index);
        }
        let mut layer_names = HashMap::with_capacity(layers.len());
        for (id, name, _) in layers {
            layer_names.entry(*id).or_insert(name.as_str());
        }
        let mut rows = ValueRows(Vec::with_capacity(defs.len()));
        let mut shown = HashSet::with_capacity(defs.len());
        for (index, def) in defs.iter().enumerate() {
            // The cell the engine reads: the name and the kind of the definition.
            let kind = VariablesState::value_kind(&def.ty);
            // A variable shared by several layers has one value, so one row: with the first of its layers.
            if !shown.insert((def.name.as_str(), kind)) {
                continue;
            }
            let Some(&cell) = cells.get(&(def.name.as_str(), kind)) else { continue };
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
fn data_sets_page(ui: &mut egui::Ui, state: &mut VariablesState, layers: &[(u64, String, bool)], table: &mut ValueTable) -> Option<usize> {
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
        let VariablesDialog { state, layers, apply, opening, table } = self;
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
            let shown_page = if page == 0 { Page::Define } else { Page::DataSets };
            if shown_page != state.page {
                // The Name field is not drawn on the next page: a name still being typed ends here.
                settle_and_announce(state, layers, ui.ctx());
            }
            state.page = shown_page;
            table.page_changed(previous, state.page);
            if layers.is_empty() {
                Notice::new(Tone::Info, label(tl!("Open a document to define variables."))).layout(NoticeLayout::Centred).show(ui);
            } else if state.page == Page::Define {
                define_page(ui, layers, state, table);
            } else {
                asked = data_sets_page(ui, state, layers, table);
            }
            // OK waits for the answer to a typed name another layer's variable has.
            state.use_existing.is_none()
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
            // The Enter that ended typing a name another layer's variable has raised the question in this pass: the
            // dialog stays for the answer.
            (None, Some(CloseReason::Enter)) if state.use_existing.is_some() => None,
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, ctx: &egui::Context) -> Option<VariablesAnswer> {
        // A name still being typed ends with OK, so it may raise the question. OK waits for the answer to a typed name
        // another layer's variable has, as in `show`.
        settle_and_announce(&mut self.state, &self.layers, ctx);
        self.state.use_existing.is_none().then(|| VariablesAnswer { state: self.state.clone() })
    }

    fn json_fields(&self) -> Option<Value> {
        // A name still being typed shows as it was before the edit.
        serde_json::to_value(VariablesState { defs: self.state.committed_defs(), ..self.state.clone() }).ok()
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let bad = |e: serde_json::Error| format!("`{field}` is not valid: {e}");
        let previous_cur = self.state.cur;
        match field {
            "defs" => {
                let defs = serde_json::from_value(value).map_err(bad)?;
                if self.state.defs != defs {
                    self.state.defs = defs;
                    self.state.use_existing = None;
                    self.state.focus_name = None;
                    self.state.select_name = None;
                    self.state.editing = None;
                    self.state.keyed = false;
                }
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
                // The Name field is not drawn on the other page: a name still being typed ends here.
                settle_and_announce(&mut self.state, &self.layers, ctx);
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

/// Ends a Name edit still pending in its field (see [`VariablesState::settle_editing`]) and announces what it did to the
/// variable's other rows.
fn settle_and_announce(state: &mut VariablesState, layers: &[(u64, String, bool)], ctx: &egui::Context) {
    if let Some((row, change)) = state.settle_editing()
        && let Some(text) = state.change_text(row, change, layers)
    {
        announce(ctx, text, Politeness::Polite);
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
    let edited = saved.is_none_or(|saved| saved.defs != state.defs || saved.data_sets != state.data_sets);
    if index.is_none() || edited {
        app.run("image.variables.define", state.params())?;
    }
    if let Some(index) = index {
        app.run("image.applyDataSet", json!({"index": index}))?;
    }
    Ok(())
}

/// Asks whether the name typed on the Define page should use the variable of that name another layer has, in a prompt
/// over the dialog. A question whose prompt went away unanswered (the host closed it) counts as Cancel.
fn ask_use_existing(app: &mut PhotocraftApp) {
    let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>() else { return };
    let parent = dialog.id();
    let Some(question) = dialog.state.use_existing.clone() else { return };
    let open = app.framework.dialogs.get::<StandardPrompt>().is_some_and(|prompt| prompt.tag_as::<UseExisting>().is_some());
    if question.asked {
        if !open && let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>() {
            dialog.state.use_existing = None;
            dialog.state.focus_name = Some(question.row);
        }
        return;
    }
    let message = crate::i18n::fmt(tl!("A variable named “{name}” already exists. Use it for this layer too?"), &[("name", &question.name)]);
    let prompt = StandardPrompt::custom(message)
        .title(tl!("Variables"))
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Use Variable"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .tag(question);
    if crate::dialogs::alerts::open_prompt_under(app, prompt, Some(parent)).is_ok()
        && let Some(asked) = app.framework.dialogs.get_mut::<VariablesDialog>().and_then(|dialog| dialog.state.use_existing.as_mut())
    {
        asked.asked = true;
    }
}

/// The answer to [`ask_use_existing`] (a `PROMPTS` row). Use Variable gives the row the existing variable's name, which
/// links its layer to it; Cancel changes nothing and returns to the row's Name field.
pub(crate) fn answer_use_existing(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(question) = answer.take_tag::<UseExisting>() else { return false };
    let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>() else { return true };
    let VariablesDialog { state, layers, .. } = dialog;
    if !state.use_existing.as_ref().is_some_and(|q| q.asked && q.row == question.row && q.layer == question.layer && q.name == question.name) {
        return true;
    }
    state.use_existing = None;
    let fits = state.defs.get(question.row).is_some_and(|def| def.layer == question.layer);
    if fits && answer.choice == PromptChoice::Proceed {
        let before = std::mem::replace(&mut state.defs[question.row].name, question.name);
        let row = state.link(question.row, &before);
        if row != question.row {
            // The row joined after the variable's other layers: the focus goes with it.
            state.focus_name = Some(row);
        }
        // The variable's other rows changed away from the focus.
        if let Some(text) = state.linked_announcement(row, layers) {
            announce(ctx, text, Politeness::Polite);
        }
    } else {
        state.focus_name = Some(question.row);
    }
    true
}

/// What OK does: saves the definitions and data sets. It applies nothing; the Data Sets page's
/// Apply and Image › Apply Data Set… do.
fn finish(app: &mut PhotocraftApp, answer: VariablesAnswer) -> Result<(), String> {
    save(app, &answer.state, None)
}

/// The dialog's result pump (a `TAKERS` row): runs a pending Apply, then the result of a closed dialog. Each call
/// runs only the request the dialog filed since the last call, and an answer is taken once.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    ask_use_existing(app);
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
    if let Some(DialogResult::Ok(answer)) = app.framework.dialogs.take::<VariablesDialog>()
        && let Err(error) = finish(app, answer)
    {
        app.ui.status = error;
    }
}

#[cfg(test)]
#[path = "variables_ui/stale_variable_tests.rs"]
mod stale_variable_tests;

#[cfg(test)]
#[path = "variables_ui/shared_variable_tests.rs"]
mod shared_variable_tests;
