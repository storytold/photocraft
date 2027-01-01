//! Image › Variables (Define… / Data Sets…), the data-driven graphics dialog, hosted on the
//! framework's dialog host as a [`VariablesDialog`]. Image › Apply Data Set… has its own small
//! dialog (`apply_data_set_ui`). All saving drives the
//! headless engine commands (`image.variables.define`, `image.applyDataSet`), so the control
//! channel drives it with `ui.dialog.set` / `confirm` exactly like a human.
//!
//! The dialog's state is [`VariablesState`], serialised in the shape of the engine command params,
//! so [`VariablesState::params`] passes it straight through.

use craft::behavior::{ColumnKey, ColumnWidth, DisplayOrder, IconId, ItemSource, NavShape, Selection, SelectionChange};
use craft::keymap::{Chord, Key, Mods};
use craft::theme::variant::Tone;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::{Radio, RadioGroup};
use craft::ui::contract::{
    Bind, CollectionEvent, ColumnEvent, ColumnSort, ColumnSpec, Entry, Politeness, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
    SideLabel, Sizing, announce,
};
use craft::ui::dialog::{ButtonPlace, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::{Elide, Text};
use craft::ui::form::Field;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::list::ListRow;
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::pickers::{ComboBox, Select};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Label, with_env};
use craft::ui::runtime::{focus, keys, overlay, windows};
use craft::ui::sections::{DialogRole, FooterButton, GroupBox};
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
    /// The variable whose value the Data Sets page edits, by name; a name no variable has (the empty one a dialog
    /// opens with) stands for the first variable alphabetically.
    #[serde(default)]
    pub variable: String,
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
    /// The document's variables as dialog state, on `page`, showing the first data set. A variable the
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
        // The Data Sets page opens on the first set and the first variable, whichever set was applied last.
        let mut state = VariablesState { defs, data_sets, page, cur: 0, variable: String::new() };
        state.clamp();
        state
    }

    /// The params of `image.variables.define`: the definitions and the data sets.
    pub fn params(&self) -> Value {
        json!({"defs": self.defs, "dataSets": self.data_sets})
    }

    /// Gives every data set one value per variable.
    fn fill_values(&mut self) {
        for set in &mut self.data_sets {
            set.fill_values(&self.defs);
        }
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
    /// What the Data Sets page asked for; [`take`] runs it once.
    ask: Option<Ask>,
    /// The Data Sets page's Preview check box.
    preview: bool,
    /// The Import Data Set dialog the page opened, and what the document held then: when it closes, the page shows
    /// the document's data sets if it imported, or if the document holds something else by then.
    importing: Option<(DialogId, VariablesState)>,
    /// The values the dialog opened with, which Alt+Reset restores; handed to the form on its first pass.
    opening: Option<VariablesState>,
    /// The set being renamed by typing in the Data Set field, and the name it had when the typing began.
    renaming: Option<(usize, String)>,
    /// The file picker this opening of the dialog waits for; an answer for any other request is dropped.
    picking: Option<Picking>,
}

/// The value a file picker was opened for: the request's own number, the row with the name it had, and the variable.
#[derive(Clone, Debug, PartialEq)]
struct Picking {
    ticket: u64,
    set: usize,
    set_name: String,
    variable: String,
}

impl VariablesDialog {
    fn new(state: VariablesState, layers: Vec<(u64, String, bool)>) -> Self {
        VariablesDialog {
            opening: Some(state.clone()),
            state,
            layers,
            ask: None,
            preview: false,
            importing: None,
            renaming: None,
            picking: None,
            table: ValueTable::default(),
        }
    }
}

/// The rows the text value box shows before it scrolls.
const TEXT_LINES: usize = 3;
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
    let VariablesState { defs, variable, .. } = state;
    // The chosen variable's definition, when this pass renames it.
    let mut renamed = None;
    // The chosen variable is the definition at the remembered position while it still has the chosen name, else the
    // first one of that name; no other definition takes the choice along by passing through its name.
    let remembered = table.selected.filter(|at| defs.get(*at).is_some_and(|def| def.name == *variable));
    let chosen_at = remembered.or_else(|| (!variable.is_empty()).then(|| defs.iter().position(|def| def.name == *variable)).flatten());
    for (i, def) in defs.iter_mut().enumerate() {
        with_env(
            ui,
            |env| env.id_salt = Some(egui::Id::unique(i)),
            |ui| {
                Row::new().show(ui, |ui, _| {
                    let chosen = chosen_at == Some(i);
                    let name = TextField::new(label(tl!("Name")), Bind::bound(&mut def.name)).show(ui);
                    if chosen && *variable != def.name {
                        renamed = Some(i);
                    }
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
    // The Data Sets page keeps showing the variable it showed, under its new name, also while another definition
    // has the old or the new name, and while the name is empty.
    if let Some(def) = renamed.and_then(|i| defs.get(i)) {
        variable.clone_from(&def.name);
    }
    table.selected = chosen_at;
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

/// What the Data Sets page asks the app to do; [`take`] runs it once.
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    /// Apply the data set at this row.
    Apply(usize),
    /// Choose the file of this row's pixel variable in the platform's open-file picker.
    PickFile { set: usize, variable: String },
    /// Open the Import Data Set dialog.
    Import,
    /// Show the Define page.
    Prev,
}

/// The variable names in the order the Name list shows them: alphabetical, the case kept as typed.
fn variable_order(defs: &[VarDef]) -> Vec<String> {
    let mut names: Vec<String> = defs.iter().map(|def| def.name.clone()).collect();
    names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    names.dedup();
    names
}

/// The row one step before or after `at` among `len` rows, going round at either end.
fn wrapped(at: usize, len: usize, forward: bool) -> usize {
    if len == 0 {
        0
    } else if forward {
        (at + 1) % len
    } else {
        (at + len - 1) % len
    }
}

/// The text box's lines break at LF; a data set keeps each break as one CR.
fn shown_text(stored: &str) -> String {
    stored.replace("\r\n", "\n").replace('\r', "\n")
}

fn stored_text(shown: &str) -> String {
    shown.replace("\r\n", "\r").replace('\n', "\r")
}

/// Before the sets are saved: a set whose rename has not ended, and whose text so far is the name of another set,
/// gets back the name it had, as it does when the edit ends there.
fn settle_rename(state: &mut VariablesState, renaming: &mut Option<(usize, String)>) {
    let Some((at, began)) = renaming.clone() else { return };
    let taken = state.data_sets.get(at).is_some_and(|row| state.data_sets.iter().enumerate().any(|(other, set)| other != at && set.name == row.name));
    if taken && let Some(row) = state.data_sets.get_mut(at) {
        row.name = began;
        *renaming = None;
    }
}

/// Whether Alt with `letter`, an access key the page shows on one of its own controls, was pressed in this pass.
/// As with a form's rows: on Windows and Linux, while the page is in the top modal dialog, whatever has the focus;
/// on macOS Option types a character. The capture holds the chord from the focused field, and lapses when the page
/// stops asking.
fn access_key_pressed(ui: &egui::Ui, letter: char) -> bool {
    let ctx = ui.ctx();
    if ui.is_sizing_pass() || windows::os_of(ctx).is_mac() || !overlay::drawing_top_modal(ctx) {
        return false;
    }
    let Some(key) = Key::from_char(letter) else { return false };
    let chord = Chord::new(Mods::ALT, key);
    let owner = egui::Id::unique("photocraft-variables-data-sets-access-keys");
    keys::capture(ctx, owner, chord);
    keys::take_claimed_press(ctx, owner, chord)
}

/// The Data Sets group: the current set's name with the list of sets, the arrows, New and Delete.
fn data_set_group(ui: &mut egui::Ui, state: &mut VariablesState, renaming: &mut Option<(usize, String)>) {
    let total = state.data_sets.len();
    let any = total > 0;
    GroupBox::new(tl!("Data Sets"), None).show(ui, |ui, _| {
        Row::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
            // The list is in document order. Typing renames the current set, whatever the text so far spells. A name
            // that ends the edit (Enter, leaving the field, a pick from the list) and that another set has shows that
            // set, and the set that was being renamed gets back the name it had. The field gives the name, not the
            // row: of several sets with that name it is the next one after the current set, so each can be reached.
            let options: Vec<Entry<String>> = state.data_sets.iter().map(|set| Entry::new(set.name.clone(), label(&set.name))).collect();
            let before = state.data_sets.get(state.cur).map(|set| set.name.clone()).unwrap_or_default();
            let mut name = before.clone();
            let mut ended = None;
            Field::new(label(tl!("Data Set"))).side(SideLabel::new().access_key('D', None)).enabled(any).sizing(Sizing::FillWidth).show(ui, |ui, _| {
                let ctx = ui.ctx().clone();
                let (shown, stops) = focus::stops_in(&ctx, || {
                    ComboBox::new(label(tl!("Data Set")), Bind::bound(&mut name), &options)
                        .edit_target(state.cur)
                        .access_key('D')
                        .enabled(any)
                        .sizing(Sizing::FillWidth)
                        .show(ui)
                });
                ended = shown.edit.events.committed().cloned();
                // Alt+D goes to the field.
                if access_key_pressed(ui, 'D')
                    && let Some(field) = stops.first
                {
                    focus::request(&ctx, field);
                }
            });
            let cur = state.cur;
            if !any {
                *renaming = None;
            } else if let Some(name) = ended {
                let began = renaming.take().filter(|(set, _)| *set == cur).map(|(_, name)| name);
                let other = (1..total).map(|step| (cur + step) % total).find(|at| state.data_sets.get(*at).is_some_and(|set| set.name == name));
                if let Some(set) = state.data_sets.get_mut(cur) {
                    match other {
                        Some(_) => set.name = began.unwrap_or(before),
                        None => set.name = name,
                    }
                }
                if let Some(other) = other {
                    state.cur = other;
                }
            } else if name != before {
                if renaming.as_ref().is_none_or(|(set, _)| *set != cur) {
                    *renaming = Some((cur, before));
                }
                if let Some(set) = state.data_sets.get_mut(cur) {
                    set.name = name;
                }
            }
            if IconButton::new(IconId::new("chevron_left")).label(label(tl!("Previous Data Set"))).enabled(any).show(ui).clicked() {
                state.cur = wrapped(state.cur, total, false);
            }
            if IconButton::new(IconId::new("chevron_right")).label(label(tl!("Next Data Set"))).enabled(any).show(ui).clicked() {
                state.cur = wrapped(state.cur, total, true);
            }
            if IconButton::new(IconId::new("plus")).label(label(tl!("New Data Set"))).enabled(!state.defs.is_empty()).show(ui).clicked() {
                let name = default_data_set_name(&state.data_sets);
                state.data_sets.push(DataSetRow { name, values: Vec::new() });
                state.cur = state.data_sets.len() - 1;
                state.fill_values();
            }
            if IconButton::new(IconId::new("trash")).label(label(tl!("Delete Data Set"))).enabled(any).show(ui).clicked() && state.cur < state.data_sets.len() {
                state.data_sets.remove(state.cur);
                state.clamp();
                *renaming = None;
            }
        });
    });
}

/// The value editor of a Visibility variable.
fn visibility_editor(ui: &mut egui::Ui, name: &str, on: &mut bool) {
    RadioGroup::new(label(name), Bind::bound(on)).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            Radio::new(true).label(label(tl!("Visible"))).show(ui);
            Radio::new(false).label(label(tl!("Invisible"))).show(ui);
        });
    });
}

/// The value editor of a Text Replacement variable: Enter breaks the line, and the set keeps the break as CR.
/// Returns whether the box has the focus.
fn text_editor(ui: &mut egui::Ui, name: &str, text: &mut String) -> bool {
    let before = shown_text(text);
    let mut shown = before.clone();
    let edit = TextField::new(label(name), Bind::bound(&mut shown)).lines(TEXT_LINES).max_lines(TEXT_LINES).sizing(Sizing::FillWidth).show(ui);
    if shown != before {
        *text = stored_text(&shown);
    }
    // The text part holds egui focus for the field, even across Enter or Escape.
    focus::is_focused(ui.ctx(), edit.response.id)
}

/// The value editor of a Pixel Replacement variable: a file, or Do Not Replace (an empty value). Returns whether
/// the user asked for the file picker.
fn pixel_editor(ui: &mut egui::Ui, name: &str, path: &mut String) -> bool {
    let has_file = !path.is_empty();
    let mut replace = has_file;
    let mut pick = false;
    RadioGroup::new(label(name), Bind::bound(&mut replace)).nav(NavShape::Spatial).show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            Row::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
                // The file choice shows no words of its own beside the button and the path; "File" names it.
                Radio::new(true).label(label(tl!("File"))).show(ui);
                // Alt+S presses the button.
                pick = Button::new(label(tl!("Select File…"))).access_key('S').show(ui).clicked() || access_key_pressed(ui, 'S');
                let shown = if has_file { path.clone() } else { tl!("No file has been selected").to_string() };
                Text::new(shown).elide(Elide::Middle).sizing(Sizing::FillWidth).show(ui);
            });
            Radio::new(false).label(label(tl!("Do Not Replace"))).show(ui);
        });
    });
    if replace != has_file {
        if replace {
            // The file choice needs a file: the picker gives it, and a cancelled picker leaves Do Not Replace.
            pick = true;
        } else {
            path.clear();
        }
    }
    pick
}

/// The Variables group: the Name list of the variables with its arrows, the table of the current set's values, and
/// the chosen variable's value editor. A click on a row of the table chooses that variable. Returns the file picker
/// the pixel editor asked for.
fn variable_group(ui: &mut egui::Ui, state: &mut VariablesState, layers: &[(u64, String, bool)], table: &mut ValueTable) -> Option<Ask> {
    // Removing every variable on the Define page keeps the sets: the group needs both.
    let any = !state.data_sets.is_empty() && !state.defs.is_empty();
    let names = variable_order(&state.defs);
    let mut at = names.iter().position(|name| *name == state.variable).unwrap_or(0);
    let mut ask = None;
    GroupBox::new(tl!("Variables"), None).show(ui, |ui, _| {
        Row::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
            let options: Vec<Entry<String>> = names.iter().map(|name| Entry::new(name.clone(), label(name))).collect();
            let mut chosen = if any { names.get(at).cloned().unwrap_or_default() } else { String::new() };
            Field::new(label(tl!("Name"))).side(SideLabel::new().access_key('m', None)).enabled(any).sizing(Sizing::FillWidth).show(ui, |ui, _| {
                let ctx = ui.ctx().clone();
                let ((), stops) = focus::stops_in(&ctx, || {
                    Select::new(label(tl!("Name")), Bind::bound(&mut chosen), &options).access_key('m').enabled(any).sizing(Sizing::FillWidth).show(ui);
                });
                // Alt+M goes to the list.
                if access_key_pressed(ui, 'm')
                    && let Some(list) = stops.first
                {
                    focus::request(&ctx, list);
                }
            });
            let mut to = names.iter().position(|name| *name == chosen).unwrap_or(at);
            if IconButton::new(IconId::new("chevron_left")).label(label(tl!("Previous Variable"))).enabled(any).show(ui).clicked() {
                to = wrapped(at, names.len(), false);
            }
            if IconButton::new(IconId::new("chevron_right")).label(label(tl!("Next Variable"))).enabled(any).show(ui).clicked() {
                to = wrapped(at, names.len(), true);
            }
            if any && let Some(name) = names.get(to) {
                state.variable.clone_from(name);
                // The editor below is the chosen variable's in this pass too.
                at = to;
            }
        });
        let cur = state.cur;
        let Some(chosen) = names.get(at) else { return };
        // A row of the table picks its variable for the Name list and the editor, in this pass too.
        let picked = if any { state.data_sets.get(cur).and_then(|set| table.show(ui, &state.defs, layers, set, chosen)) } else { None };
        if let Some(picked) = &picked
            && let Some(def) = state.defs.get(picked.def)
            && let Some(to) = names.iter().position(|name| *name == def.name)
        {
            at = to;
            state.variable.clone_from(&def.name);
        }
        let Some(name) = names.get(at) else { return };
        let Some(value) = state.data_sets.get_mut(cur).and_then(|set| set.values.iter_mut().find(|value| value.variable == *name)) else { return };
        let mut editing = false;
        // Each variable keeps its own editor state (the text box's caret and draft).
        with_env(
            ui,
            |env| env.id_salt = Some(egui::Id::unique((cur, name))),
            |ui| match (&mut value.value, value.kind.as_str()) {
                (Cell::Flag(on), _) => visibility_editor(ui, name, on),
                (Cell::Text(path), "pixels") => {
                    if pixel_editor(ui, name, path) {
                        ask = Some(Ask::PickFile { set: cur, variable: name.clone() });
                    }
                }
                (Cell::Text(text), _) => editing = text_editor(ui, name, text),
            },
        );
        // The table keeps the summary from before the edit until the text box loses the focus.
        table.editing = picked.as_ref().filter(|_| editing).map(|picked| picked.value.clone());
        if picked.is_some_and(|picked| picked.was_editing) && !editing {
            ui.ctx().request_repaint();
        }
    });
    ask
}

/// The Data Sets page: the Data Sets group over the Variables group. Returns what the page asks of the app.
fn data_sets_page(
    ui: &mut egui::Ui,
    state: &mut VariablesState,
    layers: &[(u64, String, bool)],
    renaming: &mut Option<(usize, String)>,
    table: &mut ValueTable,
) -> Option<Ask> {
    state.fill_values();
    state.clamp();
    let (previous, total) = (state.cur, state.data_sets.len());
    data_set_group(ui, state, renaming);
    // Another set, or a set made or deleted: the text box's snapshot is the previous set's.
    if previous != state.cur || total != state.data_sets.len() {
        table.editing = None;
    }
    variable_group(ui, state, layers, table)
}

/// The footer buttons the Data Sets page adds after OK and Cancel, in the order [`FormOutput::picked`] counts them
/// from 2: Prev, Next, Import… and Apply.
fn data_sets_buttons(state: &VariablesState) -> [FooterButton; 4] {
    [
        // The Data Sets page is the dialog's last: Prev shows the Define page.
        FooterButton::new(label(tl!("Prev")), DialogRole::Other).key("prev").letter('P'),
        FooterButton::new(label(tl!("Next")), DialogRole::Other).key("next").letter('N').enabled(false),
        FooterButton::new(label(tl!("Import…")), DialogRole::Other).key("import").letter('I').enabled(!state.defs.is_empty()),
        FooterButton::new(label(tl!("Apply")), DialogRole::Other).key("apply").letter('A').enabled(!state.data_sets.is_empty() && !state.defs.is_empty()),
    ]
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

/// The row the table leaves selected.
struct PickedRow {
    /// The definition, by position in Define order.
    def: usize,
    /// What the Value column showed for it before this pass's edit.
    value: String,
    /// Whether the text box had the focus in the pass before.
    was_editing: bool,
}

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
        }
    }

    /// Shows the table of the set's values with the row of the variable the page edits, `chosen`, selected; a click on
    /// another row picks that variable. Returns the selected row, which the editor below the table edits.
    fn show(&mut self, ui: &mut egui::Ui, defs: &[VarDef], layers: &[(u64, String, bool)], set: &DataSetRow, chosen: &str) -> Option<PickedRow> {
        // The row of the chosen variable: the selected definition while it has that name, else the first one that has.
        if self.selected.is_none_or(|at| defs.get(at).is_none_or(|def| def.name != chosen)) {
            self.selected = defs.iter().position(|def| def.name == chosen);
        }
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
        let first = rows.0.first()?;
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
        let row = rows.0.into_iter().find(|r| r.index == selected)?;
        self.selected = Some(selected);
        Some(PickedRow { def: selected, value: row.value, was_editing })
    }
}

impl StackDialog for VariablesDialog {
    type Result = VariablesAnswer;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.variables")
    }

    /// The Data Sets page files what it asks of the app in `ask` for [`take`]. A click is the pass's own input, so
    /// a second pass of the frame does not file it again.
    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<VariablesAnswer>> {
        let VariablesDialog { state, layers, ask, preview, opening, renaming, picking, table, .. } = self;
        let previous = state.page;
        let rows = state.data_sets.len();
        // The Data Sets page has the reference application's button column: OK, Cancel, Prev, Next, Import…, Apply
        // and the Preview check box under them.
        let on_data_sets = state.page == Page::DataSets && !layers.is_empty();
        let extra = on_data_sets.then(|| data_sets_buttons(state));
        let mut reset = false;
        let mut form = FormDialog::new(label(tl!("Variables")), Bind::bound(&mut *state)).on_reset(|_| reset = true);
        if let Some(extra) = extra {
            form = form.button_place(ButtonPlace::Side).extra_buttons(extra).preview(Some(Bind::bound(preview)));
        }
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
                asked = data_sets_page(ui, state, layers, renaming, table);
            }
            true
        });
        // A set is gone (Delete, Reset): the rows after it moved, so the row a file picker was asked for is another.
        if state.data_sets.len() < rows {
            *picking = None;
        }
        if on_data_sets {
            match shown.picked {
                Some(2) => asked = Some(Ask::Prev),
                Some(4) => asked = Some(Ask::Import),
                // The set the page shows after this pass, which may have moved to another.
                Some(5) => asked = Some(Ask::Apply(state.cur)),
                _ => {}
            }
        }
        if reset {
            // Reset restores the opening definitions, so an edited index may now refer to another variable.
            *table = ValueTable::default();
        }
        if reset || asked.is_some() || state.page != Page::DataSets {
            table.editing = None;
        }
        if asked.is_some() {
            *ask = asked;
        }
        match (shown.accepted, shown.closed) {
            (Some(mut state), _) => {
                settle_rename(&mut state, renaming);
                Some(DialogResult::Ok(VariablesAnswer { state }))
            }
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<VariablesAnswer> {
        settle_rename(&mut self.state, &mut self.renaming);
        Some(VariablesAnswer { state: self.state.clone() })
    }

    fn json_fields(&self) -> Option<Value> {
        let mut fields = serde_json::to_value(&self.state).ok()?;
        if let Some(fields) = fields.as_object_mut() {
            fields.insert("preview".into(), json!(self.preview));
        }
        Some(fields)
    }

    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let bad = |e: serde_json::Error| format!("`{field}` is not valid: {e}");
        let previous_cur = self.state.cur;
        match field {
            "defs" => {
                self.state.defs = serde_json::from_value(value).map_err(bad)?;
                self.table.selected = None;
            }
            "dataSets" => {
                self.state.data_sets = serde_json::from_value(value).map_err(bad)?;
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
            "variable" => self.state.variable = serde_json::from_value(value).map_err(bad)?,
            "preview" => self.preview = serde_json::from_value(value).map_err(bad)?,
            _ => return Err(format!("the Variables dialog has no field `{field}`")),
        }
        self.state.clamp();
        // The rows may be other rows now: a rename in progress has no set to give its name back to, and a file
        // picker's answer has no row to go to. The other fields leave the rows, and the rename, as they are.
        if field == "dataSets" {
            self.renaming = None;
        }
        if matches!(field, "defs" | "dataSets") {
            self.picking = None;
        }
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

/// Why the page reads the document's variables again.
enum Reload<'a> {
    /// Apply saved the page's sets.
    Applied,
    /// The Import Data Set dialog put its file's sets in the document.
    Imported,
    /// The Import Data Set dialog closed without an import; this is what the document held when it opened.
    NotImported(&'a VariablesState),
}

/// Shows the document's variables in the open dialog, on the set and the variable it showed. After an import
/// dialog that imported nothing, a document that still holds what it held leaves the page as it is.
fn reload(app: &mut PhotocraftApp, shown: &VariablesState, why: Reload) {
    let fresh = app.session.active().map(|st| VariablesState::from_doc(&st.doc, shown.page));
    if let (Some(mut fresh), Some(dialog)) = (fresh, app.framework.dialogs.get_mut::<VariablesDialog>()) {
        fresh.cur = shown.cur;
        fresh.variable.clone_from(&shown.variable);
        fresh.clamp();
        let mut filled = fresh.clone();
        filled.fill_values();
        // Reset restores what the document holds now: Reset then OK cannot drop an import or an Apply.
        dialog.opening = Some(fresh);
        // A cancelled import: the page keeps what it shows, with a file chosen meanwhile and a picker still waited for.
        if let Reload::NotImported(held) = why
            && held.defs == filled.defs
            && held.data_sets == filled.data_sets
        {
            return;
        }
        // An import put its rows in the document, also when they equal the rows it replaced: a file picker's answer
        // and a rename in progress have no row to go to. So it is when the document holds other rows than the page.
        if matches!(why, Reload::Imported) || filled.data_sets != dialog.state.data_sets {
            dialog.picking = None;
            dialog.renaming = None;
        }
        // With a value per variable, as the page shows it: a picker still waited for finds its value.
        dialog.state = filled;
    }
}

/// Select File…: the platform's open-file picker with File › Open's types, in the last-used folder. The chosen
/// file's path becomes the value of `variable` in the set at `set`; the web gives a file's name for its path.
///
/// The answer can come late. It is stored only in the opening of the dialog that asked, while this is its newest
/// request and the row still is the set it was asked for; otherwise it is dropped.
fn pick_file(app: &mut PhotocraftApp, set: usize, variable: String) -> Result<(), String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let ticket = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>() else { return Ok(()) };
    let Some(set_name) = dialog.state.data_sets.get(set).map(|row| row.name.clone()) else { return Ok(()) };
    let waiting = dialog.picking.replace(Picking { ticket, set, set_name, variable });
    let opened = app.pick_file_filtered_with_path(&[], move |app, file| {
        let path = match file {
            crate::file_dialog::PickedFile::Path(path) | crate::file_dialog::PickedFile::Contents(path, _) => path,
        };
        let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>() else { return Ok(Value::Null) };
        let Some(asked) = dialog.picking.take_if(|asked| asked.ticket == ticket) else { return Ok(Value::Null) };
        let value = dialog
            .state
            .data_sets
            .get_mut(asked.set)
            .filter(|row| row.name == asked.set_name)
            .and_then(|row| row.values.iter_mut().find(|value| value.variable == asked.variable && value.kind == "pixels"));
        if let Some(value) = value {
            value.value = Cell::Text(path);
        }
        Ok(Value::Null)
    });
    // No picker opened (one is open already): the request that one answers stays the one waited for.
    if opened.is_err()
        && let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>()
    {
        dialog.picking = waiting;
    }
    opened.map(|_| ())
}

/// Import…: saves the dialog's edits like Apply does, so the import reads the variables the dialog shows, then
/// opens the Import Data Set dialog over this one.
fn import(app: &mut PhotocraftApp, state: &VariablesState) -> Result<(), String> {
    // The page gives every set a value per variable before anyone edits: that alone is no edit to save.
    let saved = app.session.active().map(|st| {
        let mut saved = VariablesState::from_doc(&st.doc, state.page);
        saved.fill_values();
        saved
    });
    if saved.is_none_or(|saved| saved.defs != state.defs || saved.data_sets != state.data_sets) {
        app.run("image.variables.define", state.params())?;
    }
    let opened = crate::import_data_set_dialog::open(app)?;
    let mut held = app.session.active().map(|st| VariablesState::from_doc(&st.doc, state.page)).unwrap_or_default();
    held.fill_values();
    if let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>() {
        dialog.importing = Some((opened, held));
    }
    Ok(())
}

/// The dialog's result pump (a `TAKERS` row): runs what the Data Sets page asked for, then the result of a closed
/// dialog. Each call runs only the request the dialog filed since the last call, and an answer is taken once.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    let pending = app.framework.dialogs.get_mut::<VariablesDialog>().and_then(|d| {
        d.ask.take().map(|ask| {
            // Apply and Import… save the sets, like OK.
            settle_rename(&mut d.state, &mut d.renaming);
            (ask, d.state.clone())
        })
    });
    if let Some((ask, state)) = pending {
        let done = match ask {
            Ask::Apply(index) => save(app, &state, Some(index)).map(|()| reload(app, &state, Reload::Applied)),
            Ask::PickFile { set, variable } => pick_file(app, set, variable),
            Ask::Import => import(app, &state),
            Ask::Prev => {
                if let Some(dialog) = app.framework.dialogs.get_mut::<VariablesDialog>() {
                    dialog.state.page = Page::Define;
                }
                Ok(())
            }
        };
        if let Err(error) = done {
            app.ui.status = error;
        }
    }
    // The Import Data Set dialog closed (OK or Cancel): the document holds what the dialog had plus the import.
    let imported = app.framework.dialogs.get_mut::<VariablesDialog>().and_then(|d| d.importing.as_ref().map(|(id, _)| (*id, d.state.clone())));
    if let Some((id, state)) = imported
        && !crate::import_data_set_dialog::pending(app, id)
    {
        let held = app.framework.dialogs.get_mut::<VariablesDialog>().and_then(|d| d.importing.take()).map(|(_, held)| held);
        let why = match &held {
            Some(held) if !crate::import_data_set_dialog::take_imported(app, id) => Reload::NotImported(held),
            _ => Reload::Imported,
        };
        reload(app, &state, why);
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
