//! Image › Mode › Color Table… and Image › Mode › Indexed Color… (Palette: Custom…): the editable
//! palette grid, Load… and Save… for `.act` color tables and palette PNGs.
//!
//! The dialog itself is the filter one (`filter_dialog`); this module gives it the table row
//! ([`rows`]), the OK params rule ([`command_params`], [`indexed_color_params`]) and the footer
//! buttons' actions ([`footer_action`]). Load fills the pending table from a picked `.act`, swatches
//! `.aco`, a RIFF palette `.pal` or a palette PNG (OK then applies it); Save writes the pending table
//! — the loaded colours while the Table menu is on Custom, else its preset, else the document's table
//! — to a picked `.act` or `.png`. Picking a preset after Load… drops the loaded colours at OK. The
//! grid, the file formats and the picker plumbing live in [`crate::dialogs::palette_file_ui`];
//! parsing lives in the engine (`swatch_cmds`) and in `photocraft_codecs` for PNG.

use craft::ui::dialog::DialogId;
use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param};
use craft::ui::runtime::env::Label;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::palette_file_ui;

/// The Color Table command whose dialog this module completes.
pub const COMMAND: &str = "image.mode.colorTable";
/// The Indexed Color command whose Custom palette this module completes.
pub const INDEXED_COLOR: &str = "image.mode.indexedColor";

/// The pending table: colours and the transparent entry.
type Table = (Vec<[u8; 3]>, Option<u64>);

/// Whether the Table menu is on Custom (or unset), the only state where loaded colors apply.
fn custom(fields: &DialogFields) -> bool {
    fields.text("table").is_none_or(|t| t == "custom")
}

fn doc_table(app: &PhotocraftApp) -> Option<Table> {
    let t = app.session.active()?.doc.color_table.clone()?;
    Some((t.colors, t.transparent.map(u64::from)))
}

/// The pending table: the dialog's loaded colours (while the Table menu is on Custom), else its
/// preset, else `document`'s table.
fn pending_over(fields: &DialogFields, document: Option<Table>) -> Option<Table> {
    if custom(fields)
        && let Some(colors) = palette_file_ui::table_rgb(fields, palette_file_ui::COLORS_FIELD)
    {
        let colors = (!colors.is_empty() && colors.len() <= photocraft_engine::swatch_cmds::ACT_COLORS).then_some(colors)?;
        let transparent = fields.int(palette_file_ui::TRANSPARENT).and_then(|i| u64::try_from(i).ok());
        return Some((colors, transparent));
    }
    if let Some(name) = fields.text("table")
        && let Some(colors) = photocraft_engine::mode_cmds::preset_table(name)
    {
        return Some((colors, None));
    }
    document
}

fn pending(app: &PhotocraftApp, fields: &DialogFields) -> Option<Table> {
    pending_over(fields, doc_table(app))
}

/// The table row of the filter dialog: the table's 16×16 grid (showing the document's table until
/// the dialog has one of its own) with the "Set Transparent" switch and the palette pipette under
/// it. The `colors` and `transparent` fields stay untouched until a Load… or an edit fills them, so
/// a preset picked before any edit just applies (main's `command_params` drops them then).
pub fn rows(app: &PhotocraftApp) -> Vec<Param> {
    vec![palette_file_ui::controls_row(COMMAND, Label::from(tl!("Colors")), palette_file_ui::document_table(app))]
}

/// The `image.mode.colorTable` params at OK: a preset picked after Load… replaces the loaded
/// table, so its colors are dropped and its transparent entry cleared (`transparent: null`, else
/// the engine keeps the document's old index) unless the Table menu is on Custom.
pub fn command_params(fields: &DialogFields, mut params: Value) -> Value {
    if !custom(fields)
        && let Some(o) = params.as_object_mut()
    {
        o.remove(palette_file_ui::COLORS_FIELD);
        o.insert(palette_file_ui::TRANSPARENT.into(), Value::Null);
    }
    params
}

/// The `image.mode.indexedColor` params at OK: `paletteColors` only belongs to the Custom palette.
/// (The grid's private keys, `__…`, never reach `command_params` at all.)
pub fn indexed_color_params(_fields: &DialogFields, mut params: Value) -> Value {
    if let Some(o) = params.as_object_mut()
        && o.get("palette").and_then(Value::as_str) != Some("custom")
    {
        o.remove(palette_file_ui::CUSTOM_FIELD);
        o.remove(palette_file_ui::TRANSPARENT);
    }
    params
}

use crate::dialogs::alerts::report_error;

/// The command a dialog id belongs to (`image.mode.colorTable`, `image.mode.indexedColor`, …).
fn command_of(app: &PhotocraftApp, id: DialogId) -> String {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|d| d.key().map(str::to_owned)).unwrap_or_default()
}

/// The table the dialog `id` would save: the loaded colours while Custom, else the preset, else the
/// document's table (Color Table), or the Custom palette field (Indexed Color).
fn save_table(app: &PhotocraftApp, command: &str, fields: &DialogFields) -> Option<Table> {
    if command == COMMAND {
        return pending(app, fields);
    }
    let colors = palette_file_ui::table_rgb(fields, palette_file_ui::CUSTOM_FIELD)?;
    let transparent = fields.int(palette_file_ui::TRANSPARENT).and_then(|i| u64::try_from(i).ok());
    Some((colors, transparent))
}

/// A Load… or Save… footer button of the dialog `id` was pressed (`action` is `"load"` or `"save"`).
pub fn footer_action(app: &mut PhotocraftApp, _ctx: &egui::Context, id: DialogId, action: &str) {
    let command = command_of(app, id);
    match action {
        "load" => {
            let types: [(&str, &[&str]); 4] =
                [(tl!("Color Table"), &["act"]), (tl!("Swatches"), &["aco"]), (tl!("Palette"), &["pal"]), (tl!("Palette PNG"), &["png"])];
            if let Err(e) = app.pick_file_bytes_typed(&types, move |app, name, bytes| {
                let (colors, transparent) = palette_file_ui::parse_file(&name, &bytes)?;
                // The dialog may close while the picker is open; then there is nothing to fill.
                let Some(d) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return Ok(Value::Null) };
                if command == COMMAND {
                    d.set_field("table", FieldValue::Text("custom".into()));
                } else {
                    // Indexed Color's table belongs to Palette: Custom…: a Load… selects it, else
                    // `indexed_color_params` drops the loaded colours at OK (as the Color Table's
                    // `command_params` drops them with a preset).
                    d.set_field("palette", FieldValue::Text("custom".into()));
                }
                d.set_field(
                    palette_file_ui::colors_field(&command),
                    FieldValue::List(palette_file_ui::hex_array(&colors).into_iter().map(FieldValue::Text).collect()),
                );
                match transparent.and_then(|i| i64::try_from(i).ok()) {
                    Some(i) => d.set_field(palette_file_ui::TRANSPARENT, FieldValue::Int(i)),
                    // A loaded file without a trailer has no transparent entry: send an explicit
                    // null. Dropping the key would read as "not given" and the command would keep the
                    // document's own index (#7320), while the grid shows the loaded table.
                    None => d.set_field(palette_file_ui::TRANSPARENT, FieldValue::Json(serde_json::Value::Null)),
                }
                Ok(Value::Null)
            }) && e != crate::file_dialog::CANCELLED
            {
                report_error(app, e);
            }
        }
        "save" => {
            let Some(fields) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()) else { return };
            let Some((colors, transparent)) = save_table(app, &command, &fields) else {
                return report_error(app, tl!("There is no color table to save."));
            };
            let n = colors.len() as u64;
            let default_name = if command == COMMAND { "Table.act" } else { "Palette.act" };
            if let Err(e) = app.pick_save_unnamed(default_name, move |app, path| {
                let bytes = palette_file_ui::encode_file(&path, &colors, transparent)?;
                let write = app.services.write.as_mut().ok_or("no writer configured")?;
                write(&path, &bytes)?;
                app.ui.status_error = false;
                app.ui.status = crate::i18n::fmt(
                    &crate::i18n::trn(crate::i18n::current(), n, "Saved {n} color to {file}", "Saved {n} colors to {file}"),
                    &[("file", &crate::file_open::display_name(&path))],
                );
                Ok(json!({"path": path}))
            }) {
                report_error(app, e);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> Box<PhotocraftApp> {
        PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn save_starts_blank_and_keeps_the_act_type() {
        use craft::host::{PickKind, Picked, ScriptedFiles};
        use craft::ui::dialog::StackDialog as _;
        use std::sync::Arc;

        let files = Arc::new(ScriptedFiles::held());
        let services = crate::Services {
            files: Some(files.clone()),
            write: Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 2, "height": 2, "background": "white"})).unwrap();
        app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "transparency": false})).unwrap();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "image.mode.colorTable", json!({})).unwrap();
        crate::dialogs::testing::show(&mut app);
        let id = app.framework.dialogs.get::<HostedParamDialog>().unwrap().id();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("palette.act");

        footer_action(&mut app, &ctx, id, "save");
        let request = files.requests().pop().unwrap();
        assert_eq!(request.kind, PickKind::Save);
        assert_eq!(request.file_name, None);
        assert_eq!(request.suggested_extension.as_deref(), Some("act"));
        assert_eq!(request.filters.len(), 1);
        assert_eq!(request.filters[0].extensions, ["act"]);
        files.answer(Picked::Cancelled).unwrap();
        app.poll_file_dialog();
        assert!(!app.file_dialog_open());

        footer_action(&mut app, &ctx, id, "save");
        files.answer(Picked::Paths(vec![path.clone()])).unwrap();
        app.poll_file_dialog();
        assert_eq!(std::fs::read(path).unwrap().len(), 772);
        assert_eq!(app.save_dirs[&app.session.active().unwrap().doc.id], dir.path());
    }

    fn loaded_fields(table: &str) -> DialogFields {
        let mut f = DialogFields::new();
        f.set("table", FieldValue::Text(table.into()));
        palette_file_ui::set_table(&mut f, palette_file_ui::COLORS_FIELD, &[[255, 0, 0], [0, 255, 0]]);
        f.set(palette_file_ui::TRANSPARENT, FieldValue::Int(1));
        f
    }

    #[test]
    fn pending_prefers_dialog_colors_then_preset() {
        let app = app();
        // Loaded colors win while the Table menu is on Custom, with their transparent entry.
        assert_eq!(pending(&app, &loaded_fields("custom")), Some((vec![[255, 0, 0], [0, 255, 0]], Some(1))));
        // A preset picked after Load… is what Save… writes, not the loaded colors.
        let (colors, transparent) = pending(&app, &loaded_fields("blackBody")).unwrap();
        assert_eq!((colors.len(), transparent), (256, None));
        // Else the preset (256 entries, no transparency).
        let mut fields = DialogFields::new();
        fields.set("table", FieldValue::Text("blackBody".into()));
        let (colors, transparent) = pending(&app, &fields).unwrap();
        assert_eq!((colors.len(), transparent), (256, None));
        assert_eq!(colors[0], [0, 0, 0]);
        // Nothing pending without colors, preset or document table.
        let mut custom = DialogFields::new();
        custom.set("table", FieldValue::Text("custom".into()));
        assert_eq!(pending(&app, &custom), None);
    }

    /// What OK sends after a preset is picked has no loaded colors (which `image.mode.colorTable`
    /// would apply over the preset) and clears the transparent entry (`null`: omitting it kept the
    /// document's old index); Custom keeps them.
    #[test]
    fn a_preset_picked_after_load_drops_the_loaded_colors() {
        let sent = json!({"table": "grayscale", "colors": ["#ff0000"], "transparent": 0});
        let dropped = command_params(&loaded_fields("grayscale"), sent.clone());
        assert_eq!(dropped, json!({"table": "grayscale", "transparent": null}));
        let kept = json!({"table": "custom", "colors": ["#ff0000"], "transparent": 0});
        assert_eq!(command_params(&loaded_fields("custom"), kept.clone()), kept);
    }

    /// Indexed Color's OK keeps the Custom table only while Palette is Custom.
    #[test]
    fn indexed_color_params_keep_the_table_only_for_custom() {
        let sent = json!({"palette": "selective", "paletteColors": ["#ff0000"], "transparent": 0});
        assert_eq!(indexed_color_params(&DialogFields::new(), sent), json!({"palette": "selective"}));
        let custom = json!({"palette": "custom", "paletteColors": ["#ff0000"], "transparent": 0});
        assert_eq!(indexed_color_params(&DialogFields::new(), custom), json!({"palette": "custom", "paletteColors": ["#ff0000"], "transparent": 0}));
    }
}

#[cfg(test)]
#[path = "color_table_preview_tests.rs"]
mod color_table_preview_tests;
