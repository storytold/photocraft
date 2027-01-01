//! Image › Mode › Duotone…: the Duotone Options dialog's Preset list and gear menu (#29015).
//!
//! The list ([`row`]) stands above Type: Default, a separator, the presets PhotoCraft ships (none yet), the user's own
//! presets (only when there are any), a separator and Custom. Picking an entry (in the list or with `ui.dialog.set` on
//! [`PRESET`]) puts its type and every ink's colour, curve and name into the rows; [`reconcile`] does that after each
//! pass of the dialog host and each set, and shows Custom once the type, a colour or a curve differs from what the
//! entry gave. A name edit keeps the entry. The dialog opens on Custom every time.
//!
//! The gear menu beside the list has Save Preset…, Load Preset…, a separator and Delete Current Preset, answered through
//! the engine's `duotone.presets.*` commands (`photocraft_engine::presets::duotone`), so the CLI, the control channel and
//! MCP run the same things. The list and the file are the engine's; the rows only hold what the dialog shows.

use craft::behavior::IconId;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Bind, Entry, Outcome as _, Props as _, Show as _, Trigger};
use craft::ui::dialog::{Alert, DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::menu::Menu;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param};
use craft::ui::pickers::Select;
use craft::ui::runtime::access::{Politeness, PopupKind, announce};
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::duotone::{self, DuotonePreset};
use serde_json::{Value, json};

use super::duotone_dialog::{self as rows, COMMAND, INKS, InkRow};
use crate::PhotocraftApp;

/// The entry the list shows: `default`, `custom`, `shipped:<name>` or `user:<name>`. Dropped before the command runs,
/// like every `__` key.
pub(crate) const PRESET: &str = "__duotonePreset";
/// The entry the rows last took their values from; absent until the first pass after opening.
const APPLIED: &str = "__duotonePresetApplied";
/// The type and the live rows' colours and curves at that moment: a change makes them differ.
const BASE: &str = "__duotonePresetBase";
/// The names of the user's presets, as the list shows them: read again from the session on opening and on every pass and
/// set, so a preset a script saves, loads or deletes meanwhile is listed (or gone) too.
const LIST: &str = "__duotonePresetList";
/// Set once a preset was put into the rows: OK then sends the rows' inks, though they read the same as the document's
/// own (which the rows round to 8-bit colours and tenths). Absent until then; reset when the dialog opens.
pub(crate) const PICKED: &str = "__duotonePresetPicked";
/// Which opening of the dialog this is (a count of openings): a file dialog answered after the dialog was closed and
/// opened again belongs to the old opening and is dropped, though the new dialog has the same id.
const OPENING: &str = "__duotonePresetOpening";

/// The Default entry.
pub(crate) const DEFAULT: &str = "default";
/// The Custom entry.
pub(crate) const CUSTOM: &str = "custom";

/// The footer actions the row and its gear request.
const SAVE: &str = "preset:save";
const LOAD: &str = "preset:load";
const DELETE: &str = "preset:delete";

/// The list entry of a user preset.
pub(crate) fn user_entry(name: &str) -> String {
    format!("user:{name}")
}

/// The list entry of a shipped preset.
fn shipped_entry(name: &str) -> String {
    format!("shipped:{name}")
}

/// The user preset names the dialog holds for its list.
fn user_names(fields: &DialogFields) -> Vec<String> {
    let list = fields.get(LIST).and_then(|value| serde_json::to_value(value).ok()).unwrap_or(Value::Null);
    list.as_array().into_iter().flatten().filter_map(|name| name.as_str().map(str::to_owned)).collect()
}

/// The list's entries: Default, the shipped presets, the user's presets and Custom, each group after a separator. An
/// empty group adds no separator.
pub(crate) fn entries(fields: &DialogFields) -> Vec<Entry<String>> {
    let shipped: Vec<Entry<String>> = duotone::shipped().iter().map(|p| Entry::new(shipped_entry(&p.name), p.name.clone())).collect();
    let users: Vec<Entry<String>> = user_names(fields).iter().map(|name| Entry::new(user_entry(name), name.clone())).collect();
    let groups =
        [vec![Entry::new(DEFAULT.to_string(), tl!("Default").to_string())], shipped, users, vec![Entry::new(CUSTOM.to_string(), tl!("Custom").to_string())]];
    let mut out = Vec::new();
    for group in groups.into_iter().filter(|group| !group.is_empty()) {
        if !out.is_empty() {
            out.push(Entry::separator());
        }
        out.extend(group);
    }
    out
}

/// The entry the list shows: one it has, else Custom.
fn shown(fields: &DialogFields) -> String {
    let value = fields.text(PRESET).unwrap_or(CUSTOM);
    let known = value == DEFAULT
        || value.strip_prefix("user:").is_some_and(|name| user_names(fields).iter().any(|n| n == name))
        || value.strip_prefix("shipped:").is_some_and(|name| duotone::shipped().iter().any(|p| p.name == name));
    if known { value.to_string() } else { CUSTOM.to_string() }
}

/// The Preset row: the list and the gear button with its menu.
pub(crate) fn row() -> Param {
    Param::custom(PRESET, tl!("Preset"), |ui, fields, cx| {
        ui.horizontal(|ui| {
            let list = entries(fields);
            let current = shown(fields);
            let out = Select::new(tl!("Preset").to_string(), Bind::given(current.clone()), &list).show(ui);
            if let Some(picked) = out.value().cloned() {
                fields.set(PRESET, FieldValue::Text(picked));
                // A pick fills the rows again, also when it names the entry already shown: that undoes name edits.
                fields.remove(APPLIED);
            }
            let label = tl!("Preset options").to_string();
            let button = IconButton::new(IconId::new("settings")).label(label.clone()).popup(PopupKind::Menu).show(ui);
            let menu = [
                Entry::new(SAVE, tl!("Save Preset…").to_string()),
                Entry::new(LOAD, tl!("Load Preset…").to_string()),
                Entry::separator(),
                Entry::new(DELETE, tl!("Delete Current Preset").to_string()).enabled(current.starts_with("user:")),
            ];
            if let Some(picked) = Menu::new(label).opened_by(&button, Trigger::Press).pick(ui, &menu).picked {
                cx.request_action(picked);
            }
            out.response().clone()
        })
        .inner
    })
    .on_set(set_entry)
}

/// `ui.dialog.set` on the list: one of its entries (`default`, `custom`, `shipped:<name>`, `user:<name>`), else a refusal
/// instead of a success that leaves Custom shown.
fn set_entry(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let entry = value.as_str().ok_or_else(|| tl!("The preset must be the text of one of the list's entries.").to_string())?;
    let known = entry == DEFAULT
        || entry == CUSTOM
        || entry.strip_prefix("user:").is_some_and(|name| user_names(fields).iter().any(|n| n == name))
        || entry.strip_prefix("shipped:").is_some_and(|name| duotone::shipped().iter().any(|p| p.name == name));
    if !known {
        return Err(crate::i18n::fmt(tl!("There is no preset \"{entry}\". Use default, custom, user:<name> or shipped:<name>."), &[("entry", entry)]));
    }
    fields.set(key, FieldValue::Text(entry.to_owned()));
    // As a pick in the list: the rows are filled again from the entry.
    fields.remove(APPLIED);
    Ok(())
}

/// On opening: Custom, with the user's presets listed.
pub(crate) fn open_values(app: &PhotocraftApp, fields: &mut DialogFields) {
    fields.set(PRESET, FieldValue::Text(CUSTOM.into()));
    fields.remove(APPLIED);
    fields.remove(BASE);
    fields.remove(PICKED);
    // A count of openings, not the pass number: two openings handled in one pass still differ.
    static OPENINGS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    fields.set(OPENING, FieldValue::Int(OPENINGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    fields.set(LIST, FieldValue::Json(list_of(app)));
}

/// The opening of dialog `id` ([`OPENING`]), if it is open.
fn opening_of(app: &PhotocraftApp, id: DialogId) -> Option<i64> {
    let value = app.framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields().get(OPENING).and_then(|v| serde_json::to_value(v).ok())?;
    value.as_i64()
}

/// The user's preset names, as [`LIST`] holds them.
fn list_of(app: &PhotocraftApp) -> Value {
    json!(app.session.presets().duotone_presets.iter().map(|p| p.name.clone()).collect::<Vec<_>>())
}

/// What an entry compares: the type and each live row's colour and curve (not its name).
fn snapshot(fields: &DialogFields) -> Value {
    let live = rows::live(fields);
    let inks: Vec<Value> = (1..=live)
        .map(|i| {
            let ink = rows::row(fields, i);
            json!([ink.color.map(crate::color_picker_ui::hex), ink.curve])
        })
        .collect();
    json!({"type": fields.text("type").unwrap_or("duotone"), "inks": inks})
}

/// The preset an entry names: Default, a shipped preset or one of the user's.
fn preset_of(app: &PhotocraftApp, entry: &str) -> Option<DuotonePreset> {
    if entry == DEFAULT {
        return Some(duotone::default_preset());
    }
    if let Some(name) = entry.strip_prefix("shipped:") {
        return duotone::shipped().into_iter().find(|p| p.name == name);
    }
    let name = entry.strip_prefix("user:")?;
    app.session.presets().duotone_presets.iter().find(|p| p.name == name).cloned()
}

/// The open Duotone Options dialog, if one is.
fn open_id(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .map(|d| d.id)
        .find(|id| app.framework.dialogs.get_by_id::<HostedParamDialog>(*id).and_then(|d| craft::ui::dialog::StackDialog::key(d)) == Some(COMMAND))
}

fn set_hidden(app: &mut PhotocraftApp, id: DialogId, key: &str, value: FieldValue) {
    if let Some(form) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) {
        form.set_field(key, value);
    }
}

/// Puts `preset` into the rows of dialog `id`: its type, and its inks in rows 1 to its ink count; the other rows
/// empty. The list then shows `entry`. `false` when the dialog is gone or the preset's inks don't read.
fn apply(app: &mut PhotocraftApp, id: DialogId, preset: &DuotonePreset, entry: &str) -> bool {
    let Some(inks) = preset.inks.as_array() else { return false };
    let mut shown: Vec<InkRow> = Vec::new();
    for ink in inks.iter().take(INKS) {
        let Some(color) = ink.get("color").and_then(Value::as_str).and_then(crate::color_picker_ui::parse_hex) else { return false };
        let name = ink.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        let curve = ink.get("curve").and_then(rows::curve_of).filter(|c| c.len() >= 2).unwrap_or_else(rows::straight);
        shown.push(InkRow { color: Some(color), name, curve });
    }
    let Some(form) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return false };
    let mut fields = form.fields().clone();
    fields.set("type", FieldValue::Text(preset.kind.clone()));
    for i in 1..=INKS {
        match shown.get(i - 1) {
            Some(ink) => rows::set_row(&mut fields, i, ink),
            None => rows::clear_row(&mut fields, i),
        }
    }
    form.set_field("type", FieldValue::Text(preset.kind.clone()));
    for key in rows::row_keys() {
        match fields.get(&key) {
            Some(value) => form.set_field(key, value.clone()),
            None => form.clear_field(&key),
        }
    }
    form.set_field(PRESET, FieldValue::Text(entry.to_owned()));
    form.set_field(APPLIED, FieldValue::Text(entry.to_owned()));
    form.set_field(BASE, FieldValue::Json(snapshot(&fields)));
    form.set_field(PICKED, FieldValue::Bool(true));
    true
}

/// Shows `entry` as picked, and takes the rows as they are now for the entry's values: a load calls it before it puts the
/// preset into the rows, and [`apply`] then takes the snapshot again.
fn select(app: &mut PhotocraftApp, id: DialogId, entry: &str) {
    let base = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| snapshot(d.fields()));
    select_with(app, id, entry, base);
}

/// [`select`] with the values the entry stands for: rows that differ from `base` show Custom at the next pass. A save
/// passes what it wrote, so an edit made while the file dialog was open does not stay under the new preset's name.
fn select_with(app: &mut PhotocraftApp, id: DialogId, entry: &str, base: Option<Value>) {
    let list = list_of(app);
    let Some(form) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return };
    let base = base.unwrap_or_else(|| snapshot(form.fields()));
    form.set_field(LIST, FieldValue::Json(list));
    form.set_field(PRESET, FieldValue::Text(entry.to_owned()));
    form.set_field(APPLIED, FieldValue::Text(entry.to_owned()));
    form.set_field(BASE, FieldValue::Json(base));
}

/// Shows Custom; the rows stay as they are.
fn show_custom(app: &mut PhotocraftApp, id: DialogId) {
    set_hidden(app, id, PRESET, FieldValue::Text(CUSTOM.into()));
    set_hidden(app, id, APPLIED, FieldValue::Text(CUSTOM.into()));
}

/// Puts the session's preset names into the open dialog's list: a preset that a command saved, loaded or deleted since the
/// last pass is picked up (also by a `ui.dialog.set` that names it, which is checked against this list).
pub(crate) fn sync_list(app: &mut PhotocraftApp) {
    let Some(id) = open_id(app) else { return };
    let names = list_of(app);
    let stale = app
        .framework
        .dialogs
        .get_by_id::<HostedParamDialog>(id)
        .is_some_and(|d| d.fields().get(LIST).and_then(|v| serde_json::to_value(v).ok()) != Some(names.clone()));
    if stale {
        set_hidden(app, id, LIST, FieldValue::Json(names));
    }
}

/// After a pass or a set: loads a newly picked entry (from the list or `ui.dialog.set`), or shows Custom once the
/// type, a colour or a curve differs from what the shown entry gave.
pub(crate) fn reconcile(app: &mut PhotocraftApp) {
    let Some(id) = open_id(app) else { return };
    sync_list(app);
    let Some(fields) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()) else { return };
    let shown = shown(&fields);
    let applied = fields.text(APPLIED).map(str::to_owned);
    if applied.as_deref() == Some(shown.as_str()) {
        if shown != CUSTOM && fields.get(BASE).and_then(|v| serde_json::to_value(v).ok()) != Some(snapshot(&fields)) {
            show_custom(app, id);
            // The list changed by an edit elsewhere: said aloud, as the focus is not on the list (rule 21).
            announce_entry(app, &tl!("Custom").to_string());
        }
        return;
    }
    if shown == CUSTOM {
        show_custom(app, id);
        // A preset deleted from elsewhere turned the list to Custom: said aloud, as the focus is not on the list.
        if applied.as_deref().is_some_and(|applied| applied != CUSTOM) {
            announce_entry(app, &tl!("Custom").to_string());
        }
        return;
    }
    match preset_of(app, &shown) {
        Some(preset) if apply(app, id, &preset, &shown) => {}
        _ => show_custom(app, id),
    }
}

/// Says which entry the list now shows, for a change that did not come from the list itself.
fn announce_entry(app: &PhotocraftApp, label: &str) {
    let text = crate::i18n::fmt(tl!("Preset: {name}"), &[("name", label)]);
    announce(app.ctx(), text, Politeness::Polite);
}

/// The gear menu's rows, from the footer: Save Preset…, Load Preset… and Delete Current Preset. `false` for another
/// action.
pub(crate) fn action(app: &mut PhotocraftApp, id: DialogId, action: &str) -> bool {
    let r = match action {
        SAVE => save(app, id),
        LOAD => load(app, id),
        DELETE => {
            ask_delete(app, id);
            Ok(Value::Null)
        }
        _ => return false,
    };
    report(app, r);
    true
}

/// A gear row that failed gives a message titled Duotone Options; a file dialog the user cancelled is no failure.
fn report(app: &mut PhotocraftApp, r: Result<Value, String>) {
    if let Err(e) = r
        && e != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::show(app, Alert::new(tl!("Duotone Options"), e));
    }
}

/// What the dialog shows, as `duotone.presets.save` takes it: the type and the live rows' inks.
fn preset_params(app: &PhotocraftApp, id: DialogId) -> Result<Value, String> {
    let fields =
        app.framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()).ok_or_else(|| tl!("Duotone Options closed").to_string())?;
    if let Some(missing) = rows::missing(&fields, &[]) {
        return Err(missing);
    }
    let kind = fields.text("type").unwrap_or("duotone").to_owned();
    let inks: Vec<Value> = (1..=rows::live(&fields)).map(|i| rows::row(&fields, i).param()).collect();
    Ok(json!({"type": kind, "inks": inks}))
}

/// Save Preset…: asks where to write ("Untitled"), gets the preset's bytes from `duotone.presets.save` without
/// recording anything, writes them through the app's writer, and only then adds the preset to the user's list, so a
/// file that can't be written leaves no preset behind. The saved preset is then the one the list shows.
fn save(app: &mut PhotocraftApp, id: DialogId) -> Result<Value, String> {
    let params = preset_params(app, id)?;
    // What the file will hold, as the list compares rows: the rows may change while the file dialog is open.
    let saved = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| snapshot(d.fields()));
    let opening = opening_of(app, id);
    let suggested = format!("{}.{}", tl!("Untitled"), duotone::EXT);
    app.pick_save(&suggested, move |app, path| {
        let shown = opening_of(app, id) == opening && open_id(app) == Some(id);
        let r = write_preset(app, id, params, saved, &path, shown);
        report(app, r.clone());
        r
    })
}

/// Save Preset…'s answer: the preset's bytes at `path`, then the preset in the list. A path picked after Duotone Options
/// closed is still written and listed: the user chose it. The dialog it came from shows and announces it only while that
/// same opening is still open (`shown`).
fn write_preset(app: &mut PhotocraftApp, id: DialogId, params: Value, base: Option<Value>, path: &str, shown: bool) -> Result<Value, String> {
    let name = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().trim().to_string()).filter(|s| !s.is_empty());
    let mut asked = params.clone();
    asked["record"] = json!(false);
    if let Some(name) = &name {
        asked["name"] = json!(name);
    }
    let preview = app.run("duotone.presets.save", asked)?;
    let bytes = preview["data"]
        .as_str()
        .and_then(photocraft_engine::paint::tile::b64_decode)
        .ok_or_else(|| tl!("The preset command returned no bytes.").to_string())?;
    let write = app.services.write.as_mut().ok_or_else(|| tl!("No writer is configured for files.").to_string())?;
    write(path, &bytes)?;
    let mut recorded = params;
    if let Some(name) = preview["name"].as_str() {
        recorded["name"] = json!(name);
    }
    let saved = app.run("duotone.presets.save", recorded)?;
    let name = saved["name"].as_str().unwrap_or_default().to_owned();
    if shown {
        select_with(app, id, &user_entry(&name), base);
        announce_entry(app, &name);
    }
    Ok(json!({"path": path, "name": name}))
}

/// Load Preset…: asks for a `.pcduo` file, runs `duotone.presets.load` for it and puts its values into the rows. A
/// file that is not a duotone preset gives a message and changes neither the rows nor the list. The picker reads no
/// more than a preset can hold: on the desktop a larger file is refused before it is read, with a message that names the
/// file (the web hands over the bytes first and the size is checked then). A file picked after the dialog was closed is
/// dropped without a message, whatever the file is.
fn load(app: &mut PhotocraftApp, id: DialogId) -> Result<Value, String> {
    let opening = opening_of(app, id);
    app.pick_file_bytes_limited(&[duotone::EXT], duotone::MAX_FILE_BYTES, move |app, picked| {
        if opening_of(app, id) != opening {
            return Ok(Value::Null);
        }
        let r = picked.and_then(|(name, bytes)| read_preset(app, id, &name, &bytes));
        report(app, r.clone());
        r
    })
}

/// Load Preset…'s answer: the file's preset in the list and in the rows.
fn read_preset(app: &mut PhotocraftApp, id: DialogId, name: &str, bytes: &[u8]) -> Result<Value, String> {
    // Checked before the command runs: a picker answered after the dialog was closed on purpose leaves no preset in the
    // list, and says nothing.
    if open_id(app) != Some(id) {
        return Ok(Value::Null);
    }
    let mut source = crate::swatches_ui::source(name, bytes);
    // On the web the file comes as `data` and its name is lost: a file that names no preset is named after it.
    if let Some(stem) = std::path::Path::new(name).file_stem().map(|s| s.to_string_lossy().trim().to_string()).filter(|s| !s.is_empty()) {
        source["name"] = json!(stem);
    }
    let loaded = app.run("duotone.presets.load", source)?;
    let preset: DuotonePreset = serde_json::from_value(loaded.clone()).map_err(|e| e.to_string())?;
    let entry = user_entry(&preset.name);
    select(app, id, &entry);
    apply(app, id, &preset, &entry);
    announce_entry(app, &preset.name);
    Ok(loaded)
}

/// The question Delete Current Preset asks, kept as the prompt's tag: the dialog and the preset it names.
pub(crate) struct PendingDelete {
    dialog: DialogId,
    name: String,
}

/// Delete Current Preset: asks first, naming the preset, with Yes (the default) and No.
fn ask_delete(app: &mut PhotocraftApp, id: DialogId) {
    let Some(fields) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()) else { return };
    let Some(name) = shown(&fields).strip_prefix("user:").map(str::to_owned) else { return };
    let prompt = StandardPrompt::custom(crate::i18n::fmt(tl!("Delete the duotone preset \"{name}\"?"), &[("name", &name)]))
        .title(tl!("Duotone Options").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .tag(PendingDelete { dialog: id, name });
    if crate::dialogs::alerts::open_prompt_under(app, prompt, Some(id)).is_err() {
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first, then delete the preset again."));
    }
}

/// The answer of [`ask_delete`]'s question: Yes deletes the preset and the list reads Custom, the rows stay; No
/// changes nothing.
pub(crate) fn answer_delete(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(PendingDelete { dialog, name }) = answer.take_tag::<PendingDelete>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        let r = app.run("duotone.presets.delete", json!({"name": name}));
        if r.is_ok() {
            let list = list_of(app);
            set_hidden(app, dialog, LIST, FieldValue::Json(list));
            show_custom(app, dialog);
            announce_entry(app, &tl!("Custom").to_string());
        }
        report(app, r);
    }
    true
}

#[cfg(test)]
#[path = "duotone_presets_tests.rs"]
mod duotone_presets_tests;
