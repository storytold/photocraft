//! The path dialogs of the Pen's canvas menu, the Paths panel and the Pen options bar: Make
//! Selection, Stroke Path, Fill Path, Clipping Path, Transform Path, Define Custom Shape and Make
//! Work Path. Each is a `ParamDialog` opened through `dialogs::params::open_param`, which gives it
//! the remembered-values key `photocraft.<command>`. Only Stroke Path's Simulate Pressure is
//! remembered (#10527); every other row opens at its default.

use craft::ui::contract::Bind;
use craft::ui::dialog::Alert;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use serde_json::{Value, json};

use super::pen_pending;
use crate::PhotocraftApp;
use crate::state::Tool;

/// The commands this family's dialogs run.
const COMMANDS: [&str; 7] =
    ["edit.defineCustomShape", "path.toSelection", "path.fill", "path.stroke", "path.clippingPath.set", "path.transform", "select.toWorkPath"];

/// The brush-based tools Stroke Path can stroke with: `path.stroke`'s `tool`, its label and the tool
/// whose brush it paints with.
const STROKE_TOOLS: [(&str, &str, Tool); 17] = [
    ("brush", "Brush", Tool::Brush),
    ("pencil", "Pencil", Tool::Pencil),
    ("eraser", "Eraser", Tool::Eraser),
    ("backgroundEraser", "Background Eraser", Tool::BackgroundEraser),
    ("cloneStamp", "Clone Stamp", Tool::CloneStamp),
    ("patternStamp", "Pattern Stamp", Tool::PatternStamp),
    ("healingBrush", "Healing Brush", Tool::Healing),
    ("spotHealingBrush", "Spot Healing Brush", Tool::SpotHealing),
    ("historyBrush", "History Brush", Tool::HistoryBrush),
    ("blur", "Blur", Tool::Blur),
    ("sharpen", "Sharpen", Tool::Sharpen),
    ("smudge", "Smudge", Tool::Smudge),
    ("dodge", "Dodge", Tool::Dodge),
    ("burn", "Burn", Tool::Burn),
    ("sponge", "Sponge", Tool::Sponge),
    ("colorReplacement", "Color Replacement", Tool::ColorReplacement),
    ("mixerBrush", "Mixer Brush", Tool::MixerBrush),
];

/// The Make Selection operations, in Photoshop's order: (`path.toSelection` mode, label).
const MAKE_SELECTION_OPERATIONS: [(&str, &str); 4] =
    [("replace", "New Selection"), ("add", "Add to Selection"), ("subtract", "Subtract from Selection"), ("intersect", "Intersect with Selection")];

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
    let mut mode = plain("mode", "Operation", ParamKind::radio(operations, Some("replace".into())));
    if !has_selection {
        mode = mode.disabled_options(["add", "subtract", "intersect"]);
    }
    vec![
        Param::section(tl!("Rendering").to_string()),
        number("feather", "Feather Radius (pixels):", (0.0, 250.0), 0.0, 1),
        plain("antiAlias", "Anti-aliased", ParamKind::bool(true)),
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

/// The Fill Path dialog's Opacity reader for plain numbers, the second reader behind the row's own
/// (`or_parse`): the row's reader takes relative input and expressions (`+10`, `*2`, `100/4`) against
/// the value the edit started from and plain ASCII numbers first. This one reads what it rejects:
/// supported locale digits, one leading minus sign and the region's decimal mark (#29246). Any
/// other character, the other region's decimal mark and letters included, and malformed text (a
/// second decimal mark) is rejected so the previous value stays, as before this row had its own
/// reader; a typed -5 is held to 1 with the range alert, and a fraction is rounded by the row's
/// whole-number rule with the alert.
pub(super) fn opacity_typed_signed(text: &str, decimal: char) -> Option<f64> {
    let mut kept = String::new();
    for c in text.trim().chars() {
        if c == '-' {
            kept.push('-');
        } else if c == decimal {
            kept.push('.');
        } else {
            kept.push(craft_i18n::decimal_digit(c)?.ascii());
        }
    }
    if !kept.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    kept.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn fill_params(app: &PhotocraftApp) -> Vec<Param> {
    let fg = app.session.tools.foreground;
    // Opacity is a whole-number field from 1 to 100 with the range alert, as Edit › Fill's is
    // (#14649, #17483, #29246). The reader takes the app's decimal mark, so -5 gives 1 and a typed
    // fraction rounds with the alert, which names the bounds without the unit. The row's own reader
    // keeps relative input and arithmetic (`+10`, `*2`, `100/4`) against the edit-start value, as
    // before this row had its own codec; `opacity_typed_signed` reads only what it rejects. The
    // other mark is not filtered out on insertion (no `numeric_only`): both readers reject it, so
    // the previous value stays as it did before this row had its own reader.
    let reader = craft::ui::runtime::env::Env::of_root(app.ctx()).units().reader(None);
    let format = app.framework.host().i18n_shared().map(|i18n| i18n.format()).unwrap_or_else(|| crate::i18n::framework_i18n().format());
    let decimal = format.separators().0;
    let opacity_codec = craft::behavior::NumberCodec::new(reader.clone().decimal(decimal), 0).or_parse(move |text| opacity_typed_signed(text, decimal));
    let feather_codec = {
        let r = reader.decimal(decimal);
        craft::behavior::NumberCodec::new(r.clone(), 1).or_parse(move |text| feather_units_typed(text, r.clone()))
    };
    vec![
        plain("color", "Color:", ParamKind::color(Some([fg[0], fg[1], fg[2]]))),
        plain("opacity", "Opacity:", ParamKind::number(Some(1.0), Some(100.0), 100.0, 1.0, 0)).whole_only().codec(opacity_codec).alert_without_unit(),
        plain("feather", "Feather Radius (pixels):", ParamKind::number(Some(0.0), Some(250.0), 0.0, 1.0, 1)).codec(feather_codec),
        plain("antiAlias", "Anti-aliased", ParamKind::bool(true)),
    ]
}

/// Photoshop's Stroke Path dialog: the brush-based tool to stroke with (painting with that tool's
/// current options) and Simulate Pressure, the one remembered row (#2978, #10527).
fn stroke_params(_: &PhotocraftApp) -> Vec<Param> {
    let tools = STROKE_TOOLS.iter().map(|(key, label, _)| (key.to_string(), tl!(label).to_string().into())).collect();
    vec![
        plain("tool", "Tool:", ParamKind::choice(tools, Some("brush".into()))),
        Param::new("simulatePressure", tl!("Simulate Pressure").to_string(), ParamKind::bool(false)),
    ]
}

fn clipping_params(_: &PhotocraftApp) -> Vec<Param> {
    vec![number("flatness", "Flatness:", (0.0, 100.0), 0.0, 1)]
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
    vec![number("tolerance", "Tolerance:", (0.5, 10.0), 2.0, 1)]
}

/// Opens the dialog of `command` for the path `name` (the Paths panel menu, Alt-click on its Stroke
/// button, the Pen's canvas menu). `name` is unused by Make Work Path, which acts on the selection.
pub(crate) fn open(app: &mut PhotocraftApp, command: &str, name: &str) {
    open_with(app, command, name, None, false);
}

/// [`open`] for a path that may be a saved path called "layer": `saved` rides along as `"saved": true`, so the
/// command the dialog runs addresses that path and not the active layer's, which a bare "layer" means (#21546).
pub(crate) fn open_target(app: &mut PhotocraftApp, command: &str, name: &str, saved: bool) {
    open_with(app, command, name, None, saved);
}

/// Path Selection's Fill Subpath… and Stroke Subpath… (#13289): the dialog of `command` for the subpaths `subpaths`
/// of the path `name` only.
pub(crate) fn open_subpaths(app: &mut PhotocraftApp, command: &str, name: &str, subpaths: &[usize], saved: bool) {
    open_with(app, command, name, Some(subpaths), saved);
}

/// The key of the subpaths a dialog acts on, as their indices joined by commas; absent for the whole path.
const SUBPATHS: &str = "subpaths";

fn open_with(app: &mut PhotocraftApp, command: &str, name: &str, subpaths: Option<&[usize]>, saved: bool) {
    let build: fn(&PhotocraftApp) -> Vec<Param> = match command {
        "edit.defineCustomShape" => define_custom_shape,
        "path.toSelection" => make_selection_params,
        "path.fill" => fill_params,
        "path.stroke" => stroke_params,
        "path.clippingPath.set" => clipping_params,
        "path.transform" => transform_params,
        "select.toWorkPath" => work_path_params,
        _ => return,
    };
    let mut fields = DialogFields::new();
    match command {
        "select.toWorkPath" => {}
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
    let mut rows = build(app);
    if command == "edit.defineCustomShape" {
        rows.insert(0, crate::filter_dialog::custom_shape_preview_row(app, Some(name)));
    }
    let key = command.to_owned();
    let title = title(command);
    crate::dialogs::params::open_param(app, command, fields, Value::Null, move |fields: &mut DialogFields| {
        ParamDialog::command(key.clone(), tl!(title).to_string(), rows.clone()).values(Bind::bound(fields)).opens_on_field(key == "edit.defineCustomShape")
    });
}

/// The dialog title, including the dedicated naming form used by Define Custom Shape.
fn title(command: &str) -> &'static str {
    match command {
        "edit.defineCustomShape" => "Shape Name",
        "path.toSelection" => "Make Selection",
        "path.fill" => "Fill Path",
        "path.stroke" => "Stroke Path",
        "path.clippingPath.set" => "Clipping Path",
        "path.transform" => "Transform Path",
        _ => "Make Work Path",
    }
}

/// OK in a dialog of this family: runs the command with the confirmed values. A combining Make
/// Selection mode without a selection runs `replace`. OK in Make Selection deselects and hides the
/// path, as ⌘↩ does (#6079); a new selection is the History step Selection Change, as in Photoshop
/// (#12917). Simulate Pressure is remembered only after the stroke ran. [`check`] ran the command
/// and named the step; this runs what follows a passed check.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    match result.key.as_str() {
        "path.toSelection" => {
            let name = result.fields.text("name").unwrap_or_default().to_string();
            crate::vector_ui::deselect_loaded_path(app, &name);
        }
        "path.stroke" => result.remember(ctx),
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
    // A second shape of a taken name keys both shapes by group and position: the Shapes panel's selection and the
    // Custom Shape tool's shape get their shapes' new keys, as after a panel rename (#14291).
    let chosen = (result.key == "edit.defineCustomShape").then(|| crate::panels::preset_browser::shapes_before_manager_edit(app, None));
    let revision = app.session.active().map(|st| st.revision);
    if result.key == "path.stroke" {
        return stroke(app, params).map_err(Label::from);
    }
    app.run(result.key.as_str(), params.clone()).map_err(Label::from)?;
    if let Some(chosen) = chosen {
        crate::panels::preset_browser::keep_chosen_shapes(app, chosen);
    }
    if result.key == "path.toSelection" {
        name_make_selection_step(app, &params, revision);
    }
    Ok(())
}

/// Runs `path.stroke` with the brush of the tool it names, not the live brush (the last brush tool's,
/// #16182), and puts the live brush back after.
pub(crate) fn stroke(app: &mut PhotocraftApp, params: Value) -> Result<(), String> {
    let tool = params.get("tool").and_then(Value::as_str).unwrap_or("brush");
    let Some(&(_, _, tool)) = STROKE_TOOLS.iter().find(|(key, _, _)| *key == tool) else { return app.run("path.stroke", params).map(drop) };
    let brush = crate::paint_mouse::tool_brush(app, tool);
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
            let [r, g, b] = f.color("color").unwrap_or([0.0; 3]);
            json!({
                "name": name,
                "color": format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b)),
                "opacity": num("opacity", 100.0),
                "feather": round1(num("feather", 0.0)),
                "antiAlias": f.bool("antiAlias").unwrap_or(true),
            })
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
        "select.toWorkPath" => json!({"tolerance": num("tolerance", 2.0)}),
        _ => return None,
    };
    if let Some(list) = f.text(SUBPATHS).filter(|_| matches!(key, "path.fill" | "path.stroke")) {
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

/// A new selection is the History step Selection Change. The combining operations keep the
/// engine's Make Selection (not measured). Only a step this run added is renamed: `revision` is from
/// before it.
fn name_make_selection_step(app: &mut PhotocraftApp, params: &Value, revision: Option<u64>) {
    if params.get("mode").and_then(Value::as_str).is_some_and(|m| m != "replace") {
        return;
    }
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
