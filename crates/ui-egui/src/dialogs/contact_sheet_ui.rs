//! File › Automate › Contact Sheet II…, laid out like the reference application's dialog (#13683):
//! the sections Source Images, Document, Thumbnails and Use Filename as Caption, top to bottom.
//!
//! The rows are the command's params, so OK, `ui.dialog.set` and `ui.dialog.confirm` work as for every form. Three
//! of them are kept in the shape the dialog shows and turned into the command's at OK ([`command_params`]): the
//! resolution's unit (the command takes pixels/inch), Bit Depth (`"8"` or `"16"`) and Place (`"across"` or `"down"`).
//! Load…, Save… and Reset… in the footer read and write the values as a settings file and restore the defaults
//! (#13698). Use picks the source (#13686, [`sources`]): a folder, a list of files and open documents, or every open
//! document.

use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::patterns::form_dialogs::{CustomContext, DialogFields, FieldValue, HostedParamDialog, NumberUnit, Param, ParamKind, ParamResult};
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::runtime::requests::PathKind;
use craft::ui::sections::{DialogRole, FooterButton};
use photocraft_engine::prefs::Unit;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

pub(crate) const COMMAND: &str = "file.automate.contactSheetII";

/// The reference application's alert for OK while no image folder is chosen (#13692).
pub(crate) const NO_FOLDER_ALERT: &str = "Select an Image Folder";

const UNITS: [(&str, &str); 3] = [("inches", "inches"), ("cm", "cm"), ("pixels", "pixels")];
const MODES: [(&str, &str); 4] = [("gray", "Grayscale"), ("rgb", "RGB Color"), ("cmyk", "CMYK Color"), ("lab", "Lab Color")];
const DEPTHS: [(&str, &str); 2] = [("8", "8-bit"), ("16", "16-bit")];
const PLACES: [(&str, &str); 2] = [("across", "across first"), ("down", "down first")];

/// Choice options whose labels are `tl!` literals here.
fn opts(list: &[(&'static str, &'static str)]) -> Vec<(String, Label)> {
    list.iter().map(|(id, label)| ((*id).to_owned(), Label::from(tl!(label)))).collect()
}

/// The values the dialog's own memory leaves out, its folder and caption font, kept in the preferences' dialogs map
/// after an OK whose run succeeded (#13695). The dialog remembers its other values itself.
const KEPT_TEXT: [&str; 2] = ["input", "font"];

/// The rows of the dialog. They open with the values of the last OK (#13695); a fresh dialog has no folder chosen
/// (#13692): not the working folder, nor that of the document in front.
pub(crate) fn rows(app: &PhotocraftApp) -> Vec<Param> {
    let rows = build_for(&app.session.prefs().dialogs.get(COMMAND).cloned().unwrap_or_default(), &sources::open_documents(app));
    // The caption size row is the dialog's own, which the form's memory leaves out: it opens with the last OK's.
    let Some(size) = app.ctx().data(|data| data.get_temp::<f64>(last_font_size_id())) else { return rows };
    rows.into_iter().map(|row| if row.key == "fontSize" { row.opens_with(FieldValue::Number(size)) } else { row }).collect()
}

/// The rows over the folder and font `saved` keeps (`Null`: the defaults). The defaults are the reference ones (#13685):
/// 8 x 10 in at 300 ppi, shown in cm and pixels/cm, flattened.
fn build(saved: &Value) -> Vec<Param> {
    build_for(saved, &[])
}

/// [`build`] over the open documents `open`: with one, Use offers Open Documents (#13686).
fn build_for(saved: &Value, open: &[sources::OpenDocument]) -> Vec<Param> {
    let kept = |key: &str, default: &str| saved.get(key).and_then(Value::as_str).unwrap_or(default).to_owned();
    let font = kept("font", photocraft_text::fonts::DEFAULT_FAMILY);
    let resolution = vec![
        NumberUnit::new("in", UnitKind::PixelsPerInch, tl!("pixels/inch"), 1.0),
        NumberUnit::new("cm", UnitKind::PixelsPerCentimetre, tl!("pixels/cm"), 2.54),
    ];
    vec![
        Param::section(tl!("Source Images")),
        sources::use_row(!open.is_empty()),
        Param::new("input", tl!("Input"), ParamKind::text(kept("input", "")))
            .browse(PathKind::Folder)
            .hint(tl!("[Select Image Folder]"))
            .visible_when(sources::USE, "folder"),
        // The folder, then Include Subfolders (on) and, right below it, Group Images by Folder (off, greyed while
        // Include Subfolders is off).
        Param::new("includeSubfolders", tl!("Include Subfolders"), ParamKind::bool(true)).visible_when(sources::USE, "folder"),
        Param::new("groupByFolder", tl!("Group Images by Folder"), ParamKind::bool(false))
            .enabled_when("includeSubfolders", true)
            .tooltip(tl!("Images in subfolders will start on a new Contact Sheet"))
            .visible_when(sources::USE, "folder"),
        sources::files_row(open.to_vec()),
        sources::count_row(open.to_vec()),
        Param::section(tl!("Document")),
        Param::new("units", tl!("Units"), ParamKind::choice(opts(&UNITS), Some("cm".into()))),
        Param::custom(UNITS_SHOWN, Label::Empty, units_row).full_width(),
        Param::new("width", tl!("Width"), ParamKind::number(Some(0.0), Some(300_000.0), 20.32, 0.5, 2)),
        Param::new("height", tl!("Height"), ParamKind::number(Some(0.0), Some(300_000.0), 25.4, 0.5, 2)),
        Param::number_with_units("resolution", tl!("Resolution"), 300.0, 1.0, 2, resolution).bounds(Some(*PPI.start()), Some(*PPI.end())).default_unit("cm"),
        Param::new("flatten", tl!("Flatten All Layers"), ParamKind::bool(true)),
        Param::new("mode", tl!("Mode"), ParamKind::choice(opts(&MODES), Some("rgb".into()))),
        Param::new("depth", tl!("Bit Depth"), ParamKind::choice(opts(&DEPTHS), Some("8".into()))),
        Param::section(tl!("Thumbnails")),
        Param::new("place", tl!("Place"), ParamKind::choice(opts(&PLACES), Some("across".into()))),
        Param::new("columns", tl!("Columns"), ParamKind::int(Some(1), Some(100), 5)),
        Param::new("rows", tl!("Rows"), ParamKind::int(Some(1), Some(100), 6)),
        Param::new("rotateForBestFit", tl!("Rotate For Best Fit"), ParamKind::bool(false)),
        Param::new("autoSpacing", tl!("Use Auto-Spacing"), ParamKind::bool(true)),
        Param::section(tl!("Use Filename as Caption")),
        Param::new("caption", tl!("Use Filename as Caption"), ParamKind::bool(true)),
        Param::new("font", tl!("Font"), ParamKind::choice(font_options(&font), Some(font.clone()))).searchable().enabled_when("caption", true),
        Param::new("fontStyle", tl!("Style"), ParamKind::choice(style_options(&font), Some(first_style(&font)))).enabled_when("caption", true),
        Param::custom("fontSize", tl!("Font size"), font_size_row)
            .opens_with(FieldValue::Number(DEFAULT_FONT_PT))
            .on_set(set_font_size)
            .enabled_when("caption", true),
    ]
}

/// The `ParamFamily::check` of the dialog: OK without a folder shows [`NO_FOLDER_ALERT`] over the dialog, which stays
/// open with its values. A folder that holds no images or is gone still reaches the command and gets its error. With
/// Use: Files an empty list is asked for the same way ([`sources::NO_FILES_ALERT`]), and so is a listed document that
/// was closed since it was added; Use: Open Documents needs a document still open, and the very documents open when the
/// dialog opened, since the count it shows is theirs.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let message: String = match result.fields.text(sources::USE) {
        Some("openDocuments") if app.session.documents().is_empty() => tl!("Open a document first").to_owned(),
        // The count the dialog shows is that of the documents open at its opening: the sheet would place other documents
        // when one was closed or opened since, also when the number is the same.
        Some("openDocuments") if sources::opened_with(&result.fields).is_some_and(|shown| !sources::same_documents(app, &shown)) => {
            tl!("The open documents changed since this dialog opened. Close it and open it again.").to_owned()
        }
        Some("openDocuments") => return Ok(()),
        Some("files") => {
            let list = sources::listed(&result.fields);
            if list.is_empty() {
                tl!(sources::NO_FILES_ALERT).to_owned()
            } else if let Some(name) = sources::closed(app, &result.fields, &list).first() {
                crate::i18n::fmt(tl!("“{name}” is closed. Remove it from the list."), &[("name", name)])
            } else {
                return Ok(());
            }
        }
        _ if result.fields.text("input").is_some_and(|dir| !dir.is_empty()) => return Ok(()),
        _ => tl!(NO_FOLDER_ALERT).to_owned(),
    };
    // Repeated confirms (automation) keep one alert.
    crate::dialogs::alerts::alert(app, message.clone());
    Err(Label::from(message))
}

/// The `ParamFamily::run` of the dialog: runs the command and, when it succeeded, keeps [`KEPT_TEXT`] for the next
/// open and the next launch. Cancel never reaches here, and a failed run keeps the values from before.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let kept: Map<String, Value> = KEPT_TEXT.iter().filter_map(|key| result.fields.text(key).map(|v| ((*key).to_owned(), json!(v)))).collect();
    let size = font_size(&result.fields);
    match crate::filter_dialog::run_command(app, ctx, COMMAND, result) {
        Ok(reply) => {
            if reply.get("captionWarnings").and_then(Value::as_array).is_some_and(|warnings| !warnings.is_empty()) {
                crate::notices::post(
                    app,
                    "Some Contact Sheet captions did not fit",
                    vec!["Use a smaller caption size or fewer rows.".into()],
                    crate::notices::Tone::Neutral,
                    None,
                );
            }
            if let Some(size) = size {
                ctx.data_mut(|data| data.insert_temp(last_font_size_id(), size));
            }
            app.session.prefs.edit(|p| {
                p.dialogs.insert(COMMAND.into(), Value::Object(kept));
            })
        }
        Err(error) => crate::notices::error(app, error),
    }
}

/// The resolution's range in pixels/inch (#13691), the command's.
const PPI: std::ops::RangeInclusive<f64> = photocraft_engine::automate_cmds::CONTACT_SHEET_PPI;

/// The reference holds Width and Height in inches to its pixel range at 300 ppi, whatever the resolution (#13691).
const INCH_PPI: f64 = 300.0;

/// `v` to the three decimals the reference writes a range's ends with (0.333, 96.667, 472.441).
fn three_places(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Width and Height's range in the units `units` (#13691): the command's pixel range in pixels, and that range at
/// [`INCH_PPI`] in inches as the reference shows and takes it, 0.333..96.667 (the command clamps the pixels it gets
/// to its own range). Other units were not measured and keep the rows' own range.
fn size_range(units: &str) -> Option<std::ops::RangeInclusive<f64>> {
    let (lo, hi) = photocraft_engine::automate_cmds::CONTACT_SHEET_SIZE_PX.into_inner();
    match unit_of(units) {
        Unit::Pixels => Some(lo..=hi),
        Unit::Inches => Some(three_places(lo / INCH_PPI)..=three_places(hi / INCH_PPI)),
        _ => None,
    }
}

/// Pixels per centimetre in one pixel per inch.
const PER_CM: f64 = 2.54;

/// The resolution's range as stored (pixels/inch): the command's in pixels/inch; in pixels/cm the top end is
/// 472.441 as shown (#13691), a hair over 1200 pixels/inch, which the command clamps to 1200.
fn resolution_range(per_cm: bool) -> std::ops::RangeInclusive<f64> {
    if !per_cm {
        return PPI;
    }
    let shown = three_places(PPI.end() / PER_CM);
    // The field shows the stored number in pixels/cm; the stored end must show as no less than 472.441.
    let mut hi = shown * PER_CM;
    for _ in 0..8 {
        if hi / PER_CM >= shown && hi * (1.0 / PER_CM) >= shown {
            break;
        }
        hi = hi.next_up();
    }
    *PPI.start()..=hi
}

/// Whether the resolution is shown in pixels/cm.
fn per_cm(fields: &DialogFields) -> bool {
    fields.text(settings_file::RES_UNIT) == Some("cm")
}

/// Holds Width and Height to [`size_range`] of the units shown, and the resolution to [`resolution_range`] of its
/// unit: the form clamps a typed value past it and says so. The rows are rebuilt each pass, so the ranges follow the
/// Units and resolution unit lists.
pub(crate) fn size_bounds(rows: &mut [Param], fields: &DialogFields) {
    let size = fields.text("units").and_then(size_range);
    let resolution = resolution_range(per_cm(fields));
    for row in rows.iter_mut() {
        let range = match row.key.as_str() {
            "width" | "height" => size.clone(),
            "resolution" => Some(resolution.clone()),
            _ => None,
        };
        if let Some(range) = range
            && let ParamKind::Number { min, max, .. } = &mut row.kind
        {
            (*min, *max) = (Some(*range.start()), Some(*range.end()));
        }
    }
}

/// The caption size a fresh dialog shows, in points.
const DEFAULT_FONT_PT: f64 = 12.0;

/// The caption size's range in points (#13690), the command's.
const FONT_PT: std::ops::RangeInclusive<f64> = photocraft_engine::automate_cmds::CONTACT_SHEET_FONT_PT;

/// Where the caption size of the last OK is kept for the next open of the session.
fn last_font_size_id() -> egui::Id {
    egui::Id::unique("pc-contact-sheet-last-font-size")
}

/// Where the caption size row leaves an alert for the host to show (#13690).
fn font_size_alert_id() -> egui::Id {
    egui::Id::unique("pc-contact-sheet-font-size-alert")
}

/// The Font list (#13690): the families the Type tool lists, with `current` (the default family or the one the last
/// OK kept) where they lack it, so the dialog opens on it.
fn font_options(current: &str) -> Vec<(String, Label)> {
    let mut families: Vec<String> = crate::type_tool::families().iter().cloned().collect();
    for family in [photocraft_text::fonts::DEFAULT_FAMILY, current] {
        if !families.iter().any(|f| f == family) {
            families.push(family.to_owned());
        }
    }
    families.sort_by_key(|f| f.to_lowercase());
    families.into_iter().map(|f| (f.clone(), Label::from(f))).collect()
}

/// The Style list of `family` (#13690): the faces the Type tool lists for it ("Regular" when it has none).
fn style_options(family: &str) -> Vec<(String, Label)> {
    crate::type_tool::styles(family).into_iter().map(|style| (style.clone(), Label::from(style))).collect()
}

/// The style a family opens on: Regular, else its first face.
fn first_style(family: &str) -> String {
    let styles = crate::type_tool::styles(family);
    if styles.iter().any(|s| s == "Regular") { "Regular".to_owned() } else { styles.into_iter().next().unwrap_or_else(|| "Regular".to_owned()) }
}

/// Follows the Font list (#13690): the Style list holds the faces of the family shown, and a style that family has no
/// face of becomes its [`first_style`]. The rows are rebuilt each pass, so the list follows each pick.
pub(crate) fn follow_font(rows: &mut [Param], fields: &mut DialogFields) {
    let Some(family) = fields.text("font").map(str::to_owned) else { return };
    let styles = crate::type_tool::styles(&family);
    if let Some(style) = fields.text("fontStyle")
        && !styles.iter().any(|s| s == style)
    {
        fields.set("fontStyle", first_style(&family));
    }
    for row in rows.iter_mut().filter(|row| row.key == "fontStyle") {
        if let ParamKind::Choice { options, default, .. } = &mut row.kind {
            *options = style_options(&family);
            *default = Some(first_style(&family));
        }
    }
}

/// The caption size row (#13690): points from 4 to 72, as the reference's field takes them. A number past the range
/// takes the closest end and text that is no number puts the previous value back, each with the reference's alert.
/// A fraction stays as typed (not measured).
fn font_size_row(ui: &mut egui::Ui, fields: &mut DialogFields, cx: &mut CustomContext) -> egui::Response {
    use craft::ui::contract::{Props as _, Show as _};
    let (lo, hi) = FONT_PT.into_inner();
    let stored = font_size(fields).unwrap_or(DEFAULT_FONT_PT);
    // Whether the text did not parse in the previous pass: leaving the field then puts the value back.
    let state = ui.scope_id().with("pc-contact-sheet-font-size");
    let unparsed_before: bool = ui.data(|data| data.get_temp(state)).unwrap_or_default();
    // Enter in text that is no number puts the value back too, as Tab does, and keeps the dialog open.
    let mut field = craft::ui::text::NumberField::new(tl!("Font size"), craft::ui::contract::Bind::given(Some(stored)))
        .range(lo..=hi)
        .step(1.0)
        .commit_decimals(1)
        .unit_kind(UnitKind::Points)
        .cancel_rejected_submit();
    if let Some(key) = cx.part_key("fontSize") {
        field = field.automation_key(key);
    }
    let shown = field.show(ui);
    if let Some(next) = shown.edit.events.landed().copied().flatten() {
        fields.set("fontSize", FieldValue::Number(next));
    }
    // Whether the keyboard is still in the field: the text that is no number then is still being typed.
    let rect = shown.edit.response.rect;
    let editing = ui.ctx().memory(|memory| memory.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| rect.intersects(r.rect));
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let env = craft::ui::runtime::env::Env::of(ui);
    // The text was no number and the field put the value back: the keyboard left it (Tab, a click elsewhere), or Enter
    // refused the text. Text corrected while typing keeps the keyboard there without an Enter.
    let left = !editing || enter || shown.rejected;
    let message = if shown.out_of_range.is_some() {
        Some(value_message(&env, &FONT_PT))
    } else if left && unparsed_before && !shown.edit.unparsed {
        let end = |n: f64| env.units().number_ungrouped(n, 0..=3);
        let message = tl!("Invalid numeric entry. A value between {low} and {high} is required. Previous value inserted.");
        Some(crate::i18n::fmt(message, &[("low", end(lo).as_str()), ("high", end(hi).as_str())]))
    } else {
        None
    };
    let unparsed = shown.edit.unparsed && message.is_none();
    cx.unparsed(unparsed);
    ui.data_mut(|data| {
        data.insert_temp(state, unparsed);
        if let Some(message) = message {
            data.insert_temp(font_size_alert_id(), message);
        }
    });
    shown.edit.response
}

/// The caption size in `fields`: a number the row wrote, or one automation or Load… set (kept as JSON), held to
/// [`FONT_PT`].
fn font_size(fields: &DialogFields) -> Option<f64> {
    let (lo, hi) = FONT_PT.into_inner();
    fields.get("fontSize").and_then(|v| serde_json::to_value(v).ok()).and_then(|v| v.as_f64()).filter(|v| v.is_finite()).map(|v| v.clamp(lo, hi))
}

/// A caption size set from outside the row (`ui.dialog.set`, Load…): a number past [`FONT_PT`] takes the closest end,
/// as a typed one does; a value that is no number is refused and the size stays.
fn set_font_size(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let (lo, hi) = FONT_PT.into_inner();
    let size = value.as_f64().filter(|v| v.is_finite()).ok_or_else(|| format!("{key} must be a number from {lo} to {hi}, got {value}"))?;
    fields.set(key, FieldValue::Number(size.clamp(lo, hi)));
    Ok(())
}

/// The alert the caption size row left in this pass, once (#13690).
pub(crate) fn take_font_size_alert(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|data| data.remove_temp::<String>(font_size_alert_id()))
}

/// "A value between {low} and {high} is required. Closest value inserted." for `range`, its ends plain numbers.
pub(crate) fn value_message(env: &craft::ui::runtime::env::Env, range: &std::ops::RangeInclusive<f64>) -> String {
    value_message_with_decimals(env, range, 0..=3)
}

/// The same translated sentence with the requested precision at both ends.
pub(crate) fn value_message_with_decimals(
    env: &craft::ui::runtime::env::Env,
    range: &std::ops::RangeInclusive<f64>,
    decimals: std::ops::RangeInclusive<usize>,
) -> String {
    let end = |n: f64| env.units().number_ungrouped(n, decimals.clone());
    let (low, high) = (end(*range.start()), end(*range.end()));
    env.words::<craft::ui::text::TextWords>().range_value.fill(&[("low", low.as_str()), ("high", high.as_str())]).to_string()
}

/// The five fields the reference holds to a range (#13691).
const RANGED: [&str; 5] = ["width", "height", "resolution", "columns", "rows"];

/// The range field `key` holds its value to in `fields`, as stored, and the range the reference words in its alert in
/// the unit shown (`None`: not measured, so the form's own alert stays).
fn ranges(fields: &DialogFields, key: &str) -> Option<(std::ops::RangeInclusive<f64>, Option<std::ops::RangeInclusive<f64>>)> {
    let units = fields.text("units").unwrap_or("inches");
    match key {
        "width" | "height" => Some(size_range(units).map_or((0.0..=300_000.0, None), |r| (r.clone(), Some(r)))),
        // Stored in pixels/inch; shown and worded in the resolution's unit.
        "resolution" => {
            let factor = if per_cm(fields) { PER_CM } else { 1.0 };
            Some((resolution_range(per_cm(fields)), Some(PPI.start() / factor..=PPI.end() / factor)))
        }
        "columns" | "rows" => {
            let grid = photocraft_engine::automate_cmds::CONTACT_SHEET_GRID;
            Some((grid.clone(), Some(grid)))
        }
        _ => None,
    }
}

/// The message of the range alert the form raised for a value it clamped, as the reference words it: "A value between
/// {low} and {high} is required. Closest value inserted.", the ends plain numbers (100 and 29000, 0.333 and 96.667,
/// 13.78 and 472.441) where the form writes the number sentence, digit groups or a unit (#13691). The clamped field
/// sits at an end of its range: the one edited in the pass (`edited`), else, when the commit left its value as it was
/// (nothing edited), every field at an end. `None` when another field was edited, when they would word it differently or the reference's range is not known, and the
/// form's own alert stands.
pub(crate) fn range_message(ctx: &egui::Context, fields: &DialogFields, edited: &[String]) -> Option<String> {
    let at_end = |key: &&str| {
        let (held, _) = ranges(fields, key)?;
        let v = fields.number(key).or_else(|| fields.int(key).map(|n| n as f64))?;
        let near = |end: f64| (v - end).abs() <= 1e-9 * end.abs().max(1.0);
        Some(near(*held.start()) || near(*held.end()))
    };
    let candidates: Vec<&str> = RANGED.into_iter().filter(|key| at_end(key) == Some(true)).collect();
    let in_pass: Vec<&str> = candidates.iter().copied().filter(|key| edited.iter().any(|e| e == key)).collect();
    // An edit of a field none of these is (a field with a range of its own): its alert is the form's.
    if in_pass.is_empty() && !edited.is_empty() {
        return None;
    }
    let picked = if in_pass.is_empty() { candidates } else { in_pass };
    let env = craft::ui::runtime::env::Env::of_root(ctx);
    let mut messages = picked.into_iter().map(|key| Some(value_message(&env, &ranges(fields, key)?.1?)));
    let first = messages.next()??;
    messages.all(|m| m.as_ref() == Some(&first)).then_some(first)
}

/// The units Width and Height were last shown in, kept by [`follow_units`].
const UNITS_SHOWN: &str = "unitsShown";

/// The row of [`follow_units`]: it shows nothing, so Units stays a plain list and the dialog remembers it with the
/// size. Following here converts in the pass that picked the unit.
fn units_row(ui: &mut egui::Ui, fields: &mut DialogFields, _: &mut CustomContext) -> egui::Response {
    follow_units(fields);
    ui.allocate_response(egui::Vec2::ZERO, egui::Sense::hover())
}

/// Follows the Units list: switching it converts Width and Height at the resolution, as the command reads them, so
/// the sheet keeps its size: 8 x 10 in is 20.32 x 25.4 cm, and 2400 x 3000 px at 300 ppi. The form's builder runs it
/// too, before each pass, OK and automation write, so an OK right after `ui.dialog.set units` sends the converted size.
pub(crate) fn follow_units(fields: &mut DialogFields) {
    // The first build runs before the defaults are in: nothing to follow yet.
    let Some(units) = fields.text("units").map(str::to_owned) else { return };
    if let Some(shown) = fields.text(UNITS_SHOWN).filter(|shown| *shown != units).map(str::to_owned) {
        let ppi = fields.number("resolution").unwrap_or(300.0);
        let (from, to) = (unit_of(&shown), unit_of(&units));
        let (smallest, _) = photocraft_engine::automate_cmds::CONTACT_SHEET_SIZE_PX.into_inner();
        for (key, default) in [("width", 8.0), ("height", 10.0)] {
            // No size is 8 x 10 in the units shown, and a size of 0 or less (which only centimetres still take) the
            // command's smallest page, as the command reads them (#13691).
            let px = match fields.number(key).filter(|v| v.is_finite()) {
                Some(v) if v > 0.0 => from.to_px(v, ppi, 0.0, 72.0),
                Some(_) => smallest,
                None => from.to_px(default, ppi, 0.0, 72.0),
            };
            let v = to.from_px(px, ppi, 0.0, 72.0);
            // Kept unrounded (the field shows two decimals): a small pixel size at a high resolution would round to
            // 0 in. Pixels are whole.
            fields.set(key, if to == Unit::Pixels { v.round() } else { v });
        }
    }
    if fields.text(UNITS_SHOWN) != Some(units.as_str()) {
        fields.set(UNITS_SHOWN, units);
    }
}

/// The unit a `units` value stands for, read as the command reads it (inches when unknown).
fn unit_of(units: &str) -> Unit {
    match units {
        "cm" => Unit::Centimeters,
        "mm" => Unit::Millimeters,
        "px" | "pixels" => Unit::Pixels,
        _ => Unit::Inches,
    }
}

/// The dialog's values as the command takes them: the resolution in pixels/inch without its unit, `depth` a number
/// and Place as `placeAcrossFirst`, and the sources of the Use shown ([`sources::command_params`]).
pub(crate) fn command_params(map: &mut Map<String, Value>) {
    sources::command_params(map);
    map.remove("resolution.unit");
    map.remove(UNITS_SHOWN);
    if let Some(depth) = map.get("depth").and_then(Value::as_str).and_then(|d| d.parse::<u64>().ok()) {
        map.insert("depth".into(), json!(depth));
    }
    if let Some(place) = map.remove("place") {
        map.insert("placeAcrossFirst".into(), json!(place.as_str() != Some("down")));
    }
}

#[path = "contact_sheet_settings_file.rs"]
mod settings_file;

#[path = "contact_sheet_sources.rs"]
mod sources;

/// The footer buttons after OK and Cancel, as `(action, label)`.
pub(crate) fn footer_buttons() -> Vec<(String, FooterButton)> {
    [("load", tl!("Load…")), ("save", tl!("Save…")), ("reset", tl!("Reset…"))]
        .map(|(id, label)| (id.to_owned(), FooterButton::new(label, DialogRole::Other).stays_open(true)))
        .into()
}

/// Every open of the dialog has the same id, so Load…'s pick and Reset…'s question, answered after the dialog closed,
/// would fill the next open. They answer only the open they were asked from, counted here.
fn opens_id() -> egui::Id {
    egui::Id::unique("pc-contact-sheet-opens")
}

/// Counts a new open of the dialog.
pub(crate) fn opened(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        let opens = data.get_temp_mut_or_default::<u64>(opens_id());
        *opens = opens.wrapping_add(1);
    });
}

/// The number of the dialog's latest open.
fn opens(ctx: &egui::Context) -> u64 {
    ctx.data(|data| data.get_temp::<u64>(opens_id())).unwrap_or_default()
}

/// The largest settings file Load… reads: the reference's are under 1 KiB.
const SETTINGS_FILE_MAX: usize = 1 << 20;

/// The `ParamFamily::footer` of the dialog: Load… and Save… read and write its values as a settings file through the
/// platform's file dialog; Reset… asks before restoring the defaults.
pub(crate) fn footer(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, action: &str) {
    let outcome = match action {
        "load" => {
            let (ctx, asked) = (ctx.clone(), opens(ctx));
            let start = crate::file_dialog::last_used_dir(&app.ui.recent_files);
            app.pick_file_bytes_titled(&["xml"], start, Some(tl!("Load Contact Sheet Settings")), None, None, move |app, name, bytes| {
                if opens(&ctx) == asked {
                    load(app, &ctx, id, &name, &bytes);
                }
                Ok(Value::Null)
            })
        }
        "save" => {
            let Some(text) = settings_text(app, id) else { return };
            app.pick_save_titled(settings_file::FILE_NAME, tl!("Save Contact Sheet Settings").to_string(), move |app, path| {
                let write = app.services.write.as_mut().ok_or("no writer configured")?;
                write(&path, text.as_bytes())?;
                Ok(json!({"path": path}))
            })
        }
        "reset" => {
            ask_reset(app, id, opens(ctx));
            Ok(Value::Null)
        }
        sources::BROWSE | sources::ADD_OPEN => sources::action(app, id, action),
        _ => Ok(Value::Null),
    };
    if let Err(e) = outcome
        && e != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::report_error(app, e);
    }
}

/// The values of dialog `id` as a settings file; `None` once it closed.
fn settings_text(app: &PhotocraftApp, id: DialogId) -> Option<String> {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields();
    Some(settings_file::write(&file_values(fields), &settings_file::Stamp::now()))
}

/// The dialog's values in the settings file's shape: the command's, with the resolution's unit. The file holds the
/// folder whatever Use shows: a list of files and the open documents are not settings.
fn file_values(fields: &DialogFields) -> Map<String, Value> {
    let mut map = match serde_json::to_value(fields) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let unit = map.get(settings_file::RES_UNIT).cloned();
    let folder = map.get("input").cloned();
    command_params(&mut map);
    if let Some(unit) = unit {
        map.insert(settings_file::RES_UNIT.into(), unit);
    }
    map.remove("useOpenDocuments");
    if let Some(folder) = folder {
        map.insert("input".into(), folder);
    }
    map
}

/// Load…: the values of the settings file `bytes` (named `name`) the dialog can show go into dialog `id`; the others
/// keep the dialog's. A file that is not a settings file shows an alert and changes nothing.
fn load(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, name: &str, bytes: &[u8]) {
    // The dialog may close while the picker is open; then there is nothing to fill.
    let Some(fields) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()) else { return };
    let read = if bytes.len() > SETTINGS_FILE_MAX {
        Err(tl!("too large").to_string())
    } else {
        std::str::from_utf8(bytes).map_err(|e| e.to_string()).and_then(|xml| settings_file::read(xml, &file_values(&fields)))
    };
    match read {
        Ok(read) => apply(app, ctx, id, read),
        Err(e) => {
            crate::dialogs::alerts::alert(app, format!("{}: {e}", crate::file_open::display_name(name)));
        }
    }
}

/// Sets the values `read` (the settings file's shape) on dialog `id`. A value its row cannot show keeps the current
/// one. Width and Height come in the file's units, so they are not converted: the units go first and are taken as
/// shown, as each write below runs [`follow_units`].
fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, mut read: Map<String, Value>) {
    if let Some(units) = read.remove("units") {
        let _ = app.framework.dialogs.set_json_field(ctx, id, "units", units);
        if let Some(d) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id)
            && let Some(units) = d.fields().text("units").map(str::to_owned)
        {
            d.set_field(UNITS_SHOWN, FieldValue::Text(units));
        }
    }
    let mut folder: Vec<(String, Value)> = Vec::new();
    for (key, value) in read {
        let (key, value) = match key.as_str() {
            "depth" => ("depth".to_owned(), json!(value.as_u64().map(|d| d.to_string()))),
            // The file's numbers read as reals; the grid rows hold whole numbers.
            "columns" | "rows" => (key, value.as_f64().filter(|n| n.fract() == 0.0).map_or(value, |n| json!(n as i64))),
            "placeAcrossFirst" => ("place".to_owned(), json!(if value.as_bool() == Some(false) { "down" } else { "across" })),
            // No control yet (#13689).
            "horizontal" | "vertical" => continue,
            // The rows of Use: Folder take no write while another Use shows: set below, whatever Use shows.
            key if sources::FOLDER_ROWS.contains(&key) => {
                folder.push((key.to_owned(), value));
                continue;
            }
            _ => (key, value),
        };
        let _ = app.framework.dialogs.set_json_field(ctx, id, &key, value);
    }
    // The file holds the folder whatever Use shows (Save… writes it in every Use), so Load… fills it in every Use too.
    if let Some(d) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) {
        for (key, value) in folder {
            let value = match (key.as_str(), value) {
                ("input", Value::String(path)) => FieldValue::Text(path),
                ("includeSubfolders" | "groupByFolder", Value::Bool(on)) => FieldValue::Bool(on),
                // A value its row cannot show keeps the current one.
                _ => continue,
            };
            d.set_field(key, value);
        }
    }
}

/// The tag of Reset…'s question: the dialog it resets and the open it was asked from ([`opens`]).
struct ResetQuestion(DialogId, u64);

/// Reset… asks first, as the reference application's script alert does.
fn ask_reset(app: &mut PhotocraftApp, id: DialogId, asked: u64) {
    let prompt = StandardPrompt::custom(tl!("Restore default settings?"))
        .title(tl!("Script Alert"))
        .button(PromptChoice::Proceed, tl!("Yes"))
        .button(PromptChoice::Cancel, tl!("No"))
        .tag(ResetQuestion(id, asked));
    let _ = crate::dialogs::alerts::open_prompt(app, prompt);
}

/// The `PROMPTS` entry of Reset…'s question: Yes shows the defaults, with no folder chosen; No changes nothing. `false`
/// for another prompt's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ResetQuestion(id, asked)) = answer.take_tag::<ResetQuestion>() else { return false };
    if answer.choice == PromptChoice::Proceed
        && opens(ctx) == asked
        && let Some(d) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id)
    {
        for param in build(&Value::Null) {
            // The count row holds the documents this dialog opened with: the defaults have none.
            if param.key == sources::COUNT {
                continue;
            }
            if let Some(value) = param.kind.default_value() {
                d.set_field(param.key.clone(), value);
            }
            if let Some(unit) = param.unit_key() {
                d.set_field(unit, FieldValue::Text("cm".into()));
            }
        }
        d.set_field(UNITS_SHOWN, FieldValue::Text("cm".into()));
        // The list's selected row is a companion of its row, not a row: the defaults above leave it as it was.
        d.set_field(sources::SELECTED, FieldValue::Int(-1));
    }
    true
}

#[cfg(test)]
#[path = "contact_sheet_layout_tests.rs"]
mod contact_sheet_layout_tests;

#[cfg(test)]
#[path = "contact_sheet_sources_ui_tests.rs"]
mod contact_sheet_sources_ui_tests;

#[cfg(test)]
#[path = "contact_sheet_ok_validation_tests.rs"]
mod contact_sheet_ok_validation_tests;

#[cfg(test)]
#[path = "contact_sheet_sticky_tests.rs"]
mod contact_sheet_sticky_tests;

#[cfg(test)]
#[path = "contact_sheet_picker_titles_tests.rs"]
mod contact_sheet_picker_titles_tests;

#[cfg(test)]
#[path = "contact_sheet_ranges_tests.rs"]
mod contact_sheet_ranges_tests;

#[cfg(test)]
#[path = "contact_sheet_font_tests.rs"]
mod contact_sheet_font_tests;
