use std::num::NonZeroIsize;

use craft::behavior::EditEvent;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Outcome as _, Props as _, Show as _};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, NumberUnit, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::runtime::requests::PathKind;
use craft::ui::runtime::windows::WindowHost;
use craft_print::ui::{
    Destination, DriverControls, Duplex, HostedPrint, PrintAnswer, PrintFinish, PrintLayout, PrintMarks, PrintSection, PrintSheet, Printer, Settings, State,
};
use photocraft_engine::paper_preset_cmds::{self, PaperPreset};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

/// The command whose layout the preview and the drag use.
const COMMAND: &str = "file.print";

/// Keys of `file.print` that the print panel's `Settings` carries instead of a section row.
const SETTINGS_KEYS: [&str; 4] = ["printer", "copies", "duplex", "grayscale"];

/// The Paper menu's key of a saved paper preset is this prefix and the preset's name, so a preset never takes a
/// built-in paper's key or `custom`.
const PRESET_PREFIX: &str = "preset:";

/// The dialog's own row with the name Save Paper Preset saves under; it is not a `file.print` parameter.
const PRESET_NAME: &str = "paperPresetName";

/// The saved presets' sizes, `{name: [width, height]}` in points, kept in the dialog's own fields so choosing a preset
/// (by hand or by a script's `ui.dialog.set`) sets the size rows at once. It is not a `file.print` parameter.
const PRESET_SIZES: &str = "paperPresetSizes";

/// The buttons that save the custom paper as a preset (under Preset Name, shown for Custom) and delete the chosen saved
/// preset (under Paper, shown for a saved preset), and the rows that hold them.
const SAVE_PRESET: &str = "savePaperPreset";
const DELETE_PRESET: &str = "deletePaperPreset";
const SAVE_ROW: &str = "savePaperPresetRow";
const DELETE_ROW: &str = "deletePaperPresetRow";

/// The action the Functions section's Bleed... button files.
const BLEED_ACTION: &str = "bleed";

/// The Bleed dialog's key. It runs no command: OK writes `bleed` into the Print dialog.
const BLEED_KEY: &str = "file.print.bleed";

/// The action the Printing Marks section's Edit... button files.
const DESCRIPTION_ACTION: &str = "editDescription";

/// The Edit Description dialog's key. It runs no command of its own: OK runs `file.fileInfo` with the description.
const DESCRIPTION_KEY: &str = "file.print.description";
/// Where the Print dialog keeps the description typed in Edit Description until the dialog is answered, and the id of
/// the document it was typed for. Neither is a `file.print` parameter (`print_params` leaves them out).
const DESCRIPTION_PENDING: &str = "descriptionPending";
const DESCRIPTION_PENDING_DOC: &str = "descriptionPendingDoc";
/// The document Edit... was pressed on, kept while Edit Description is open: its text belongs to that document even if
/// another becomes active meanwhile.
const DESCRIPTION_EDIT_DOC: &str = "descriptionEditDoc";
/// The File Info description Edit Description opened on, kept while it is open and absent when it opened on a staged
/// draft: an OK on exactly that text is no edit, even if File Info's description has changed since.
const DESCRIPTION_EDIT_SHOWN: &str = "descriptionEditShown";
/// 1 when an automation client answered Edit Description with OK: the write at Print or Done then goes through the
/// automation policy for `file.fileInfo`, as that client's own write would, whoever presses Print.
const DESCRIPTION_PENDING_AUTOMATION: &str = "descriptionPendingAutomation";
/// 1 in Edit Description's answer when its Description field was set from outside (the control channel, an action step)
/// rather than typed: a client's edit, whoever then presses OK.
const DESCRIPTION_SET_BY_CLIENT: &str = "descriptionSetByClient";

/// The widest bleed the Bleed dialog takes, in inches (76.20 mm, measured).
const MAX_BLEED_INCHES: f64 = 3.0;

/// Number fields: a remembered whole number (`100`) is still a number field's value.
const NUMERIC_KEYS: [&str; 4] = ["top", "left", "scale", "bleed"];

/// The printed size rows, in inches: shown from the layout, and a typed one sets `scale` (`sync_print_size`). They are
/// not `file.print` parameters.
const PRINT_SIZE_KEYS: [&str; 2] = ["printWidth", "printHeight"];

/// The printers as the print panel lists them: the default printer first, CUPS queue names (which
/// stand in for spaces with `_`) shown with spaces. Which printer is chosen is `State::poll`'s rule.
pub(super) fn printer_list(list: Option<&Value>) -> Vec<Printer> {
    let named: Vec<(String, bool)> = list
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|p| Some((p.get("name")?.as_str()?.to_string(), p.get("default").and_then(Value::as_bool).unwrap_or(false)))).collect())
        .unwrap_or_default();
    default_first(named)
}

/// `(name, is default)` pairs as panel printers, the default ones first and the rest in order.
fn default_first(mut named: Vec<(String, bool)>) -> Vec<Printer> {
    named.sort_by_key(|(_, default)| !*default);
    named.into_iter().map(|(name, default)| Printer::new(name.clone()).label(name.replace('_', " ")).is_default(default)).collect()
}

/// The canonical `PAPERS` name a remembered paper name stands for (`file.print` remembers the name
/// as typed, aliases included); an unknown name stays as it is.
fn paper_key(name: &str) -> String {
    match photocraft_engine::print_cmds::paper_size(name) {
        Some(size) => photocraft_engine::print_cmds::PAPERS.iter().find(|p| (p.1, p.2) == size).map_or_else(|| name.to_string(), |p| p.0.to_string()),
        None => name.to_string(),
    }
}

/// The dialog value of a remembered `file.print` parameter, when it has one.
fn field_value(key: &str, v: &Value) -> Option<FieldValue> {
    match v {
        Value::Null => None,
        Value::Number(n) if NUMERIC_KEYS.contains(&key) => n.as_f64().map(FieldValue::Number),
        _ => serde_json::from_value(v.clone()).ok(),
    }
}

/// The panel settings of the last print's parameters.
fn last_settings(m: &Map<String, Value>) -> Settings {
    let mut settings = Settings::default();
    if let Some(printer) = m.get("printer").and_then(Value::as_str) {
        settings.destination = Destination::Printer(printer.to_string());
    }
    if let Some(copies) = m.get("copies").and_then(Value::as_u64) {
        settings.copies = copies.clamp(1, 999) as u32;
    }
    settings.duplex = match m.get("duplex").and_then(Value::as_str) {
        Some("off") => Some(Duplex::Off),
        Some("longEdge") => Some(Duplex::LongEdge),
        Some("shortEdge") => Some(Duplex::ShortEdge),
        _ => None,
    };
    settings.grayscale = m.get("grayscale").and_then(Value::as_bool).unwrap_or(false);
    settings
}

/// Writes the panel's settings into the `file.print` fields that carry them.
fn write_settings(fields: &mut DialogFields, settings: &Settings) {
    // The image layout lists printers only: Save as PDF is the dialog's own `output` row, not a destination.
    let printer = match &settings.destination {
        Destination::Printer(name) => name.clone(),
        _ => String::new(),
    };
    fields.set("printer", FieldValue::Text(printer));
    fields.set("copies", FieldValue::Int(i64::from(settings.copies)));
    match settings.duplex {
        Some(Duplex::Off) => fields.set("duplex", FieldValue::Text("off".into())),
        Some(Duplex::LongEdge) => fields.set("duplex", FieldValue::Text("longEdge".into())),
        Some(Duplex::ShortEdge) => fields.set("duplex", FieldValue::Text("shortEdge".into())),
        _ => {
            fields.remove("duplex");
        }
    }
    fields.set("grayscale", FieldValue::Bool(settings.grayscale));
}

/// Opens the Print dialog seeded from the last print (also from an earlier session), filling
/// missing fields with defaults. The printer list is asked for by the dialog's first pass
/// (`take`). Returns the dialog's id without submitting a print job.
pub fn open_print(app: &mut PhotocraftApp) -> DialogId {
    let cmyk = document_is_cmyk(app);
    let mut last = photocraft_engine::print_cmds::last_print(&app.session);
    if let Some(last) = &mut last {
        photocraft_engine::print_cmds::fit_color_handling(last, cmyk);
    }
    let mut fields = DialogFields::new();
    let mut state = State::default();
    let mut paper = Value::String("letter".into());
    if let Some(Value::Object(m)) = &last {
        state.settings = last_settings(m);
        if let Some(p) = m.get("paper") {
            paper = p.clone();
        }
        for (k, v) in m {
            if k == "paper" || SETTINGS_KEYS.contains(&k.as_str()) {
                continue;
            }
            if let Some(value) = field_value(k, v) {
                fields.set(k.clone(), value);
            }
        }
    }
    // A custom paper (an array in points) is the `custom` choice with its two sizes; a named paper
    // also seeds the sizes, so choosing Custom starts from the paper that was shown.
    // A remembered size that a saved preset has shows as that preset.
    let presets = app.session.presets().paper_presets.clone();
    let (name, (w, h)) = match &paper {
        Value::Array(_) => {
            let size = print_paper_size(Some(&paper));
            (presets.iter().find(|p| same_size((p.width, p.height), size)).map_or_else(|| "custom".to_string(), preset_key), size)
        }
        Value::String(n) => (paper_key(n), print_paper_size(Some(&paper))),
        _ => ("letter".to_string(), print_paper_size(None)),
    };
    fields.set("paper", FieldValue::Text(name));
    fields.set("paperWidth", FieldValue::Number(w));
    fields.set("paperHeight", FieldValue::Number(h));
    for (k, v) in [
        ("orientation", FieldValue::Text("portrait".into())),
        ("colorHandling", FieldValue::Text("printerManages".into())),
        ("printerProfile", FieldValue::Text(photocraft_engine::print_cmds::DEFAULT_PRINTER_PROFILE.into())),
        ("intent", FieldValue::Text("relative".into())),
        ("bpc", FieldValue::Bool(true)),
        ("center", FieldValue::Bool(true)),
        ("top", FieldValue::Number(0.0)),
        ("left", FieldValue::Number(0.0)),
        ("scale", FieldValue::Number(100.0)),
        ("scaleToFit", FieldValue::Bool(false)),
        ("cornerCropMarks", FieldValue::Bool(false)),
        ("centerCropMarks", FieldValue::Bool(false)),
        ("registrationMarks", FieldValue::Bool(false)),
        ("description", FieldValue::Bool(false)),
        ("labels", FieldValue::Bool(false)),
        ("emulsionDown", FieldValue::Bool(false)),
        ("bleed", FieldValue::Number(0.0)),
        ("output", FieldValue::Text(String::new())),
    ] {
        if !fields.contains(k) {
            fields.set(k, v);
        }
    }
    write_settings(&mut fields, &state.settings);
    sync_preset_size(&mut fields, &presets);
    let sections = sections(&fields, document_profile(app), cmyk, &presets);
    // Properties… opens the printer driver's own settings where craft-print can show them (Windows, #21486).
    let driver = if craft_print::HAS_DRIVER_SETTINGS_DIALOG { DriverControls::Properties } else { DriverControls::None };
    // The size the rows open with is the baseline the first edit is told apart from, so a size set before the first
    // pass (a script's `ui.dialog.set`) sets Scale too.
    let shown = app.session.active().and_then(|state| sync_print_size(&mut fields, &state.doc, None));
    let shown_slot = egui::Id::unique(PRINT_SIZE_SHOWN);
    app.ctx().data_mut(|d| {
        if let Some(shown) = shown {
            d.insert_temp(shown_slot, shown);
        } else {
            d.remove_temp::<(f64, f64)>(shown_slot);
        }
    });
    app.framework.dialogs.open(HostedPrint::new(state, fields, sections).layout(PrintLayout::Panes).driver(driver).json_form(|fields, listing| {
        if fields.text("paper").is_some_and(sized_by_rows) {
            listing.insert("paper".into(), print_params(fields)["paper"].clone());
        }
        listing.remove(PRESET_NAME);
        listing.remove(PRESET_SIZES);
    }))
}

/// Whether the active document is CMYK, which Separations needs.
fn document_is_cmyk(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|state| state.doc.mode == photocraft_doc::ColorMode::Cmyk)
}

/// The Document Profile row's text: a tagged document by its profile's name; an untagged one as "Untagged RGB"
/// (Lab: "Lab Color"), as the status bar names it.
fn document_profile(app: &PhotocraftApp) -> Option<Label> {
    app.session.active().map(|state| Label::from(crate::panels::chrome_ui::profile_name(&state.doc)))
}

/// The Paper menu key of `preset`.
fn preset_key(preset: &PaperPreset) -> String {
    format!("{PRESET_PREFIX}{}", preset.name)
}

/// Whether the paper `key` takes its size from the Paper Width and Height rows: Custom, and a saved preset, whose size
/// the dialog copies into them.
fn sized_by_rows(key: &str) -> bool {
    key == "custom" || key.starts_with(PRESET_PREFIX)
}

/// Two paper sizes in points that are the same paper (a remembered size went through JSON and unit conversions).
fn same_size(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
}

/// Keeps the dialog's copy of the saved presets' sizes (`PRESET_SIZES`) current, and the size rows on the chosen
/// preset's size. A chosen preset saved again under a spelling that reads alike (`Small` as `small`) is the same
/// preset under its new spelling, so it stays chosen.
fn sync_preset_size(fields: &mut DialogFields, presets: &[PaperPreset]) {
    let sizes: Map<String, Value> = presets.iter().map(|p| (p.name.clone(), json!([p.width, p.height]))).collect();
    fields.set(PRESET_SIZES, FieldValue::Json(Value::Object(sizes)));
    let chosen = fields.text("paper").and_then(|key| key.strip_prefix(PRESET_PREFIX)).map(str::to_owned);
    if let Some(chosen) = chosen
        && presets.iter().all(|p| p.name != chosen)
        && let Some(respelled) = presets.iter().find(|p| paper_preset_cmds::same_name(&p.name, &chosen))
    {
        fields.set("paper", FieldValue::Text(format!("{PRESET_PREFIX}{}", respelled.name)));
    }
    choose_preset_size(fields);
}

/// After a command (the dialog's own buttons, a script, an action or an agent) the open Print dialog follows the saved
/// presets at once: its Paper menu lists a new preset and its copy of the sizes has a changed one, so a preset chosen
/// before the next frame is accepted and gets its current size.
pub(crate) fn paper_presets_changed(app: &mut PhotocraftApp) {
    if app.framework.dialogs.get::<HostedPrint>().is_none() {
        return;
    }
    let ctx = app.ctx().clone();
    refresh_paper_rows(app, &ctx);
}

/// The Paper row's change rule: a chosen preset sets the size rows to its size before anything reads them, a listing
/// or Delete Paper Preset included. A preset that is no longer saved leaves its size as Custom.
fn choose_preset_size(fields: &mut DialogFields) {
    let Some(name) = fields.text("paper").and_then(|key| key.strip_prefix(PRESET_PREFIX)).map(str::to_owned) else { return };
    let size = match fields.get(PRESET_SIZES) {
        Some(FieldValue::Json(Value::Object(sizes))) => sizes.get(&name).and_then(|size| Some((size.get(0)?.as_f64()?, size.get(1)?.as_f64()?))),
        _ => None,
    };
    match size {
        Some((width, height)) => {
            fields.set("paperWidth", FieldValue::Number(width));
            fields.set("paperHeight", FieldValue::Number(height));
        }
        None => fields.set("paper", FieldValue::Text("custom".into())),
    }
}

/// Save Paper Preset and Delete Paper Preset, run as their engine commands. Saving names the custom size by the
/// Preset Name row and chooses the new preset; deleting the chosen preset leaves its size chosen as Custom. A refusal
/// shows under the preview.
fn paper_preset_action(app: &mut PhotocraftApp, action: &str) {
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() else { return };
    let fields = dialog.fields().clone();
    let outcome = match action {
        SAVE_PRESET => {
            let name = fields.text(PRESET_NAME).unwrap_or_default().trim().to_string();
            if name.is_empty() {
                Err(tl!("Type a name for the paper preset first.").to_string())
            } else {
                let (w, h) = (fields.number("paperWidth").unwrap_or_default(), fields.number("paperHeight").unwrap_or_default());
                app.run("file.print.paperPresets.save", json!({"name": name, "width": w, "height": h}))
                    .map(|r| Some(format!("{PRESET_PREFIX}{}", r["preset"]["name"].as_str().unwrap_or(&name))))
            }
        }
        DELETE_PRESET => match fields.text("paper").and_then(|key| key.strip_prefix(PRESET_PREFIX)) {
            Some(name) => app.run("file.print.paperPresets.delete", json!({"name": name})).map(|_| Some("custom".to_string())),
            None => Ok(None),
        },
        // Another button of the dialog: nothing to do here.
        _ => return,
    };
    let profile = document_profile(app);
    let cmyk = document_is_cmyk(app);
    let presets = app.session.presets().paper_presets.clone();
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() else { return };
    match outcome {
        Ok(chosen) => {
            if let Some(key) = chosen {
                dialog.fields_mut().set("paper", FieldValue::Text(key));
                dialog.fields_mut().set(PRESET_NAME, FieldValue::Text(String::new()));
                dialog.set_message(None);
            }
        }
        Err(e) => dialog.set_message(Some(Label::from(e))),
    }
    sync_preset_size(dialog.fields_mut(), &presets);
    let sections = sections(dialog.fields(), profile, cmyk, &presets);
    dialog.set_sections(sections);
}

/// Keeps the open dialog's Paper menu and its Delete Paper Preset row in step with the saved presets (another window
/// or an agent can change them). The preset rows show and hide with the chosen paper by themselves.
fn refresh_paper_rows(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let presets = app.session.presets().paper_presets.clone();
    let profile = document_profile(app);
    let cmyk = document_is_cmyk(app);
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() else { return };
    sync_preset_size(dialog.fields_mut(), &presets);
    let slot = egui::Id::unique("print-paper-rows");
    if ctx.data(|d| d.get_temp::<Vec<PaperPreset>>(slot)).as_ref() != Some(&presets) {
        let sections = sections(dialog.fields(), profile, cmyk, &presets);
        dialog.set_sections(sections);
        ctx.data_mut(|d| d.insert_temp(slot, presets));
    }
}

/// Properties…: the printer driver's own settings for this job (paper type, print quality, borderless), shown by
/// `run` (the driver's dialog), owned by the Print window and opened on the settings chosen before.
/// The settings it returns go into `printerSettings`, which `file.print` hands the driver. Cancel or OK with
/// nothing changed keeps the earlier settings. A failure or busy spooler shows under the preview.
pub(super) fn driver_properties(
    app: &mut PhotocraftApp,
    parent: Option<NonZeroIsize>,
    run: impl FnOnce(&mut craft_print::Job, NonZeroIsize) -> Result<bool, craft_print::Error>,
) {
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() else { return };
    let Some(parent) = parent else {
        dialog.set_message(Some(Label::from(tl!("Printer Properties needs an open PhotoCraft window."))));
        return;
    };
    let settings = &dialog.state().settings;
    let chosen = match &settings.destination {
        Destination::Printer(name) if !name.is_empty() => Some(name.clone()),
        _ => None,
    };
    let (copies, collate) = (settings.copies, settings.collate);
    let owner = chosen.clone();
    let earlier = dialog.fields().text("printerSettings").and_then(|hex| craft_print::rgb::DevMode::from_hex(hex).ok());
    let outcome = photocraft_engine::print_cmds::try_with_spooler(|| {
        // No printer chosen prints to the default one: its settings are the ones to show.
        let printer = chosen.or_else(|| craft_print::rgb::default_printer().ok().flatten());
        let driver_settings = printer.clone().zip(earlier).map(|(name, dev_mode)| craft_print::DriverSettings::new(name, dev_mode));
        let mut job = craft_print::Job { printer, copies, collate, driver_settings, ..craft_print::Job::default() };
        let chosen = run(&mut job, parent).map(|changed| changed.then_some(job.driver_settings).flatten());
        // The paper the driver will print on, while the spooler is held for asking the driver.
        chosen.map(|chosen| {
            chosen.map(|settings| {
                let paper = driver_paper(settings.printer(), settings.dev_mode());
                (settings, paper)
            })
        })
    });
    let presets = app.session.presets().paper_presets.clone();
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() else { return };
    match outcome {
        Some(Ok(Some((chosen, paper)))) => {
            dialog.fields_mut().set("printerSettings", FieldValue::Text(chosen.dev_mode().to_hex()));
            // The paper chosen in the driver becomes the layout's, as `file.print` refuses a layout on another paper (#23929).
            if let Some(paper) = paper {
                set_paper(dialog.fields_mut(), paper, &presets);
            }
            if let Some(owner) = owner {
                dialog.fields_mut().set("printer", FieldValue::Text(owner));
            }
            dialog.set_message(None);
        }
        Some(Ok(None)) => dialog.set_message(None),
        Some(Err(e)) => dialog.set_message(Some(Label::from(e.to_string()))),
        None => dialog.set_message(Some(Label::from(photocraft_engine::print_cmds::SPOOLER_BUSY))),
    }
}

/// The portrait paper in points that driver settings print on: read from the settings themselves, or, for a driver's
/// own form they name by its code alone, asked of the driver (Windows only; nothing where printing is turned off).
fn driver_paper(printer: &str, settings: &craft_print::rgb::DevMode) -> Option<(f64, f64)> {
    use photocraft_engine::print_cmds::{printing_disabled, settings_landscape, settings_paper};
    settings_paper(settings).or_else(|| {
        if printing_disabled() {
            return None;
        }
        let (w, h) = craft_print::rgb::page(printer, Some(settings)).ok()?.paper;
        // The driver's page is turned with the settings; the layout's paper is portrait, with its own orientation.
        Some(if settings_landscape(settings) { (h, w) } else { (w, h) })
    })
}

/// Sets the dialog's paper rows to `paper` (portrait points): the named paper of that size, else the saved preset of
/// that size, or Custom at the exact size. A driver rounds its size to a tenth of a millimetre, so a named paper matches within 0.3 pt; a nearby other
/// paper (10 × 15 cm beside 4 × 6 in, up to 6.8 pt apart) stays Custom at the driver's size.
fn set_paper(fields: &mut DialogFields, (w, h): (f64, f64), presets: &[PaperPreset]) {
    let near = |a: f64, b: f64| (a - b).abs() <= 0.3;
    let named = photocraft_engine::print_cmds::PAPERS.iter().find(|p| near(p.1, w) && near(p.2, h));
    // A preset saved as landscape matches only under Orientation: Landscape, which prints either way round as the same
    // page; under Portrait its size would turn the print, so the driver's paper stays Custom.
    let landscape = fields.text("orientation") == Some("landscape");
    let preset =
        presets.iter().find(|p| near(p.width, w) && near(p.height, h)).or_else(|| presets.iter().find(|p| landscape && near(p.width, h) && near(p.height, w)));
    let round = |v: f64| (v * 100.0).round() / 100.0;
    let (name, w, h) = match (named, preset) {
        (Some(p), _) => (p.0.to_string(), p.1, p.2),
        (None, Some(p)) => (preset_key(p), p.width, p.height),
        (None, None) => ("custom".to_string(), round(w), round(h)),
    };
    fields.set("paper", FieldValue::Text(name));
    fields.set("paperWidth", FieldValue::Number(w));
    fields.set("paperHeight", FieldValue::Number(h));
}

/// The dialog's sections under the printer panel, as rows over today's `file.print` keys.
/// Lengths are shown in the unit `file.print` keeps them in: positions in inches, the custom paper
/// in points.
fn sections(fields: &DialogFields, document_profile: Option<Label>, cmyk: bool, presets: &[PaperPreset]) -> Vec<PrintSection> {
    let choice = |options: &[(&str, &'static str)], default: &str| {
        ParamKind::choice(options.iter().map(|(k, l)| ((*k).to_string(), (*l).into())).collect(), Some(default.to_string()))
    };
    let limit = photocraft_engine::print_cmds::MAX_POSITION_INCHES;

    // Photoshop's Printer Profile menu: the built-ins, then every installed printer (output class)
    // profile by its description.
    let mut profiles: Vec<(String, craft::ui::runtime::env::Label)> = vec![
        ("coated-cmyk".into(), tl!("Coated CMYK").into()),
        ("srgb".into(), "sRGB IEC61966-2.1".into()),
        ("adobe-rgb-compat".into(), tl!("Adobe RGB (1998) compatible").into()),
        ("display-p3".into(), tl!("Display P3").into()),
        ("gray-gamma-2.2".into(), tl!("Gray Gamma 2.2").into()),
    ];
    // A separator line before the first installed or remembered profile, after the built-ins (#9851).
    let built_in = profiles.len();
    profiles.extend(
        photocraft_engine::installed_profiles::installed()
            .into_iter()
            .filter(|p| p.is_destination() && p.class == craft::cms::ProfileClass::Output)
            .map(|p| (p.path.clone(), p.description.clone().into())),
    );
    // A remembered profile that is no longer installed still shows, by its file name.
    if let Some(current) = fields.text("printerProfile")
        && !profiles.iter().any(|(k, _)| k == current)
    {
        let stem = std::path::Path::new(current).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        profiles.push((current.to_string(), stem.into()));
    }

    let mut papers: Vec<(String, craft::ui::runtime::env::Label)> =
        photocraft_engine::print_cmds::PAPERS.iter().map(|p| (p.0.to_string(), print_paper_label(p.0).into())).collect();
    // The saved paper presets follow the built-in papers, and Custom ends the menu, each group set off by a line.
    let presets_at = papers.len();
    papers.extend(presets.iter().map(|p| (preset_key(p), Label::from(p.name.clone()))));
    let custom_at = papers.len();
    papers.push(("custom".into(), tl!("Custom").into()));
    let mut paper = Param::new("paper", tl!("Paper"), ParamKind::choice(papers, Some("letter".into()))).separated_at(custom_at).on_change(choose_preset_size);
    if !presets.is_empty() {
        paper = paper.separated_at(presets_at);
    }

    // The rows are shown in the section's Units menu; stored values keep their units (paper in points, position in
    // inches). A typed zero reaches the value, and the engine refuses a paper that small.
    // Points are 1/72 in and picas 12 points, as the reference application's Units menu takes them (#14136).
    let lengths = |per_unit: f64| {
        vec![
            NumberUnit::new("in", UnitKind::Inches, tl!("Inches"), per_unit),
            NumberUnit::new("cm", UnitKind::Centimetres, tl!("Centimeters"), per_unit / 2.54),
            NumberUnit::new("mm", UnitKind::Millimetres, tl!("Millimeters"), per_unit / 25.4),
            NumberUnit::new("pt", UnitKind::Points, tl!("Points"), per_unit / 72.0),
            NumberUnit::new("pica", UnitKind::Picas, tl!("Picas"), per_unit / 6.0),
        ]
    };
    let pt = |key: &str, label: &'static str| {
        Param::number_in_units(key, label, 612.0, 1.0, 2, "units", lengths(72.0))
            .bounds(Some(0.0), Some(14400.0))
            .visible_when("paper", FieldValue::Text("custom".into()))
    };
    let position = |key: &str, label: &'static str| {
        Param::number_in_units(key, label, 0.0, 0.1, 2, "units", lengths(1.0)).bounds(Some(-limit), Some(limit)).enabled_when("center", FieldValue::Bool(false))
    };
    let printer_manages = "printerManages";
    let photocraft_manages = "photocraftManages";
    let separations = "separations";
    let managed = |row: Param| row.visible_when_in("colorHandling", [printer_manages, photocraft_manages, separations]);
    let warning = |key, text: Label| Param::read_only_text(key, text.clone(), text).full_width();
    let has_document = document_profile.is_some();
    let mark = |key: &str, label: &'static str| Param::new(key, label, ParamKind::bool(false));
    // The printed size, kept in inches, follows Scale; Scale to Fit Media decides it.
    let size = |key: &str, label: &'static str| {
        Param::number_in_units(key, label, 1.0, 0.1, 2, "units", lengths(1.0))
            .bounds(Some(0.01 / 2.54), Some(3000.0))
            .enabled_when("scaleToFit", FieldValue::Bool(false))
    };

    vec![
        // Printer Setup holds the paper, under the printer it is printed on.
        PrintSection::new(
            tl!("Paper"),
            vec![
                paper,
                // Only a saved preset can be deleted: the row is not shown for a built-in paper or Custom.
                Param::read_only_text(DELETE_ROW, "", "")
                    .action(DELETE_PRESET, tl!("Delete Paper Preset"))
                    .visible_when_in("paper", presets.iter().map(|p| FieldValue::Text(preset_key(p)))),
                pt("paperWidth", tl!("Paper Width")),
                pt("paperHeight", tl!("Paper Height")),
                Param::new(PRESET_NAME, tl!("Preset Name"), ParamKind::text(""))
                    .hint(tl!("(name to save this paper size as)"))
                    .visible_when("paper", FieldValue::Text("custom".into())),
                Param::read_only_text(SAVE_ROW, "", "").action(SAVE_PRESET, tl!("Save Paper Preset")).visible_when("paper", FieldValue::Text("custom".into())),
            ],
        )
        .in_printer_setup(),
        // Two columns: the size (Scale, Width, Height) beside the position (Top, Left, Center).
        PrintSection::new(
            tl!("Position and Size"),
            vec![
                Param::new("orientation", tl!("Orientation"), choice(&[("portrait", tl!("Portrait")), ("landscape", tl!("Landscape"))], "portrait")),
                // The reference application's order (#14136); Centimeters stays the default.
                Param::new(
                    "units",
                    tl!("Units"),
                    choice(
                        &[("in", tl!("Inches")), ("cm", tl!("Centimeters")), ("mm", tl!("Millimeters")), ("pt", tl!("Points")), ("pica", tl!("Picas"))],
                        "cm",
                    ),
                )
                .beside(),
                Param::new("scale", tl!("Scale (%)"), ParamKind::number(Some(0.01), Some(1500.0), 100.0, 1.0, 2))
                    .enabled_when("scaleToFit", FieldValue::Bool(false)),
                // Shown while Center owns them, so choosing manual placement cannot resize the dialog.
                position("top", tl!("Top")).beside(),
                size("printWidth", tl!("Width")),
                position("left", tl!("Left")).beside(),
                size("printHeight", tl!("Height")),
                Param::new("center", tl!("Center"), ParamKind::bool(true)).beside(),
                Param::new("scaleToFit", tl!("Scale to Fit Media"), ParamKind::bool(false)),
            ],
        ),
        PrintSection::new(
            tl!("Color Management"),
            vec![
                warning("enablePrinterColorManagement", tl!("Remember to enable the printer's color management in the print settings dialog box.").into())
                    .visible_when("colorHandling", printer_manages),
                warning("disablePrinterColorManagement", tl!("Remember to disable the printer's color management in the print settings dialog box.").into())
                    .visible_when_in("colorHandling", [photocraft_manages, separations]),
                managed(Param::read_only_text("documentProfile", tl!("Document Profile"), document_profile.unwrap_or_default()).shown(has_document)),
                Param::new(
                    "colorHandling",
                    tl!("Color Handling"),
                    choice(
                        &[
                            (printer_manages, tl!("Printer Manages Colors")),
                            (photocraft_manages, tl!("PhotoCraft Manages Colors")),
                            (separations, tl!("Separations")),
                            ("noColorManagement", tl!("No Color Management")),
                        ],
                        printer_manages,
                    ),
                )
                .disabled_options((!cmyk).then_some(separations)),
                managed(
                    Param::new("printerProfile", tl!("Printer Profile"), ParamKind::choice(profiles, Some("coated-cmyk".into())))
                        .separated_at(built_in)
                        .enabled_when("colorHandling", photocraft_manages),
                ),
                managed(
                    Param::new(
                        "intent",
                        tl!("Rendering Intent"),
                        choice(
                            &[
                                ("perceptual", tl!("Perceptual")),
                                ("relative", tl!("Relative Colorimetric")),
                                ("saturation", tl!("Saturation")),
                                ("absolute", tl!("Absolute Colorimetric")),
                            ],
                            "relative",
                        ),
                    )
                    .enabled_when("colorHandling", photocraft_manages),
                ),
                // Printer-managed color and separations display an unchecked box without changing the saved BPC.
                Param::custom("printerManagedBpc", Label::Empty, |ui, _, _| {
                    Checkbox::new(Bind::given(false)).label(tl!("Black Point Compensation")).enabled(false).show(ui).response().clone()
                })
                .full_width()
                .disabled()
                .visible_when_in("colorHandling", [printer_manages, separations]),
                Param::new("bpc", tl!("Black Point Compensation"), ParamKind::bool(true)).visible_when("colorHandling", photocraft_manages),
            ],
        )
        .folded(true),
        // Two columns: the crop and registration marks beside the description and the labels.
        PrintSection::new(
            tl!("Printing Marks"),
            vec![
                mark("cornerCropMarks", tl!("Corner Crop Marks")),
                mark("description", tl!("Description")).beside(),
                mark("centerCropMarks", tl!("Center Crop Marks")),
                mark("labels", tl!("Labels")).beside(),
                mark("registrationMarks", tl!("Registration Marks")),
            ],
        )
        .folded(false)
        .button(DESCRIPTION_ACTION, tl!("Edit..."), true),
        PrintSection::new(tl!("Functions"), vec![mark("emulsionDown", tl!("Emulsion Down"))]).folded(false).button(BLEED_ACTION, tl!("Bleed..."), true),
        PrintSection::new(
            tl!("Save as PDF"),
            vec![Param::new("output", tl!("Save as PDF"), ParamKind::text("")).hint(tl!("(print to the printer)")).browse(PathKind::SaveFile)],
        )
        .folded(false),
    ]
}

#[cfg(test)]
#[path = "print_color_section_layout_tests.rs"]
mod print_color_section_layout_tests;

/// The system's printers, as the engine lists them without waiting: the driver list where the
/// driver API answers (Windows), else the spooler's.
fn take_printer_lists(app: &mut PhotocraftApp) -> Vec<Printer> {
    let system = photocraft_engine::print_cmds::printers_without_waiting(&mut app.session);
    match photocraft_engine::print_cmds::rgb_printers_without_waiting(&app.session) {
        Ok(list) => default_first(list.iter().map(|p| (p.name.clone(), p.default)).collect()),
        Err(_) => printer_list(system.get("printers")),
    }
}

/// Answers the dialog's request for a printer list. The list goes through a channel to
/// `HostedPrint::listen`, so `State::poll`'s choice rule picks the printer. While another print holds the spooler the
/// list is the cached one (or empty), and the dialog asks again on its next pass, after a short wait, so the real
/// list arrives once the spooler is free. A cached list without the chosen printer is not sent, so the chosen
/// printer and its driver settings stay, and Print stays unavailable, until a fresh list arrives. A fresh list
/// without the chosen printer replaces it (an empty list leaves no printer chosen), and the driver settings of the
/// replaced printer are dropped. With no printer chosen (the system's default), the driver settings stay.
fn refresh_printers(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let (list, listed) = match photocraft_engine::print_cmds::try_with_spooler(|| take_printer_lists(app)) {
        Some(list) => (list, true),
        None => (take_printer_lists(app), false),
    };
    if let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() {
        let chosen = dialog.json_fields().and_then(|f| f.get("printer").and_then(Value::as_str).map(str::to_owned)).unwrap_or_default();
        let missing = !chosen.is_empty() && !list.iter().any(|p| p.name == chosen);
        let replaces = listed && missing;
        if listed || !missing {
            let (tx, rx) = std::sync::mpsc::channel();
            let _ = tx.send(list);
            if dialog.listen(rx) && replaces {
                dialog.fields_mut().remove("printerSettings");
            }
        }
        if !listed {
            dialog.request_refresh();
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

/// The print dialog's label for a paper: the familiar name and, for the Japanese papers, the
/// customary name with its metric size.
fn print_paper_label(name: &'static str) -> &'static str {
    photocraft_engine::print_cmds::paper_label(name).unwrap_or(name)
}

/// Unrotated paper dimensions in points, for either the current preset or a custom array.
fn print_paper_size(value: Option<&Value>) -> (f64, f64) {
    let default = (612.0, 792.0);
    match value {
        Some(Value::Array(a)) => (a.first().and_then(Value::as_f64).unwrap_or(default.0), a.get(1).and_then(Value::as_f64).unwrap_or(default.1)),
        Some(Value::String(name)) => photocraft_engine::print_cmds::paper_size(name).unwrap_or(default),
        _ => default,
    }
}

/// Save as PDF › Browse…: where to write the PDF. The answer goes to the open print dialog's
/// `output` row when the file dialog replies. Without it the only way to save a PDF was to type a
/// full path (#5328).
fn browse_pdf(app: &mut PhotocraftApp, suggested: &str) {
    let r = app.pick_save(suggested, move |app, path| {
        let dialog = app.framework.dialogs.get_mut::<HostedPrint>().ok_or("the dialog was closed")?;
        dialog.requests_mut().answer_path("output", std::path::PathBuf::from(path));
        Ok(Value::Null)
    });
    if let Err(e) = r
        && e != crate::file_dialog::CANCELLED
    {
        app.ui.status = e;
    }
}

/// Moves the image box to `position`, its top-left corner on the shown paper in paper points,
/// by turning it into the manual Left and Top (inches). Emulsion Down mirrors the shown x; `layout`
/// is the layout the box was drawn from. Center is turned off and the offsets clamp to the
/// engine's safety bound. A position equal to where the box already is, or a nonfinite one,
/// changes nothing and returns false: a click without a drag leaves Center on.
pub(super) fn drag_print_position(f: &mut DialogFields, position: egui::Pos2, layout: &photocraft_engine::print_cmds::PrintLayout) -> bool {
    let (px, py) = (f64::from(position.x), f64::from(position.y));
    if !px.is_finite() || !py.is_finite() {
        return false;
    }
    let (paper_w, paper_h) = layout.paper;
    let (x, y, w, h) = layout.rect;
    let shown_x = if layout.emulsion_down { paper_w - x - w } else { x };
    let shown_y = paper_h - y - h;
    if (px - shown_x).abs() < 0.01 && (py - shown_y).abs() < 0.01 {
        return false;
    }
    let left = (if layout.emulsion_down { paper_w - px - w } else { px }) / 72.0;
    let top = py / 72.0;
    if !left.is_finite() || !top.is_finite() {
        return false;
    }
    let limit = photocraft_engine::print_cmds::MAX_POSITION_INCHES;
    fields_set_position(f, left.clamp(-limit, limit), top.clamp(-limit, limit));
    true
}

fn fields_set_position(f: &mut DialogFields, left: f64, top: f64) {
    f.set("center", FieldValue::Bool(false));
    f.set("left", FieldValue::Number(left));
    f.set("top", FieldValue::Number(top));
}

/// The document's flattened picture at the preview size, mirrored for Emulsion Down (the sheet
/// draws the picture unmirrored in the box). The texture lives in the context's memory under the
/// document's id and revision, and the scratch read-error generation (`crate::scratch_reads`).
fn picture(ctx: &egui::Context, doc: &photocraft_doc::Document, revision: u64, mirror: bool) -> egui::load::SizedTexture {
    let key = egui::Id::unique(("print-thumb", doc.id.0, revision, mirror, crate::scratch_reads::generation()));
    let tex: Option<std::sync::Arc<egui::TextureHandle>> = ctx.data(|d| d.get_temp(key));
    let tex = tex.unwrap_or_else(|| {
        let th = photocraft_compose::thumbnail(doc, 400);
        let (w, h) = (th.width as usize, th.height as usize);
        let mut pixels = th.pixels.clone();
        if mirror {
            for row in pixels.chunks_exact_mut(w * 4) {
                let mut mirrored = Vec::with_capacity(row.len());
                for px in row.as_chunks::<4>().0.iter().rev() {
                    mirrored.extend_from_slice(px);
                }
                row.copy_from_slice(&mirrored);
            }
        }
        let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &pixels);
        let handle = std::sync::Arc::new(ctx.load_texture("print-thumb", image, egui::TextureOptions::LINEAR));
        ctx.data_mut(|d| d.insert_temp(key, handle.clone()));
        handle
    });
    egui::load::SizedTexture::new(tex.id(), egui::vec2(tex.size()[0] as f32, tex.size()[1] as f32))
}

/// The sheet the preview draws from the engine's shared layout, in paper points with the top-left
/// origin; `None` when the fields describe no valid layout.
fn build_sheet(ctx: &egui::Context, doc: &photocraft_doc::Document, revision: u64, fields: &DialogFields) -> Option<PrintSheet> {
    let l = photocraft_engine::print_cmds::layout(doc, &print_params(fields), COMMAND).ok()?;
    let (pw, ph) = l.paper;
    let (x, y, w, h) = l.rect;
    let shown_x = if l.emulsion_down { pw - x - w } else { x };
    let image = egui::Rect::from_min_size(egui::pos2(shown_x as f32, (ph - y - h) as f32), egui::vec2(w as f32, h as f32));
    let fits = x >= 0.0 && y >= 0.0 && x + w <= pw && y + h <= ph;
    let note = if fits { "" } else { "  ·  larger than the paper" };
    // The size in the Units the rows show, as points per unit.
    let (per_unit, unit) = match fields.text("units") {
        Some("cm") => (72.0 / 2.54, "cm"),
        Some("mm") => (72.0 / 25.4, "mm"),
        Some("pt") => (1.0, "pt"),
        Some("pica") => (12.0, "pica"),
        _ => (72.0, "in"),
    };
    let readout = format!("Scale {:.1}%  ·  {:.2} × {:.2} {unit}{note}", l.scale * 100.0, w / per_unit, h / per_unit);
    let mut marks = PrintMarks::default();
    marks.corner_crop = l.marks.corner_crop;
    marks.center_crop = l.marks.center_crop;
    marks.registration = l.marks.registration;
    marks.description = fields.bool("description").unwrap_or(false);
    marks.labels = fields.bool("labels").unwrap_or(false);
    Some(PrintSheet::new(egui::vec2(pw as f32, ph as f32), image, picture(ctx, doc, revision, l.emulsion_down), readout.into()).marks(marks))
}

/// Serves the open Print dialog and files its answer; called once per frame by `file_ui::take`.
///
/// It drains the dialog's request queues (`take_refresh`, `take_moves`, the Browse request), so a
/// second pass in the same frame finds them empty and applies only what its own input raised.
/// The sheet is rebuilt only when the fields' parameters or the document's revision differ from
/// the last sheet's; the open dialog gets it every pass.
pub(super) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    take_bleed(app);
    take_description(app);
    match app.framework.dialogs.take::<HostedPrint>() {
        Some(DialogResult::Ok(answer)) => return finish(app, answer),
        Some(DialogResult::Cancel) => return,
        // `DialogResult` is non-exhaustive; a result this code does not know files nothing.
        Some(_) => return,
        None => {}
    }
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() else { return };
    let refresh = dialog.take_refresh();
    let properties = dialog.take_settings_clicked();
    // Driver settings belong to the printer they were chosen for, the `printer` field (kept in step with the panel
    // here): another printer starts from its own, the same printer chosen again (`ui.dialog.set`) keeps them.
    if let Some(chosen) = dialog.take_printer_chosen() {
        let name = match chosen {
            Destination::Printer(name) => name,
            _ => String::new(),
        };
        if dialog.fields().text("printer") != Some(name.as_str()) {
            dialog.fields_mut().remove("printerSettings");
            dialog.fields_mut().set("printer", FieldValue::Text(name));
        }
    }
    let action = dialog.take_action();
    let bleed = action.as_deref() == Some(BLEED_ACTION);
    let describe = action.as_deref() == Some(DESCRIPTION_ACTION);
    if let Some(action) = action {
        paper_preset_action(app, &action);
    }
    refresh_paper_rows(app, ctx);
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() else { return };
    let moves = dialog.take_moves();
    let browse = dialog.requests_mut().take_path();
    let mut fields = dialog.fields_mut().clone();
    if refresh {
        refresh_printers(app, ctx);
    }
    if bleed {
        open_bleed(app);
    }
    if describe {
        open_description(app);
    }
    if properties {
        let parent = WindowHost::of(ctx).main_window_handle();
        driver_properties(app, parent, |job, parent| craft_print::driver_settings_dialog(job, Some(parent.get())));
    }
    let Some((doc, revision)) = app.session.active().map(|d| (d.doc.clone(), d.revision)) else { return };
    let mut moved = false;
    for event in moves.iter() {
        let position = match event {
            EditEvent::Update { value, .. } => *value,
            EditEvent::Commit { after, .. } => *after,
            _ => continue,
        };
        if let Ok(l) = photocraft_engine::print_cmds::layout(&doc, &print_params(&fields), COMMAND) {
            moved |= drag_print_position(&mut fields, position, &l);
        }
    }
    let shown_slot = egui::Id::unique(PRINT_SIZE_SHOWN);
    let shown = ctx.data(|d| d.get_temp::<(f64, f64)>(shown_slot));
    let resized = sync_print_size(&mut fields, &doc, shown);
    if let Some(now) = resized {
        ctx.data_mut(|d| d.insert_temp(shown_slot, now));
    }
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() else { return };
    let mut changed: Vec<&str> = Vec::new();
    if moved {
        changed.extend(["center", "left", "top"]);
    }
    if resized.is_some() {
        changed.extend(["scale", "printWidth", "printHeight"]);
    }
    for key in changed {
        if let Some(v) = fields.get(key)
            && dialog.fields().get(key) != Some(v)
        {
            dialog.fields_mut().set(key, v.clone());
        }
    }
    // The last sheet built, with the parameters and revision it was built from. Every pass hands the open dialog the
    // sheet: a dialog opened again over the same settings starts without one and shows nothing until it has it.
    // The readout follows Units, which is no print parameter.
    let key = format!("{}|{}|{}|{revision}", print_params(&fields), fields.text("units").unwrap_or_default(), doc.id.0);
    let slot = egui::Id::unique("print-sheet");
    let cached = ctx.data(|d| d.get_temp::<(String, PrintSheet)>(slot)).filter(|(built, _)| *built == key).map(|(_, sheet)| sheet);
    let sheet = cached.or_else(|| {
        let sheet = build_sheet(ctx, &doc, revision, &fields)?;
        ctx.data_mut(|d| d.insert_temp(slot, (key, sheet.clone())));
        Some(sheet)
    });
    if let Some(sheet) = sheet {
        dialog.set_sheet(sheet);
    }
    if browse.is_some() {
        let current = fields.text("output").unwrap_or_default().to_string();
        let suggested = if current.is_empty() { std::path::Path::new(&doc.name).with_extension("pdf").to_string_lossy().into_owned() } else { current };
        browse_pdf(app, &suggested);
    }
}

/// The Bleed dialog over the Print dialog: a Width field in Inches, Millimeters or Points (Millimeters first shown), its
/// value kept in inches. Its own type, so its answer comes to Print (`take_bleed`) and not to the command forms' runner.
struct BleedDialog(HostedParamDialog);

impl StackDialog for BleedDialog {
    type Result = ParamResult;

    fn id(&self) -> DialogId {
        StackDialog::id(&self.0)
    }

    fn show(&mut self, ui: &mut egui::Ui, stack: &DialogStack) -> Option<DialogResult<ParamResult>> {
        StackDialog::show(&mut self.0, ui, stack)
    }

    fn key(&self) -> Option<&str> {
        StackDialog::key(&self.0)
    }

    fn confirm(&mut self, ctx: &egui::Context) -> Option<ParamResult> {
        StackDialog::confirm(&mut self.0, ctx)
    }

    fn json_fields(&self) -> Option<Value> {
        StackDialog::json_fields(&self.0)
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        StackDialog::set_json_field(&mut self.0, ctx, field, value)
    }

    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, Value)]) -> Result<(), String> {
        StackDialog::set_json_fields(&mut self.0, ctx, fields)
    }

    fn cancelled(&mut self, ctx: &egui::Context) {
        StackDialog::cancelled(&mut self.0, ctx);
    }
}

/// Bleed...: opens the Bleed dialog on the Print dialog's bleed.
fn open_bleed(app: &mut PhotocraftApp) -> Option<DialogId> {
    let bleed = app.framework.dialogs.get::<HostedPrint>()?.fields().number("bleed").unwrap_or(0.0);
    let units = vec![
        NumberUnit::new("in", UnitKind::Inches, tl!("Inches"), 1.0),
        NumberUnit::new("mm", UnitKind::Millimetres, tl!("Millimeters"), 1.0 / 25.4),
        NumberUnit::new("pt", UnitKind::Points, tl!("Points"), 1.0 / 72.0),
    ];
    let width = Param::number_with_units("width", tl!("Width"), 0.0, 0.01, 2, units).bounds(Some(0.0), Some(MAX_BLEED_INCHES)).default_unit("mm");
    let rows = vec![width];
    let dialog = HostedParamDialog::new(app.ctx(), BLEED_KEY, DialogFields::from_pairs([("width", bleed)]), move |fields| {
        ParamDialog::new(BLEED_KEY, tl!("Bleed"), rows.clone()).values(Bind::bound(fields))
    });
    Some(app.framework.dialogs.open(BleedDialog(dialog)))
}

/// Answers the Bleed dialog: a clamped value shows its range alert, OK sets the Print dialog's `bleed` (inches) unless
/// the engine refuses the layout it gives, Cancel keeps it.
fn take_bleed(app: &mut PhotocraftApp) {
    if let Some(alert) = app.framework.dialogs.get_mut::<BleedDialog>().and_then(|dialog| dialog.0.take_range_alert()) {
        crate::dialogs::alerts::show(app, alert);
    }
    let Some(DialogResult::Ok(result)) = app.framework.dialogs.take::<BleedDialog>() else { return };
    let Some(width) = result.fields.number("width") else { return };
    let Some(print) = app.framework.dialogs.get::<HostedPrint>() else { return };
    let mut fields = print.fields().clone();
    fields.set("bleed", FieldValue::Number(width.clamp(0.0, MAX_BLEED_INCHES)));
    // A bleed that leaves no image inside the trim is the engine's to refuse: the alert names the widest one it takes,
    // in the unit the Bleed dialog shows, and the bleed stays.
    let refused = app.session.active().and_then(|state| photocraft_engine::print_cmds::layout(&state.doc, &print_params(&fields), COMMAND).err());
    match refused {
        Some(_) => {
            let (factor, unit) = bleed_unit(result.fields.text("width.unit"));
            let widest = app.session.active().and_then(|state| widest_bleed(&state.doc, &fields, factor));
            crate::dialogs::alerts::alert(app, bleed_refusal(widest, &unit));
        }
        None => {
            if let (Some(print), Some(bleed)) = (app.framework.dialogs.get_mut::<HostedPrint>(), fields.get("bleed")) {
                print.fields_mut().set("bleed", bleed.clone());
            }
        }
    }
}

/// The Bleed dialog's units as (id, base per shown unit, name): the dialog stores `shown * factor` inches.
fn bleed_unit(unit: Option<&str>) -> (f64, String) {
    match unit {
        Some("in") => (1.0, tl!("in").to_string()),
        Some("pt") => (1.0 / 72.0, tl!("pt").to_string()),
        _ => (1.0 / 25.4, tl!("mm").to_string()),
    }
}

/// The widest bleed `fields` lays out with, as a width of two decimals in a unit that is `factor` inches. It starts
/// from the engine's limit (a bleed under half the printed image's shorter side) and steps down one displayed
/// increment while the engine's own layout refuses the width as the dialog stores it, so typing the result is taken.
/// `None` when the layout fails without any bleed, so the bleed is not what it refuses.
fn widest_bleed(doc: &photocraft_doc::Document, fields: &DialogFields, factor: f64) -> Option<f64> {
    let mut fields = fields.clone();
    let mut fits = |hundredths: f64| {
        fields.set("bleed", FieldValue::Number(hundredths / 100.0 * factor));
        photocraft_engine::print_cmds::layout(doc, &print_params(&fields), COMMAND)
    };
    let layout = fits(0.0).ok()?;
    let half_side = layout.rect.2.min(layout.rect.3) / 72.0 / 2.0;
    let mut hundredths = ((half_side / factor * 100.0).ceil() - 1.0).max(0.0);
    while hundredths > 0.0 && fits(hundredths).is_err() {
        hundredths -= 1.0;
    }
    Some(hundredths / 100.0)
}

/// The alert for a bleed the engine refuses, in the Bleed dialog's own unit (`unit`, its Width's unit id: Millimeters
/// when it names none) and not the engine's inches. The limit is the widest width of two decimals the engine takes, and a print that takes none says to enter 0.
fn bleed_refusal(widest: Option<f64>, unit: &str) -> String {
    let Some(widest) = widest else { return tl!("This bleed does not fit the print layout.").to_string() };
    // Not even the narrowest width fits: zero is the one the engine takes, and "0.00 or less" would read as a width
    // to type.
    if widest <= 0.0 {
        return crate::i18n::fmt(tl!("Any bleed leaves no image inside the trim at this print size. Enter 0 {unit} for no bleed."), &[("unit", unit)]);
    }
    crate::i18n::fmt(
        tl!("A bleed this wide leaves no image inside the trim. Use a width of {limit} {unit} or less."),
        &[("limit", &format!("{widest:.2}")), ("unit", unit)],
    )
}

#[cfg(test)]
#[path = "../../../tests/it/print_bleed_button.rs"]
mod print_bleed_button;

/// The Edit Description dialog over the Print dialog: one multi-line Description field holding the document's File
/// Info description. Its own type, so its answer comes to Print (`take_description`) and not to the command forms' runner.
///
/// A set of the Description field that does not come from typing (the control channel, an action step) is an automation
/// client's edit: its answer carries [`DESCRIPTION_SET_BY_CLIENT`], and the text keeps that authority whoever presses OK.
struct DescriptionDialog(HostedParamDialog, bool);

impl DescriptionDialog {
    /// `result` with the mark of a client's edit when the field was set from outside.
    fn marked(&self, mut result: ParamResult) -> ParamResult {
        if self.1 {
            result.fields.set(DESCRIPTION_SET_BY_CLIENT, FieldValue::Number(1.0));
        }
        result
    }
}

impl StackDialog for DescriptionDialog {
    type Result = ParamResult;

    fn id(&self) -> DialogId {
        StackDialog::id(&self.0)
    }

    fn show(&mut self, ui: &mut egui::Ui, stack: &DialogStack) -> Option<DialogResult<ParamResult>> {
        match StackDialog::show(&mut self.0, ui, stack) {
            Some(DialogResult::Ok(result)) => Some(DialogResult::Ok(self.marked(result))),
            other => other,
        }
    }

    fn key(&self) -> Option<&str> {
        StackDialog::key(&self.0)
    }

    fn confirm(&mut self, ctx: &egui::Context) -> Option<ParamResult> {
        StackDialog::confirm(&mut self.0, ctx).map(|result| self.marked(result))
    }

    fn json_fields(&self) -> Option<Value> {
        StackDialog::json_fields(&self.0)
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let set = StackDialog::set_json_field(&mut self.0, ctx, field, value);
        self.1 |= set.is_ok() && field == "description";
        set
    }

    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, Value)]) -> Result<(), String> {
        let set = StackDialog::set_json_fields(&mut self.0, ctx, fields);
        self.1 |= set.is_ok() && fields.iter().any(|(field, _)| field == "description");
        set
    }

    fn cancelled(&mut self, ctx: &egui::Context) {
        StackDialog::cancelled(&mut self.0, ctx);
    }
}

/// The File Info description of the open document `doc`, empty when it has none or the document is gone.
fn description_of(app: &PhotocraftApp, doc: photocraft_doc::DocId) -> String {
    app.session
        .tracked(doc)
        .and_then(|state| photocraft_engine::file_cmds::read_file_info(state.doc.metadata.xmp.as_deref())["description"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The active document's File Info description, empty when it has none.
fn document_description(app: &PhotocraftApp) -> String {
    app.session.active().map(|state| description_of(app, state.doc.id)).unwrap_or_default()
}

/// Edit...: opens the Edit Description dialog on the document's File Info description.
fn open_description(app: &mut PhotocraftApp) -> Option<DialogId> {
    let doc = app.session.active()?.doc.id.0;
    if let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() {
        dialog.fields_mut().set(DESCRIPTION_EDIT_DOC, FieldValue::Number(doc as f64));
    }
    let staged = pending_description(app);
    let description = staged.clone().unwrap_or_else(|| document_description(app));
    if let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() {
        if staged.is_some() {
            dialog.fields_mut().remove(DESCRIPTION_EDIT_SHOWN);
        } else {
            dialog.fields_mut().set(DESCRIPTION_EDIT_SHOWN, FieldValue::Text(description.clone()));
        }
    }
    let rows = vec![Param::new("description", tl!("Description"), ParamKind::text("")).multiline(5)];
    let dialog = HostedParamDialog::new(app.ctx(), DESCRIPTION_KEY, DialogFields::from_pairs([("description", description)]), move |fields| {
        ParamDialog::new(DESCRIPTION_KEY, tl!("Edit Description"), rows.clone()).values(Bind::bound(fields))
    });
    Some(app.framework.dialogs.open(DescriptionDialog(dialog, false)))
}

/// The text typed in Edit Description for the active document and not yet written, while the Print dialog is open.
fn pending_description(app: &PhotocraftApp) -> Option<String> {
    let doc = app.session.active()?.doc.id.0;
    let dialog = app.framework.dialogs.get::<HostedPrint>()?;
    let fields = dialog.fields();
    (fields.number(DESCRIPTION_PENDING_DOC) == Some(doc as f64)).then(|| fields.text(DESCRIPTION_PENDING).map(str::to_owned)).flatten()
}

/// Answers the Edit Description dialog: OK keeps the text in the Print dialog, which writes it to the document's File
/// Info through `file.fileInfo` (one undoable change, as File Info makes) when it is answered with Print or Done;
/// cancelling the Print dialog leaves the description as it was (#26039). Cancel here changes nothing. Text that
/// differs from the stored description only by surrounding whitespace is no change: File Info trims what it stores.
fn take_description(app: &mut PhotocraftApp) {
    let Some(DialogResult::Ok(result)) = app.framework.dialogs.take::<DescriptionDialog>() else { return };
    let text = result.fields.text("description").unwrap_or_default().to_string();
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() else { return };
    let Some(doc) = dialog.fields().number(DESCRIPTION_EDIT_DOC).map(|doc| doc as u64) else { return };
    // The text the editor opened on, handed back as it was, is no edit even when File Info's description moved on while
    // it was open: staging it would overwrite that newer description at Print or Done. Surrounding whitespace is no edit
    // either (File Info trims what it stores), so the two are compared trimmed.
    let shown = dialog.fields().text(DESCRIPTION_EDIT_SHOWN).map(str::to_owned);
    dialog.fields_mut().remove(DESCRIPTION_EDIT_SHOWN);
    if shown.as_deref().is_some_and(|shown| shown.trim() == text.trim()) {
        return;
    }
    let unchanged = text.trim() == description_of(app, photocraft_doc::DocId(doc));
    // The text is an automation client's when OK came from one, or when the client set the field and a person pressed OK.
    let automated = app.automation_input || result.fields.number(DESCRIPTION_SET_BY_CLIENT) == Some(1.0);
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedPrint>() else { return };
    let fields = dialog.fields_mut();
    // An OK on the staged text as it stands is no new edit: the draft keeps the authority it was confirmed under.
    let same_draft =
        fields.number(DESCRIPTION_PENDING_DOC) == Some(doc as f64) && fields.text(DESCRIPTION_PENDING).is_some_and(|staged| staged.trim() == text.trim());
    let automated = automated || (same_draft && fields.number(DESCRIPTION_PENDING_AUTOMATION) == Some(1.0));
    if unchanged {
        // Only the draft of this document: an untouched OK on another one leaves a draft staged for the first.
        if fields.number(DESCRIPTION_PENDING_DOC) == Some(doc as f64) {
            fields.remove(DESCRIPTION_PENDING);
            fields.remove(DESCRIPTION_PENDING_DOC);
            fields.remove(DESCRIPTION_PENDING_AUTOMATION);
        }
    } else {
        fields.set(DESCRIPTION_PENDING, FieldValue::Text(text));
        fields.set(DESCRIPTION_PENDING_DOC, FieldValue::Number(doc as f64));
        fields.set(DESCRIPTION_PENDING_AUTOMATION, FieldValue::Number(f64::from(u8::from(automated))));
    }
}

/// Writes the description typed in Edit Description when the Print dialog is answered with Print or Done, to the
/// document it was typed for; the print then carries it. False when the text could not be written (the notice says why):
/// another document is active, the document closed, the command failed, or an automation client's text is not allowed
/// to edit File Info. A Print is not sent then, so no job goes out without the confirmed text.
fn write_pending_description(app: &mut PhotocraftApp, fields: &DialogFields) -> bool {
    let (Some(text), Some(doc)) = (fields.text(DESCRIPTION_PENDING), fields.number(DESCRIPTION_PENDING_DOC)) else { return true };
    let id = photocraft_doc::DocId(doc as u64);
    if app.session.active().map(|state| state.doc.id) != Some(id) {
        let notice = if app.session.tracked(id).is_some() {
            tl!("The description was typed for another document, so it was not written and nothing was printed.").to_string()
        } else {
            tl!("The description was typed for a document that is closed, so it was not written and nothing was printed.").to_string()
        };
        crate::notices::error(app, notice);
        return false;
    }
    if text.trim() == description_of(app, id) {
        return true;
    }
    // The text keeps the authority of whoever confirmed it: the command-time policy checks the current input, which at
    // Print or Done is the local user's.
    let automated = fields.number(DESCRIPTION_PENDING_AUTOMATION) == Some(1.0);
    let outer = app.automation_input;
    app.automation_input = outer || automated;
    let written = app.run_command("file.fileInfo", json!({ "description": text }));
    app.automation_input = outer;
    match written {
        Ok(_) => true,
        Err(error) => {
            crate::notices::error(app, error);
            false
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/it/print_description_edit.rs"]
mod print_description_edit;

/// Files the dialog's answer: Print runs `file.print`, Done keeps the settings without printing.
/// The panel's printer, copies, two-sided mode and grayscale go into the parameters.
fn finish(app: &mut PhotocraftApp, answer: PrintAnswer) {
    let mut fields = answer.fields;
    write_settings(&mut fields, &answer.settings);
    sync_preset_size(&mut fields, &app.session.presets().paper_presets);
    // A Print an automation client answers is judged as `file.print` before the staged description is written: the
    // generic precheck of a confirmed dialog covers the command forms, not this one, and a refused print must not leave
    // a File Info change behind.
    if answer.finish == PrintFinish::Print
        && app.automation_input
        && let Some(authorize) = app.services.automation_command.as_ref()
        && let Err(error) = authorize(COMMAND, &print_params(&fields))
    {
        crate::notices::error(app, error.to_string());
        return;
    }
    let written = write_pending_description(app, &fields);
    match answer.finish {
        PrintFinish::Print if !written => {}
        PrintFinish::Print => {
            if let Err(e) = print_confirm(app, &fields) {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
        PrintFinish::Done | _ => photocraft_engine::print_cmds::remember_print(&mut app.session, &print_params(&fields)),
    }
}

/// Where `take` keeps the printed size it last showed, in inches, so a typed Width or Height tells itself apart from a
/// size that followed Scale.
const PRINT_SIZE_SHOWN: &str = "print-size-shown";

/// Keeps Width and Height (`PRINT_SIZE_KEYS`, inches) and Scale linked. `shown` is the size the rows showed last: a row
/// that differs from it was typed, and Scale is set so the printed size has that width or height, the other side
/// following. The rows then show the printed size: `doc` at Scale, or the engine's fitted size under Scale to Fit
/// Media. Returns the size now shown, or `None` under Scale to Fit Media when the fields describe no layout.
fn sync_print_size(fields: &mut DialogFields, doc: &photocraft_doc::Document, shown: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let lays_out = |fields: &DialogFields| photocraft_engine::print_cmds::layout(doc, &print_params(fields), COMMAND);
    if fields.bool("scaleToFit") == Some(true) {
        let l = lays_out(fields).ok()?;
        let (width, height) = (l.rect.2 / 72.0, l.rect.3 / 72.0);
        fields.set("printWidth", FieldValue::Number(width));
        fields.set("printHeight", FieldValue::Number(height));
        return Some((width, height));
    }
    // The printed size at 100 %, as the engine lays it out: the document at its resolution.
    let dpi = f64::from(doc.resolution_dpi.max(1.0));
    let (natural_width, natural_height) = (f64::from(doc.size.width) / dpi, f64::from(doc.size.height) / dpi);
    let typed = |key: &str, last: f64| fields.number(key).filter(|value| (value - last).abs() > 1e-9);
    if let Some((last_width, last_height)) = shown {
        let factor = typed("printWidth", last_width).map(|w| w / natural_width).or_else(|| typed("printHeight", last_height).map(|h| h / natural_height));
        if let Some(factor) = factor.filter(|f| f.is_finite() && *f > 0.0) {
            let worked = lays_out(fields).is_ok();
            let before = fields.get("scale").cloned();
            fields.set("scale", FieldValue::Number((factor * 100.0).clamp(0.01, 1500.0)));
            // A typed size that breaks a layout that worked (crop marks with a bleed wider than the printed image) is
            // refused: Scale goes back. One that mends a failing layout, or leaves it failing for another reason, stays.
            if worked
                && lays_out(fields).is_err()
                && let Some(before) = before
            {
                fields.set("scale", before);
            }
        }
    }
    // The rows always show the size Scale prints at, so they never claim a size `file.print` would not use.
    let scale = fields.number("scale").filter(|s| *s > 0.0).unwrap_or(100.0) / 100.0;
    let (width, height) = (natural_width * scale, natural_height * scale);
    fields.set("printWidth", FieldValue::Number(width));
    fields.set("printHeight", FieldValue::Number(height));
    Some((width, height))
}

/// `file.print`'s params from the dialog's fields: a custom paper or a saved preset goes back to `[w, h]` in points,
/// a built-in paper stays a name; the size rows, the printed size rows and the preset name row are not parameters.
pub(super) fn print_params(f: &DialogFields) -> Value {
    let mut p = Map::new();
    for (k, v) in f.iter() {
        if matches!(
            k,
            "paperWidth"
                | "paperHeight"
                | PRESET_NAME
                | PRESET_SIZES
                | DESCRIPTION_PENDING
                | DESCRIPTION_PENDING_DOC
                | DESCRIPTION_PENDING_AUTOMATION
                | DESCRIPTION_EDIT_DOC
                | DESCRIPTION_EDIT_SHOWN
        ) || PRINT_SIZE_KEYS.contains(&k)
        {
            continue;
        }
        if let Ok(v) = serde_json::to_value(v) {
            p.insert(k.to_string(), v);
        }
    }
    // The ruler unit is the dialog's own display setting; `file.print` takes no `units`.
    p.remove("units");
    // The driver's printable area belongs to a print to the printer, not to a file or a dry run.
    if f.text("output").is_some_and(|output| !output.is_empty()) || f.bool("dryRun") == Some(true) {
        p.remove("printable");
    }
    // A saved preset prints as its size, so a recorded print does not depend on the preset.
    if f.text("paper").is_some_and(sized_by_rows) {
        let (default_w, default_h) = print_paper_size(None);
        p.insert("paper".into(), json!([f.number("paperWidth").unwrap_or(default_w), f.number("paperHeight").unwrap_or(default_h)]));
    }
    Value::Object(p)
}

/// The label's text with Labels on: the title of the document being printed (the active one), as its tab shows it at
/// its view's zoom (#14142), but without "[scaled]" (#27921). `None` with Labels off or without a view; `file.print`
/// then names the document itself.
pub(super) fn label_title(app: &PhotocraftApp, labels: bool) -> Option<String> {
    let i = app.session.active_index().filter(|_| labels)?;
    let view = app.ui.views.get(i)?;
    Some(crate::canvas::tabs::unscaled_title_at(app, i, view.zoom * 100.0))
}

/// Submits the dialog parameters to `file.print`, propagating command errors unchanged.
/// Updates the status for completed results only; pending jobs report completion later.
pub(super) fn print_confirm(app: &mut PhotocraftApp, f: &DialogFields) -> Result<Value, String> {
    let mut params = print_params(f);
    if let Some(title) = label_title(app, f.bool("labels") == Some(true)) {
        params["labelText"] = json!(title);
    }
    let r = app.run("file.print", params)?;
    if r["pending"] != json!(true) {
        print_status(app, &r);
    }
    Ok(r)
}

pub(crate) fn print_status(app: &mut PhotocraftApp, r: &Value) {
    app.ui.status = if let Some(printer) = r["spooler"]["printer"].as_str() {
        crate::i18n::fmt(tl!("Sent to {printer}"), &[("printer", printer)])
    } else if r["sent"] == json!(true) {
        let template = "Sent to the printer ({spooler})";
        crate::i18n::fmt(tl!(template), &[("spooler", r["spooler"].as_str().unwrap_or(""))])
    } else {
        let template = "Printed to {path}";
        crate::i18n::fmt(tl!(template), &[("path", r["pdf"].as_str().unwrap_or(""))])
    };
    app.ui.status_error = false;
}

#[cfg(test)]
mod scratch_tests {
    /// A tile that fails to read and recovers keeps the document's revision; the preview picture still draws again,
    /// so it does not keep the zeros it read during the error.
    #[test]
    fn the_preview_picture_draws_again_after_a_scratch_read_error_transition() {
        use photocraft_doc::{ColorMode, Document, SampleType};
        let ctx = egui::Context::default();
        let doc = Document::new("Print", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
        let first = super::picture(&ctx, &doc, 3, false).id;
        assert_eq!(super::picture(&ctx, &doc, 3, false).id, first, "the same revision keeps its picture");
        crate::scratch_reads::tests::simulate_read_error_transition();
        assert_ne!(super::picture(&ctx, &doc, 3, false).id, first, "the picture draws again after the transition");
    }
}
