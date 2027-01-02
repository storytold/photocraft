//! The path dialogs of the Pen's canvas menu, the Paths panel and the Pen options bar: Make
//! Selection, Stroke Path, Fill Path, Clipping Path, Transform Path, Define Custom Shape, New Path
//! and Make Work Path. Each is a `ParamDialog` opened through `dialogs::params::open_param`, which gives it
//! the remembered-values key `photocraft.<command>`. Fill Path remembers every row (#29250) and Stroke
//! Path its Tool and Simulate Pressure (#10527, #31554). Make Work Path keeps Tolerance (#29307).
//! Make Selection's Feather Radius and Anti-aliased open with the
//! values the engine keeps for `path.toSelection` (#29272) and Clipping Path's Flatness at the document's
//! (#29185); every other row opens at its default.

use craft::ui::contract::Bind;
use craft::ui::dialog::Alert;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use photocraft_color::{BlendMode, ColorMode};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::pen_pending;
use crate::PhotocraftApp;
use crate::dialogs::blend_options::{
    BEHIND, CLEAR, PRESERVE, document_mode_param, forced_preserve_transparency, preserve_row, remembered_preserve, with_painting_modes,
};
use crate::state::Tool;

/// The commands this family's dialogs run.
const COMMANDS: [&str; 8] =
    ["edit.defineCustomShape", "path.toSelection", "path.fill", "path.stroke", "path.clippingPath.set", "path.transform", "path.set", "select.toWorkPath"];

/// The brush-based tools Stroke Path can stroke with: `path.stroke`'s `tool`, its label and the tool
/// whose brush it paints with.
const STROKE_TOOLS: [(&str, &str, Tool); 18] = [
    ("pencil", "Pencil", Tool::Pencil),
    ("brush", "Brush", Tool::Brush),
    ("eraser", "Eraser", Tool::Eraser),
    ("backgroundEraser", "Background Eraser", Tool::BackgroundEraser),
    ("cloneStamp", "Clone Stamp", Tool::CloneStamp),
    ("patternStamp", "Pattern Stamp", Tool::PatternStamp),
    ("mixerBrush", "Mixer Brush Tool", Tool::MixerBrush),
    ("healingBrush", "Healing Brush", Tool::Healing),
    ("spotHealingBrush", "Spot Healing Brush", Tool::SpotHealing),
    ("historyBrush", "History Brush", Tool::HistoryBrush),
    ("smudge", "Smudge", Tool::Smudge),
    ("blur", "Blur", Tool::Blur),
    ("sharpen", "Sharpen", Tool::Sharpen),
    ("dodge", "Dodge", Tool::Dodge),
    ("burn", "Burn", Tool::Burn),
    ("sponge", "Sponge", Tool::Sponge),
    ("colorReplacement", "Color Replacement Tool", Tool::ColorReplacement),
    ("quickSelection", "Quick Selection Tool", Tool::QuickSelection),
];

/// The Make Selection operations, in Photoshop's order: (`path.toSelection` mode, label).
const MAKE_SELECTION_OPERATIONS: [(&str, &str); 4] =
    [("replace", "New Selection"), ("add", "Add to Selection"), ("subtract", "Subtract from Selection"), ("intersect", "Intersect with Selection")];

/// The `path.stroke` tool name for the active tool `tool`, when it is one of the dialog's Tool list
/// (#29327). The other tools are not in the list (Quick Selection and the Art History Brush are not
/// in our Tool list yet), so a plain click with them keeps the remembered tool.
pub(crate) fn stroke_tool_name(tool: Tool) -> Option<&'static str> {
    STROKE_TOOLS.iter().find(|(_, _, t)| *t == tool).map(|(key, _, _)| *key)
}

/// The Simulate Pressure the Stroke Path dialog remembered last (#10527): the saved value under the
/// `path.stroke` memory scope, `false` when there is none or the field was never saved (#29327).
pub(crate) fn remembered_simulate_pressure(ctx: &egui::Context) -> bool {
    use craft::ui::runtime::memory::{SaveKey, saved_value};
    saved_value::<Option<DialogFields>>(ctx, &SaveKey::named(crate::dialogs::params::memory_scope("path.stroke")))
        .and_then(|fields| fields.bool("simulatePressure"))
        .unwrap_or(false)
}

/// Does the dialog of `key` belong to this family?
pub(crate) fn owns(key: &str) -> bool {
    COMMANDS.contains(&key)
}

/// A row that opens at its default: the dialog does not remember it.
fn plain(key: &str, label: &str, kind: ParamKind) -> Param {
    Param::new(key, tl!(label).to_string(), kind).not_remembered()
}

fn number(key: &str, label: &str, range: (f64, f64), default: f64, decimals: u32) -> Param {
    plain(key, label, ParamKind::number(Some(range.0), Some(range.1), default, 1.0, decimals))
}

fn define_custom_shape(_: &PhotocraftApp) -> Vec<Param> {
    vec![plain("name", "Name:", ParamKind::text("Shape 1")).select_on_focus()]
}

/// Photoshop's Make Selection dialog: Rendering (Feather Radius, Anti-aliased) and Operation.
/// Without a selection there is nothing to combine with, so only New Selection is available.
fn make_selection_params(app: &PhotocraftApp) -> Vec<Param> {
    let has_selection = app.session.active().is_some_and(|st| st.doc.selection.is_some());
    let operations = MAKE_SELECTION_OPERATIONS.iter().map(|(key, label)| (key.to_string(), tl!(label).to_string().into())).collect();
    let mut mode = plain("mode", "Operation", ParamKind::radio(operations, Some("replace".into()))).stacked_options();
    if !has_selection {
        mode = mode.disabled_options(["add", "subtract", "intersect"]);
    }
    let (feather, anti_alias) = photocraft_engine::vector_cmds::make_selection_values(&app.session);
    vec![
        Param::section(tl!("Rendering").to_string()),
        number("feather", "Feather Radius:", (0.0, 250.0), feather, 1).unit_label(tl!("pixels")).alert_without_unit(),
        plain("antiAlias", "Anti-aliased", ParamKind::bool(anti_alias)),
        Param::section(tl!("Operation").to_string()),
        mode,
    ]
}

/// The number reader of the Fill Path dialog's Feather Radius: a number followed by an optional
/// `mm` unit (#29246). The unit the field shows stays px; `2 mm` gives 2. Any other text keeps the
/// row's own reader. This reader only sees the text, not the value the edit started from, so relative
/// input with the unit (`+2 mm`, `*2 mm`) gives no value and the field keeps its current one instead
/// of applying to 0.
fn feather_units_typed(text: &str, reader: craft::behavior::Reader) -> Option<f64> {
    let t = text.trim();
    let num = t.strip_suffix("mm").or_else(|| t.strip_suffix("MM")).map(str::trim_end);
    match num {
        Some(n) if n.trim_start().starts_with(['+', '*', '/', '×', '÷']) => None,
        Some(n) => reader.read(n, Some(0.0)).ok().filter(|v| v.is_finite()),
        None => reader.read(t, Some(0.0)).ok().filter(|v| v.is_finite()),
    }
}

/// The Fill Path dialog's Opacity text reader: digits of any script the field's typing filter takes,
/// a leading minus sign and the region's decimal mark (#29246). Unlike Edit › Fill's `opacity_typed`
/// it keeps the minus sign, so a typed -5 is held to the row's 1 with the alert instead of reading as 5; a typed fraction reads as is
/// and the row's whole-number rule rounds it with the alert.
pub(super) fn opacity_typed_signed(text: &str, decimal: char) -> Option<f64> {
    const CUT_SHORT: f64 = 0.25;
    let negative = text.trim_start().starts_with('-');
    let kept: String = text.chars().filter_map(|c| if c == decimal { Some(c) } else { craft_i18n::decimal_digit(c).map(|d| d.ascii()) }).collect();
    if !kept.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut parts = kept.split(decimal);
    let whole = parts.next().filter(|w| !w.is_empty()).unwrap_or("0");
    let fraction = parts.next().unwrap_or("");
    let n = if parts.next().is_some() {
        whole.parse::<f64>().ok().filter(|w| w.is_finite()).map(|w| w + CUT_SHORT)?
    } else {
        format!("{whole}.{fraction}").parse::<f64>().ok().filter(|v| v.is_finite())?
    };
    Some(if negative { -n } else { n })
}

/// Indexed Color and Bitmap documents cannot take anti-aliased edges.
fn hard_edges_only(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| matches!(st.doc.mode, ColorMode::Indexed | ColorMode::Bitmap))
}

/// What Fill Path can fill with, in the dialog's order: (`path.fill` contents, label).
pub(super) const FILL_CONTENTS: [(&str, &str); 7] = [
    ("foreground", "Foreground Color"),
    ("background", "Background Color"),
    ("color", "Color…"),
    ("history", "History"),
    ("black", "Black"),
    ("gray", "50% Gray"),
    ("white", "White"),
];

/// The Fill Path dialog (#29204): Contents, Blending and Rendering.
pub(super) fn fill_params(app: &PhotocraftApp) -> Vec<Param> {
    // Preserve Transparency is the layer pixels' state; with a layer mask targeted, `path.fill` fills the mask and
    // ignores it, while the Mode row greys the modes a mask refuses.
    let forced = forced_preserve_transparency(app, &Value::Null);
    // Opacity is a whole-number field from 1 to 100 with the range alert, as Edit › Fill's is
    // (#14649, #17483, #29246). Its own text reader keeps the minus sign, so -5 gives 1 (not 5),
    // a typed fraction rounds with the alert, and the alert names the bounds without the unit.
    let reader = craft::ui::runtime::env::Env::of_root(app.ctx()).units().reader(None);
    let decimal =
        crate::i18n::framework_i18n().format().number_ungrouped(0.5, 1).chars().find(|c| !c.is_ascii_digit()).unwrap_or_else(|| reader.decimal_separator());
    let opacity_codec = craft::behavior::NumberCodec::new(reader.clone().decimal(decimal), 0).parse_with(move |text| opacity_typed_signed(text, decimal));
    let feather_codec = {
        let r = reader.clone();
        craft::behavior::NumberCodec::new(reader, 1).or_parse(move |text| feather_units_typed(text, r.clone()))
    };
    vec![
        Param::section(tl!("Contents").to_string()),
        fill_contents(app),
        Param::section(tl!("Blending").to_string()),
        fill_mode(app),
        Param::new("opacity", tl!("Opacity:").to_string(), ParamKind::number(Some(1.0), Some(100.0), 100.0, 1.0, 0))
            .whole_only()
            .numeric_only()
            .codec(opacity_codec)
            .alert_without_unit(),
        preserve_row(forced),
        Param::section(tl!("Rendering").to_string()),
        Param::new("feather", tl!("Feather Radius (pixels):").to_string(), ParamKind::number(Some(0.0), Some(250.0), 0.0, 1.0, 1)).codec(feather_codec),
        fill_anti_alias(app),
    ]
}

/// Fill Path's Mode list (#29225): Edit › Fill's document mode list (with Threshold in Indexed Color and Bitmap) and
/// Behind/Clear entries. Behind and Clear stay greyed while `path.fill` still fills like Normal for them, and so does
/// Dissolve outside Indexed Color and Bitmap documents, where `path.fill` already fills with it as Edit › Fill does.
/// With a layer mask targeted, `path.fill` fills the mask, which takes no colour-only mode: those stay greyed as in
/// Edit › Fill, so neither a pick nor a remembered mode can leave OK refused.
fn fill_mode(app: &PhotocraftApp) -> Param {
    let row = with_painting_modes(document_mode_param(app, tl!("Mode:"), true), false);
    let on_mask = app.with_mask_target("path.fill", json!({})).get("target").and_then(Value::as_str) == Some("mask");
    let mask_greyed: Vec<String> = if on_mask { crate::dialogs::fill_ui::channel_greyed_keys().collect() } else { Vec::new() };
    let dissolve_works = app.session.active().is_some_and(|st| photocraft_engine::fill_cmds::normal_is_threshold(st.doc.mode));
    let dissolve = BlendMode::Dissolve.key();
    let greyed: Vec<String> = BlendMode::LAYER_MODES
        .iter()
        .map(|m| m.key())
        .chain([BEHIND, CLEAR])
        .filter(|k| (*k == dissolve && !dissolve_works) || mask_greyed.iter().any(|g| g == k) || !row.option_enabled(k))
        .map(str::to_string)
        .collect();
    row.disabled_options(greyed)
}

/// Fill Path's Anti-alias row: greyed and off in a [`hard_edges_only`] document, on elsewhere.
fn fill_anti_alias(app: &PhotocraftApp) -> Param {
    let hard = hard_edges_only(app);
    let row = Param::new("antiAlias", tl!("Anti-alias").to_string(), ParamKind::bool(!hard));
    // No value enables it, so neither the user nor automation can turn it on; it shows unchecked whatever its own
    // field holds, the same as the `false` OK sends.
    if hard { row.enabled_when_in("antiAlias", Vec::<FieldValue>::new()).disabled_value(false) } else { row }
}

/// The Contents list, greyed as in Edit › Fill. Color… opens the Color Picker at the colour under `color`.
fn fill_contents(app: &PhotocraftApp) -> Param {
    let options = FILL_CONTENTS.iter().map(|(key, label)| (key.to_string(), tl!(label).to_string().into())).collect();
    let history = app.session.active().is_some_and(photocraft_engine::history_source::fill_path_source_usable);
    let mode = app.session.active().map(|st| st.doc.mode);
    let greyed = mode.map_or(&[][..], photocraft_engine::fill_cmds::greyed_contents);
    let greyed = FILL_CONTENTS.iter().map(|(key, _)| *key).filter(|key| greyed.contains(key) || *key == "history" && !history);
    Param::new("contents", tl!("Contents:").to_string(), ParamKind::choice(options, Some("foreground".into())))
        .separated_at(3)
        .separated_at(4)
        .disabled_options(greyed)
        .option_picks_color("color", "color", tl!("Fill Color"))
}

/// Keeps a confirmed Fill Path's settings for the next opening. The colour is kept with Color… only, so the picker
/// otherwise opens on the foreground of that moment. A Preserve Transparency the layer forced, and the greyed
/// Anti-alias of a [`hard_edges_only`] document, are not the user's choice: the ones remembered before stay.
fn remember_fill(app: &PhotocraftApp, ctx: &egui::Context, result: &ParamResult) {
    let mut values = ParamDialog::remembered(&fill_params(app), &result.fields);
    if values.text("contents") != Some("color") {
        values.remove("color");
    }
    if hard_edges_only(app) {
        let kept = saved_value::<Option<DialogFields>>(ctx, &fill_memory()).and_then(|fields| fields.bool("antiAlias"));
        match kept {
            Some(on) => values.set("antiAlias", on),
            None => {
                values.remove("antiAlias");
            }
        }
    }
    if !values.contains(PRESERVE)
        && let Some(before) = remembered_preserve(ctx, &fill_memory())
    {
        values.set(PRESERVE, before);
    }
    set_saved_value(ctx, &fill_memory(), Some(values));
}

/// Drops the remembered Fill Path settings: the next dialog opens at its defaults.
pub(crate) fn forget_fill(ctx: &egui::Context) {
    set_saved_value(ctx, &fill_memory(), None::<DialogFields>);
}

fn fill_memory() -> SaveKey {
    SaveKey::named(crate::dialogs::params::memory_scope("path.fill"))
}

/// Photoshop's Stroke Path dialog: the brush-based tool to stroke with (painting with that tool's
/// current options). Both Tool and Simulate Pressure remember a successful stroke.
fn stroke_params(_: &PhotocraftApp) -> Vec<Param> {
    let tools = STROKE_TOOLS.iter().map(|(key, label, _)| (key.to_string(), tl!(label).to_string().into())).collect();
    let mut tool = Param::new("tool", tl!("Tool:").to_string(), ParamKind::choice(tools, Some("brush".into())));
    for &(key, _, brush) in &STROKE_TOOLS {
        tool = tool.option_icon(key, IconSpec::svg(crate::icons::tool_icon(brush)));
    }
    vec![tool, Param::new("simulatePressure", tl!("Simulate Pressure").to_string(), ParamKind::bool(false))]
}

/// Opens at the document's stored flatness (#29185), rounded to one decimal. A stored value further than one PSD
/// 16.16 step from that decimal, or outside 0.2 to 100, opens at 0.
fn clipping_params(app: &PhotocraftApp) -> Vec<Param> {
    // A PSD truncates flatness to 16.16 fixed point, so a saved and reopened 2.3 reads a little under 2.3.
    const PSD_STEP: f64 = 1.0 / 65536.0;
    let stored = app.session.active().and_then(|st| st.doc.clipping_path.as_ref()).map(|c| f64::from(c.flatness));
    let flatness = stored
        .map(|f| (f, (f * 10.0).round() / 10.0))
        .filter(|&(f, shown)| (shown - f).abs() <= PSD_STEP && (0.2..=100.0).contains(&shown))
        .map_or(0.0, |(_, shown)| shown);
    vec![number("flatness", "Flatness:", (0.0, 100.0), flatness, 1)]
}

fn transform_params(_: &PhotocraftApp) -> Vec<Param> {
    vec![
        number("translateX", "Horizontal:", (-30000.0, 30000.0), 0.0, 2),
        number("translateY", "Vertical:", (-30000.0, 30000.0), 0.0, 2),
        number("scaleX", "Scale Horizontal:", (0.01, 100.0), 1.0, 2),
        number("scaleY", "Scale Vertical:", (0.01, 100.0), 1.0, 2),
        number("angle", "Angle:", (-360.0, 360.0), 0.0, 2),
    ]
}

/// Photoshop's Make Work Path… asks for the tolerance first.
fn work_path_params(_: &PhotocraftApp) -> Vec<Param> {
    vec![Param::new("tolerance", tl!("Tolerance:"), ParamKind::number(Some(0.5), Some(10.0), 2.0, 1.0, 1))]
}

fn work_path_memory() -> SaveKey {
    SaveKey::named(crate::dialogs::params::memory_scope("select.toWorkPath"))
}

/// Plain clicks in Paths follow the last successful choice, including a played action (#29307).
pub(crate) fn work_path_tolerance(ctx: &egui::Context) -> f64 {
    saved_value::<Option<DialogFields>>(ctx, &work_path_memory())
        .and_then(|fields| fields.number("tolerance"))
        .filter(|value| (0.5..=10.0).contains(value))
        .unwrap_or(2.0)
}

/// Stores the tolerance of the last successful Make Work Path run that passed an in-range one; the session leaves out
/// a run that used the default or had a value the command clamps, which keep the dialog's choice.
pub(crate) fn remember_work_path(ctx: &egui::Context, tolerance: f64) {
    let mut fields = DialogFields::new();
    fields.set("tolerance", tolerance);
    set_saved_value(ctx, &work_path_memory(), Some(fields));
}

/// New Path dialog (Alt-click on the Paths panel's Create New Path button, #31553): one Name field,
/// pre-filled with the next free saved-path name and selected on open.
fn new_path_params(_: &PhotocraftApp) -> Vec<Param> {
    vec![plain("name", "Name:", ParamKind::text("Path 1")).select_on_focus()]
}

/// Opens the dialog of `command` for the path `name` (the Paths panel menu, Alt-click on its Stroke
/// button, the Pen's canvas menu). `name` is unused by Make Work Path, which acts on the selection.
pub(crate) fn open(app: &mut PhotocraftApp, command: &str, name: &str) {
    open_with(app, command, name, None, false, None);
}

/// [`open`] for a path that may be a saved path called "layer": `saved` rides along as `"saved": true`, so the
/// command the dialog runs addresses that path and not the active layer's, which a bare "layer" means (#21546).
pub(crate) fn open_target(app: &mut PhotocraftApp, command: &str, name: &str, saved: bool) {
    open_with(app, command, name, None, saved, None);
}

/// Path Selection's Fill Subpath…, Stroke Subpath… (#13289) and Make Selection… (#29267): the dialog of `command` for
/// the subpaths `subpaths` of the path `name` only.
pub(crate) fn open_subpaths(app: &mut PhotocraftApp, command: &str, name: &str, subpaths: &[usize], saved: bool) {
    open_with(app, command, name, Some(subpaths), saved, None);
}

/// Make Selection for the path `name`, starting on the `path.toSelection` mode `operation` (Alt-click on the Paths
/// panel's load button, #29278). Without a selection it starts on New Selection.
pub(crate) fn open_make_selection(app: &mut PhotocraftApp, name: &str, saved: bool, operation: &str) {
    open_with(app, "path.toSelection", name, None, saved, Some(operation));
}

/// The key of the subpaths a dialog acts on, as their indices joined by commas; absent for the whole path.
const SUBPATHS: &str = "subpaths";

fn open_with(app: &mut PhotocraftApp, command: &str, name: &str, subpaths: Option<&[usize]>, saved: bool, operation: Option<&str>) {
    let build: fn(&PhotocraftApp) -> Vec<Param> = match command {
        "edit.defineCustomShape" => define_custom_shape,
        "path.toSelection" => make_selection_params,
        "path.fill" => fill_params,
        "path.stroke" => stroke_params,
        "path.clippingPath.set" => clipping_params,
        "path.transform" => transform_params,
        "path.set" => new_path_params,
        "select.toWorkPath" => work_path_params,
        _ => return,
    };
    let mut fields = DialogFields::new();
    match command {
        "select.toWorkPath" => {}
        // Color… opens its picker on the foreground colour.
        "path.fill" => {
            let [r, g, b, _] = app.session.tools.foreground;
            fields.set("name", name);
            fields.set("color", FieldValue::Color([r, g, b]));
        }
        // The shape's name is typed; the path it is defined from rides along.
        "edit.defineCustomShape" => fields.set("path", name),
        _ => fields.set("name", name),
    }
    if let Some(subpaths) = subpaths {
        fields.set(SUBPATHS, subpaths.iter().map(usize::to_string).collect::<Vec<_>>().join(","));
    }
    if saved {
        fields.set("saved", true);
    }
    if let Some(operation) = operation.filter(|_| app.session.active().is_some_and(|st| st.doc.selection.is_some())) {
        fields.set("mode", operation);
    }
    let mut rows = build(app);
    if command == "edit.defineCustomShape" {
        rows.insert(0, crate::filter_dialog::custom_shape_preview_row(app, Some(name)));
    }
    let key = command.to_owned();
    // Stroke Path is named for one subpath only from Path Selection; Direct Selection keeps the path title (#29331).
    let stroke_subpath = app.ui.tool == Tool::PathSelection && subpaths.is_some_and(|s| s.len() == 1);
    let title = title(command, subpaths, stroke_subpath);
    crate::dialogs::params::open_param(app, command, fields, Value::Null, move |fields: &mut DialogFields| {
        ParamDialog::command(key.clone(), tl!(title).to_string(), rows.clone())
            .values(Bind::bound(fields))
            .opens_on_field(matches!(key.as_str(), "edit.defineCustomShape" | "path.set"))
    });
}

/// The dialog title, including the dedicated naming form used by Define Custom Shape. Fill Subpath… on one subpath
/// opens "Fill Subpath", as in the reference (#29254); several subpaths keep "Fill Path" (not measured).
/// `stroke_subpath` names Stroke Path's dialog for one subpath.
fn title(command: &str, subpaths: Option<&[usize]>, stroke_subpath: bool) -> &'static str {
    match command {
        "edit.defineCustomShape" => "Shape Name",
        "path.toSelection" => "Make Selection",
        "path.fill" if subpaths.is_some_and(|s| s.len() == 1) => "Fill Subpath",
        "path.fill" => "Fill Path",
        "path.stroke" if stroke_subpath => "Stroke Subpath",
        "path.stroke" => "Stroke Path",
        "path.clippingPath.set" => "Clipping Path",
        "path.transform" => "Transform Path",
        "path.set" => "New Path",
        _ => "Make Work Path",
    }
}

/// OK in a dialog of this family: runs the command with the confirmed values. A combining Make
/// Selection mode without a selection runs `replace`. OK in Make Selection deselects and hides the
/// path, as ⌘↩ does (#6079); a new selection is the History step Selection Change, as in Photoshop
/// (#12917). Fill Path's settings and Stroke Path's Tool and Simulate Pressure are remembered only after the
/// command ran.
/// [`check`] ran the command and named the step; this runs what follows a passed check. A path of
/// which only some parts were used stays targeted (#29267).
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    match result.key.as_str() {
        "path.toSelection" if result.fields.text(SUBPATHS).is_none() => {
            let name = result.fields.text("name").unwrap_or_default().to_string();
            // The dialog's own target decides what "layer" means, not the panel's current selection.
            let saved = result.fields.bool("saved") == Some(true);
            crate::vector_ui::deselect_loaded_target(app, &name, saved);
        }
        "path.fill" => remember_fill(app, ctx, &result),
        "path.stroke" => result.remember(ctx),
        "path.set" => {
            let name = result.fields.text("name").map(str::trim).unwrap_or_default();
            if !name.is_empty() {
                app.ui.selected_path_saved = name == "layer";
                app.ui.selected_path = Some(name.to_owned());
                app.ui.direct_selection.escape_hidden = None;
                app.ui.freeform_enter_ready = None;
                app.ui.direct_selection.escape_work = None;
                crate::direct_select::clear_stale_escape(app);
            }
        }
        _ => {}
    }
}

/// OK held in a dialog of this family: runs the command, so a refusal keeps the dialog open with
/// its message and leaves the previous step unrenamed. A new selection's step is named here, as
/// it belongs to the step the command added.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let Some(params) = command_params(app, result) else { return Ok(()) };
    // An empty or spaces-only shape name: the "Shape Name" alert, over the dialog, which stays open (#14291). The Edit
    // menu's dialog has this key too, so both openers come here.
    if result.key == "edit.defineCustomShape"
        && params.get("name").and_then(Value::as_str).and_then(photocraft_engine::edit_menu_cmds::custom_shape_name).is_none()
    {
        let message = tl!("You must specify a name for the shape.");
        crate::dialogs::alerts::show(app, Alert::new(tl!("Shape Name"), message));
        return Err(Label::from(message));
    }
    if result.key == "path.set" {
        let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
        if name.is_empty() {
            return Err(Label::from(tl!("Enter a name for the new path.")));
        }
        if name.eq_ignore_ascii_case("work") || name == "Work Path" {
            return Err(Label::from(tl!("That name is reserved for the Work Path. Enter another name for the new path.")));
        }
        if app.session.active().is_some_and(|st| st.doc.paths.iter().any(|p| p.name == name)) {
            return Err(Label::from(tl!("A path with that name already exists.")));
        }
    }
    // A second shape of a taken name keys both shapes by group and position: the Shapes panel's selection and the
    // Custom Shape tool's shape get their shapes' new keys, as after a panel rename (#14291).
    let chosen = (result.key == "edit.defineCustomShape").then(|| crate::panels::preset_browser::shapes_before_manager_edit(app, None));
    let revision = app.session.active().map(|st| st.revision);
    if result.key == "path.stroke" {
        return stroke(app, params).map_err(Label::from);
    }
    app.run(result.key.as_str(), params).map_err(Label::from)?;
    if let Some(chosen) = chosen {
        crate::panels::preset_browser::keep_chosen_shapes(app, chosen);
    }
    if result.key == "path.toSelection" {
        name_make_selection_step(app, revision);
    }
    Ok(())
}

/// Runs `path.stroke` with the brush of the tool it names, not the live brush (the last brush tool's,
/// #16182), and puts the live brush back after. Clone Stamp and Healing Brush without a source point
/// are refused here in the user's words, not the command's (#29338).
pub(crate) fn stroke(app: &mut PhotocraftApp, mut params: Value) -> Result<(), String> {
    let tool = params.get("tool").and_then(Value::as_str).unwrap_or("brush");
    let Some(&(_, _, tool)) = STROKE_TOOLS.iter().find(|(key, _, _)| *key == tool) else { return app.run("path.stroke", params).map(drop) };
    if matches!(tool, Tool::CloneStamp | Tool::Healing) && app.session.presets().clone.active().source.is_none() {
        let message = if cfg!(target_os = "macos") {
            tl!("No source point is set. Option-click the image with the Clone Stamp or Healing Brush to set one.")
        } else {
            tl!("No source point is set. Alt-click the image with the Clone Stamp or Healing Brush to set one.")
        };
        return Err(message.to_string());
    }
    let brush = crate::paint_mouse::tool_brush(app, tool);
    // Capture the chosen tool's mode in the command so Action replay keeps it too.
    if tool == Tool::SpotHealing
        && let Some(fields) = params.as_object_mut()
    {
        fields.entry("mode").or_insert_with(|| json!(app.ui.tool_options.spot_mode));
    }
    if tool == Tool::QuickSelection
        && let Some(fields) = params.as_object_mut()
    {
        let o = &app.ui.tool_options;
        let mode = match o.quick_selection_mode {
            crate::state::QuickSelectionMode::New => "replace",
            crate::state::QuickSelectionMode::Add => "add",
            crate::state::QuickSelectionMode::Subtract => "subtract",
        };
        fields.entry("size").or_insert_with(|| json!(brush.size));
        fields.entry("mode").or_insert_with(|| json!(mode));
        fields.entry("sampleAllLayers").or_insert_with(|| json!(o.sample_all.quick_selection));
        fields.entry("enhanceEdge").or_insert_with(|| json!(o.enhance_edge));
    }
    let live = std::mem::replace(&mut *app.session.tools.brush, brush);
    let result = app.run("path.stroke", params);
    *app.session.tools.brush = live;
    result.map(drop)
}

/// The engine parameters a dialog's confirmed values make; `None` for a key the family does not own.
fn command_params(app: &PhotocraftApp, result: &ParamResult) -> Option<Value> {
    let key = result.key.as_str();
    let f = &result.fields;
    let num = |k: &str, default: f64| f.number(k).unwrap_or(default);
    let name = f.text("name").unwrap_or_default().to_string();
    let round1 = |v: f64| (v * 10.0).round() / 10.0;
    let mut params = match key {
        // This family also confirms the Edit menu's dialog, which leaves path resolution to
        // the command. Only the Pen opener supplies an explicit path; do not invent an empty name.
        "edit.defineCustomShape" => match f.text("path") {
            Some(path) => json!({"path": path, "name": name}),
            None => json!({"name": name}),
        },
        "path.toSelection" => {
            let has_selection = app.session.active().is_some_and(|st| st.doc.selection.is_some());
            let mode = f.text("mode").filter(|_| has_selection).unwrap_or("replace");
            json!({"name": name, "feather": round1(num("feather", 0.0)), "antiAlias": f.bool("antiAlias").unwrap_or(true), "mode": mode})
        }
        "path.fill" => {
            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let contents = f.text("contents").unwrap_or("foreground");
            let mut fill = json!({
                "name": name,
                "contents": contents,
                "mode": f.text("mode").unwrap_or(BlendMode::Normal.key()),
                "opacity": num("opacity", 100.0),
                "preserveTransparency": f.bool(PRESERVE).unwrap_or(false),
                "feather": round1(num("feather", 0.0)),
                "antiAlias": !hard_edges_only(app) && f.bool("antiAlias").unwrap_or(true),
            });
            if let Some([r, g, b]) = f.color("color").filter(|_| contents == "color") {
                fill["color"] = json!(format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b)));
            }
            fill
        }
        "path.stroke" => json!({"name": name, "tool": f.text("tool").unwrap_or("brush"), "simulatePressure": f.bool("simulatePressure").unwrap_or(false)}),
        "path.clippingPath.set" => json!({"name": name, "flatness": num("flatness", 0.0)}),
        "path.transform" => json!({
            "name": name,
            "translateX": num("translateX", 0.0),
            "translateY": num("translateY", 0.0),
            "scaleX": num("scaleX", 1.0),
            "scaleY": num("scaleY", 1.0),
            "angle": num("angle", 0.0),
        }),
        "path.set" => {
            let trimmed = name.trim();
            let mut set = json!({"name": trimmed, "path": {"subpaths": []}, "historyName": "New Path"});
            if trimmed == "layer" {
                set["saved"] = json!(true);
            }
            set
        }
        "select.toWorkPath" => json!({"tolerance": num("tolerance", 2.0)}),
        _ => return None,
    };
    if let Some(list) = f.text(SUBPATHS).filter(|_| matches!(key, "path.fill" | "path.stroke" | "path.toSelection")) {
        // Only this module writes the list; a part that is not an index is dropped, and the command refuses an empty or
        // out-of-range list.
        let subpaths: Vec<u64> = list.split(',').filter_map(|i| i.trim().parse().ok()).collect();
        params[SUBPATHS] = json!(subpaths);
    }
    if f.bool("saved") == Some(true) {
        params["saved"] = json!(true);
    }
    Some(params)
}

/// Each of the dialog's four operations is the History step Selection Change (#12917, #29288). Only a
/// step this run added is renamed: `revision` is from before it.
pub(crate) fn name_make_selection_step(app: &mut PhotocraftApp, revision: Option<u64>) {
    if let Some(st) = app.session.active_mut().filter(|st| Some(st.revision) != revision) {
        st.history.set_current_label("Selection Change");
    }
}

/// The Pen options bar's Make Selection (Path mode, #5703): the canvas menu's Make Selection…
/// dialog for the path being drawn (committed first, as the menu does) or the active path.
pub(crate) fn make_selection(app: &mut PhotocraftApp) -> Result<(), String> {
    let pending = pen_pending(app);
    // Where `pen_commit` puts the path being drawn: a shape layer or the targeted vector mask,
    // else the Paths panel path it adds to (a selected saved path, or the Work Path), which it
    // selects so it is the active path.
    let pending_layer =
        pending && (app.ui.tool_options.vector_mode == craft::draw::ui::VectorMode::Shape || crate::vector_ui::targeted_vector_mask(app).is_some());
    if pending && !crate::vector_ui::pen_commit(app, false) {
        return Err(app.ui.status.clone());
    }
    let name = if pending_layer { Some("layer".to_string()) } else { crate::vector_ui::active_path_name(app) }
        .ok_or_else(|| "No path is available for this action".to_string())?;
    let saved = !pending_layer && crate::vector_ui::active_path_is_saved(app);
    open_target(app, "path.toSelection", &name, saved);
    Ok(())
}

#[cfg(test)]
#[path = "define_custom_shape_alert_tests.rs"]
mod define_custom_shape_alert_tests;

#[cfg(test)]
#[path = "fill_path_title_tests.rs"]
mod fill_path_title_tests;

#[cfg(test)]
#[path = "stroke_subpath_title_tests.rs"]
mod stroke_subpath_title_tests;

#[cfg(test)]
#[path = "stroke_path_eyedropper_tests.rs"]
mod stroke_path_eyedropper_tests;
