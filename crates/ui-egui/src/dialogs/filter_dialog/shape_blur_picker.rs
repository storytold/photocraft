//! #31908: the Shape row of the Shape Blur dialog picks from the custom shape library. Its field shows the current
//! shape's thumbnail and name, and its popup lists the library's groups, closed each time the dialog opens, with a
//! thumbnail for every shape, as the Custom Shape tool's picker shows them.
//!
//! A picked shape is held as #31907 holds the library shape of a smart filter: `shape` is [`LIBRARY_SHAPE`], and
//! `shapeName`, `shapePath` and `shapeId` carry it, so OK and the preview send the shape's own outline. [`SHAPE_KEY`]
//! names its thumbnail. A built-in `shape` of a recorded step or a smart filter is shown by name and sent unchanged
//! until a thumbnail is clicked.

use std::sync::{Arc, Mutex, PoisonError};

use craft::ui::contract::Bind;
use craft::ui::list::{ThumbPoints, ThumbSize};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind};
use craft::ui::patterns::presets::{DefaultOpen, PickerField, PresetPicker, PresetRowMenu, PresetState};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use photocraft_engine::presets::shapes::ShapePreset;
use serde_json::{Map, Value};

use super::rows::{LIBRARY_SHAPE, LIBRARY_SHAPE_KEYS, SHAPE_BLUR, holds_library_shape};
use crate::PhotocraftApp;
use crate::panels::preset_browser::ShapeLibrary;

/// The picker key of the library shape the dialog holds; the command has no such parameter.
pub(crate) const SHAPE_KEY: &str = "__shapeKey";
/// Set in the dialog the menu opens: its OK is remembered. The command has no such parameter.
pub(crate) const REMEMBERED: &str = "__shapeRemembered";
/// The dialog's own keys, which never reach the command.
pub(crate) const PRIVATE_KEYS: [&str; 2] = [SHAPE_KEY, REMEMBERED];

const SHAPE: &str = "shape";
/// The built-in shape of a command that names none.
const DEFAULT_SHAPE: &str = "circle";

/// The side of the field's thumbnail: the Shape preview, larger than the popup's thumbnails.
const FIELD_THUMB: ThumbSize = ThumbSize::Custom(ThumbPoints::new(48));
/// The thumbnails in a row of the popup, as in the reference application.
const COLUMNS: u16 = 9;

/// The built-in shapes of the command, as `(id, label)`.
fn builtin_shapes() -> Vec<(String, Label)> {
    let Some(spec) = photocraft_engine::commands::find(SHAPE_BLUR) else { return Vec::new() };
    Param::parse_list(spec.params)
        .into_iter()
        .find(|param| param.key == SHAPE)
        .and_then(|param| match param.kind {
            ParamKind::Choice { options, .. } => Some(options),
            _ => None,
        })
        .unwrap_or_default()
}

/// What `shape` holds: a built-in shape's id or [`LIBRARY_SHAPE`].
fn token(fields: &DialogFields) -> Option<&str> {
    match fields.get(SHAPE)? {
        FieldValue::Text(shape) => Some(shape),
        FieldValue::Json(Value::String(shape)) => Some(shape),
        _ => None,
    }
}

/// The text under `key`, whether a row or automation wrote it.
fn text<'a>(fields: &'a DialogFields, key: &str) -> Option<&'a str> {
    match fields.get(key)? {
        FieldValue::Text(text) => Some(text),
        FieldValue::Json(Value::String(text)) => Some(text),
        _ => None,
    }
}

/// The row `param` of `command`'s dialog: Shape Blur's Shape as the picker, any other row as it is.
pub(crate) fn row_of(app: &PhotocraftApp, command: &str, param: Param) -> Param {
    if command == SHAPE_BLUR && param.key == SHAPE { row(app, param) } else { param }
}

/// The Shape row in place of the menu of built-in shapes `shape`: the picker over the library of `app`.
fn row(app: &PhotocraftApp, shape: Param) -> Param {
    let library = ShapeLibrary::of(&app.session);
    let builtin = builtin_shapes();
    // A state of its own for each dialog: every group is closed when the dialog opens.
    let state = Arc::new(Mutex::new(PresetState::<String>::new()));
    let name = shape.label.clone();
    Param::custom(SHAPE, shape.label, move |ui, fields, _| draw(ui, fields, &library, &builtin, &state, &name))
        .opens_with(DEFAULT_SHAPE)
        .companions(LIBRARY_SHAPE_KEYS.into_iter().chain(PRIVATE_KEYS))
        .on_set(set)
}

/// The picker: a click on a thumbnail holds that shape.
fn draw(
    ui: &mut egui::Ui,
    fields: &mut DialogFields,
    library: &ShapeLibrary,
    builtin: &[(String, Label)],
    state: &Mutex<PresetState<String>>,
    name: &Label,
) -> egui::Response {
    let source = library.source();
    let current =
        (token(fields) == Some(LIBRARY_SHAPE)).then(|| text(fields, SHAPE_KEY)).flatten().filter(|key| library.shape(key).is_some()).map(str::to_owned);
    let mut value = current.clone();
    let mut held = state.lock().unwrap_or_else(PoisonError::into_inner);
    let mut picker = PresetPicker::new(name.clone(), Bind::bound(&mut value), &source, Bind::bound(&mut *held))
        .field(PickerField::ThumbnailAndName)
        .face_thumb_size(FIELD_THUMB)
        .columns(COLUMNS)
        .default_open(DefaultOpen::None)
        // The dialog only picks: renaming and deleting stay with the Shapes panel.
        .row_menu(PresetRowMenu::Off)
        .keep_open();
    if current.is_none() {
        // A built-in shape, or a library shape this library does not hold: its name alone.
        picker = picker.placeholder(shown_name(fields, builtin));
    }
    let out = picker.show(ui);
    drop(held);
    if let Some(key) = value.filter(|key| current.as_ref() != Some(key) && !ShapeLibrary::is_group(key))
        && let Some(shape) = library.shape(&key)
    {
        hold(fields, &key, shape);
    }
    out.edit.response
}

/// The name of a held shape that has no thumbnail in the picker.
fn shown_name(fields: &DialogFields, builtin: &[(String, Label)]) -> Label {
    match token(fields) {
        Some(LIBRARY_SHAPE) => Label::from(text(fields, "shapeName").filter(|name| !name.is_empty()).unwrap_or(tl!("Custom Shape")).to_owned()),
        Some(shape) => builtin.iter().find(|(id, _)| id == shape).map_or_else(|| Label::from(shape.to_owned()), |(_, label)| label.clone()),
        None => Label::Empty,
    }
}

/// Holds the library `shape` of the picker `key`: its name, its id if it has one, and its outline, which is what the
/// filter blurs with, so two shapes of one name stay apart.
fn hold(fields: &mut DialogFields, key: &str, shape: &ShapePreset) {
    fields.set(SHAPE, LIBRARY_SHAPE);
    fields.set(SHAPE_KEY, key);
    fields.set("shapeName", shape.name.as_str());
    fields.set("shapePath", FieldValue::Json(photocraft_engine::vector_cmds::path_json(&shape.path)));
    match &shape.id {
        Some(id) => fields.set("shapeId", id.as_str()),
        None => drop(fields.remove("shapeId")),
    }
    // What a recorded step said of its own shape's origin.
    fields.remove("shapeOriginType");
}

/// Holds the first shape of `library`; an empty library keeps the built-in shape.
fn hold_first(fields: &mut DialogFields, library: &ShapeLibrary) {
    match library.shapes().next() {
        Some((key, shape)) => hold(fields, key, shape),
        None => fields.set(SHAPE, token(fields).unwrap_or(DEFAULT_SHAPE).to_owned()),
    }
}

/// A value set from outside the row. `shape` takes a built-in shape; `shapeId`, `shapeName` and `shapePath` name a
/// library shape as the command takes it, in place of a picked one.
fn set(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    if key == SHAPE {
        let Value::String(shape) = value else { return Err("shape must be a string".into()) };
        if shape != LIBRARY_SHAPE && !builtin_shapes().iter().any(|(id, _)| *id == shape) {
            return Err(format!("shape: no built-in shape \"{shape}\""));
        }
        fields.set(SHAPE, shape);
        return Ok(());
    }
    if PRIVATE_KEYS.contains(&key) {
        return Err(format!("{key} is the dialog's own"));
    }
    let held = match fields.get(key) {
        Some(FieldValue::Text(held)) => value.as_str() == Some(held),
        Some(FieldValue::Json(held)) => *held == value,
        _ => false,
    };
    if held && token(fields) == Some(LIBRARY_SHAPE) {
        // A recorded step's editor is filled with the values it opened on. Beside a built-in shape the value is a
        // leftover of the library shape held before, and setting it holds that shape again.
        return Ok(());
    }
    if key != "shapeOriginType" {
        if fields.remove(SHAPE_KEY).is_some() {
            // The picked shape goes whole, not only the part being set.
            LIBRARY_SHAPE_KEYS.iter().for_each(|key| drop(fields.remove(key)));
        }
        if !value.is_null() {
            fields.set(SHAPE, LIBRARY_SHAPE);
        }
    }
    if value.is_null() {
        fields.remove(key);
    } else {
        fields.set(key, FieldValue::Json(value));
    }
    Ok(())
}

/// The values the menu's dialog of `command` opens with: Shape Blur's with its shape ([`open_values`]), any other
/// dialog's as they are.
pub(crate) fn opened(app: &PhotocraftApp, command: &str, mut fields: DialogFields) -> DialogFields {
    if command == SHAPE_BLUR {
        open_values(app, &mut fields);
    }
    fields
}

fn memory() -> SaveKey {
    SaveKey::named(crate::dialogs::params::memory_scope(SHAPE_BLUR))
}

/// The shape the menu's dialog opens with: the last confirmed one, the library's first shape at the first use or when
/// the confirmed one left the library, and the built-in shape when the library is empty.
fn open_values(app: &PhotocraftApp, fields: &mut DialogFields) {
    let library = ShapeLibrary::of(&app.session);
    let saved = saved_value::<Option<DialogFields>>(app.ctx(), &memory()).unwrap_or_default();
    fields.set(REMEMBERED, true);
    match token(&saved) {
        Some(LIBRARY_SHAPE) | None => {
            // By its thumbnail, or by its name when the thumbnail's key went to another shape or it was set by name.
            let by_key = text(&saved, SHAPE_KEY).and_then(|key| library.shape(key).map(|shape| (key, shape)));
            let by_name = || text(&saved, "shapeName").and_then(|name| library.shapes().find(|(_, shape)| shape.name == name));
            match by_key.or_else(by_name) {
                Some((key, shape)) => hold(fields, key, shape),
                None => hold_first(fields, &library),
            }
        }
        Some(shape) if builtin_shapes().iter().any(|(id, _)| id == shape) => fields.set(SHAPE, shape.to_owned()),
        Some(_) => hold_first(fields, &library),
    }
}

/// The shape a smart filter or a recorded step with the parameters `recorded` opens with, after they were laid over
/// `fields`: its library shape, on its thumbnail if the library holds it, or its built-in shape.
pub(crate) fn recorded_values(app: &PhotocraftApp, recorded: &Map<String, Value>, fields: &mut DialogFields) {
    PRIVATE_KEYS.iter().for_each(|key| drop(fields.remove(key)));
    if !holds_library_shape(recorded) {
        fields.set(SHAPE, token(fields).unwrap_or(DEFAULT_SHAPE).to_owned());
        return;
    }
    fields.set(SHAPE, LIBRARY_SHAPE);
    let library = ShapeLibrary::of(&app.session);
    let text = |key: &str| recorded.get(key).and_then(Value::as_str);
    // A thumbnail stands for its shape's outline, so a recorded outline that the library's shape no longer has is on none.
    let outline = recorded.get("shapePath").filter(|path| !path.is_null());
    let same = |shape: &ShapePreset| outline.is_none_or(|outline| photocraft_engine::vector_cmds::path_json(&shape.path) == *outline);
    let by_id = text("shapeId").and_then(|id| library.shapes().find(|(_, shape)| shape.id.as_deref() == Some(id) && same(shape)));
    let by_name = || text("shapeName").and_then(|name| library.shapes().find(|(_, shape)| shape.name == name && same(shape)));
    if let Some((key, _)) = by_id.or_else(by_name) {
        fields.set(SHAPE_KEY, key);
    }
}

/// Keeps the confirmed shape for the next time the menu's dialog opens, beside the radius the form keeps.
pub(crate) fn remember(ctx: &egui::Context, fields: &DialogFields) {
    let Some(shape) = token(fields) else { return };
    let key = memory();
    let mut saved = saved_value::<Option<DialogFields>>(ctx, &key).unwrap_or_default();
    saved.set(SHAPE, shape.to_owned());
    for key in [SHAPE_KEY, "shapeName"] {
        match text(fields, key).filter(|_| shape == LIBRARY_SHAPE) {
            Some(held) => saved.set(key, held.to_owned()),
            None => drop(saved.remove(key)),
        }
    }
    set_saved_value::<Option<DialogFields>>(ctx, &key, Some(saved));
}
