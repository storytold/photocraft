//! The Preset menu of Filter › Render › Flame (#30308), Picture Frame (#31602) and Tree (#32284): one dropdown above the
//! other rows with the current entry, Default, the saved presets, Load Preset…, Save Preset…, Delete Preset… and
//! Custom. Filter › Sharpen › Smart Sharpen (#32025) has the menu as its reference application lays it out
//! ([`Style::Chooser`]): no current entry, the saved presets between separators, Delete Preset… greyed only while no
//! preset is saved, and a dialog that chooses the preset to delete.
//!
//! The menu is a custom row ([`row`]); [`reconcile`] does the rest after each pass of the dialog host and after each
//! `ui.dialog.set`: Default and a saved preset load their values, any later change of a field shows Custom, and the
//! three action entries open their picker or question and leave the menu on the entry it showed. The menu's keys all
//! start with `__`, which `command_params` leaves out of what the command, the preview and a recorded step get.
//!
//! A preset holds the dialog's value rows but the ones bound to the document ([`NOT_KEPT`]). The saved list lives in
//! the app's saved interface state, one list per filter, so it is the same on the desktop and on the web; a file is
//! only what Load Preset… reads and Save Preset… writes ([`PresetFile`], our own versioned JSON, `.pcpreset`).
//!
//! The module is not tied to these filters: a filter dialog opts in with an entry in [`COMMANDS`].

use craft::ui::contract::{Bind, Entry, Show as _};
use craft::ui::dialog::{Alert, DialogId, PromptAnswer, PromptChoice, StackDialog, StandardPrompt, dialog_id};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use photocraft_engine::render_cmds::PICTURE_FRAME;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

const FLAME: &str = "filter.render.flame";
const TREE: &str = "filter.render.tree";
pub(crate) const SMART_SHARPEN: &str = "filter.sharpen.smartSharpen";
/// The filter dialogs with a Preset menu.
const COMMANDS: [&str; 4] = [FLAME, PICTURE_FRAME, TREE, SMART_SHARPEN];
static FLAME_LIST: SaveKey = SaveKey::new("photocraft.filterPresets.flame");
static PICTURE_FRAME_LIST: SaveKey = SaveKey::new("photocraft.filterPresets.pictureFrame");
static TREE_LIST: SaveKey = SaveKey::new("photocraft.filterPresets.tree");
static SMART_SHARPEN_LIST: SaveKey = SaveKey::new("photocraft.filterPresets.smartSharpen");

/// How a filter's menu is laid out and what its Delete Preset… does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    /// The render filters': the current entry first, Delete Preset… for the current saved preset, whose values stay.
    Render,
    /// Smart Sharpen's: the closed menu shows the current entry and the list has no copy of it; the saved presets stand
    /// between separators; Delete Preset… chooses one of them in a dialog, asks Yes or No, and the fields go back to
    /// Default.
    Chooser,
}

/// The menu style of `command`'s dialog.
pub(crate) fn style(command: &str) -> Style {
    if command == SMART_SHARPEN { Style::Chooser } else { Style::Render }
}

/// The menu's row: its value is the entry the menu shows.
pub(crate) const KEY: &str = "__preset";
/// The entry the fields last took their values from.
const APPLIED: &str = "__presetApplied";
/// The fields' values at that moment: an edit makes them differ.
const BASE: &str = "__presetBase";

pub(crate) const CUSTOM: &str = "custom";
pub(crate) const DEFAULT: &str = "default";
const LOAD: &str = "load";
const SAVE: &str = "save";
const DELETE: &str = "delete";
/// The menu's first entry repeats the current one, as in the reference application: it is the entry the closed menu
/// shows and the open one starts on, and picking it changes nothing.
const CURRENT: &str = "current";
/// A saved preset's entry is this and its name.
pub(crate) const USER: &str = "user:";

/// Rows a preset leaves alone: the path a flame follows and the layer choice belong to the document.
const NOT_KEPT: [&str; 2] = ["path", "newLayer"];
/// The file type of a saved preset.
pub(crate) const EXT: &str = "pcpreset";
const TAG: &str = "filterPreset";
const VERSION: u32 = 1;
/// A preset file is a few hundred bytes; a larger file is refused before it is read.
pub(crate) const MAX_FILE: u64 = 64 * 1024;
/// The saved list's cap per filter.
pub(crate) const MAX_PRESETS: usize = 200;
const MAX_NAME_CHARS: usize = 64;

/// A saved preset: its name and its values by parameter key, in the command's form (a colour is `#rrggbb`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Saved {
    pub(crate) name: String,
    pub(crate) values: Map<String, Value>,
}

/// A preset file: `{"photocraft":"filterPreset","version":1,"command":…,"name":…,"values":{…}}`.
#[derive(Serialize, Deserialize)]
struct PresetFile {
    photocraft: String,
    version: u32,
    command: String,
    #[serde(default)]
    name: String,
    values: Map<String, Value>,
}

/// Says a preset that was chosen or asked about has left the list since.
fn gone(name: &str) -> String {
    crate::i18n::fmt(tl!("The preset “{name}” is no longer in the list."), &[("name", name)])
}

/// Whether `command`'s dialog has the Preset menu.
pub(crate) fn offers(command: &str) -> bool {
    list_key(command).is_some()
}

/// The key of `command`'s saved list.
pub(crate) fn list_key(command: &str) -> Option<&'static SaveKey> {
    match command {
        FLAME => Some(&FLAME_LIST),
        PICTURE_FRAME => Some(&PICTURE_FRAME_LIST),
        TREE => Some(&TREE_LIST),
        SMART_SHARPEN => Some(&SMART_SHARPEN_LIST),
        _ => None,
    }
}

/// The saved presets of `command`, by name, as the menu lists them: a name no preset can have in any language is left
/// out, and so is every preset past the cap. What is left out stays stored ([`stored`]).
pub(crate) fn saved(ctx: &egui::Context, command: &str) -> Vec<Saved> {
    let mut list = listable(ctx, command);
    list.truncate(MAX_PRESETS);
    list
}

/// `command`'s stored presets with a name the menu can list, past the cap too: a name is taken, and the list full,
/// by these, so no stored preset is replaced without a question.
fn listable(ctx: &egui::Context, command: &str) -> Vec<Saved> {
    let mut list = stored(ctx, command);
    list.retain(|preset| stored_name_ok(&preset.name));
    list
}

/// `command`'s stored list as it is: Save and Delete edit this one, so a preset [`saved`] leaves out is never erased.
fn stored(ctx: &egui::Context, command: &str) -> Vec<Saved> {
    list_key(command).map(|key| saved_value(ctx, key)).unwrap_or_default()
}

/// Whether a stored name can be listed. Unlike [`name_refusal`], it does not depend on the interface language, so a
/// preset saved as "Standard" still lists after a switch to a language whose Default reads "Standard".
fn stored_name_ok(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name.chars().count() <= MAX_NAME_CHARS && !["Default", "Custom"].iter().any(|entry| same_name(entry, name))
}

/// Why `command`'s list can't take a preset called `name`: it is full, and none of that name would be replaced.
fn list_refusal(ctx: &egui::Context, command: &str, name: &str) -> Option<String> {
    // Every addition passes here, so the stored list stays within the cap and a delete frees a place.
    let list = listable(ctx, command);
    (list.len() >= MAX_PRESETS && !list.iter().any(|held| same_name(&held.name, name)))
        .then(|| tl!("The preset list is full. Delete a preset first.").to_string())
}

/// Stores `preset` in `command`'s list, over one of the same name.
fn store(ctx: &egui::Context, command: &str, preset: Saved) -> Result<(), String> {
    let Some(key) = list_key(command) else { return Ok(()) };
    if let Some(why) = list_refusal(ctx, command, &preset.name) {
        return Err(why);
    }
    let mut list = stored(ctx, command);
    list.retain(|held| !same_name(&held.name, &preset.name));
    list.push(preset);
    list.sort_by_key(|preset| preset.name.to_lowercase());
    set_saved_value(ctx, key, list);
    Ok(())
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// [`name_refusal`] for a name Save or Load gives `command`'s list: a name the list already holds stays usable after
/// a change of the interface language made it read like Default or Custom there, as long as it has no folder separator.
fn list_name_refusal(ctx: &egui::Context, command: &str, name: &str) -> Option<String> {
    let listed = listable(ctx, command).iter().any(|held| same_name(&held.name, name));
    match name_refusal(name) {
        Some(_) if listed && !name.contains(['/', '\\']) => None,
        why => why,
    }
}

/// Why `name` can't name a preset: empty, too long, or one of the menu's own entries.
fn name_refusal(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Some(crate::i18n::fmt(tl!("A preset name has 1 to {max} characters."), &[("max", &MAX_NAME_CHARS.to_string())]));
    }
    // The name is also the file's: a folder separator would save under another name.
    if name.contains(['/', '\\']) {
        return Some(tl!("A preset name can't contain / or \\.").to_string());
    }
    let taken = ["Default", "Custom", tl!("Default"), tl!("Custom")];
    taken.iter().any(|entry| same_name(entry, name)).then(|| crate::i18n::fmt(tl!("A preset can't be named “{name}”."), &[("name", name)]))
}

/// The Preset row, which stands above the dialog's other rows.
pub(crate) fn row(command: &str) -> Param {
    let label = Label::from(tl!("Preset").to_string());
    let (name, command, style) = (label.clone(), command.to_owned(), style(command));
    Param::custom(KEY, label, move |ui, fields, _| {
        let presets = saved(ui.ctx(), &command);
        let shown = fields.text(KEY).filter(|entry| is_state(entry, &presets)).unwrap_or(CUSTOM).to_owned();
        let label_of = |entry: &str| match entry.strip_prefix(USER) {
            Some(name) => Label::from(name.to_owned()),
            None if entry == DEFAULT => Label::from(tl!("Default").to_string()),
            None => Label::from(tl!("Custom").to_string()),
        };
        // Every entry is an action on the fields: only a pick in the open list runs one, never an arrow or the wheel
        // over the closed menu.
        let entry = |value: &str, label: Label| Entry::new(value.to_owned(), label).stepped(false);
        // A saved preset's name may read like Default in another language: its description tells them apart.
        let saved_preset = Label::from(tl!("Saved preset").to_string());
        // Where the name reads like an entry of the menu's own in this language, the label says it is a saved one.
        let own = [tl!("Default").to_string(), tl!("Custom").to_string()];
        let label = |name: &str| match own.iter().any(|entry| same_name(entry, name)) {
            true => crate::i18n::fmt(tl!("{name} (saved preset)"), &[("name", name)]),
            false => name.to_owned(),
        };
        let listed = presets.iter().map(|preset| entry(&format!("{USER}{}", preset.name), Label::from(label(&preset.name))).description(saved_preset.clone()));
        let (mut entries, bound, deletable) = match style {
            Style::Render => {
                // The first entry repeats the current one's label; its description tells the two apart.
                let current = entry(CURRENT, label_of(&shown)).key(CURRENT).description(Label::from(tl!("The current preset").to_string()));
                let mut entries = vec![current, entry(DEFAULT, label_of(DEFAULT))];
                entries.extend(listed);
                (entries, CURRENT.to_owned(), shown.starts_with(USER))
            }
            Style::Chooser => {
                let mut entries = vec![entry(DEFAULT, label_of(DEFAULT)), Entry::separator()];
                if !presets.is_empty() {
                    entries.extend(listed);
                    entries.push(Entry::separator());
                }
                (entries, shown.clone(), !presets.is_empty())
            }
        };
        if style == Style::Render {
            entries.push(Entry::separator());
        }
        entries.push(entry(LOAD, Label::from(tl!("Load Preset…").to_string())));
        entries.push(entry(SAVE, Label::from(tl!("Save Preset…").to_string())));
        entries.push(entry(DELETE, Label::from(tl!("Delete Preset…").to_string())).enabled(deletable));
        entries.push(Entry::separator());
        entries.push(entry(CUSTOM, label_of(CUSTOM)));
        let out = Select::new(name.clone(), Bind::given(bound.clone()), &entries).show(ui);
        // The entries the keys pass in the open list are proposals; only the pick counts, and picking the entry shown
        // changes nothing.
        if let Some(picked) = out.events.committed().filter(|picked| **picked != bound) {
            fields.set(KEY, FieldValue::Text(picked.clone()));
        }
        out.response
    })
    .opens_with(FieldValue::Text(CUSTOM.to_owned()))
}

/// Whether `entry` is one the menu can show as current: Custom, Default or a saved preset.
fn is_state(entry: &str, presets: &[Saved]) -> bool {
    match entry.strip_prefix(USER) {
        Some(name) => presets.iter().any(|preset| preset.name == name),
        None => entry == CUSTOM || entry == DEFAULT,
    }
}

/// After a pass or a set, for each open dialog with the menu: loads a newly picked Default or saved preset, runs a
/// picked action, or shows Custom once a field differs from the values the shown entry gave.
pub(crate) fn reconcile(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    for command in COMMANDS {
        reconcile_one(app, command);
    }
}

fn reconcile_one(app: &mut PhotocraftApp, command: &str) {
    let id = dialog_id(command);
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id) else { return };
    let f = fields_map(dialog.fields());
    // Before its first pass the dialog holds no values yet.
    if f.is_empty() {
        return;
    }
    // A script can leave anything under the menu's key, or nothing: that is no entry, and the menu goes back to its own.
    let shown = f.get(KEY).and_then(Value::as_str).unwrap_or_default().to_owned();
    let presets = saved(app.ctx(), command);
    let applied = f.get(APPLIED).and_then(Value::as_str).filter(|entry| is_state(entry, &presets)).unwrap_or(CUSTOM).to_owned();
    if f.get(APPLIED).and_then(Value::as_str) != Some(applied.as_str()) {
        set_hidden(app, id, APPLIED, json!(applied));
    }
    if shown != applied {
        match shown.as_str() {
            CUSTOM => set_hidden(app, id, APPLIED, json!(CUSTOM)),
            DEFAULT => apply_default(app, id, command),
            LOAD | SAVE | DELETE => {
                // An action is no state: the menu goes back to its entry before the picker or question opens.
                set_hidden(app, id, KEY, json!(applied));
                let outcome = match shown.as_str() {
                    LOAD => load(app, id, command),
                    SAVE => save(app, id, command, &applied),
                    _ => ask_delete(app, id, command, &applied),
                };
                if let Err(error) = outcome
                    && error != crate::file_dialog::CANCELLED
                {
                    tell(app, id, command, error);
                }
            }
            entry => match entry.strip_prefix(USER).and_then(|name| presets.iter().find(|preset| preset.name == name)) {
                Some(preset) => apply_saved(app, id, command, preset),
                // The first entry, a deleted preset or a name the menu doesn't have.
                None => set_hidden(app, id, KEY, json!(applied)),
            },
        }
        return;
    }
    if applied == CUSTOM {
        return;
    }
    let edited = match f.get(BASE) {
        Some(Value::Object(base)) => base.iter().any(|(key, was)| match f.get(key) {
            Some(now) => !same(was, now),
            // A row the entry left without a value still has none.
            None => !was.is_null(),
        }),
        // Without the values the entry gave, nothing says the fields still hold them.
        _ => true,
    };
    if edited {
        set_hidden(app, id, KEY, json!(CUSTOM));
        set_hidden(app, id, APPLIED, json!(CUSTOM));
        // The menu changed away from the control being edited.
        let note = crate::i18n::fmt(tl!("Preset: {name}"), &[("name", tl!("Custom"))]);
        craft::ui::runtime::access::announce(app.ctx(), note, craft::ui::runtime::access::Politeness::Polite);
    }
}

/// The rows of `command`'s dialog a preset holds: the plain value rows but the menu's own and [`NOT_KEPT`].
fn kept_rows(app: &mut PhotocraftApp, command: &str) -> Vec<Param> {
    let Some(spec) = photocraft_engine::commands::find(command) else { return Vec::new() };
    let mut rows = super::params(app, command, spec.params);
    rows.retain(|row| {
        let plain = matches!(
            row.kind,
            ParamKind::Range { .. }
                | ParamKind::Int { .. }
                | ParamKind::Number { .. }
                | ParamKind::Bool { .. }
                | ParamKind::Choice { .. }
                | ParamKind::Radio { .. }
                | ParamKind::Angle { .. }
                | ParamKind::Color { alpha: None, .. }
                | ParamKind::OptionalNumber { .. }
        );
        plain && !row.key.starts_with("__") && !NOT_KEPT.contains(&row.key.as_str())
    });
    rows
}

/// Sets every field a preset holds to the value the dialog's Reset gives it (the default of the command's parameter
/// text) and shows Default in the menu. `path` and `newLayer` keep their values.
pub(crate) fn apply_default(app: &mut PhotocraftApp, id: DialogId, command: &str) {
    if !offers(command) {
        return;
    }
    let rows = kept_rows(app, command);
    let opening = super::fields(app, command, &rows);
    let (mut values, mut unset) = (Vec::new(), Vec::new());
    for row in &rows {
        match opening.get(&row.key).cloned().or_else(|| row.kind.default_value()) {
            Some(value) => values.push((row.key.clone(), value)),
            None => unset.push(row.key.clone()),
        }
    }
    // A row without a default has no value after Reset (Tree's colours): a value picked before is removed, not kept.
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) {
        for key in &unset {
            dialog.clear_field(key);
        }
    }
    apply(app, id, &rows, values, DEFAULT);
}

/// Loads a saved preset's values and shows it in the menu. A value the row no longer takes (a range that changed
/// since the preset was saved) keeps what the field shows.
fn apply_saved(app: &mut PhotocraftApp, id: DialogId, command: &str, preset: &Saved) {
    let rows = kept_rows(app, command);
    let (values, skipped) = saved_fields(&rows, preset);
    // A row without a default that the preset holds no value for was unset when it was saved (Tree's colours): it goes
    // back to having no value instead of keeping the one a preset picked before left there.
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) {
        for row in rows.iter().filter(|row| row.kind.default_value().is_none() && !preset.values.contains_key(&row.key)) {
            dialog.clear_field(&row.key);
        }
    }
    apply(app, id, &rows, values, &format!("{USER}{}", preset.name));
    if !skipped.is_empty() {
        let message = crate::i18n::fmt(
            tl!("Some values of “{name}” do not fit {filter} and were left as they were: {rows}."),
            &[("name", &preset.name), ("filter", &filter_name(command)), ("rows", &skipped.join(", "))],
        );
        tell(app, id, command, message);
    }
}

/// The fields a saved preset sets, and the labels of the rows whose stored value no longer fits (a range that changed
/// since the preset was saved).
fn saved_fields(rows: &[Param], preset: &Saved) -> (Vec<(String, FieldValue)>, Vec<String>) {
    let (mut values, mut skipped) = (Vec::new(), Vec::new());
    for row in rows {
        let Some(value) = preset.values.get(&row.key) else { continue };
        match super::field_for(row, value) {
            Some(field) => values.push((row.key.clone(), field)),
            None => skipped.push(crate::i18n::t(row.label.as_str()).to_string()),
        }
    }
    (values, skipped)
}

/// Writes `values` into the dialog `id` and makes `entry` the one the menu shows, with the fields' values as the
/// ones an edit is measured against.
fn apply(app: &mut PhotocraftApp, id: DialogId, rows: &[Param], values: Vec<(String, FieldValue)>, entry: &str) {
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return };
    for (key, value) in values {
        dialog.set_field(key, value);
    }
    let f = fields_map(dialog.fields());
    // A row without a default that has no value is part of the entry too (as null): giving it one is an edit.
    let base: Map<String, Value> = rows
        .iter()
        .filter_map(|row| match f.get(&row.key) {
            Some(value) => Some((row.key.clone(), value.clone())),
            None => row.kind.default_value().is_none().then(|| (row.key.clone(), Value::Null)),
        })
        .collect();
    dialog.set_field(KEY, FieldValue::Text(entry.to_owned()));
    dialog.set_field(APPLIED, FieldValue::Text(entry.to_owned()));
    dialog.set_field(BASE, FieldValue::Json(Value::Object(base)));
}

/// The values of the dialog `id` a preset holds, in the command's form.
fn values_of(app: &mut PhotocraftApp, id: DialogId, command: &str) -> Option<Map<String, Value>> {
    let rows = kept_rows(app, command);
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields().clone();
    Some(rows.iter().filter_map(|row| Some((row.key.clone(), value_json(fields.get(&row.key)?)?))).collect())
}

fn value_json(value: &FieldValue) -> Option<Value> {
    match value {
        FieldValue::Color(rgb) => Some(json!(crate::color_picker_ui::hex(*rgb))),
        value => serde_json::to_value(value).ok(),
    }
}

/// The filter's name as its dialog's title gives it.
fn filter_name(command: &str) -> String {
    photocraft_engine::commands::find(command).map(|spec| crate::i18n::t(spec.label).trim_end_matches('…').to_string()).unwrap_or_default()
}

/// Says `message` in an alert over the dialog, titled as the filter.
fn tell(app: &mut PhotocraftApp, id: DialogId, command: &str, message: String) {
    let parent = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|_| id);
    crate::dialogs::alerts::show_under(app, Alert::new(Label::from(filter_name(command)), message), parent);
}

/// Whether the dialog `id` is still the open of `command`'s dialog that asked: a picker or a question can answer
/// after it closed, or after it closed and opened again under the same id.
fn still_open(app: &PhotocraftApp, id: DialogId, serial: u64, command: &str) -> bool {
    app.framework.dialogs.open_serial(id) == Some(serial)
        && app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(StackDialog::key) == Some(command)
}

/// The preset the bytes of the file `name` hold for `command`'s dialog, or why they are refused. Every value must
/// fit its row, so a file is taken whole or not at all; a key the dialog has no row for is ignored, and a row the
/// file doesn't name keeps its value.
fn read_file(app: &mut PhotocraftApp, command: &str, name: &str, bytes: &[u8]) -> Result<(Saved, Vec<(String, FieldValue)>), String> {
    let file = crate::file_open::display_name(name);
    let refuse = |why: &str, args: &[(&str, &str)]| Err(format!("{file}: {}", crate::i18n::fmt(why, args)));
    let filter = filter_name(command);
    // The tag and version first, so a newer file of another layout is called newer, not foreign.
    let loose = serde_json::from_slice::<Value>(bytes).ok();
    let version = loose.as_ref().filter(|v| v.get("photocraft").and_then(Value::as_str) == Some(TAG)).and_then(|v| v.get("version")?.as_u64());
    let Some(version) = version.filter(|version| *version >= 1) else { return refuse(tl!("This is not a PhotoCraft filter preset."), &[]) };
    if version > u64::from(VERSION) {
        return refuse(tl!("This preset was saved by a newer version of PhotoCraft."), &[]);
    }
    let Some(parsed) = loose.and_then(|v| serde_json::from_value::<PresetFile>(v).ok()) else {
        return refuse(tl!("This is not a PhotoCraft filter preset."), &[]);
    };
    if parsed.command != command {
        return refuse(tl!("This is not a {filter} preset."), &[("filter", &filter)]);
    }
    let rows = kept_rows(app, command);
    let mut values = Vec::new();
    let mut kept = Map::new();
    for row in &rows {
        let Some(value) = parsed.values.get(&row.key) else { continue };
        let Some(field) = super::field_for(row, value) else {
            let label = crate::i18n::t(row.label.as_str()).to_string();
            return refuse(tl!("The value of “{key}” does not fit {filter}."), &[("key", &label), ("filter", &filter)]);
        };
        // In the form the dialog's own values are listed in, so the same settings compare equal.
        kept.insert(row.key.clone(), value_json(&field).unwrap_or_else(|| value.clone()));
        values.push((row.key.clone(), field));
    }
    // A file saved without a name is called after the file.
    let stem = std::path::Path::new(&file).file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    // A name with a folder separator (from another system's file) is called after the file too.
    let name = if parsed.name.trim().is_empty() || parsed.name.contains(['/', '\\']) { stem } else { parsed.name };
    let name = name.trim().to_owned();
    if let Some(why) = list_name_refusal(app.ctx(), command, &name) {
        return Err(format!("{file}: {why}"));
    }
    Ok((Saved { name, values: kept }, values))
}

/// What a question of this module asks about: the tag of its prompt.
pub(crate) struct Ask {
    command: String,
    dialog: DialogId,
    serial: u64,
    kind: AskKind,
}

enum AskKind {
    /// Replace the saved preset of the same name. `write` is the file Save Preset… writes once the answer is Replace;
    /// `values` are set in the dialog when the preset was loaded from a file.
    Replace {
        preset: Saved,
        write: Option<(String, Vec<u8>)>,
        values: Option<Vec<(String, FieldValue)>>,
    },
    Delete {
        name: String,
    },
}

fn ask(app: &mut PhotocraftApp, id: DialogId, message: String, (proceed, cancel): (&str, &str), ask: Ask) -> Result<Value, String> {
    let prompt = StandardPrompt::custom(message)
        .title(filter_name(&ask.command))
        .button(PromptChoice::Proceed, proceed.to_owned())
        .button(PromptChoice::Cancel, cancel.to_owned())
        .tag(ask);
    match crate::dialogs::alerts::open_prompt_under(app, prompt, Some(id)) {
        Ok(_) => Ok(Value::Null),
        Err(_) => Err(tl!("Answer the open question first.").to_string()),
    }
}

/// Load Preset…: reads the picked file, lists its preset and loads it. A file that is damaged, another filter's or
/// has a value a row refuses changes nothing and says why.
fn load(app: &mut PhotocraftApp, id: DialogId, command: &str) -> Result<Value, String> {
    let Some(serial) = app.framework.dialogs.open_serial(id) else { return Ok(Value::Null) };
    let command = command.to_owned();
    app.pick_file_bytes_limited_titled(&[EXT, "json"], MAX_FILE, tl!("Load Preset"), tl!("Filter Presets"), move |app, file| {
        if !still_open(app, id, serial, &command) {
            return Ok(Value::Null);
        }
        let read = file.and_then(|(name, bytes)| read_file(app, &command, &name, &bytes));
        let (preset, values) = match read {
            Ok(read) => read,
            Err(error) if error == crate::file_dialog::CANCELLED => return Err(error),
            Err(error) => {
                tell(app, id, &command, error);
                return Ok(Value::Null);
            }
        };
        // Only the rows the file names are compared: the others keep the dialog's values when it is listed.
        let held = listable(app.ctx(), &command).into_iter().find(|held| same_name(&held.name, &preset.name));
        if held.as_ref().is_some_and(|held| preset.values.iter().any(|(key, value)| held.values.get(key) != Some(value))) {
            let message = replace_question(&preset.name);
            let kind = AskKind::Replace { preset, write: None, values: Some(values) };
            let asked = ask(app, id, message, (tl!("Replace"), tl!("Cancel")), Ask { command: command.clone(), dialog: id, serial, kind });
            return asked.or_else(|error| {
                tell(app, id, &command, error);
                Ok(Value::Null)
            });
        }
        // A preset already listed with the same values keeps the name it is listed under and its stored values: the
        // file's rows are set and nothing is listed again, so a row the preset holds no value for (an unset colour) does
        // not take the dialog's current one into the preset. The menu names the preset only when every kept row, one
        // without a value included, is what the preset holds; a file that names some rows leaves the others as they
        // were, so it can leave the dialog beside the preset, and the menu then shows Custom.
        if let Some(held) = held {
            let rows = kept_rows(app, &command);
            apply(app, id, &rows, values, &format!("{USER}{}", held.name));
            let now = values_of(app, id, &command).unwrap_or_default();
            let alike = rows.iter().all(|row| match (now.get(&row.key), held.values.get(&row.key)) {
                (Some(now), Some(stored)) => same(now, stored),
                (None, None) => true,
                _ => false,
            });
            if !alike {
                set_hidden(app, id, KEY, json!(CUSTOM));
                set_hidden(app, id, APPLIED, json!(CUSTOM));
                // The menu changed away from the control that was used.
                let note = crate::i18n::fmt(tl!("Preset: {name}"), &[("name", tl!("Custom"))]);
                craft::ui::runtime::access::announce(app.ctx(), note, craft::ui::runtime::access::Politeness::Polite);
            }
            return Ok(Value::Null);
        }
        finish_replace(app, id, &command, preset, None, Some(values)).or_else(|error| {
            tell(app, id, &command, error);
            Ok(Value::Null)
        })
    })
}

fn replace_question(name: &str) -> String {
    crate::i18n::fmt(tl!("A preset named “{name}” already exists. Replace it?"), &[("name", name)])
}

/// Save Preset…: asks where to write the dialog's values, and lists them under the file's name. A name the list
/// already has is asked about before anything is written. Where the save can't ask for a name (a browser download
/// takes the name it is given), [`ask_name`] asks for it first.
fn save(app: &mut PhotocraftApp, id: DialogId, command: &str, applied: &str) -> Result<Value, String> {
    let Some(serial) = app.framework.dialogs.open_serial(id) else { return Ok(Value::Null) };
    if app.services.write_unconfirmed {
        ask_name(app, id, serial, command, applied);
        return Ok(Value::Null);
    }
    let suggested = applied.strip_prefix(USER).map(str::to_owned).unwrap_or_else(|| tl!("Untitled").to_string());
    save_named(app, id, serial, command, &suggested)
}

/// Asks where to write `name`'s file and writes the preset there.
fn save_named(app: &mut PhotocraftApp, id: DialogId, serial: u64, command: &str, name: &str) -> Result<Value, String> {
    let command = command.to_owned();
    app.pick_save(&format!("{name}.{EXT}"), move |app, path| {
        if !still_open(app, id, serial, &command) {
            return Ok(Value::Null);
        }
        let written = write_preset(app, id, &command, &path);
        written.or_else(|error| {
            tell(app, id, &command, error);
            Ok(Value::Null)
        })
    })
}

/// The dialog that asks for the name of a preset Save Preset… writes where no file dialog asks for it (the web).
pub(crate) const NAME_KEY: &str = "filter.presets.name";
/// Its one row.
const NAME: &str = "name";

/// The name [`ask_name`] offers: the current preset's, or the first of "Untitled", "Untitled 2", … the list doesn't
/// hold, so OK saves a new preset and never replaces one unasked.
fn offered_name(ctx: &egui::Context, command: &str, applied: &str) -> String {
    if let Some(name) = applied.strip_prefix(USER) {
        return name.to_owned();
    }
    let untitled = tl!("Untitled");
    let list = saved(ctx, command);
    (1..=MAX_PRESETS + 1)
        .map(|n| if n == 1 { untitled.to_owned() } else { format!("{untitled} {n}") })
        .find(|name| !list.iter().any(|held| same_name(&held.name, name)))
        .unwrap_or_else(|| untitled.to_owned())
}

/// Opens the name dialog over the filter dialog `id`; its OK goes on as Save Preset… does with a file dialog.
fn ask_name(app: &mut PhotocraftApp, id: DialogId, serial: u64, command: &str, applied: &str) {
    let fields = DialogFields::from_pairs([(NAME, offered_name(app.ctx(), command, applied))]);
    let title = tl!("Save Preset").to_string();
    let dialog = HostedParamDialog::new(app.ctx(), NAME_KEY, fields, move |fields| {
        let row = Param::new(NAME, tl!("Name"), ParamKind::text("")).max_chars(MAX_NAME_CHARS);
        ParamDialog::new(NAME_KEY, title.clone(), vec![row]).ok_label(Label::from(tl!("Save").to_string())).values(Bind::bound(fields))
    })
    .held_ok();
    app.framework.captured.insert(NAME_KEY.to_owned(), json!({"command": command, "serial": serial}));
    app.framework.dialogs.open_child(dialog, id);
}

/// The dialog that chooses the preset Smart Sharpen's Delete Preset… deletes.
pub(crate) const CHOOSE_KEY: &str = "filter.presets.delete";
/// Its one row.
const CHOSEN: &str = "preset";

/// Opens the chooser over the filter dialog `id`, the first saved preset chosen. Without a saved preset the entry is
/// greyed, and a script that picks it anyway opens nothing.
fn choose_delete(app: &mut PhotocraftApp, id: DialogId, command: &str) {
    let presets = saved(app.ctx(), command);
    let Some(first) = presets.first().map(|preset| preset.name.clone()) else { return };
    let Some(serial) = app.framework.dialogs.open_serial(id) else { return };
    let names: Vec<(String, Label)> = presets.into_iter().map(|preset| (preset.name.clone(), Label::from(preset.name))).collect();
    let title = tl!("Delete Preset").to_string();
    let fields = DialogFields::from_pairs([(CHOSEN, first.clone())]);
    let dialog = HostedParamDialog::new(app.ctx(), CHOOSE_KEY, fields, move |fields| {
        let row = Param::new(CHOSEN, tl!("Preset"), ParamKind::choice(names.clone(), Some(first.clone())));
        ParamDialog::new(CHOOSE_KEY, title.clone(), vec![row]).ok_label(Label::from(tl!("Delete").to_string())).values(Bind::bound(fields))
    })
    .held_ok();
    app.framework.captured.insert(CHOOSE_KEY.to_owned(), json!({"command": command, "serial": serial}));
    app.framework.dialogs.open_child(dialog, id);
}

/// Whether the parameter dialog `key` is one this module opens over a filter dialog: the name dialog or the chooser
/// (their `ParamFamily` row).
pub(crate) fn owns_dialog(key: &str) -> bool {
    key == NAME_KEY || key == CHOOSE_KEY
}

/// Holds the name dialog's OK on a name no preset can have, with the reason under the row.
pub(crate) fn check_dialog(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if result.key != NAME_KEY {
        return Ok(());
    }
    let name = result.fields.text(NAME).unwrap_or_default();
    let captured = crate::dialogs::params::captured(app, NAME_KEY);
    let why = match captured.get("command").and_then(Value::as_str) {
        Some(command) => list_name_refusal(app.ctx(), command, name),
        None => name_refusal(name),
    };
    why.map_or(Ok(()), |why| Err(Label::from(why)))
}

/// The OK of a dialog of [`owns_dialog`]. The name dialog writes the preset under the name, as a file dialog's answer
/// would; the chooser asks before the chosen preset leaves the list. Nothing happens when the filter dialog closed
/// meanwhile; a chosen preset that is no longer listed is said so.
pub(crate) fn run_dialog(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let captured = crate::dialogs::params::captured(app, &result.key);
    let Some(command) = captured.get("command").and_then(Value::as_str).filter(|command| offers(command)).map(str::to_owned) else { return };
    let Some(serial) = captured.get("serial").and_then(Value::as_u64) else { return };
    let id = dialog_id(command.as_str());
    if !still_open(app, id, serial, &command) {
        return;
    }
    let outcome = if result.key == NAME_KEY {
        let name = result.fields.text(NAME).unwrap_or_default().trim().to_owned();
        save_named(app, id, serial, &command, &name)
    } else {
        let chosen = result.fields.text(CHOSEN).unwrap_or_default();
        let listed = saved(app.ctx(), &command).into_iter().map(|preset| preset.name).find(|name| name == chosen);
        let Some(name) = listed else {
            tell(app, id, &command, gone(chosen));
            return;
        };
        let message = match style(&command) {
            Style::Render => crate::i18n::fmt(tl!("Remove the preset “{name}” from the list? A file saved from it stays."), &[("name", &name)]),
            // The fields go back to Default with the delete (#32025): the question says so.
            Style::Chooser => crate::i18n::fmt(
                tl!("Remove the preset “{name}” from the list? A file saved from it stays. The current settings go back to Default."),
                &[("name", &name)],
            ),
        };
        let kind = AskKind::Delete { name };
        ask(app, id, message, (tl!("Yes"), tl!("No")), Ask { command: command.clone(), dialog: id, serial, kind })
    };
    if let Err(error) = outcome
        && error != crate::file_dialog::CANCELLED
    {
        tell(app, id, &command, error);
    }
}

/// [`save`] once the picker answered `path`.
fn write_preset(app: &mut PhotocraftApp, id: DialogId, command: &str, path: &str) -> Result<Value, String> {
    let Some(serial) = app.framework.dialogs.open_serial(id) else { return Ok(Value::Null) };
    let name = std::path::Path::new(path).file_stem().map(|stem| stem.to_string_lossy().trim().to_owned()).unwrap_or_default();
    if let Some(why) = list_name_refusal(app.ctx(), command, &name) {
        return Err(why);
    }
    let Some(values) = values_of(app, id, command) else { return Ok(Value::Null) };
    let file = PresetFile { photocraft: TAG.to_owned(), version: VERSION, command: command.to_owned(), name: name.clone(), values: values.clone() };
    let bytes = serde_json::to_vec_pretty(&file).map_err(|error| error.to_string())?;
    let preset = Saved { name, values };
    if listable(app.ctx(), command).iter().any(|held| same_name(&held.name, &preset.name)) {
        let message = replace_question(&preset.name);
        let kind = AskKind::Replace { preset, write: Some((path.to_owned(), bytes)), values: None };
        return ask(app, id, message, (tl!("Replace"), tl!("Cancel")), Ask { command: command.to_owned(), dialog: id, serial, kind });
    }
    finish_replace(app, id, command, preset, Some((path.to_owned(), bytes)), None)
}

/// Writes the file (Save Preset…), lists `preset`, sets the `values` its caller passes in the dialog (Load Preset…, and
/// Replace after Save Preset…) and shows the preset in the menu. Nothing is listed when the file can't be written.
fn finish_replace(
    app: &mut PhotocraftApp,
    id: DialogId,
    command: &str,
    preset: Saved,
    write: Option<(String, Vec<u8>)>,
    values: Option<Vec<(String, FieldValue)>>,
) -> Result<Value, String> {
    // A full list is refused before the file is written, so no file is left without its entry.
    if let Some(why) = list_refusal(app.ctx(), command, &preset.name) {
        return Err(why);
    }
    if let Some((path, bytes)) = &write {
        let writer = app.services.write.as_mut().ok_or_else(|| tl!("This build can't write files.").to_string())?;
        writer(path, bytes)?;
    }
    let entry = format!("{USER}{}", preset.name);
    let rows = kept_rows(app, command);
    // The rows a loaded file doesn't name keep the dialog's values, and the listed preset holds them too, so picking it
    // later gives back every row.
    let mut preset = preset;
    let mut full = values_of(app, id, command).unwrap_or_default();
    full.extend(std::mem::take(&mut preset.values));
    preset.values = full;
    store(app.ctx(), command, preset)?;
    apply(app, id, &rows, values.unwrap_or_default(), &entry);
    Ok(match write {
        Some((path, _)) => json!({"path": path}),
        None => Value::Null,
    })
}

/// Delete Preset…: asks before the current saved preset leaves the list. Its file, if it has one, stays. Smart
/// Sharpen's menu first chooses the preset in [`choose_delete`].
fn ask_delete(app: &mut PhotocraftApp, id: DialogId, command: &str, applied: &str) -> Result<Value, String> {
    if style(command) == Style::Chooser {
        choose_delete(app, id, command);
        return Ok(Value::Null);
    }
    // Greyed for Custom and Default: a script that sets it anyway deletes nothing.
    let Some(name) = applied.strip_prefix(USER) else { return Ok(Value::Null) };
    let Some(serial) = app.framework.dialogs.open_serial(id) else { return Ok(Value::Null) };
    let message = crate::i18n::fmt(tl!("Remove the preset “{name}” from the list? A file saved from it stays."), &[("name", name)]);
    let kind = AskKind::Delete { name: name.to_owned() };
    ask(app, id, message, (tl!("Delete"), tl!("Cancel")), Ask { command: command.to_owned(), dialog: id, serial, kind })
}

/// The `PROMPTS` row of the replace and delete questions. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(Ask { command, dialog, serial, kind }) = answer.take_tag::<Ask>() else { return false };
    if answer.choice != PromptChoice::Proceed || !still_open(app, dialog, serial, &command) {
        return true;
    }
    match kind {
        AskKind::Replace { preset, write, values } => {
            // Save Preset… stores the values of the moment it was picked: the dialog shows them again, so a field
            // changed while the question was open does not stand beside a menu that names the preset.
            // Only the rows that changed are set, so a value the stored form rounds (a colour) stays as it is.
            let values = values.or_else(|| {
                let rows = kept_rows(app, &command);
                let now = values_of(app, dialog, &command).unwrap_or_default();
                let changed = preset.values.iter().filter(|&(key, value)| now.get(key) != Some(value));
                let changed = Saved { name: preset.name.clone(), values: changed.map(|(key, value)| (key.clone(), value.clone())).collect() };
                Some(saved_fields(&rows, &changed).0)
            });
            if let Err(error) = finish_replace(app, dialog, &command, preset, write, values) {
                tell(app, dialog, &command, error);
            }
        }
        AskKind::Delete { name } => {
            let mut list = stored(app.ctx(), &command);
            let held = list.len();
            // Only the chosen preset: a list written elsewhere may hold another whose name differs in case alone.
            if let Some(at) = list.iter().position(|preset| preset.name == name) {
                drop(list.remove(at));
            }
            let Some(key) = list_key(&command).filter(|_| list.len() < held) else {
                // Removed elsewhere while the question was open: nothing is deleted and the fields keep their values.
                tell(app, dialog, &command, gone(&name));
                return true;
            };
            set_saved_value(app.ctx(), key, list);
            // The menu, and for Smart Sharpen the fields too, change away from the control that was used: say so.
            let note = match style(&command) {
                // The values stay; they are no longer a preset's.
                Style::Render => {
                    set_hidden(app, dialog, KEY, json!(CUSTOM));
                    set_hidden(app, dialog, APPLIED, json!(CUSTOM));
                    crate::i18n::fmt(tl!("Preset “{name}” deleted."), &[("name", &name)])
                }
                // As measured: the menu shows Default and the fields take the defaults.
                Style::Chooser => {
                    apply_default(app, dialog, command.as_str());
                    crate::i18n::fmt(tl!("Preset “{name}” deleted. The settings are back to Default."), &[("name", &name)])
                }
            };
            craft::ui::runtime::access::announce(app.ctx(), note, craft::ui::runtime::access::Politeness::Polite);
        }
    }
    true
}

/// Writes `value` under `key` of the open dialog `id`: an entry as text, the bookkeeping as JSON.
fn set_hidden(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return };
    match value {
        Value::String(text) => dialog.set_field(key, FieldValue::Text(text)),
        value => dialog.set_field(key, FieldValue::Json(value)),
    }
}

fn fields_map(fields: &DialogFields) -> Map<String, Value> {
    match serde_json::to_value(fields) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// Equal values; numbers, and the channels of a colour, within the controls' rounding.
fn same(a: &Value, b: &Value) -> bool {
    let near = |a: &Value, b: &Value| match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() <= 1e-4,
        _ => a == b,
    };
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| near(x, y)),
        _ => near(a, b),
    }
}

#[cfg(test)]
#[path = "filter_presets_testing.rs"]
mod testing;

#[cfg(test)]
#[path = "../flame_presets_tests.rs"]
mod flame_presets_tests;

#[cfg(test)]
#[path = "../picture_frame_presets_tests.rs"]
mod picture_frame_presets_tests;

#[cfg(test)]
#[path = "../tree_presets_tests.rs"]
mod tree_presets_tests;

#[cfg(test)]
#[path = "../../smart_sharpen_presets_tests.rs"]
mod smart_sharpen_presets_tests;
