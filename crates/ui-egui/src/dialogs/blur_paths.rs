//! Filter › Blur Gallery › Path Blur: the paths the blur follows are drawn on the image (#1759).
//!
//! The paths are the framework's `BlurPaths`: the dialog row shows `BlurPathsPanel` (its hint) and the canvas body shows
//! `BlurPathsOverlay`. This module is the glue to the app, beside [`crate::blur_pins`], whose bounds it shares: the
//! dialog's fields in the engine's command shape, and the row and the overlay that read and write them.
//!
//! The fields hold what the command takes: `paths` (a JSON array, `FieldValue::Json`) of `{points, speed, taper}` with
//! the points as fractions of the filter's bounds. `selected` and `selectedPoint` are the selected path and point (-1
//! for none), shared by the row and the overlay, which run in different passes. The dialog's Speed and Taper rows
//! (`speed`, `taper`) show the selected path's values and edit them; with no path selected they are what the next path
//! drawn takes. `shownSpeed` and `shownTaper` hold what the rows were last given, so a row that differs from them was
//! edited, by hand or by `ui.dialog.set`, and its value goes to the selected path; otherwise the rows follow the path.
//! None of these keys but `paths`, `speed` and `taper` is a command parameter, and the dialog sends none of them.
//!
//! The dialog is modal and keeps the keyboard, so the paths' keys (Delete, the arrows) are read by the row while no
//! control holds the keyboard; a press on the image that changes the paths or the selection gives the keyboard up.
//!
//! Which paths the fields stand for is the engine's reading of them (`filters_ext::path_blur`): an empty list is no
//! path; a list with at least one entry the engine can read is those entries; anything else is the one straight path
//! of `startX`, `startY`, `endX`, `endY`, `speed` and `taper`.

use craft::imaging::ui::blur_paths::{BlurPath, BlurPaths, BlurPathsCommand, BlurPathsOverlay, BlurPathsPanel, DEFAULT_SPEED, MAX_PATHS, MAX_POINTS};
use craft::ui::contract::{Bind, Show as _};
use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param};
use serde_json::{Map, Value, json};

use photocraft_engine::smart_cmds::{PIN_SPACE, PIN_SPACE_OBJECT};

use crate::PhotocraftApp;

pub const COMMAND: &str = "filter.blurGallery.pathBlur";

const PATHS: &str = "paths";
const SELECTED: &str = "selected";
const POINT: &str = "selectedPoint";
const SPEED: &str = "speed";
const TAPER: &str = "taper";
const SHOWN_SPEED: &str = "shownSpeed";
const SHOWN_TAPER: &str = "shownTaper";
/// The rows of the one straight path the command takes without `paths`. The path is drawn on the image instead.
const LINE_ROWS: [&str; 4] = ["startX", "startY", "endX", "endY"];

/// Whether `command` is Path Blur, whose dialog is this workspace.
pub fn handles(command: &str) -> bool {
    command == COMMAND
}

/// One path the engine can read (`photocraft_algo::BlurPath`), with the numbers as the entry gives them.
fn path_of(entry: &Value) -> Option<BlurPath> {
    serde_json::from_value::<photocraft_algo::BlurPath>(entry.clone()).ok()?;
    let number = |key: &str, default: f64| entry.get(key).and_then(Value::as_f64).unwrap_or(default);
    let points = entry
        .get("points")
        .and_then(Value::as_array)
        .map(|points| points.iter().take(MAX_POINTS).filter_map(|point| Some([point.get(0)?.as_f64()?, point.get(1)?.as_f64()?])).collect())
        // The engine gives an entry without points its straight path.
        .unwrap_or_else(|| BlurPath::straight().points);
    Some(BlurPath::new(points, number(SPEED, DEFAULT_SPEED), number(TAPER, 0.0)))
}

/// The paths `fields` stand for, as the engine reads them (see the module's head), before they are cleaned.
fn read_paths(fields: &DialogFields) -> Vec<BlurPath> {
    let number = |key: &str, default: f64| fields.number(key).filter(|value| value.is_finite()).unwrap_or(default);
    let listed = fields.get(PATHS).and_then(|list| serde_json::to_value(list).ok());
    if let Some(Value::Array(list)) = &listed {
        let read: Vec<BlurPath> = list.iter().filter_map(path_of).take(MAX_PATHS).collect();
        if list.is_empty() || !read.is_empty() {
            return read;
        }
    }
    let line = vec![[number("startX", 0.2), number("startY", 0.5)], [number("endX", 0.8), number("endY", 0.5)]];
    vec![BlurPath::new(line, number(SPEED, DEFAULT_SPEED), number(TAPER, 0.0))]
}

/// The paths in `fields`, cleaned, over `bounds`, with the Speed and Taper rows' edits on the selected path. A dialog
/// that holds no selection yet (it was just opened) has its first path selected.
pub(crate) fn paths_of(fields: &DialogFields, bounds: [f64; 4]) -> BlurPaths {
    let number = |key: &str| fields.number(key).filter(|value| value.is_finite());
    let index = |key: &str| fields.int(key).and_then(|index| usize::try_from(index).ok());
    let mut paths = BlurPaths::empty(bounds);
    paths.paths = read_paths(fields);
    paths.selected = if fields.contains(SELECTED) { index(SELECTED) } else { Some(0) };
    paths.point = index(POINT);
    paths.speed = number(SPEED).unwrap_or(DEFAULT_SPEED);
    paths.taper = number(TAPER).unwrap_or(0.0);
    // A row that no longer shows what it was given was edited: its value is the selected path's.
    if let Some(path) = paths.selected.and_then(|selected| paths.paths.get_mut(selected)) {
        if let (Some(row), Some(shown)) = (number(SPEED), number(SHOWN_SPEED))
            && row != shown
        {
            path.speed = row;
        }
        if let (Some(row), Some(shown)) = (number(TAPER), number(SHOWN_TAPER))
            && row != shown
        {
            path.taper = row;
        }
    }
    paths.clean();
    paths
}

/// One path as the command takes it.
fn path_json(path: &BlurPath) -> Value {
    json!({"points": path.points, "speed": path.speed, "taper": path.taper})
}

/// The fields `paths` map to: the command's `paths`, the selection, and the Speed and Taper rows with what they were
/// given (the selected path's values, else the ones the next path takes).
fn fields_of(paths: &BlurPaths) -> [(&'static str, FieldValue); 7] {
    let (speed, taper) = paths.selected_path().map_or((paths.speed, paths.taper), |path| (path.speed, path.taper));
    let index = |index: Option<usize>| FieldValue::Int(index.and_then(|index| i64::try_from(index).ok()).unwrap_or(-1));
    [
        (PATHS, FieldValue::Json(Value::Array(paths.paths.iter().map(path_json).collect()))),
        (SELECTED, index(paths.selected)),
        (POINT, index(paths.point)),
        (SPEED, FieldValue::Number(speed)),
        (TAPER, FieldValue::Number(taper)),
        (SHOWN_SPEED, FieldValue::Number(speed)),
        (SHOWN_TAPER, FieldValue::Number(taper)),
    ]
}

/// Whether `held` already is `value`: a number row may hold a whole number as an integer.
fn holds(held: Option<&FieldValue>, value: &FieldValue) -> bool {
    match (held, value) {
        (Some(FieldValue::Int(held)), FieldValue::Number(value)) => *held as f64 == *value,
        (Some(held), value) => held == value,
        (None, _) => false,
    }
}

/// Writes `paths` to `fields`, touching only the fields that change, so a pass that changes nothing leaves the dialog
/// as it is.
fn store(paths: &BlurPaths, fields: &mut DialogFields) {
    for (key, value) in fields_of(paths) {
        if !holds(fields.get(key), &value) {
            fields.set(key, value);
        }
    }
}

/// The dialog's rows for Path Blur: Speed and Taper stay, the rows of the one straight path go (the path is drawn on
/// the image), and the paths' row comes last. `bounds` are a new filter's (the object's on a Smart Object) and `canvas`
/// the canvas's, for a saved filter whose paths are fractions of it.
pub(crate) fn rows(params: &mut Vec<Param>, bounds: [f64; 4], canvas: [f64; 4], on_object: bool) {
    params.retain(|param| !LINE_ROWS.contains(&param.key.as_str()) && param.key != PATHS);
    let row = Param::custom(PATHS, tl!("Blur Paths"), move |ui, fields, cx| {
        let bounds = if crate::blur_pins::object_space(fields) { bounds } else { canvas };
        // A new filter on a Smart Object states that its paths are fractions of the object.
        if on_object && !fields.contains(PIN_SPACE) {
            fields.set(PIN_SPACE, FieldValue::Text(PIN_SPACE_OBJECT.to_owned()));
        }
        let mut paths = paths_of(fields, bounds);
        keys(ui, &mut paths);
        // The Speed and Taper rows above are the selected path's.
        let mut panel = BlurPathsPanel::new(&mut paths).values(false);
        if let Some(canvas) = cx.canvas() {
            panel = panel.canvas(canvas);
        }
        let response = panel.show(ui).response;
        store(&paths, fields);
        response
    })
    // Each opening starts from the command's straight path, as the other Blur Gallery dialogs start from one pin.
    .not_remembered();
    params.push(row);
}

/// The keys of the paths while no control holds the keyboard, which is so after a press on the image (see
/// [`overlay`]): Delete or Backspace removes the selected path, and the arrow keys move the selected point one document
/// pixel, ten with Shift. The dialog is modal, so the canvas itself never has the keyboard while it is open.
fn keys(ui: &egui::Ui, paths: &mut BlurPaths) {
    if ui.ctx().memory(|memory| memory.focused().is_some()) {
        return;
    }
    let (delete, by, far) = ui.input(|input| {
        let step = |key, x: f64, y: f64| if input.key_pressed(key) { [x, y] } else { [0.0, 0.0] };
        let moves = [
            step(egui::Key::ArrowLeft, -1.0, 0.0),
            step(egui::Key::ArrowRight, 1.0, 0.0),
            step(egui::Key::ArrowUp, 0.0, -1.0),
            step(egui::Key::ArrowDown, 0.0, 1.0),
        ];
        let by = moves.iter().fold([0.0, 0.0], |sum, step| [sum[0] + step[0], sum[1] + step[1]]);
        let plain = !(input.modifiers.command || input.modifiers.ctrl || input.modifiers.alt);
        (plain && (input.key_pressed(egui::Key::Delete) || input.key_pressed(egui::Key::Backspace)), if plain { by } else { [0.0, 0.0] }, input.modifiers.shift)
    });
    if delete {
        BlurPathsCommand::DeletePath.apply(paths);
        return;
    }
    if by == [0.0, 0.0] {
        return;
    }
    let (width, height) = (paths.bounds[2] - paths.bounds[0], paths.bounds[3] - paths.bounds[1]);
    let distance = if far { 10.0 } else { 1.0 };
    let Some(point) = paths.selected.zip(paths.point).and_then(|(path, point)| paths.paths.get_mut(path)?.points.get_mut(point)) else { return };
    if width > 0.0 && height > 0.0 {
        *point = [(point[0] + by[0] * distance / width).clamp(0.0, 1.0), (point[1] + by[1] * distance / height).clamp(0.0, 1.0)];
    }
}

/// Opening a saved smart filter's dialog on `recorded` params: its paths, which the rows alone do not carry.
pub(crate) fn seed_saved(fields: &mut DialogFields, command: &str, recorded: &Map<String, Value>) {
    if !handles(command) {
        return;
    }
    if let Some(paths) = recorded.get(PATHS).filter(|paths| paths.is_array()) {
        fields.set(PATHS, FieldValue::Json(paths.clone()));
    }
    for key in LINE_ROWS {
        if let Some(value) = recorded.get(key).and_then(Value::as_f64) {
            fields.set(key, FieldValue::Number(value));
        }
    }
}

/// The paths over the canvas while the Path Blur dialog is the top dialog. Called among the canvas body's controls with
/// the canvas's rect. Each pass reads the paths from the dialog's fields and writes back only what its own edit
/// changed, so a second pass in one frame applies only the input it has.
pub(crate) fn overlay(app: &mut PhotocraftApp, ui: &mut egui::Ui, at: egui::Rect) {
    let top = app.framework.dialogs.stack().top();
    let open = app.framework.dialogs.get::<HostedParamDialog>().filter(|d| Some(d.id()) == top).filter(|d| d.key().is_some_and(handles));
    let Some(object) = open.map(|d| crate::blur_pins::object_space(d.fields())) else { return };
    let Some(bounds) = crate::blur_pins::document_bounds(app, object) else { return };
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedParamDialog>() else { return };
    let mut paths = paths_of(dialog.fields(), bounds);
    let before = paths.clone();
    BlurPathsOverlay::new(tl!("Blur Paths"), Bind::bound(&mut paths)).show_at(ui, at);
    if paths != before {
        // The press was on the image: the keys are the paths' now (see `keys`), not those of the row that had them.
        ui.ctx().memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
        for (key, value) in fields_of(&paths) {
            if !holds(dialog.fields().get(key), &value) {
                dialog.set_field(key, value);
            }
        }
    }
}

/// Preview proxies run at 1/`k` of the document: each path's speed is a length in document pixels and scales with
/// them, as the top-level pixel params do. Taper is a percentage and the points are fractions; they stay.
pub fn scale_for_proxy(params: &mut Value, k: u32) {
    if k <= 1 {
        return;
    }
    let Some(list) = params.get_mut(PATHS).and_then(Value::as_array_mut) else { return };
    for path in list.iter_mut().filter_map(Value::as_object_mut) {
        if let Some(speed) = path.get(SPEED).and_then(Value::as_f64) {
            path.insert(SPEED.to_owned(), json!(speed / f64::from(k)));
        }
    }
}
