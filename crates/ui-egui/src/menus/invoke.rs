use craft::keymap::CommandRef;
use craft::menu::{LANGUAGE_COMMAND, LanguageChoice, THEME_COMMAND, ThemeChoice};
use craft::theme::ModeChoice;
// PLAN: assumed facade paths `craft::keymap::CommandRef` and `craft::ui::dialog::DialogId`.
use craft::ui::dialog::DialogId;
use photocraft_engine::error::AutomationErrorCode;
use photocraft_engine::{EngineError, Result as EngineResult};

use super::{DOCUMENT_ITEM, PhotocraftApp, Value, json};

/// The reply of a command that opened a dialog: the id in the form `ui.dialog.open` and `ui.inspect` use.
pub(crate) fn dialog_reply(id: DialogId) -> Value {
    json!({"dialog": id.value().to_string()})
}

/// The open Free Transform as the control protocol reports it, `null` without one.
fn transform_reply(app: &PhotocraftApp) -> Value {
    json!({"transform": app.ui.transform.as_ref().map(crate::state::FreeTransform::record)})
}

/// Photoshop's Window › <panel> ids for the panels the shell already has, as `window.toggle.*`.
pub(crate) fn panel_alias(id: &str) -> Option<&'static str> {
    Some(match id.strip_prefix("window.panel.")? {
        "layers" => "window.toggle.layers",
        "history" => "window.toggle.history",
        "properties" | "adjustments" => "window.toggle.properties",
        "color" => "window.toggle.color",
        "navigator" => "window.toggle.navigator",
        "tools" => "window.toggle.toolbar",
        "options" => "window.toggle.options",
        "contextualTaskBar" => "window.toggle.contextualTaskBar",
        "brushSettings" => "window.toggle.brushSettings",
        "brushes" => "window.toggle.brushes",
        _ => return None,
    })
}

/// View › Proof Setup presets we can simulate, as `view.proofSetup` profiles.
pub(super) fn proof_preset(id: &str) -> Option<&'static str> {
    Some(match id.strip_prefix("view.proofSetup.")? {
        "workingCmyk" => "working-cmyk",
        "internetStandardRgb" | "monitorRgb" => "srgb",
        _ => return None,
    })
}

/// The workspace id of a `window.workspace.<id>` command; `select` is the command that takes the id as a parameter.
pub(super) fn workspace_id(id: &str) -> Option<&str> {
    id.strip_prefix("window.workspace.").filter(|workspace| *workspace != "select")
}

/// Whether command `id` leaves a Type box-handle drag going: only the ones that change what is
/// on screen and nothing else. `UI_COMMANDS` is every command the shell carries out itself, so it
/// can't tell them apart: it holds `edit.freeTransform` and `file.save`, which must see the dragged
/// box, `view.clearSelectedGuides`, which edits the document, and `window.nextDocument`, which
/// switches to another one mid-drag. So the commands that cannot touch either are listed one by
/// one, and the panel ones (open, close, arrange: `window.panel.*`, `window.toggle.*` and
/// `type.panels.*`, the Character panel's Cmd+T among them) by prefix, since they only lay out
/// windows. `channel.toggleColors` (the key left of 1) only changes which channels the canvas shows. Everything else
/// applies the box first, which is harmless when no drag is going. The control channel's `engine.execute` asks too.
pub(crate) fn keeps_box_drag(id: &str) -> bool {
    const VIEW: &[&str] = &[
        "view.zoomIn",
        "view.zoomOut",
        "view.fitOnScreen",
        "view.actualPixels",
        "view.actualSize",
        "view.rotateView",
        "view.resetView",
        photocraft_engine::artboard_cmds::SHOW_NAMES_COMMAND,
        "view.darkenInterface",
        "view.lightenInterface",
        // Only how the Warp grid is drawn, and a refused call must not apply the box either.
        "edit.transform.toggleWarpGuides",
        "updates.status",
        crate::hold_keys::TOGGLE_COLORS,
    ];
    VIEW.contains(&id) || ["window.panel.", "window.toggle.", "type.panels."].iter().any(|prefix| id.starts_with(prefix))
}

/// Run a command id from any source (menu, shortcut, palette, automation).
pub fn invoke(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: Value) -> Result<Value, String> {
    invoke_typed(app, ctx, id, params).map_err(|error| error.to_string())
}

pub(crate) fn invoke_typed(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: Value) -> EngineResult<Value> {
    invoke_with_origin(app, ctx, id, params, Origin::Menu)
}

enum Origin {
    Menu,
    LayersPanel,
    LockShortcut,
}

/// Ctrl+/ toggles immediately, through the same admission checks as picking Lock Layers.
pub(crate) fn invoke_lock_shortcut(app: &mut PhotocraftApp, ctx: &egui::Context, params: Value) -> Result<Value, String> {
    invoke_with_origin(app, ctx, crate::layers_panel_ui::LOCK_LAYERS, params, Origin::LockShortcut).map_err(|error| error.to_string())
}

/// The Layers panel footer opens fill controls directly while retaining the menu's admission checks.
pub(crate) fn invoke_from_layers_panel(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: Value) -> Result<Value, String> {
    invoke_with_origin(app, ctx, id, params, Origin::LayersPanel).map_err(|error| error.to_string())
}

fn perspective_crop_pending() -> String {
    tl!("This command is unavailable while a Perspective Crop is pending.").into()
}

/// Why a mode that waits for its own end holds command `id`: a pending Perspective Crop, the comparison with the original or
/// Remove strokes. For a control that does the work of a command without going through [`invoke`] too.
pub(crate) fn held_by_mode(app: &PhotocraftApp, id: &str) -> Option<String> {
    if crate::perspective_crop_ui::blocks_menu(app, id) {
        return Some(perspective_crop_pending());
    }
    if crate::canvas::compare_split::blocks(app, id) {
        return Some(crate::canvas::compare_split::refusal());
    }
    crate::retouch_ui::wait::blocks(app, id).then(|| tl!("Apply or reset the Remove strokes first").into())
}

fn invoke_with_origin(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, mut params: Value, origin: Origin) -> EngineResult<Value> {
    let picked = crate::delete_layer_prompt::take_pick(&mut params);
    let kept = crate::discard_ui::kept_by_perspective_crop(app, id, &params).then(perspective_crop_pending);
    if let Some(message) = kept.or_else(|| held_by_mode(app, id)) {
        return Err(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message });
    }
    // The regions that ran before it in this pass show its change in the next one. A view command changes only what
    // the view's regions hold in their versions.
    if !crate::panels::region_versions::changes_only_the_view(app, id) {
        app.commands_run += 1;
    }
    ctx.request_repaint();
    if app.automation_input
        && let Some(authorize) = app.services.automation_command.as_ref()
    {
        authorize(id, &params)?;
    }
    // The macOS bar shows a menu whole from Show All Menu Items until another command runs: the app does not see its
    // menus open and close (#14333).
    if app.services.native_menu.is_some() && !id.starts_with(super::SHOW_ALL_ITEM) {
        app.menu_show_all = super::ShowAll::default();
    }
    // Ask before committing a pending Type box so cancelling the warning cannot add a history step.
    if matches!(id, "image.mode.grayscale" | "image.mode.cmyk" | "image.mode.lab" | "image.mode.bits32")
        && (params.is_null() || params.as_object().is_some_and(|object| object.is_empty()))
        && crate::enable_rules::refusal(app, id, &params).is_none()
        && let Some(prompt) = crate::dialogs::mode_change_vibrance::ask(app, id)
            .or_else(|| (id == "image.mode.grayscale").then(|| crate::dialogs::grayscale_mode_prompt::ask(app)).flatten())
            .or_else(|| (id == "image.mode.grayscale").then(|| crate::dialogs::bitmap_to_gray_dialog::ask(app)).flatten())
    {
        return prompt.map(dialog_reply).map_err(EngineError::Other);
    }
    // Layer › Delete asks first (#30494), before a held Type box is applied, so that No changes nothing.
    if let Some(asked) = crate::delete_layer_prompt::before_menu_delete(app, id, &params, picked) {
        return asked.map_err(EngineError::Other);
    }
    if let Some(asked) = crate::dialogs::create_layer_warning::ask(app, id, &params) {
        return asked.map(dialog_reply).map_err(EngineError::Other);
    }
    // A held Type box handle applies its box before any command that may read or edit the
    // document runs; a command that edits it first would make the drag's box stale and lose it.
    // Flatten Image's, Purge's, Restore All Frames' and Select › Subject's questions come first, so that their Cancel leaves the box alone.
    if !keeps_box_drag(id)
        && !crate::dialogs::flatten_hidden_alert::asks(app, id, &params)
        && crate::dialogs::purge_prompt::asks(app, id, &params).is_none()
        && !crate::dialogs::restore_all_frames_prompt::asks(app, id, &params)
        && !(id == "select.subject" && subject_asks(app, &params))
    {
        crate::type_box_preview::end_drag(app);
    }
    // An item the menu greys for the layer selection opens nothing when invoked anyway (#18501).
    if let Some(why) = crate::enable_rules::refusal(app, id, &params) {
        return Err(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message: why });
    }
    // The View items the menu greys with no document open change nothing then, so no later document opens flipped (#19551).
    if crate::view_cmds::needs_document(id) && app.session.active().is_none() {
        return Err(EngineError::Automation { code: AutomationErrorCode::NoDocument, message: tl!("No document is open.").into() });
    }
    if let Some(message) = crate::discard_ui::view_close_refusal(app, id, &params) {
        return Err(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message });
    }
    // A Revert of a missing file is refused before the unsaved-changes question, whose answer could only fail, and
    // before a control client is told the call succeeded (#30124).
    if id == "file.revert"
        && app.session.is_enabled(id)
        && let Some(message) = photocraft_engine::file_cmds::revert_refusal(&app.session)
    {
        tell_missing_revert_file(app);
        return Err(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message });
    }
    crate::canvas::compare_split::end_before_close(app, id, &params);
    if crate::discard_ui::intercept(app, id, &params) {
        return Ok(Value::Null);
    }
    let revealed = crate::layer_reveal::mark(app);
    let history = crate::panels::history::mark(app);
    // Select › Subject's question only opens here: the palette notes the command when OK has run it.
    let subject_question = id == "select.subject" && subject_asks(app, &params);
    let result = match origin {
        Origin::LockShortcut => app.run_typed(id, params),
        Origin::Menu | Origin::LayersPanel => invoke_unguarded_typed(app, ctx, id, params, matches!(origin, Origin::LayersPanel)),
    };
    crate::layer_reveal::file(app, revealed);
    crate::panels::history::file(app, history);
    let r = result?;
    if id.starts_with("type.openType.") {
        crate::type_tool::remember_opentype_result(app, &r);
    }
    // The palette's empty-query list (UI-217-7); opening the palette isn't a command to recall.
    if !matches!(id, "edit.search" | "updates.status") && !subject_question {
        crate::palette::note_recent(app, id);
    }
    Ok(r)
}

/// An error box for a Revert that was refused because the changed document's file is gone (#29993). Only for a person's
/// choice: a control client or a script gets the error reply alone. A file that is there but can't be read, and a
/// document without changes, were not measured and keep the status line alone.
fn tell_missing_revert_file(app: &mut PhotocraftApp) {
    if app.control_invoked || app.programmatic_playback {
        return;
    }
    let Some(path) = app.session.active().filter(|st| st.is_dirty()).and_then(|st| st.path.as_deref()) else { return };
    if !std::fs::metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound) {
        return;
    }
    let name = crate::file_open::display_name(path);
    let message = crate::i18n::fmt(tl!("“{name}” was not reverted: its file was not found."), &[("name", name.as_str())]);
    crate::dialogs::alerts::alert(app, message);
}

/// Does Edit › Clear delete the work path: it is selected in the Paths panel, nothing is selected in the document, and
/// Clear would empty the layer's pixels. The rest was not measured and keeps Clear as it is: a saved, vector mask or
/// shape path, selected components, a path being drawn, a targeted mask, channel or Quick Mask, and a layer Clear is
/// greyed on. A selection made in another document, not dropped yet by `sync_views`, doesn't count.
fn clears_work_path(app: &PhotocraftApp) -> bool {
    use photocraft_engine::channel_cmds::ChannelTarget;
    app.ui.selected_path.as_deref() == Some("work")
        && app.session.active().is_some_and(|st| {
            app.path_document.as_ref().is_some_and(|(id, ..)| *id == st.doc.id)
                && st.doc.work_path.is_some()
                && st.doc.selection.is_none()
                && st.doc.quick_mask.is_none()
                && st.channel_view.target == ChannelTarget::Composite
        })
        && app.ui.pen.is_none()
        && crate::path_components::selected(app).is_none()
        && !(app.layer_mask_targeted() || app.vector_mask_targeted() || app.filter_mask_targeted())
        && app.session.is_enabled_with("edit.clear", &app.with_mask_target("edit.clear", Value::Null))
}

/// The frame size the Convert to Frame dialog takes, in pixels, as in the reference (#17324).
const FRAME_SIZE: std::ops::RangeInclusive<f64> = 4.0..=32_000.0;

/// The Add Frame to Layer dialog's rows: the name, and a width and height that take 4 to 32000 px (a value
/// outside is clamped when the field is left) and read `in`, `cm` and the other length units at
/// the document's resolution and `%` of the layer's own width or height (#17324).
fn frame_convert_rows(units: &craft::ui::runtime::env::Units, extent: (f64, f64), ppi: f64) -> Vec<craft::ui::patterns::form_dialogs::Param> {
    use craft::behavior::NumberCodec;
    use craft::ui::patterns::form_dialogs::{Param, ParamKind};
    use craft::ui::runtime::env::UnitKind;
    let size = |key: &'static str, label: &'static str, extent: f64| {
        let reader = units.document_reader(UnitKind::Pixels, extent, ppi, units.points_per_inch());
        // Text that is no size (`abc`, or `10.6` where the decimal mark is a comma) is the smallest frame, with no
        // alert, as in the reference (#18316).
        let codec = NumberCodec::new(reader, 0).or_parse(|_| Some(*FRAME_SIZE.start()));
        Param::new(key, label, ParamKind::number(Some(*FRAME_SIZE.start()), Some(*FRAME_SIZE.end()), 100.0, 1.0, 0))
            .unit(UnitKind::Pixels)
            .codec(codec)
            .on_change(whole_frame_size)
    };
    vec![Param::new("name", tl!("Name"), ParamKind::text("")), size("width", tl!("Width"), extent.0), size("height", tl!("Height"), extent.1)]
}

/// The layer's frame size in pixels and the document's resolution, which the size rows read
/// `%` and the length units against.
fn frame_convert_basis(doc: &photocraft_doc::Document, layer: &photocraft_doc::Layer) -> ((f64, f64), f64) {
    let (width, height) = frame_convert_size(doc, layer);
    ((width as f64, height as f64), document_ppi(doc))
}

/// The document's resolution, or 72 ppi when it has none the length units can read.
fn document_ppi(doc: &photocraft_doc::Document) -> f64 {
    let ppi = f64::from(doc.resolution_dpi);
    if ppi.is_finite() && ppi > 0.0 { ppi } else { 72.0 }
}

/// The menu dialog's `key` row (`name`, `width` or `height`) for a recorded Convert to Frame step (#20578, #29647), `%`
/// reading `layer`, else the active one. Without a layer `%` reads against 1 px.
pub(crate) fn frame_convert_row(app: &PhotocraftApp, layer: Option<photocraft_doc::LayerId>, key: &str) -> Option<craft::ui::patterns::form_dialogs::Param> {
    use craft::ui::runtime::env::Env;
    let (extent, ppi) = match app.session.active() {
        Some(st) => match layer.or(st.active_layer).and_then(|id| st.doc.layer(id)) {
            Some(layer) => frame_convert_basis(&st.doc, layer),
            None => ((1.0, 1.0), document_ppi(&st.doc)),
        },
        None => ((1.0, 1.0), 72.0),
    };
    frame_convert_rows(&Env::of_root(app.ctx()).units(), extent, ppi).into_iter().find(|p| p.key == key)
}

/// The frame is a whole number of pixels, as in the reference: a size typed in another unit (`3 cm` at 72 ppi is
/// 85.04 px) or with a fraction (`10.6`) rounds to the nearest pixel (#18316).
fn whole_frame_size(fields: &mut craft::ui::patterns::form_dialogs::DialogFields) {
    use craft::ui::patterns::form_dialogs::FieldValue;
    for key in ["width", "height"] {
        if let Some(size) = fields.number(key).filter(|size| size.fract() != 0.0) {
            fields.set(key, FieldValue::Number(size.round()));
        }
    }
}

/// The Width and Height Add Frame to Layer opens with: the whole pixels of the outline the engine
/// sizes the frame from, not the layer's content bounds (#19453), which a selection or stroke widens.
fn frame_convert_size(doc: &photocraft_doc::Document, layer: &photocraft_doc::Layer) -> (i64, i64) {
    let (w, h) = photocraft_engine::frame_cmds::convert_size(doc, layer).unwrap_or_else(|| {
        let b = photocraft_engine::transform_cmds::shown_frame(doc, layer);
        (f64::from(b.width()), f64::from(b.height()))
    });
    // The fields take whole pixels from 1 to 300000; a float would not seed them.
    let whole = |v: f64| v.round().clamp(1.0, 300_000.0) as i64;
    (whole(w), whole(h))
}

/// The key of the per-open state holding the Width and Height Add Frame to Layer filled in itself:
/// from the menu without params, or on a recorded step that kept no size. A value the step recorded
/// is not held (`null`).
const FRAME_OPENED_SIZE: &str = "frameOpenedSize";

/// Holds `opened`, the `[width, height]` the dialog filled in, with what opening it captured (the
/// opening document).
pub(crate) fn keep_frame_opened_size(app: &mut PhotocraftApp, command: &str, opened: Value) {
    let captured = app.framework.captured.entry(command.to_owned()).or_insert_with(|| json!({}));
    if let Some(map) = captured.as_object_mut() {
        map.insert(FRAME_OPENED_SIZE.into(), opened);
    }
}

/// OK in Add Frame to Layer sends a Width or Height the dialog filled in itself only when it differs
/// from the one it opened with, so OK with the defaults converts exactly as no size would (#19453):
/// the fields hold whole pixels, and the outline need not. Recorded values are sent as they are.
pub(crate) fn drop_unchanged_frame_size(command: &str, captured: &Value, params: &mut Value) {
    if command != "layer.frame.convert" {
        return;
    }
    let Some(opened) = captured.get(FRAME_OPENED_SIZE) else { return };
    let Some(map) = params.as_object_mut() else { return };
    for (at, key) in ["width", "height"].into_iter().enumerate() {
        let default = opened.get(at).and_then(Value::as_f64);
        if default.is_some() && map.get(key).and_then(Value::as_f64) == default {
            map.remove(key);
        }
    }
}

/// A recorded Convert to Frame step that kept no Width or Height (OK on the defaults drops them) is
/// opened on the layer's own size, as the menu's dialog opens, not on the generic fields' 100 × 100.
/// Returns what it filled in, for [`keep_frame_opened_size`] once the editor is open.
pub(crate) fn seed_frame_size(app: &PhotocraftApp, command: &str, values: &mut Value) -> Option<Value> {
    if command != "layer.frame.convert" {
        return None;
    }
    // The layer the step converts, by id or name; one the document lacks seeds nothing, as the step will fail.
    let named = photocraft_engine::cmd::explicit_layer(&app.session, values).ok()?;
    let map = values.as_object_mut()?;
    if map.contains_key("width") && map.contains_key("height") {
        return None;
    }
    let st = app.session.active()?;
    let layer = named.or(st.active_layer).and_then(|id| st.doc.layer(id))?;
    let (width, height) = frame_convert_size(&st.doc, layer);
    let seeded = [("width", width), ("height", height)].map(|(key, v)| {
        if map.contains_key(key) {
            return None;
        }
        // A whole number: the fields ignore a float seed.
        let v = v.clamp(*FRAME_SIZE.start() as i64, *FRAME_SIZE.end() as i64);
        map.insert(key.into(), json!(v));
        Some(v)
    });
    Some(json!(seeded))
}

/// Convert to Frame without params, from either menu: asks for the frame's name and size first.
fn frame_convert_dialog(app: &mut PhotocraftApp, id: &str) -> EngineResult<Value> {
    use craft::ui::contract::Bind;
    use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, ParamDialog, ParamLayout};
    use craft::ui::runtime::env::{Env, Label};
    let st = app.session.active().ok_or_else(|| no_document("no document"))?;
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).ok_or_else(|| EngineError::Other("select a shape or type layer".into()))?;
    let ((w, h), ppi) = frame_convert_basis(&st.doc, layer);
    // The size the fields take: what OK is compared with, so it must be what they show (#19453).
    let (field_w, field_h) = (w.clamp(*FRAME_SIZE.start(), *FRAME_SIZE.end()), h.clamp(*FRAME_SIZE.start(), *FRAME_SIZE.end()));
    let mut fields = DialogFields::new();
    fields.set("layer", FieldValue::Json(json!(layer.id.0)));
    // The layer's own name (#17323); an empty name falls back to it on OK.
    fields.set("name", FieldValue::Text(layer.name.clone()));
    // The layer's own size, within the range the fields take.
    fields.set("width", FieldValue::Number(field_w));
    fields.set("height", FieldValue::Number(field_h));
    let rows = frame_convert_rows(&Env::of_root(app.ctx()).units(), (w, h), ppi);
    let (key, title) = (id.to_owned(), Label::from(tl!("Add Frame to Layer")));
    let dialog = crate::dialogs::params::open_param_unsaved(app, id, fields, Value::Null, move |fields| {
        ParamDialog::command(key.clone(), title.clone(), rows.clone()).values(Bind::bound(fields)).layout(ParamLayout::Stacked).alert_title(tl!("PhotoCraft"))
    });
    keep_frame_opened_size(app, id, json!([field_w, field_h]));
    Ok(dialog_reply(dialog))
}

fn frame_from_layers_dialog(app: &mut PhotocraftApp, id: &str, params: &Value) -> Result<Value, String> {
    app.session.precheck(id, params).map_err(|error| error.to_string())?;
    let (name, bounds) = photocraft_engine::frame_cmds::from_layers_defaults(&app.session, params).map_err(|e| e.to_string())?;
    let mut fixed = params.as_object().cloned().unwrap_or_default();
    fixed.insert("name".into(), json!(name));
    fixed.insert("width".into(), json!(bounds.width()));
    fixed.insert("height".into(), json!(bounds.height()));
    let dialog =
        crate::filter_dialog::open_with_spec(app, id, tl!("Add Frame to Layer"), r#"{"name":text,"width":1..300000=100,"height":1..300000=100}"#, fixed);
    Ok(dialog_reply(dialog))
}

#[cfg(test)]
#[path = "invoke/frame_dialog_range_tests.rs"]
mod frame_dialog_range_tests;

/// [`invoke`] without the unsaved-changes prompt, for once the user has already answered it.
fn invoke_early_commands(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if let Some(tool) = crate::tool_shortcuts::tool(id) {
        crate::tool_memory::select(app, tool);
        // The tool's own brush now, not at the next frame, so a paint command right after uses
        // it: a first Pencil pick its 1 px tip (#12200), any other tool its remembered brush.
        crate::paint_mouse::sync_tool_brush(app);
        return Some(Ok(json!({"tool": tool})));
    }
    // Type menu convert slot: run the matching engine convert (#18338).
    if id == "type.convertTextShape" {
        // Through the same dispatch as the engine id, so a guard on that id (the Point Text overflow warning, #18341)
        // also covers the slot instead of being bypassed by a direct `app.run`.
        let cmd = super::state::type_convert_command(app);
        return Some(invoke_unguarded(app, ctx, cmd, params.clone()));
    }
    // Row menus may name a layer. Confirmed fields and explicit automation/replay continue to
    // the engine; only the UI's empty or layer-only request asks for the dialog first.
    if id == "layer.new.frameFromLayers" && (params.is_null() || params.as_object().is_some_and(|p| p.keys().all(|key| key == "layer"))) {
        return Some(frame_from_layers_dialog(app, id, params));
    }
    if id == crate::panels::QUICK_MASK {
        return Some(crate::panels::run_quick_mask(app, params.clone()));
    }
    if id == "help.checkForUpdates" {
        return Some(crate::updates_ui::check(app, ctx, params.clone()));
    }
    if id == "updates.status" {
        return Some(crate::updates_ui::status(app, params));
    }
    // Layer › Copy CSS: the engine writes the CSS, the clipboard is the shell's (#9372).
    if id == photocraft_engine::layer_css_cmds::ID {
        return Some(app.run(id, params.clone()).inspect(|r| {
            if let Some(css) = r.get("css").and_then(Value::as_str) {
                ctx.copy_text(css.to_string());
            }
        }));
    }
    // Layer › Copy SVG, likewise, as plain text (#18300). The filter layers SVG can't hold are
    // left out, and a notice lists them.
    if id == photocraft_engine::layer_svg_cmds::ID {
        let r = app.run(id, params.clone());
        if let Ok(v) = &r {
            if let Some(svg) = v.get("svg").and_then(Value::as_str) {
                ctx.copy_text(svg.to_string());
            }
            crate::notices::io_result_warnings(app, v, crate::i18n::t("Copied SVG"));
        }
        return Some(r);
    }
    if id == crate::type_tool::insertion_style::PASTE_PLAIN && params.as_object().is_none_or(|object| object.is_empty()) {
        return Some(crate::type_tool::insertion_style::plain_paste(app));
    }
    if id == "ui.symmetryTransform" {
        return Some(crate::symmetry_ui::begin(app).map(|_| Value::Null));
    }
    if let Some(r) = crate::tool_reset::invoke(app, id, params) {
        return Some(r);
    }
    // A filter on a type layer asks to rasterize it first (#4303); Last Filter mostly does it without asking (#30213).
    if let Some(r) = crate::rasterize_prompt::intercept_filter(app, id, params) {
        return Some(r);
    }
    // So does the pin warp (#29675).
    if let Some(r) = crate::rasterize_prompt::intercept_pin_warp(app, id, params) {
        return Some(r);
    }
    // A pending Pen anchor is gesture state; Edit › Undo must match the keyboard. Undo back to
    // where a Pen path was finished (closed, ↩/Esc, another tool) gives the path back to the Pen
    // rather than deleting it; Redo finishes it again. Step Backward/Forward step the same way.
    // An open Free Transform or Crop box steps itself first.
    // Waiting Remove strokes are gesture state too: Undo takes back the last one first (#12544).
    if crate::retouch_ui::wait::takes_back_stroke(id) && crate::retouch_ui::remove_pending_undo_last(app) {
        return Some(Ok(json!({"strokes": app.remove_pending.len()})));
    }
    if let Some(r) = crate::vector_ui::pen_history_step(app, id) {
        return Some(r.map(|_| Value::Null));
    }
    if id == "edit.undo" && crate::actions::library::edit_undo_label(app).is_some() {
        return Some(crate::actions::library::undo(app));
    }
    // Image › Crop while the Crop tool has a pending frame commits that frame (#1918).
    if id == "image.crop" && crate::crop_ui::pending(app) {
        let committed = crate::crop_ui::apply(app);
        return Some(Ok(json!({"committed": committed})));
    }
    // Character/Paragraph Styles with `options`, Edit › Check Spelling dialog: before the panel ids, which would only
    // show or hide the panel.
    if let Some(r) = crate::type_panels_ui::menu(app, id, params) {
        return Some(r);
    }
    if let Some(result) = crate::panel_docking::command(app, id, params) {
        return Some(result);
    }
    // Help › Discord, website, GitHub, Report an Issue.
    if let Some(url) = crate::links::url_for(id) {
        return Some(Ok(crate::links::open(app, ctx, url)));
    }
    if id == "view.proofSetup.custom" {
        return Some(crate::filter_dialog::open(app, "view.proofSetup").map(dialog_reply));
    }
    // Image › Analysis tools/dialogs, Measurement Log and Notes panels, File › Import › Notes.
    if let Some(r) = crate::analysis::menu(app, id, params) {
        return Some(r);
    }
    // Workspace Select, Modifier Keys, custom pixel aspect, Extras/32-bit options.
    if let Some(r) = crate::workspace_ui::menu(app, id, params) {
        return Some(r);
    }
    // Image > Variables (Define / Data Sets), Apply Data Set.
    if let Some(r) = crate::variables_ui::menu(app, id, params) {
        return Some(r);
    }

    // Filter › Plug-ins (installed WebAssembly plug-ins, Install Plug-in…).
    if let Some(r) = crate::plugin_ui::menu(app, id, params) {
        return Some(r);
    }
    // History panel menu › History Options… (without params: its dialog).
    if let Some(r) = crate::history_options_ui::menu(app, id, params) {
        return Some(r);
    }
    None
}

fn invoke_shell_commands(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    // View/Window/Type shell items, and dialogs/pickers in front of File commands.
    // Edit › Preferences, Keyboard Shortcuts, Color Settings and other Edit dialogs.
    if let Some(r) = crate::prefs_ui::invoke(app, ctx, id, params) {
        return Some(r);
    }
    // Save for Web's dialog would export the committed document, not the open Free Transform (#6737).
    if id == crate::transform_tool::SAVE_FOR_WEB
        && let Some(r) = crate::transform_tool::intercept(app, id, params)
    {
        return Some(r);
    }
    // Save for Web, Print and the other File-menu dialogs added with slices.
    if let Some(r) = crate::file_ui::invoke(app, ctx, id, params) {
        return Some(r);
    }
    // While editing type, View › Extras hides the text's selection highlight and line instead (#28589).
    if let Some(r) = crate::type_tool::edit_marks::intercept(app, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::view_cmds::invoke(app, ctx, id, params) {
        return Some(r);
    }
    // Liquify dialog, Puppet Warp and Perspective Warp modes, Filter Gallery and Vanishing Point (and their control params).
    if let Some(r) = crate::distort_ui::menu(app, ctx, id, params) {
        return Some(r);
    }
    // Camera Raw Filter dialog (and its control params).
    if let Some(r) = crate::camera_raw_ui::menu(app, ctx, id, params) {
        return Some(r);
    }
    if let Some(r) = crate::wide_angle_ui::menu(app, ctx, id, params) {
        return Some(r);
    }
    if let Some(profile) = proof_preset(id) {
        // View › Proof Setup presets: set the proof profile and turn Proof Colors on.
        return Some(app.run("view.proofSetup", json!({"profile": profile})).and_then(|_| app.run("view.proofColors", json!({"on": true}))));
    }
    if let Some(alias) = panel_alias(id) {
        return Some(invoke(app, ctx, alias, params.clone()));
    }
    // The four commands the framework's workspace set owns keep their menu ids on this path.
    let owned = photocraft_engine::prefs::theme_ids::command_id(id);
    // #31115: the short ids (`workspace.new`, `workspace.delete`, `workspace.lock`,
    // `workspace.reset`) answer the same result as their `window.workspace.*` names, so scripts
    // and the control protocol see the outcome instead of `null`; the menu/shortcut source still
    // runs them through `run_fired`, which keeps a refusal in the status bar.
    let workspace_short = matches!(id, "workspace.new" | "workspace.delete" | "workspace.lock" | "workspace.reset");
    if (owned != id || workspace_short)
        && let Some(result) = crate::workspace_ui::run_command(app, ctx, &CommandRef::with_params(owned, params.clone()))
    {
        return Some(result);
    }
    if let Some(workspace) = workspace_id(id) {
        return Some(crate::workspace_ui::select(app, workspace).map(|()| json!({"workspace": app.workspaces.set.current})));
    }
    None
}

/// The commands the shell answers itself before the engine (File › Open and Save with the
/// dialogs they ask, loading a path as a selection, …); `Ok(None)` for any other.
fn invoke_file_commands(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Result<Option<Value>, String> {
    let result = match id {
        // ⌘↩ / Ctrl+Enter (#306): load the path selected in the Paths panel (or the one being
        // drawn) as a selection.
        "path.toSelection" if params.get("name").is_none() => crate::vector_ui::path_to_selection(app, params.clone()),
        // ⌘⇧↩ / ⌘⌥↩ / ⇧⌥⌘↩ load the same path, adding it to, subtracting it from or intersecting
        // it with the selection.
        "path.addToSelection" | "path.subtractFromSelection" | "path.intersectWithSelection" if params.get("name").is_none() => {
            let mut p = params.as_object().cloned().unwrap_or_default();
            let mode = match id {
                "path.addToSelection" => "add",
                "path.subtractFromSelection" => "subtract",
                _ => "intersect",
            };
            p.insert("mode".into(), json!(mode));
            // As in the engine's commands, these leave Make Selection's remembered values alone (#29272).
            p.insert("remember".into(), json!(false));
            crate::vector_ui::path_to_selection(app, Value::Object(p))
        }
        "image.duplicate" if params.as_object().is_none_or(|o| o.is_empty()) && !ctx.input(|i| i.modifiers.alt) => {
            crate::duplicate_image_ui::open(app, false).map(dialog_reply)
        }
        "layer.duplicate" if params.as_object().is_none_or(|o| o.is_empty()) => crate::duplicate_layer_ui::open(app).map(dialog_reply),
        // Type › Manage Missing Fonts asks in a dialog; with no missing font it does nothing (#18322).
        "type.resolveMissingFonts" if params.as_object().is_none_or(|o| o.is_empty()) => {
            Ok(crate::dialogs::manage_missing_fonts::open(app).map_or_else(|| json!({"missing": []}), dialog_reply))
        }
        "file.new" if params.as_object().is_none_or(|o| o.is_empty()) => Ok(dialog_reply(crate::dialogs::legacy_new_dialog::open_new(app))),
        "file.open" => {
            if let Some(path) = params.get("path").and_then(Value::as_str) {
                match params.get("svgScale") {
                    // An SVG at a size of the caller's own, as the Open SVG dialog opens it (#8910).
                    // The scale is judged as the f32 the import uses: 1e-50 or 1e300 would otherwise
                    // become 0 or infinity there and open at the drawing's own size.
                    Some(k) => match k.as_f64().map(|k| k as f32).filter(|k| k.is_finite() && *k > 0.0) {
                        Some(k) => app.open_svg_scaled(path, k, None).map(|w| json!({"warnings": w})),
                        None => Err("`svgScale` must be a positive number the import can scale by (about 1e-38 to 3e38)".into()),
                    },
                    None => open_path(app, path),
                }
            } else {
                app.open_dialog_file()
            }
        }
        "file.import.videoFramesToLayers" if params.get("path").and_then(Value::as_str).is_none() => {
            // Footage over the frame limit asks before it imports the first frames (#26747).
            app.ask_folder(|app, path| import_video_frames(app, path, true))
        }
        // The menu opens the form. Parameterized scripts keep the existing picker/direct path.
        "file.import.variableDataSets" if params.is_null() || params.as_object().is_some_and(|params| params.is_empty()) => {
            crate::import_data_set_dialog::open(app).map(dialog_reply)
        }
        // Parameterized no-path imports still ask for the CSV (#8816); a path imports directly.
        "file.import.variableDataSets" if params.get("path").and_then(Value::as_str).is_none() => {
            let doc = app.active_doc_id()?;
            let params = params.clone();
            app.pick_file_bytes_filtered(&["csv", "txt"], move |app, _name, bytes| {
                app.refocus(doc)?;
                let text = data_sets_text(&bytes, &params)?;
                // A file that does not fit the document's variables is refused with an alert
                // that says why, and nothing changes (#13923).
                if let Some(problem) = photocraft_engine::data_sets_problem(&app.session, &text, &params) {
                    let reason = problem_text(&problem);
                    let message = format!("{} {reason}", tl!("Could not parse the file contents as a data set."));
                    crate::dialogs::alerts::alert(app, message.clone());
                    return Err(message);
                }
                let r = photocraft_engine::import_data_sets_text(&mut app.session, &text, &params).map_err(|e| e.to_string());
                app.sync_views();
                r
            })
        }
        // File > Import > WIA Support… (#13938): with no WIA device, the reference application
        // answers the menu item with the "WIA Support" error alert instead of nothing. A result
        // that reports devices stays as silent as it is today, and off Windows the item keeps
        // today's path whole (the reference was not measured there).
        #[cfg(target_os = "windows")]
        "file.import.wiaSupport" => {
            let r = app.run("file.import.wiaSupport", params.clone())?;
            if let Some((message, hint)) = wia_no_device_text(&r) {
                // This notice requires an explicit OK; Escape and the title-bar close button do not answer it.
                let alert = craft::ui::dialog::Alert::new(tl!("WIA Support"), message)
                    .tone(craft::theme::variant::Tone::Bad, hint)
                    .close_on_escape(false)
                    .show_close_button(false);
                crate::dialogs::alerts::show(app, alert);
            }
            Ok(r)
        }
        "file.save" => {
            // Writes back only to a layered file that holds the whole document; anything else
            // goes through Save As, so the original is never overwritten with less (#3806).
            let choices = crate::FormatChoices::from_params(params, id)?;
            match params.get("path").and_then(Value::as_str) {
                Some(path) => app.save_as_with(Some(path.to_string()), choices),
                None => {
                    // Whether its own file can hold the document counts the path being drawn (#33131). With no file
                    // yet the save dialog comes first, and cancelling it must change nothing. With a file, the path
                    // goes in before the prompt or dialog below opens, so cancelling the changed-on-disk prompt,
                    // the format options or the Save dialog leaves that History step (Undo takes it back). A shape being
                    // drawn adds a layer, which its own file can't hold if it doesn't hold the document now: the Save
                    // dialog then comes first, as with no file, and the shape goes in once a file is chosen.
                    let mut defer = false;
                    if app.session.active().is_some_and(|d| d.file_to_save().is_some()) {
                        // Another save waiting on its format options refuses this one: before the drawing goes in.
                        if app.save_options_open() {
                            return Err(crate::SAVE_OPTIONS_OPEN.into());
                        }
                        defer = crate::vector_ui::draft_adds_layer(app)
                            && app.session.active().is_some_and(|d| d.file_to_save().is_some_and(|p| !photocraft_engine::file_cmds::holds_at(&d.doc, p)));
                        if !defer {
                            crate::vector_ui::save_draft(app)?;
                        }
                    }
                    let own = app
                        .session
                        .active()
                        .and_then(|d| d.file_to_save().map(str::to_owned).map(|p| (photocraft_engine::file_cmds::holds_at(&d.doc, &p), p, d)));
                    // Before a prompt asks about its own file: a print standard can't go there.
                    if let (Some(pdf), Some((holds, path, d))) = (&choices.pdf, &own)
                        && (*holds || crate::saves_flat_in_place(&d.doc, path))
                    {
                        pdf.check_own_file(path)?;
                    }
                    match own {
                        Some((true, path, d)) => {
                            // Another app changed the file since it was opened or saved: ask first (#6596).
                            let doc = d.doc.id;
                            // No file name is asked here either, so no ICC Profile box: the file keeps its profile (#26063).
                            let choices = crate::FormatChoices { embed_profile: None, ..choices };
                            crate::disk_change_prompt::intercept(app, doc, &path, false, choices.clone()).unwrap_or_else(|| app.save_in_place(path, choices))
                        }
                        Some((false, path, d)) if photocraft_engine::file_cmds::saves_in_place(&path) => {
                            // Its own file is layered but can't hold what the document has now.
                            let losses = photocraft_engine::file_cmds::losses_at(&d.doc, &path);
                            let name = crate::file_open::display_name(&path);
                            let title = crate::i18n::fmt(tl!("{name} can't keep everything in this document"), &[("name", name.as_str())]);
                            let mut lines = losses;
                            lines.push(tl!("Choose a format that keeps it, such as PhotoCraft (.pcraft), or save a copy.").to_string());
                            crate::notices::post(app, title, lines, craft::theme::variant::Tone::Neutral, None);
                            app.save_dialog_flow(None, choices, false, true)
                        }
                        // Its own flat file, while it still keeps the whole document (one plain
                        // layer it can store): written back, as Photoshop's Save does (#5733),
                        // asking first if another app changed it (#6596), then JPEG Options for a
                        // JPEG (#2223), or TIFF, Targa or DDS Options for those. Cancel in either writes
                        // nothing.
                        Some((false, path, d)) if !defer && crate::saves_flat_in_place(&d.doc, &path) => {
                            let doc = d.doc.id;
                            if app.save_options_open() {
                                return Err(crate::SAVE_OPTIONS_OPEN.into());
                            }
                            // No file name is asked, so there is no ICC Profile box: the file keeps its profile,
                            // as a layered file written back does (#26063). A recorded plain Save that carries
                            // the box plays through `replay_save`.
                            let choices = crate::FormatChoices { embed_profile: None, ..choices };
                            crate::disk_change_prompt::intercept(app, doc, &path, false, choices.clone())
                                .unwrap_or_else(|| app.save_flat_in_place(path, choices))
                        }
                        // Any other flat file asks for its name; confirming its own file records a
                        // plain Save that writes the file an action is played on (#3531).
                        _ => app.save_dialog_flow(None, choices, true, true),
                    }
                }
            }
        }
        "file.exit" => {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            Ok(Value::Null)
        }
        "file.clearRecent" => {
            app.clear_recent();
            Ok(Value::Null)
        }
        "file.removeRecent" => {
            let path = params.get("path").and_then(Value::as_str).ok_or("file.removeRecent needs a \"path\"")?;
            app.remove_recent(path);
            Ok(Value::Null)
        }
        id if id.starts_with("file.openRecent.") => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                match id.rsplit('.').next().and_then(|s| s.parse::<usize>().ok()).and_then(|i| app.ui.recent_files.get(i).cloned()) {
                    Some(p) => open_path(app, &p),
                    None => Err("no such recent file".to_string()),
                }
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = app;
                let message = "Open Recent is unavailable on the web";
                Err(tl!(message).to_string())
            }
        }
        "file.saveAs" => {
            let choices = crate::FormatChoices::from_params(params, id)?;
            let path = params.get("path").and_then(Value::as_str).map(str::to_string);
            // A path whose type can't keep the whole document is refused: Save a Copy writes
            // those (#26060). A recorded Save As replays as before (`replay_save`).
            if let Some(refusal) = path.as_deref().and_then(|path| app.session.active().and_then(|st| crate::file_dialog::save_as_refusal(&st.doc, path))) {
                return Err(refusal);
            }
            app.save_as_with(path, choices)
        }
        crate::dialogs::save_all::COMMAND => crate::dialogs::save_all::start(app, ctx),
        _ => return Ok(None),
    };
    result.map(Some)
}

// Ids that reached `invoke_unguarded`, in order, so a test can see a command re-enter the shared dispatch.
#[cfg(test)]
thread_local! {
    pub(crate) static DISPATCHED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The no-device alert's message and hint for a `file.import.wiaSupport` result, or `None` when
/// it opens nothing: a list that names devices, or a result without one. An empty list from a
/// real enumeration (`enumerated: true`) gets the "connect and switch it on" advice; today's
/// Windows builds report `enumerated: false`, where a connected scanner would be missed too, so
/// the alert says the search is not available yet instead of blaming the device. Only the
/// Windows arm uses it; off Windows that arm is not built.
#[cfg(target_os = "windows")]
pub(crate) fn wia_no_device_text(result: &Value) -> Option<(&'static str, &'static str)> {
    let devices = result.get("devices").and_then(Value::as_array)?;
    if !devices.is_empty() {
        return None;
    }
    if result.get("enumerated").and_then(Value::as_bool) == Some(true) {
        Some((tl!("No WIA-compatible device was found."), tl!("Check that the device is connected to the computer and switched on.")))
    } else {
        Some((
            tl!("PhotoCraft cannot search for WIA devices yet."),
            tl!("A connected scanner or camera is not found either; importing through WIA is not available in this version."),
        ))
    }
}

/// Dispatch UI actions and dialogs, falling back to the engine for other commands.
pub(crate) fn invoke_unguarded(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: Value) -> Result<Value, String> {
    invoke_unguarded_typed(app, ctx, id, params, false).map_err(|error| error.to_string())
}

fn no_document(message: &str) -> EngineError {
    EngineError::Automation { code: AutomationErrorCode::NoDocument, message: message.to_owned() }
}

fn invoke_document_command(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<EngineResult<Value>> {
    match id {
        // The menu opens Rename Layers for a multi-selection and renames a single layer in place (#11828).
        "layer.renameLayer" if params.get("name").is_none() => Some((|| {
            if params.get("layer").is_none()
                && let Some(dialog) = crate::dialogs::rename_layers_ui::open(app)
            {
                return Ok(dialog_reply(dialog));
            }
            let st = app.session.active().ok_or_else(|| no_document("no document"))?;
            let id = params.get("layer").and_then(Value::as_u64).or(st.active_layer.map(|l| l.0));
            let id = photocraft_doc::LayerId(id.ok_or_else(|| EngineError::Other("no active layer".into()))?);
            st.doc.layer(id).ok_or_else(|| EngineError::Other("no such layer".into()))?;
            // The name field is in the Layers panel, which the Home screen does not show.
            if app.home_screen_up() {
                return Err(EngineError::Other(tl!("Leave the Home screen to rename a layer.").into()));
            }
            crate::panel_docking::show_over_hidden(app, "layers").map_err(EngineError::Other)?;
            app.layers_rename = Some(id);
            // The name field needs the layer's row: its closed groups open and the row scrolls into view (#28448).
            app.pending_reveal = Some((id, craft::layers::ui::panel::Groups::Open));
            Ok(Value::Null)
        })()),
        // With the work path selected in the Paths panel, Clear deletes it, not the layer's pixels (#29600).
        "edit.clear" if params.as_object().is_none_or(|o| o.is_empty()) && clears_work_path(app) => {
            // An open Free Transform box may be on that path, and the layer isn't what the user meant either.
            if app.ui.transform.is_some() {
                return Some(Err(EngineError::Other(tl!("Commit or cancel the transform first").into())));
            }
            Some(app.run_typed("path.delete", json!({"name": "work", "historyName": "Delete Selection"})))
        }
        // Layer › New Adjustment Layer › <kind>… asks with the New Layer dialog first (#25572); with params it runs as is.
        // The Layers panel's adjustment button runs the command itself, so it makes the layer at once.
        adjustment if crate::new_layer_ui::asks_adjustment_first(adjustment, params) => {
            Some(crate::new_layer_ui::open_adjustment(app, adjustment).map(dialog_reply).map_err(EngineError::Other))
        }
        "window.newWindowForDocument" => Some((|| {
            let doc = app.session.active_index().ok_or_else(|| no_document("no document"))?;
            let wid = app.ui.alloc_id();
            // As in Arrange › New Window, a new window starts unmirrored.
            let view = crate::state::View { flip_horizontal: false, ..app.ui.views[doc].clone() };
            app.ui.windows.push(crate::state::DocWindow { id: wid, document: doc, view, open: true, floating: false, focused: false, position: None });
            Ok(json!({"window": wid}))
        })()),
        _ => None,
    }
}

/// Layer Content Options on a filter layer: its filter's dialog on the layer's parameters, as a
/// double-click on its thumbnail opens it (the keyboard's way there, #11408). `None` when the
/// active layer is not a filter layer.
fn filter_layer_options(app: &mut PhotocraftApp) -> Option<EngineResult<Value>> {
    let st = app.session.active()?;
    let layer = st.active_layer.filter(|id| st.doc.layer(*id).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Filter(_))))?;
    Some(match crate::filter_layer_dialog::open(app, layer) {
        Ok(Some(dialog)) => Ok(dialog_reply(dialog)),
        Ok(None) => Err(EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message: tl!("This filter has no settings to change.").into() }),
        Err(e) => Err(EngineError::Other(e)),
    })
}

/// Runs Layer Content Options before Properties opens. The Layers panel comes here also where the menu entry is greyed:
/// the engine then refuses the command, whose reply only names the editor (#27151, #27154, #27155). Parameters that are
/// not an object or null, or that the command does not document, are refused either way, as the engine refuses them
/// before Properties shows.
fn run_content_options(app: &mut PhotocraftApp, id: &str, params: Value) -> EngineResult<Value> {
    if !app.session.is_enabled(id) && crate::panels::layers_events::opens_content(app) {
        if !(params.is_object() || params.is_null()) {
            return Err(EngineError::BadParams { cmd: id.to_string(), msg: "params must be a JSON object".into() });
        }
        photocraft_engine::check_command_parameter_keys(id, &params)?;
        // No command runs here, so the reply the engine would give (the layer and its editor) is built from the
        // active layer, and a failure shown earlier is cleared as a command's success does.
        let reply = app.session.active().and_then(|st| {
            use photocraft_doc::LayerContent as C;
            let l = st.doc.layer(st.active_layer?)?;
            let editor = match &l.content {
                C::Adjustment(a) => format!("adjustment:{}", photocraft_engine::commands::adjustment_kind(a)),
                C::Fill(_) => "fill".to_owned(),
                C::Text(_) => "text".to_owned(),
                C::Smart(_) => "smartObject".to_owned(),
                C::Shape(_) => "shape".to_owned(),
                C::Filter(f) => format!("filter:{}", f.command),
                _ => return None,
            };
            Some(json!({"layer": l.id.0, "editor": editor}))
        });
        if app.ui.status_error {
            app.ui.status.clear();
            app.ui.status_error = false;
        }
        return Ok(reply.unwrap_or(Value::Null));
    }
    app.run_typed(id, params)
}

/// What a save does first: a pending Free Transform is applied, and Save a Copy and Save Contents put the path being drawn
/// into the document (the other saves do so when they write). The display options go in here, before the engine's command writes
/// them and the drawing ends over it (#33131). `Some` ends the command with that result.
fn before_save(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let done = crate::transform_tool::before_save(app, id, params);
    if done.is_some() {
        return done;
    }
    draft_before_save(app, id)
}

/// Save a Copy and Save Contents put the path being drawn into the document before the engine's command writes (#33131),
/// whichever route runs them: the menu, a script, an action or `engine.execute`. `Some` ends the command with that result.
pub(crate) fn draft_before_save(app: &mut PhotocraftApp, id: &str) -> Option<Result<Value, String>> {
    if !matches!(id, "file.saveACopy" | photocraft_engine::actions_cmds::SAVE_CONTENTS) {
        return None;
    }
    // On a document that is no smart object's contents Save Contents is refused whatever is drawn.
    if id == photocraft_engine::actions_cmds::SAVE_CONTENTS && !app.session.is_enabled(id) {
        return None;
    }
    if let Err(e) = crate::vector_ui::save_draft(app) {
        return Some(Err(e));
    }
    if id == "file.saveACopy" {
        app.own_mask_overlay();
    }
    None
}

/// A menu creation has a New Layer step; the panel footer starts at Pattern Fill.
fn open_pattern_fill_dialog(app: &mut PhotocraftApp, from_layers_panel: bool) -> EngineResult<Value> {
    let dialog = if from_layers_panel { crate::pattern_fill_ui::open_new(app) } else { crate::new_layer_ui::open_pattern(app) };
    dialog.map(dialog_reply).map_err(EngineError::Other)
}

fn invoke_unguarded_typed(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: Value, from_layers_panel: bool) -> EngineResult<Value> {
    #[cfg(test)]
    DISPATCHED.with(|log| log.borrow_mut().push(id.to_owned()));
    let disabled = |message| EngineError::Automation { code: AutomationErrorCode::CommandDisabled, message };
    // File › Save and the unsaved-changes prompt's Save write from here without `run`: they must
    // not write Apply Data Set's Preview either. The dialog shows it again on the next frame.
    crate::panels::apply_data_set_ui::end_preview(app);
    if let Some(result) = before_save(app, id, &params) {
        return result.map_err(EngineError::Other);
    }
    if let Some(result) = crate::smart_svg_ui::intercept(app, id, &params) {
        return result.map_err(EngineError::Other);
    }
    if id == "layer.selectUnderCursor" {
        return select_layer_under_cursor(app, ctx).map_err(EngineError::Other);
    }
    if id == "layer.frame.convert" && params.as_object().is_none_or(|o| o.is_empty()) {
        return frame_convert_dialog(app, id);
    }
    // Artboard from Group from the menu makes the Artboard tool current, its bar showing the new board, as in Photoshop
    // (#14563). Run through the engine, an action or the control channel's command, the tool stays.
    if id == "layer.new.artboardFromGroup" {
        // A layer it doesn't convert changes nothing (an empty reply, #14560), so the tool stays.
        return app.run_typed(id, params).inspect(|made| {
            if !made.as_object().is_some_and(serde_json::Map::is_empty) {
                crate::tool_memory::select(app, crate::state::Tool::Artboard);
            }
        });
    }
    // New Guides From Shape shows the kinds of guide it added; a refusal keeps the engine's error, so automation tells
    // a bad request from a fault.
    if id == "view.newGuidesFromShape" {
        return crate::canvas::rulers::run_adding_guides(app, id, params);
    }
    // Current Path from the menu names the path selected in the Paths panel or being drawn with the Pen (#30657);
    // without a name the command reads the Work Path, as scripts and actions rely on.
    let params = crate::vector_ui::with_current_path(app, id, params);
    if let Some(up) = crate::move_hover::boundary_command(id) {
        return boundary_step(app, ctx, &params, up).map_err(EngineError::Other);
    }
    if let Some(result) = invoke_early_commands(app, ctx, id, &params) {
        return result.map_err(EngineError::Other);
    }
    if let Some(result) = invoke_shell_commands(app, ctx, id, &params) {
        return result.map_err(EngineError::Other);
    }
    if let Some(result) = invoke_document_command(app, id, &params) {
        return result;
    }
    if let Some(result) = invoke_file_commands(app, ctx, id, &params).map_err(EngineError::Other)? {
        return Ok(result);
    }
    if let Some(result) = invoke_window_command(app, ctx, id, &params) {
        return result.map_err(EngineError::Other);
    }
    if let Some(result) = invoke_export_command(app, id, &params).map_err(EngineError::Other)? {
        return result.map_err(EngineError::Other);
    }
    if let Some(result) = invoke_type_command(app, ctx, id, &params) {
        return result.map_err(EngineError::Other);
    }
    if let Some(result) = invoke_view_command(app, ctx, id, &params) {
        return result.map_err(EngineError::Other);
    }
    match id {
        "edit.search" => {
            crate::palette::toggle(app);
            Ok(Value::Null)
        }
        "help.about" => Ok(dialog_reply(crate::credits::open_about(app, Default::default()))),
        "help.systemInfo" => {
            let dialog = crate::credits::open_system_info(app);
            Ok(json!({"dialog": dialog.value().to_string(), "info": crate::gpu_status::system_info_json(app)}))
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::perf_report::COMMAND => crate::perf_report::invoke(app, &params).map_err(EngineError::Other),
        #[cfg(target_arch = "wasm32")]
        "help.performanceReport" => Err(EngineError::Other(tl!("The performance report needs the desktop app.").to_owned())),
        "layer.smartFilter.blendingOptions" if params.get("blend").is_none() && params.get("opacity").is_none() => {
            let st = app.session.active().ok_or_else(|| no_document("no document open"))?;
            let layer = params
                .get("layer")
                .and_then(Value::as_u64)
                .map(photocraft_doc::LayerId)
                .or(st.active_layer)
                .ok_or_else(|| disabled("no layer selected".into()))?;
            let Some(photocraft_doc::LayerContent::Smart(sm)) = st.doc.layer(layer).map(|l| &l.content) else {
                return Err(disabled("the layer is not a Smart Object".into()));
            };
            let index = match params.get("index") {
                Some(v) => v
                    .as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .ok_or_else(|| EngineError::Automation { code: AutomationErrorCode::InvalidParameters, message: "invalid Smart Filter index".into() })?,
                None => sm.smart_filters.len().checked_sub(1).ok_or_else(|| disabled("the Smart Object has no Smart Filters".into()))?,
            };
            crate::smart_filter_dialog::open(app, layer, index).map(dialog_reply).map_err(EngineError::Other)
        }
        crate::layers_panel_ui::LOCK_LAYERS
            if (params.is_null() || params.as_object().is_some_and(|o| o.is_empty()))
                && app.session.active().is_some_and(|st| st.selected_layers().iter().any(|id| st.doc.is_background(*id))) =>
        {
            if let Some(reason) = app.session.disabled_reason(id) {
                return Err(disabled(reason));
            }
            Ok(dialog_reply(crate::layers_panel_ui::open_lock_layers(app)))
        }
        "layer.layerStyle.blendingOptions" if params.as_object().is_none_or(|o| o.is_empty()) => {
            if let Some(reason) = app.session.disabled_reason(id) {
                return Err(disabled(reason));
            }
            crate::layer_style::open(app, Some(crate::layer_style::BLENDING)).map(dialog_reply).ok_or_else(|| disabled(crate::layer_style::refusal(app)))
        }
        // Only interactive creation opens the Color Picker; it creates the layer on OK,
        // so Cancel leaves neither an orphan layer nor an undo/redo history entry. Fill Behind (the cut-out bar's
        // bucket, #19674) works the same way. Explicit parameters continue straight to the engine.
        // Layer › New Fill Layer › Solid Color… asks with the New Layer step first, whose OK opens the picker; the
        // Layers panel's fill button asks for the picker at once (#26628).
        "layer.newFillLayer.solidColor" | photocraft_engine::solid_fill_cmds::FILL_BEHIND if crate::solid_fill_ui::is_interactive(id, &params) => {
            let dialog = crate::solid_fill_ui::open_interactive(app, id, &params).ok_or_else(|| no_document("no document is open"))?;
            Ok(dialog_reply(dialog))
        }
        // Solid Color fills and solid-colour shapes use the Color Picker, Pattern fills the Pattern
        // Fill dialog; other adjustment / fill / shape controls use Properties.
        "layer.layerContentOptions" => {
            if let Some(r) = filter_layer_options(app) {
                return r;
            }
            if let Some(dialog) = crate::solid_fill_ui::open(app).or_else(|| crate::shape_fill_ui::open(app)) {
                return Ok(dialog_reply(dialog));
            }
            if let Some(dialog) = crate::pattern_fill_ui::open(app) {
                return Ok(dialog_reply(dialog));
            }
            let r = run_content_options(app, id, params)?;
            crate::panel_docking::show_panel(app, "properties", Some(true)).map_err(EngineError::Other)?;
            Ok(r)
        }
        // Edit › Stroke…: open its full options dialog when called from menus/context
        // menus. Explicit params from Actions, CLI, MCP and control channel execute directly.
        crate::stroke_ui::COMMAND if params.as_object().is_none_or(|o| o.is_empty()) => {
            // A targeted smart-filter mask can admit Stroke without a raster layer.
            if let Some(why) = app.session.disabled_reason_with(id, &app.with_mask_target(id, params)) {
                return Err(disabled(why));
            }
            Ok(dialog_reply(crate::stroke_ui::open(app)))
        }
        // Layer › New › Group… / Group from Layers… (and the Layers panel's menu, ⌥-click on its
        // New Group button): Photoshop's New Group dialog. Explicit params run the engine directly,
        // and Group Layers (⌘G) never asks.
        _ if crate::new_group_ui::fronts(id) && params.as_object().is_none_or(|o| o.is_empty()) => {
            if let Some(Err(why)) = photocraft_engine::commands::find(id).map(|c| (c.enabled)(&app.session)) {
                return Err(disabled(why));
            }
            Ok(dialog_reply(crate::new_group_ui::open(app, id)))
        }
        // Channels › Channel Options… without params: the dialog on the targeted alpha/spot
        // channel (also in Quick Mask mode, where its row is the selected one), Quick Mask Options
        // in Quick Mask otherwise, or Layer Mask Display Options on a targeted layer mask (with
        // params: the engine directly).
        crate::channel_options_ui::COMMAND if params.as_object().is_none_or(|o| o.is_empty()) => {
            let mask = app.layer_mask_targeted();
            let st = app.session.active().ok_or_else(|| no_document("no document is open"))?;
            let channel = match st.channel_view.target {
                photocraft_engine::channel_cmds::ChannelTarget::Alpha(i) => json!(i),
                _ if st.doc.quick_mask.is_some() => json!("quickMask"),
                _ if mask => json!("mask"),
                _ => return Err(disabled("target an alpha or spot channel, or a layer mask, first".into())),
            };
            let dialog = crate::channel_options_ui::open(app, &channel).ok_or_else(|| disabled("no such channel".into()))?;
            Ok(dialog_reply(dialog))
        }
        // Channels › New Channel… without params: its dialog (with params: the engine). The
        // panel's New button makes one at once, as Photoshop's does.
        crate::channel_options_ui::NEW_CHANNEL if params.as_object().is_none_or(|o| o.is_empty()) => {
            crate::channel_options_ui::open_new_channel(app).map(dialog_reply).map_err(EngineError::Other)
        }
        // Channels › Merge Channels… without params: its dialog, which picks the mode and the
        // documents (with params: the engine).
        crate::dialogs::merge_channels_ui::COMMAND if params.as_object().is_none_or(|o| o.is_empty()) => {
            if let Some(Err(why)) = photocraft_engine::commands::find(id).map(|c| (c.enabled)(&app.session)) {
                return Err(disabled(why));
            }
            let dialog = crate::dialogs::merge_channels_ui::open(app).ok_or_else(|| no_document("no document is open"))?;
            Ok(dialog_reply(dialog))
        }
        // Channels › New Spot Channel… without params: its dialog (with params: the engine).
        crate::channel_options_ui::NEW_SPOT if params.as_object().is_none_or(|o| o.is_empty()) => {
            if app.session.active().is_none() {
                return Err(no_document("no document is open"));
            }
            crate::channel_options_ui::open_new_spot(app).map(dialog_reply).map_err(disabled)
        }
        // Select › Find Layers: the Layers panel's Name filter (#10884).
        "select.findLayers" => crate::layer_filter_ui::find::invoke(app, params).map_err(EngineError::Other),
        // Select › Subject from the menu replaces a selection only after the question (#31850); the options bar, the
        // task bar, scripts and actions run the command as before.
        "select.subject" if subject_asks(app, &params) => {
            if let Some(why) = app.session.disabled_reason(id) {
                return Err(disabled(why));
            }
            ask_subject(app).map(dialog_reply).map_err(EngineError::Other)
        }
        "select.sky" if params.as_object().is_none_or(|o| o.is_empty()) => {
            let result = app.run_typed(id, params)?;
            let no_sky = tl!("No sky was detected");
            match result.get("changed").and_then(Value::as_bool) {
                Some(false) => {
                    app.ui.status = no_sky.into();
                    app.ui.status_error = false;
                }
                Some(true) if app.ui.status == no_sky => app.ui.status.clear(),
                _ => {}
            }
            Ok(result)
        }
        // Photoshop's "Select and Mask…" is the engine's select.refineEdge.
        // Select › Color Range… from the menu: the dialog (with params: the engine directly).
        "select.colorRange" if params.as_object().is_none_or(|o| o.is_empty()) => {
            if let Some(why) = app.session.disabled_reason(id) {
                return Err(disabled(why));
            }
            crate::color_range_ui::open(app).map(dialog_reply).map_err(EngineError::Other)
        }
        // Explicit parameters continue straight to the engine.
        photocraft_engine::pattern_fill_cmds::CREATE if params.as_object().is_none_or(|o| o.is_empty()) => open_pattern_fill_dialog(app, from_layers_panel),
        // Edit › Fill… from the menu or its shortcuts: the Fill dialog (with params: the engine).
        crate::fill_ui::COMMAND if params.as_object().is_none_or(|o| o.is_empty()) => {
            // Admission follows the effective mask/channel target, just like enablement and run.
            if let Some(why) = app.session.disabled_reason_with(id, &app.with_mask_target(id, params)) {
                return Err(disabled(why));
            }
            Ok(dialog_reply(crate::fill_ui::open(app)))
        }
        // Photoshop's workspace (select_mask_ui); `distort_ui::menu` routes it first.
        "select.selectAndMask" => crate::select_mask_ui::open_routed(app, &params)
            .map(|_| json!({"selectAndMask": crate::distort_ui::workspace_fields(app, "select.selectAndMask")}))
            .map_err(EngineError::Other),
        // Select › Transform Selection from the menu: the interactive box (with params: the engine).
        "select.transformSelection" if params.as_object().is_none_or(|o| o.is_empty()) => {
            crate::transform_tool::begin_selection(app, ctx).map(|_| transform_reply(app)).map_err(EngineError::Other)
        }
        // With path components or anchors selected, Copy and Cut take them, not the layer (#7321, #33233).
        "edit.copy" | "edit.cut" if params.as_object().is_none_or(|o| o.is_empty()) && crate::path_components::takes(app, id) => {
            crate::path_components::copy_or_cut(app, id)
        }
        "edit.paste" if app.session.active().is_some() && params.as_object().is_none_or(|o| o.is_empty()) => paste_from_menu(app),
        // Components copied after any pixels paste in place here too (they always paste in place);
        // otherwise the engine's Paste in Place runs as before.
        "edit.pasteSpecial.pasteInPlace" if app.session.active().is_some() && params.as_object().is_none_or(|o| o.is_empty()) => {
            let read = app.import_os_clipboard();
            if app.session.clipboard_busy().is_none() && crate::path_components::pastes(app) {
                return crate::path_components::paste(app);
            }
            read.map_err(EngineError::Other)?;
            app.clip_read_for_paste = true;
            app.run_typed("edit.pasteSpecial.pasteInPlace", json!({}))
        }
        // Layer › New › Layer… (⇧⌘N) asks first, as in Photoshop; with params it runs as is.
        crate::new_layer_ui::COMMAND if params.as_object().is_none_or(|o| o.is_empty()) || crate::new_layer_ui::from_footer_request(&params) => {
            let dialog = if crate::new_layer_ui::from_footer_request(&params) {
                crate::new_layer_ui::open_from_footer(app, &params).map_err(EngineError::Other)?
            } else {
                crate::new_layer_ui::open(app).map_err(EngineError::Other)?
            };
            Ok(dialog_reply(dialog))
        }
        // Layer › New › Layer from Background… asks with the New Layer dialog too (#14819); with params it runs as is.
        crate::dialogs::layer_from_background_ui::COMMAND if params.as_object().is_none_or(|o| o.is_empty()) => {
            Ok(dialog_reply(crate::dialogs::layer_from_background_ui::open(app).map_err(EngineError::Other)?))
        }
        // A mode greyed in the document asks with that dialog too, Mode Normal and the other values kept (#18167).
        crate::dialogs::layer_from_background_ui::COMMAND if crate::dialogs::layer_from_background_ui::asks_about(app, &params).is_some() => {
            let mut reply = dialog_reply(crate::dialogs::layer_from_background_ui::open_for_greyed_mode(app, &params).map_err(EngineError::Other)?);
            reply["greyedMode"] = params["mode"].clone();
            Ok(reply)
        }
        // Layer › Layer Style › <effect>… opens the Layer Style dialog on that effect.
        ls if params.as_object().is_none_or(|o| o.is_empty())
            && ls.strip_prefix("layer.layerStyle.").is_some_and(|k| crate::layer_style::KINDS.iter().any(|(kind, _)| *kind == k)) =>
        {
            if let Some(reason) = app.session.disabled_reason(ls) {
                return Err(disabled(reason));
            }
            let kind = &ls["layer.layerStyle.".len()..];
            crate::layer_style::open(app, Some(kind)).map(dialog_reply).ok_or_else(|| disabled(crate::layer_style::refusal(app)))
        }
        // The rotations and flips refuse the Background among several selected layers with an alert (#28315), and two of
        // them a layer linked to it (#28317).
        "edit.transform.rotate180"
        | "edit.transform.rotate90Cw"
        | "edit.transform.rotate90Ccw"
        | "edit.transform.flipHorizontal"
        | "edit.transform.flipVertical" => app.run_typed(id, params).inspect_err(|error| {
            use photocraft_engine::extra_cmds::{FLIP_LINKED_LOCKED, FLIP_LOCKED, ROTATE_LINKED_LOCKED, ROTATE_LOCKED};
            let message = match error.to_string().as_str() {
                ROTATE_LOCKED => tl!("Could not rotate because the layer is locked."),
                FLIP_LOCKED => tl!("Could not flip because the layer is locked."),
                ROTATE_LINKED_LOCKED => tl!("Could not rotate because linked layers are locked."),
                FLIP_LINKED_LOCKED => tl!("Could not flip because linked layers are locked."),
                _ => return,
            };
            let alert = craft::ui::dialog::Alert::new(tl!("PhotoCraft"), message).tone(craft::theme::variant::Tone::Bad, tl!("Error"));
            crate::dialogs::alerts::show(app, alert);
        }),
        "layer.newLayerBasedSlice" => app.run_typed(id, params).inspect_err(|error| {
            if matches!(error, EngineError::Disabled(_, why) if why == photocraft_engine::slice_cmds::SLICES_LOCKED) {
                crate::slice_ui::locked_alert(app);
            }
        }),
        "layer.videoLayers.reloadFrame" => {
            let r = app.run_typed(id, params)?;
            // #11113: reloading a clip salvaged from a truncated GIF or WebP discloses the loss,
            // as the import and replace-footage paths do.
            crate::notices::footage_warnings(app, &r, crate::i18n::t("Reloaded the footage"));
            Ok(r)
        }
        // An id no arm took and the engine does not know belongs to a framework command set (panel commands,
        // workspace commands, `actionsPanel.*`).
        _ => {
            if photocraft_engine::commands::find(id).is_none() && crate::app::framework::run_command(app, ctx, &CommandRef::with_params(id, params.clone())) {
                return Ok(Value::Null);
            }
            app.run_typed(id, params)
        }
    }
}

/// `problem` in the UI language, its data set number or name filled in.
fn problem_text(problem: &photocraft_engine::ImportProblem) -> String {
    use photocraft_engine::ImportProblem as P;
    match problem {
        P::EmptyFile => tl!("The file is empty: it has no first line of variable names.").to_owned(),
        P::TooManyNames => tl!("There were too many variable names in the first line of the text file.").to_owned(),
        P::TooFewNames => tl!("There were not enough variable names in the first line of the text file.").to_owned(),
        P::UnknownName(name) => crate::i18n::fmt(tl!("The name '{name}' is not a variable in the current document."), &[("name", name)]),
        P::DuplicateName(name) => crate::i18n::fmt(tl!("'{name}' appears more than once in the first line."), &[("name", name)]),
        P::MissingValue(set) => crate::i18n::fmt(tl!("Data set {set} was incomplete."), &[("set", &set.to_string())]),
        P::ExtraValues(set) => crate::i18n::fmt(tl!("Too many values were listed for data set {set}."), &[("set", &set.to_string())]),
    }
}

/// The text of a picked Variable Data Sets file, decoded with the params' `encoding` by the same
/// function the engine's path-based import uses (#13935), so a file it refuses is refused here
/// too and a failed read never replaces the document's data sets.
pub(super) fn data_sets_text(bytes: &[u8], params: &Value) -> Result<String, String> {
    photocraft_engine::decode_data_sets(bytes, params).map_err(|e| e.to_string())
}

fn open_path(app: &mut PhotocraftApp, path: &str) -> Result<Value, String> {
    app.open_path(path).map(|w| json!({"warnings": w}))
}

fn invoke_export_command(app: &mut PhotocraftApp, id: &str, params: &Value) -> Result<Option<Result<Value, String>>, String> {
    let result = match id {
        "file.export.exportAs" => Some(Ok(json!({"dialog": crate::export_dialog::open(app)?.value()}))),
        "file.export.quickExportAsPng" => Some(crate::export_dialog::quick_export_png(app)),
        "file.export.shareJpg" => Some(crate::export_dialog::share(app)),
        "file.export.renderVideo" if params.get("dir").is_none() => {
            #[cfg(target_arch = "wasm32")]
            {
                Some(Err("Render Video to a local directory is unavailable on the web".into()))
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let document = app.session.active().ok_or("no document")?.doc.id;
                let mut render_params = params.as_object().cloned().unwrap_or_default();
                Some(app.ask_folder(move |app, dir| {
                    render_params.insert("dir".into(), json!(dir));
                    app.with_document(document, |app| app.run("file.export.renderVideo", Value::Object(render_params)))
                }))
            }
        }
        layer if matches!(layer, "layer.exportAs" | "layer.quickExportAsPng") && params.as_object().is_none_or(|object| object.is_empty()) => {
            let selected = app.session.active().and_then(|document| document.active_layer).ok_or("no active layer")?;
            if layer == "layer.exportAs" {
                // Several layers (artboards, say) selected: one file each (#3629). The rows follow
                // the Layers panel, top to bottom (#14803); the session keeps its selection bottom
                // to top, so the order is rebuilt from the layer paths: siblings top to bottom, a group
                // before its own members.
                let layers: Vec<photocraft_doc::LayerId> = app
                    .session
                    .active()
                    .map(|document| {
                        let index = document.doc.layers.index();
                        let mut layers = document.selected_layers().to_vec();
                        layers.sort_by(|a, b| {
                            let (a, b) = (index.path(*a).unwrap_or_default(), index.path(*b).unwrap_or_default());
                            // The first differing step decides, higher sibling index first; a path that
                            // ends where the other goes on is the parent, which is listed first.
                            a.iter().zip(b).find(|(x, y)| x != y).map_or_else(|| a.len().cmp(&b.len()), |(x, y)| y.cmp(x))
                        });
                        layers
                    })
                    .unwrap_or_default();
                if layers.len() > 1 {
                    Some(Ok(json!({"dialog": crate::export_dialog::open_layers(app, &layers)?.value()})))
                } else {
                    Some(Ok(json!({"dialog": crate::export_dialog::open_layer(app, selected)?.value()})))
                }
            } else {
                Some(crate::export_dialog::quick_export_selected_layers_png(app))
            }
        }
        _ => None,
    };
    Ok(result)
}

/// Preference key for the Select › Subject question about the current selection (#31850).
pub(crate) const SUBJECT_PREF: &str = "select.subject.discardSelection";

/// Held while the question is open, with the document and the state of it the question was about, and whether it
/// stopped a playing timeline (which is played again after the answer).
pub(crate) struct SubjectAsk {
    document: photocraft_doc::DocId,
    revision: u64,
    playing: bool,
}

/// Whether Select › Subject has a selection to discard and the question was not switched off.
fn ask_before_subject(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.selection.is_some()) && !crate::dialogs::alerts::dismissed(app, SUBJECT_PREF)
}

/// Whether the menu's Select › Subject with `params` asks first: no params or empty ones (as the mode-change guard
/// takes them; other params run the command, which judges them) and [`ask_before_subject`].
/// A playing action's step asks nothing: it runs unattended, as the delete questions' steps do.
fn subject_asks(app: &PhotocraftApp, params: &Value) -> bool {
    (params.is_null() || params.as_object().is_some_and(|o| o.is_empty())) && !app.programmatic_playback && ask_before_subject(app)
}

/// Opens the question; the engine runs `select.subject` only on OK. A playing timeline is stopped while it is open:
/// playback sets the document's frame all the time, which moves the revision that OK is judged against.
fn ask_subject(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    use craft::behavior::IconId;
    use craft::ui::dialog::{PromptChoice, StandardPrompt};
    let (document, revision) = app.session.active().map(|st| (st.doc.id, st.revision)).ok_or_else(|| tl!("No document is open.").to_owned())?;
    let playing = app.ui.timeline.playing();
    let prompt = StandardPrompt::custom(tl!("Your current selection will be discarded. Do you want to continue?").to_owned())
        .title(tl!("Select Subject").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .dont_show_again()
        .tag(SubjectAsk { document, revision, playing });
    let id = crate::dialogs::alerts::open_prompt(app, prompt).map_err(|_| tl!("Answer the open question first.").to_owned())?;
    if playing {
        crate::panels::timeline_ui::stop(app);
    }
    Ok(id)
}

/// Why OK on the question cannot select the subject now: another document or an edit since it was asked, or a mode that
/// holds the command (a pending Perspective Crop, the comparison with the original, Remove strokes).
fn subject_refusal_of(app: &PhotocraftApp, ask: &SubjectAsk) -> Option<String> {
    // The question was about one document as it was then; another one or an edit since would replace a different selection.
    if app.session.active().is_none_or(|st| st.doc.id != ask.document || st.revision != ask.revision) {
        return Some(tl!("The document changed. Choose Select > Subject again.").into());
    }
    held_by_mode(app, "select.subject")
}

/// The command OK on the open question `id` runs, which the automation policy judges it as; `None` for another dialog.
pub(crate) fn subject_command_of(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    crate::dialogs::alerts::prompt_tag::<SubjectAsk>(app).filter(|_| crate::dialogs::alerts::prompt_tagged::<SubjectAsk>(app) == Some(id))?;
    Some(("select.subject".to_owned(), json!({})))
}

/// Why OK on the open question `id` would select nothing, for the control channel, which then leaves the question open
/// with the refusal as the reply. `None` for another dialog or an OK that can run.
pub(crate) fn subject_refusal(app: &PhotocraftApp, id: DialogId) -> Option<String> {
    let ask = crate::dialogs::alerts::prompt_tag::<SubjectAsk>(app).filter(|_| crate::dialogs::alerts::prompt_tagged::<SubjectAsk>(app) == Some(id))?;
    subject_refusal_of(app, ask)
}

/// `PROMPTS` row for the Select › Subject question: OK selects the subject and keeps a ticked "Don't show again";
/// Cancel changes nothing. A timeline the question stopped plays again after either answer, if its document is still
/// the active one. `false` for another family's answer.
pub(crate) fn answer_subject(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut craft::ui::dialog::PromptAnswer) -> bool {
    use craft::ui::dialog::PromptChoice;
    let Some(ask) = answer.take_tag::<SubjectAsk>() else { return false };
    // Only in the document the playback was stopped in: another one has its own playhead.
    let resume = |app: &mut PhotocraftApp| {
        if ask.playing && app.session.active().is_some_and(|st| st.doc.id == ask.document) {
            crate::panels::timeline_ui::resume(app, ctx.input(|i| i.time));
        }
    };
    if answer.choice != PromptChoice::Proceed {
        resume(app);
        return true;
    }
    if let Some(why) = subject_refusal_of(app, &ask) {
        crate::dialogs::alerts::report_error(app, why);
        resume(app);
        return true;
    }
    // Injected Enter and a click on the drawn OK close the question without `dialogs::confirm`: it is judged here.
    if let Err(error) = crate::dialogs::purge_prompt::authorized(app, "select.subject") {
        crate::dialogs::alerts::report_error(app, error);
        resume(app);
        return true;
    }
    // As from the menu without the question: a held Type box drag is applied first, so Select Subject doesn't make it
    // stale. Checked after the revision, which applying it changes.
    crate::type_box_preview::end_drag(app);
    // The History panel scrolls to the new state, as for the menu run without the question.
    let history = crate::panels::history::mark(app);
    let result = app.run_typed("select.subject", json!({}));
    crate::panels::history::file(app, history);
    match result {
        Ok(_) => {
            if answer.skip {
                crate::dialogs::alerts::remember_skip(app, SUBJECT_PREF);
            }
            crate::palette::note_recent(app, "select.subject");
        }
        Err(error) => crate::dialogs::alerts::report_error(app, error.to_string()),
    }
    resume(app);
    true
}

/// Preference key for the Convert to Point Text overflow warning (#18341).
pub(crate) const POINT_OVERFLOW_PREF: &str = "type.convertToPointText.overflow";

/// Held while the overflow warning is open, with the document and the state of it the warning was about.
pub(crate) struct PointOverflowAsk {
    params: Value,
    document: photocraft_doc::DocId,
    revision: u64,
}

/// Whether a paragraph type layer that command `id` would turn into point text (`params.layer`, else every selected
/// one) has a box that hides any of its text.
fn paragraph_overflows(app: &PhotocraftApp, id: &str, params: &Value) -> bool {
    let Some(st) = app.session.active() else { return false };
    photocraft_engine::type_extra_cmds::point_text_targets(&app.session, id, params).into_iter().any(|target| {
        let Some(photocraft_doc::LayerContent::Text(text)) = st.doc.layer(target).map(|l| &l.content) else { return false };
        let layout = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).layout(text, st.doc.resolution_dpi);
        // Vertical type keeps its hidden text when converted, so there is nothing to warn about.
        !layout.vertical && layout.overflows(&text.text)
    })
}

/// Opens the overflow warning when converting would drop hidden text: `Some` stops the caller, with the warning's id
/// or, when another question keeps it from opening, an error (#23854).
fn ask_point_overflow(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<DialogId, String>> {
    if !paragraph_overflows(app, id, params) || crate::dialogs::alerts::dismissed(app, POINT_OVERFLOW_PREF) {
        return None;
    }
    let (document, revision) = app.session.active().map(|st| (st.doc.id, st.revision))?;
    use craft::behavior::IconId;
    use craft::ui::dialog::{PromptChoice, StandardPrompt};
    let prompt = StandardPrompt::custom(tl!("Some of the text does not fit in its box and will be deleted if you convert to point text. Continue?").to_owned())
        .title(tl!("Convert to Point Text").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .dont_show_again()
        .tag(PointOverflowAsk { params: params.clone(), document, revision });
    // Another open question keeps the warning closed and nothing converts: the call fails (#23854).
    Some(crate::dialogs::alerts::open_prompt(app, prompt).map_err(|_| "another question is already open".to_owned()))
}

/// `PROMPTS` row for the Convert to Point Text overflow warning (#18341).
pub(crate) fn answer_point_overflow(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut craft::ui::dialog::PromptAnswer) -> bool {
    use craft::ui::dialog::PromptChoice;
    let Some(ask) = answer.take_tag::<PointOverflowAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    // The warning was about one document as it was then: another document made active, or an edit since, would
    // convert (and drop text from) something the warning did not look at.
    if app.session.active().is_none_or(|st| st.doc.id != ask.document || st.revision != ask.revision) {
        crate::dialogs::alerts::report_error(app, tl!("The document changed. Choose Convert to Point Text again."));
        return true;
    }
    let history = crate::panels::history::mark(app);
    let result = app.run("type.convertToPointText", ask.params);
    crate::panels::history::file(app, history);
    match result {
        Ok(_) if answer.skip => crate::dialogs::alerts::remember_skip(app, POINT_OVERFLOW_PREF),
        Ok(_) => {}
        Err(error) => crate::dialogs::alerts::report_error(app, error),
    }
    true
}

/// The tag of the Video Frames to Layers frame limit warning (#26747): the footage asked about.
pub(crate) struct FrameLimitAsk {
    path: String,
}

/// Runs Video Frames to Layers on `path` and shows the import's warnings. With `ask`, footage with more frames than
/// the command imports opens nothing and opens the frame limit warning instead: Continue imports the first frames
/// as a new document ([`answer_frame_limit`]), Cancel changes nothing (#26747).
fn import_video_frames(app: &mut PhotocraftApp, path: String, ask: bool) -> Result<Value, String> {
    let result = app.run("file.import.videoFramesToLayers", json!({"path": &path, "askOverLimit": ask}))?;
    if result["overLimit"] == true {
        use craft::behavior::IconId;
        use craft::ui::dialog::{PromptChoice, StandardPrompt};
        let limit = result["limit"].as_u64().unwrap_or_default().to_string();
        let message = crate::i18n::fmt(
            tl!("This will produce a large document and possibly take a long time. Frames will be limited to {limit}."),
            &[("limit", limit.as_str())],
        );
        let prompt = StandardPrompt::custom(message)
            .title(tl!("Import Video To Layers").to_owned())
            .icon(IconId::new("warning"))
            .button(PromptChoice::Proceed, tl!("Continue").to_owned())
            .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
            .tag(FrameLimitAsk { path });
        // Another open question keeps the warning closed, and nothing was imported: the call fails.
        return crate::dialogs::alerts::open_prompt(app, prompt).map(dialog_reply).map_err(|_| "another question is already open".to_owned());
    }
    // #11113: a truncated GIF or WebP in the folder salvages its early frames; the command's warning says the
    // animation arrived shortened.
    let what = crate::i18n::fmt(crate::i18n::t("Imported {name}"), &[("name", &crate::file_open::display_name(&path))]);
    crate::notices::footage_warnings(app, &result, &what);
    Ok(result)
}

/// `PROMPTS` row for the Video Frames to Layers frame limit warning (#26747): Continue imports the first frames
/// as a new document, Cancel changes nothing.
pub(crate) fn answer_frame_limit(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut craft::ui::dialog::PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<FrameLimitAsk>() else { return false };
    if answer.choice == craft::ui::dialog::PromptChoice::Proceed {
        let history = crate::panels::history::mark(app);
        let result = import_video_frames(app, ask.path, false);
        crate::panels::history::file(app, history);
        crate::dialogs::alerts::report(app, result);
    }
    true
}

fn invoke_type_command(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    match id {
        // The toggle's paragraph branch converts to point text too, so it asks the same overflow question first; on
        // point text `ask_point_overflow` has nothing to ask.
        "type.convertToPointText" | "type.togglePointParagraph" => Some((|| {
            if let Some(asked) = ask_point_overflow(app, id, params) {
                return asked.map(dialog_reply);
            }
            app.run(id, params.clone())
        })()),
        // Create Work Path ends a running text edit first (#28145): the layer stays type, so nothing else would end the
        // edit. An edit whose commit takes its layer away stays open, since the path is made from that layer.
        "type.createWorkPath" if crate::type_tool::active_edit(app).is_some() && !crate::type_tool::commit_removes_layer(app) => {
            let mut params = if params.is_null() { json!({}) } else { params.clone() };
            // Ending the edit deletes a new layer left empty and selects a neighbour, and names a new layer after its
            // text. So the layer is looked up first: the command then refuses instead of outlining the neighbour, and
            // finds a layer given by its old name. A call the engine refuses leaves the edit open.
            if app.session.precheck(id, &params).is_ok()
                && let Ok(layer) = photocraft_engine::commands::layer_param(&app.session, &params)
                && app.session.active().and_then(|st| st.doc.layer(layer)).is_some_and(|target| matches!(target.content, photocraft_doc::LayerContent::Text(_)))
            {
                params["layer"] = json!(layer.0);
                crate::type_tool::commit(app);
            }
            Some(app.run(id, params))
        }
        "type.pasteLoremIpsum" if app.ui.text_edit.is_none() && params.as_object().is_none_or(|object| object.is_empty()) => Some(Ok(Value::Null)),
        // Edit › Paste Special › Paste Text Attributes acts on the edit's selection with the copied style, as its
        // right-click row does (#29697), but not in a type mask edit, whose right-click menu has no such row; with
        // params (anything but null or an empty object) or in a mask edit the engine command runs as is.
        crate::canvas_tool_menu::PASTE_TEXT_ATTRIBUTES
            if crate::type_tool::active_edit(app).is_some_and(|ed| !ed.mask)
                && (params.is_null() || params.as_object().is_some_and(|object| object.is_empty())) =>
        {
            Some(crate::canvas_tool_menu::paste_text_attributes(app, ctx).map(|()| Value::Null))
        }
        // Type › Match Font… without params: its window (with params: the engine searches or applies).
        crate::dialogs::match_font_ui::COMMAND if params.as_object().is_none_or(|object| object.is_empty()) => Some(crate::dialogs::match_font_ui::open(app)),
        command if steps_type_size(command) && params.as_object().is_none_or(|object| object.is_empty()) => Some((|| {
            if crate::type_tool::step_bare_caret_size(app, id) {
                return Ok(Value::Null);
            }
            let target = type_command_target(app).ok_or("the active layer is not a type layer")?;
            app.run(id, target)
        })()),
        command if formats_type(command) && ["layer", "layers", "range"].iter().all(|key| params.get(key).is_none()) => Some((|| {
            let Some(mut target) = crate::type_tool::formatting_params(app) else { return app.run(id, params.clone()) };
            if let Some(properties) = params.as_object() {
                for (key, value) in properties {
                    target[key] = value.clone();
                }
            }
            let locked = (id.starts_with("type.antiAlias.") || id.starts_with("type.openType."))
                && params.as_object().is_none_or(|object| object.is_empty())
                && only_locked_type_layer_selected(app);
            let result = app.run(id, target);
            if locked && result.is_err() {
                crate::dialogs::alerts::alert(app, tl!("Could not use the type tool because the layer is locked."));
            }
            let reply = result?;
            // As the first change of an edit it opens the edit's one history state (#32317, #32352).
            if id.starts_with("type.antiAlias.") || id.starts_with("type.orientation.") {
                crate::type_tool::name_edit_history(app);
            }
            Ok(reply)
        })()),
        // During a text edit, the paragraphs of the selection or of a bare caret, which `formatting_params` leaves out (#31471).
        "type.resetParagraph"
            if (params.is_null() || params.is_object()) && ["layer", "layers", "range"].iter().all(|key| params.get(key).is_none_or(Value::is_null)) =>
        {
            let edit = crate::type_tool::active_edit(app)?;
            let mut target = json!({"layer": edit.layer, "coalesce": edit.session, "range": [edit.caret.min(edit.anchor), edit.caret.max(edit.anchor)]});
            for (key, value) in params.as_object().into_iter().flatten().filter(|(_, value)| !value.is_null()) {
                target[key] = value.clone();
            }
            // It changes no character setting, so a font or size chosen at a bare caret and not yet typed stays.
            Some(crate::type_tool::run_keeping_caret_style(app, id, target))
        }
        "type.editText" => Some((|| {
            crate::type_tool::edit_active(app, ctx)?;
            if let Some(focus) = ctx.memory(|memory| memory.focused()) {
                ctx.memory_mut(|memory| memory.surrender_focus(focus));
            }
            Ok(Value::Null)
        })()),
        // While editing type, Select > All works on the text (#1355, #2893); the clipboard rows are the framework's
        // `EditCommands`, which the focused text editor takes before they reach the app.
        "select.all" if app.ui.text_edit.is_some() => {
            use craft::ui::runtime::commands::{CommandSet, EditCommands, FireSource, fire};
            fire(ctx, CommandRef::new(EditCommands::SelectAll.id()), FireSource::Menu);
            Some(Ok(Value::Null))
        }
        // Copy/Cut/Paste while the type editor holds the keyboard: the editor takes the framework's `EditCommands` itself
        // (its copy hook keeps the character runs, #18251). Without the editor's focus (an options-bar combo, a panel) the
        // engine paths below stay in charge, so an image or a copied layer still pastes.
        "edit.copy" | "edit.cut" if app.ui.text_edit.is_some() && type_editor_has_focus(ctx) => {
            use craft::ui::runtime::commands::{CommandSet, EditCommands, FireSource, fire};
            let command = if id == "edit.cut" { EditCommands::Cut } else { EditCommands::Copy };
            fire(ctx, CommandRef::new(command.id()), FireSource::Menu);
            Some(Ok(Value::Null))
        }
        // Only a bare Paste: one with parameters (such as `as`) stays on the engine path. The clipboard text reaches the
        // editor once the window answers its paste request, a frame later, so the reply says a text paste is under way
        // rather than what was pasted (#18254).
        "edit.paste" if app.ui.text_edit.is_some() && type_editor_has_focus(ctx) && params.as_object().is_none_or(|object| object.is_empty()) => {
            use craft::ui::runtime::commands::{CommandSet, EditCommands, FireSource, fire};
            fire(ctx, CommandRef::new(EditCommands::Paste.id()), FireSource::Menu);
            Some(Ok(json!({"text": true, "pending": true})))
        }
        // While editing type without the editor's focus, Paste inserts clipboard text at the caret (#18254), not an
        // image layer.
        "edit.paste" if app.ui.text_edit.is_some() && params.as_object().is_none_or(|o| o.is_empty()) => Some(paste_into_type_edit(app, ctx)),
        _ => None,
    }
}

/// Whether a type layer under its own Lock All is the whole layer selection, which Type › Anti-Alias and Type › OpenType
/// answer with an alert (#32315, #32345). Several selected layers, a lock held by a group and a running text edit are
/// not measured and keep the status text alone.
fn only_locked_type_layer_selected(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active().filter(|_| app.ui.text_edit.is_none()) else { return false };
    let [id] = st.selected_layers() else { return false };
    st.doc.layer(*id).is_some_and(|layer| layer.locks.all && matches!(layer.content, photocraft_doc::LayerContent::Text(_)))
}

/// Commands already dispatched to the edited text or selected Type layers, rather than the
/// active layer. The enabled check must use that same target while a mask keeps a pixel layer active.
pub(super) fn formats_type(id: &str) -> bool {
    id.starts_with("type.antiAlias.") || id.starts_with("type.orientation.") || id.starts_with("type.openType.") || id == "type.warpText"
}

pub(super) fn steps_type_size(id: &str) -> bool {
    matches!(id, "type.increaseSize" | "type.decreaseSize" | "type.increaseSizeMore" | "type.decreaseSizeMore")
}

/// Whether keyboard focus is on a framework text editor (the type editor is the one open while `text_edit` is set).
fn type_editor_has_focus(ctx: &egui::Context) -> bool {
    craft::ui::runtime::focus::focused_rec(ctx).is_some_and(|rec| rec.stop.text && !rec.stop.host)
}

fn type_command_target(app: &PhotocraftApp) -> Option<Value> {
    let (layer, range) = crate::type_tool::target(app)?;
    let mut params = json!({"layer": layer});
    if let Some(range) = range {
        params["range"] = json!(range);
    }
    if let Some(session) = app.ui.text_edit.as_ref().map(|edit| edit.session.clone()) {
        params["coalesce"] = json!(session);
    }
    Some(params)
}

/// Edit > Paste without parameters: reads the OS clipboard first, then picks where the pixels land.
fn paste_from_menu(app: &mut PhotocraftApp) -> EngineResult<Value> {
    // An image copied in another app since the path components is newer: it is read first.
    let read = app.import_os_clipboard();
    // While a Copy job still runs, the pixels it makes are the newer copy: Paste waits for
    // it (the busy error from the read) rather than pasting the older components.
    if app.session.clipboard_busy().is_none() && crate::path_components::pastes(app) {
        return crate::path_components::paste(app);
    }
    read.map_err(EngineError::Other)?;
    // Vector art copied in another app: the Paste dialog asks what to make of it (#11158).
    if crate::paste_vector_ui::asks(app) {
        return Ok(dialog_reply(crate::paste_vector_ui::open(app)));
    }
    // The engine centres on an active selection first. Without one, a copy from this document
    // goes to the middle of the canvas while the whole canvas shows (#29661). In a view of a
    // part of it, such a copy keeps its origin while that is visible. What is not visible, or
    // comes from another application, is centred in the view. A copy from another open
    // document whose old place is in view is centred on the canvas.
    app.clip_read_for_paste = true;
    let external = app.clip_external;
    let visible = !external && drawn_view(app).zip(app.session.clipboard.as_ref()).is_some_and(|(shown, clip)| shows_any_of(&shown, &clip.bounds));
    let own = !external && app.session.active().zip(app.session.clipboard.as_ref()).is_some_and(|(st, clip)| clip.source == Some(st.doc.id));
    // Where the engine would not centre the paste on the canvas (a selection, artboards, a targeted mask or channel,
    // content larger than the canvas) there is no origin to keep, and a recorded step stays a plain Paste, which an
    // action file can hold. The params are the ones the engine gets: with the targeted mask or channel.
    let engine_params = photocraft_engine::channel_cmds::inject_target(&app.session, "edit.paste", app.with_mask_target("edit.paste", json!({})));
    let centred = photocraft_engine::edit_cmds::paste_centres_on_canvas(&app.session, &engine_params);
    let p = match app.session.active_index() {
        Some(_) if own && whole_canvas_shows(app) => json!({}),
        Some(i) if !visible => json!({"viewportCenter": app.ui.views[i].center}),
        Some(_) if own && centred => json!({"keepPosition": true}),
        _ => json!({}),
    };
    app.run_typed("edit.paste", p)
}

/// The camera the active document's canvas draws now: its last pass's view, which is the eased one while an animated
/// zoom runs (the stored view already holds the zoom's target). Without a drawn pass, the stored view over the last
/// canvas rect.
fn drawn_view(app: &PhotocraftApp) -> Option<craft::behavior::CanvasView> {
    crate::canvas::active_view(app).or_else(|| {
        let view = app.session.active_index().and_then(|i| app.ui.views.get(i))?;
        Some(view.canvas_view(app.last_canvas_rect, app.canvas_ppp(), view.flip_horizontal, app.ui.view.display_aspect()))
    })
}

/// Whether `shown` draws any part of the document rectangle `bounds`, a pixel it covers by a fraction included. The
/// canvas rect, turned and mirrored back into the document, is a parallelogram: it is tested against the rectangle
/// on the axes of both (a turned view's bounding box would count a corner it does not show). Rectangles that only
/// touch do not overlap.
pub(crate) fn shows_any_of(shown: &craft::behavior::CanvasView, bounds: &photocraft_geom::Rect) -> bool {
    let (x0, y0, x1, y1) = (f64::from(bounds.x0), f64::from(bounds.y0), f64::from(bounds.x1), f64::from(bounds.y1));
    if x0 >= x1 || y0 >= y1 {
        return false;
    }
    let r = shown.rect;
    let quad = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].map(|corner| shown.to_doc(corner));
    if quad.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return false;
    }
    let rect = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    let range = |points: &mut dyn Iterator<Item = f64>| points.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let mut axes = [(1.0, 0.0), (0.0, 1.0)].into_iter().chain((0..4).map(|i| {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        (b.y - a.y, a.x - b.x)
    }));
    axes.all(|(ax, ay)| {
        let (q_lo, q_hi) = range(&mut quad.iter().map(|p| p.x * ax + p.y * ay));
        let (r_lo, r_hi) = range(&mut rect.iter().map(|&(x, y)| x * ax + y * ay));
        q_hi > r_lo && r_hi > q_lo
    })
}

/// Whether the active document's canvas shows all of the document. A corner may lie half a point
/// outside, as a view fitted to the canvas rounds.
fn whole_canvas_shows(app: &PhotocraftApp) -> bool {
    let Some((shown, doc)) = drawn_view(app).zip(app.session.active().map(|st| &st.doc)) else { return false };
    let rect = shown.rect;
    let (w, h) = (f64::from(doc.size.width), f64::from(doc.size.height));
    [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].into_iter().all(|corner| rect.expand(0.5).contains(shown.to_screen(corner.into())))
}

/// Insert clipboard text into the open type edit (#18254). Reads text now when the craft clipboard or the OS
/// can, and replies `{"pasted": true}`. Otherwise it asks the window (as a real Ctrl+V does), whose text
/// arrives as a Paste event on a later frame, and replies `{"pasted": false, "pending": true}`: nothing is
/// pasted yet. Either way the image paste path is left alone, so no "clipboard holds no image" status.
fn paste_into_type_edit(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<Value, String> {
    paste_clipboard_text_into_type_edit(app, ctx).unwrap_or_else(|| {
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        Ok(json!({"pasted": false, "pending": true}))
    })
}

/// Insert the clipboard's text at the open type edit's caret now: `None` when there is no text to read here (the
/// caller then asks the window for it), else the paste's reply. Reads the clipboard, so call it only for a paste.
pub(crate) fn paste_clipboard_text_into_type_edit(app: &mut PhotocraftApp, ctx: &egui::Context) -> Option<Result<Value, String>> {
    use craft::text::ui::editor::TextEditorHost as _;

    let text = crate::shortcuts::type_edit_clipboard_text(ctx, &mut crate::shortcuts::services_text_reader(&mut app.services))?;
    let Some(ed) = app.ui.text_edit.as_ref() else { return Some(Err("no type is being edited".into())) };
    let layer = photocraft_doc::LayerId(ed.layer);
    let range = ed.caret.min(ed.anchor)..ed.caret.max(ed.anchor);
    let taken = crate::type_tool::LayerHost::new(app, layer).replace(range, &text, craft::text::ui::editor::EditKind::Pasted).is_some();
    Some(if taken { Ok(json!({"pasted": true})) } else { Err("the paste was not taken".into()) })
}

fn invoke_view_command(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    // Edit › Transform Points' Rotate and Flip turn only the anchors selected with Direct Selection (#16902), Add or
    // Delete Anchor Point, else the work path selected in the Paths panel (#29734).
    if params.as_object().is_none_or(|object| object.is_empty())
        && let Some(r) = crate::transform_tool::points_preset(app, id).or_else(|| crate::transform_tool::work_path_preset(app, id))
    {
        return Some(r);
    }
    match id {
        // The canvas's view commands (zoom, fits, 100%, 200%, Print Size, the rotate rows): asked of the active
        // document's canvas, which runs them in its next pass as it runs their chords.
        v if crate::shortcut_dispatch::is_view_command(v) => Some(crate::panels::actions::runner::run_view(app, v, params.clone())),
        // A menu row's Alternate: the adjustment's dialog with its last settings. `invoke` notes the palette recent.
        a if params.get("lastSettings").and_then(Value::as_bool) == Some(true) && crate::adjust_dialog::has_dialog(a) => {
            Some(crate::adjust_dialog::open_last(app, a).map(dialog_reply))
        }
        "view.editSelectedGuides" => Some(crate::new_guide_ui::open_edit(app).map(|_| Value::Null)),
        "view.clearSelectedGuides" => {
            Some(crate::guide_select::delete_selected(app).and_then(|done| if done { Ok(Value::Null) } else { Err("No guide is selected".to_string()) }))
        }
        "view.snap" => {
            let enabled = !app.active_snap();
            app.set_snap(enabled);
            Some(Ok(json!(enabled)))
        }
        "view.show.grid" => {
            let enabled = !app.active_show().grid;
            app.set_show_grid(enabled);
            Some(Ok(json!(enabled)))
        }
        "view.rulers" | "view.lockGuides" => {
            let extras = &mut app.ui.extras;
            let slot = match id {
                "view.rulers" => &mut extras.rulers,
                _ => &mut extras.lock_guides,
            };
            *slot = !*slot;
            let enabled = *slot;
            if id == "view.rulers" {
                crate::prefs_ui::remember_rulers(app, enabled);
            } else {
                crate::guide_select::lock_changed(app, enabled);
            }
            Some(Ok(json!(enabled)))
        }
        // View › Show › Guides masters Canvas Guides and Artboard Guides (#18533).
        "view.show.guides" => {
            app.sync_document_show();
            let held = super::view_cmds::held_guide_kinds(app);
            let show = app.ui.view.show;
            let (canvas, artboard) = (show.canvas_guides, show.artboard_guides);
            let (next_canvas, next_artboard) = match (held.canvas, held.artboard) {
                (true, false) => (!canvas, artboard),
                (false, true) => (canvas, !artboard),
                _ => match (canvas, artboard) {
                    (true, true) => (false, false),
                    (false, false) => (true, false),
                    (true, false) => (true, true),
                    (false, true) => (true, false),
                },
            };
            app.set_show_guide_kinds(next_canvas, next_artboard);
            let shown = super::view_cmds::checked(app, id) == Some(true);
            if shown {
                app.ui.view.extras = true;
            }
            Some(Ok(json!(shown)))
        }
        "edit.freeTransform"
        | "edit.transform.scale"
        | "edit.transform.rotate"
        | "edit.transform.skew"
        | "edit.transform.distort"
        | "edit.transform.perspective" => Some((|| {
            if app.ui.transform.as_ref().is_some_and(|transform| transform.content_aware.is_some()) {
                return Err(crate::transform_tool::CAS_ONLY_SCALES.into());
            }
            if app.ui.transform.is_none() {
                if let Some(prompt) = crate::dialogs::video_transform_prompt::before_begin(app, id)? {
                    return Ok(dialog_reply(prompt));
                }
                if matches!(id, "edit.transform.skew" | "edit.transform.distort" | "edit.transform.perspective") {
                    crate::transform_tool::begin_distorting(app, ctx)?;
                } else if id == "edit.transform.scale" {
                    crate::transform_tool::begin_scaling(app, ctx)?;
                } else if id == "edit.transform.rotate" {
                    crate::transform_tool::begin_rotating(app, ctx)?;
                } else {
                    crate::transform_tool::begin(app, ctx)?;
                }
            }
            // Picked in Warp mode, the box comes back with the warp held, as the reference does (#12493).
            crate::transform_tool::hold_warp(app);
            let mode = crate::transform_tool::mode_for_command(id);
            crate::transform_tool::apply_menu_mode(app, ctx, mode);
            super::state::remember_transform_mode(app, ctx, id);
            Ok(transform_reply(app))
        })()),
        "edit.freeTransformCopy" => Some(crate::transform_tool::begin_copy(app, ctx).map(|_| transform_reply(app))),
        "edit.transform.warp" | "layer.smartObjects.warp" if params.as_object().is_none_or(|object| object.is_empty()) => Some((|| {
            if id == "edit.transform.warp"
                && let Some(prompt) = crate::dialogs::video_transform_prompt::before_begin(app, id)?
            {
                return Ok(dialog_reply(prompt));
            }
            if id == "layer.smartObjects.warp" {
                crate::transform_tool::begin_layer_warp(app, ctx)?;
            } else {
                crate::transform_tool::begin_warp(app, ctx)?;
            }
            Ok(transform_reply(app))
        })()),
        "edit.transform.toggleWarpGuides" => Some(if super::enable_rules::disabled(app, id) {
            Err(tl!("Toggle Guides needs an open Warp grid: a Cylinder warp, Warp over type and a Warp being applied have none").into())
        } else {
            app.ui.tool_options.warp_guides.toggle();
            Ok(json!({"showGuides": app.ui.tool_options.warp_guides.show}))
        }),
        "edit.transform.splitWarpCrosswise"
        | "edit.transform.splitWarpHorizontally"
        | "edit.transform.splitWarpVertically"
        | "edit.transform.removeWarpSplit"
        | "edit.transform.convertWarpAnchorPoint"
            if app.ui.transform.as_ref().is_some_and(|transform| transform.session.warp().is_some()) && params.get("warp").is_none() =>
        {
            let at = params.get("at").and_then(Value::as_array).and_then(|array| Some([array.first()?.as_f64()?, array.get(1)?.as_f64()?]));
            // A bad `at` is refused as in the engine, not read as "the picked point".
            if id == "edit.transform.convertWarpAnchorPoint" && at.is_none() && params.get("at").is_some() {
                Some(Err("`at` must be a document point [x, y]".into()))
            } else {
                Some(crate::transform_tool::split(app, id, at).map(|_| transform_reply(app)))
            }
        }
        "edit.transform.warpGrid" if app.ui.transform.as_ref().is_some_and(|transform| transform.session.warp().is_some()) && params.get("warp").is_none() => {
            Some(crate::transform_tool::edit_session_warp(app, id, params).map(|_| transform_reply(app)))
        }
        sz if crate::sizing::is_sizing(sz) && params.as_object().is_none_or(|object| object.is_empty()) => {
            Some(crate::sizing::open(app, sz).map(dialog_reply).ok_or_else(|| "no document".to_string()))
        }
        "view.newGuide" if params.as_object().is_none_or(|object| object.is_empty()) => Some(Ok(dialog_reply(crate::new_guide_ui::open(app)))),
        // Image › Adjustments › Equalize with a selection asks what to equalize, as in Photoshop.
        crate::equalize_ui::COMMAND if params.as_object().is_none_or(|object| object.is_empty()) && crate::equalize_ui::asks(app) => {
            Some(Ok(dialog_reply(crate::equalize_ui::open(app))))
        }
        // Edit › Assign Profile on a document with layers asks first (#14235).
        "edit.assignProfile" if params.as_object().is_none_or(|object| object.is_empty()) && crate::dialogs::assign_profile_layers_alert::asks(app) => {
            Some(Ok(dialog_reply(crate::dialogs::assign_profile_layers_alert::open(app))))
        }
        // Flatten Image with a hidden layer asks before it discards it (#30584).
        flatten if crate::dialogs::flatten_hidden_alert::asks(app, flatten, params) => {
            crate::dialogs::flatten_hidden_alert::open(app).map(|id| Ok(dialog_reply(id)))
        }
        // Convert for Smart Filters first says what it does to the layer (#30216).
        convert if crate::dialogs::convert_smart_filters_info::asks(app, convert, params) => {
            crate::dialogs::convert_smart_filters_info::open(app).map(|id| Ok(dialog_reply(id)))
        }
        // Edit › Purge asks before it deletes the clipboard or the histories (#29699).
        "edit.purge.clipboard" | "edit.purge.histories" | "edit.purge.all" => {
            let command = crate::dialogs::purge_prompt::asks(app, id, params)?;
            Some(crate::dialogs::purge_prompt::open(app, command).map(dialog_reply))
        }
        // Restore All Frames asks before it discards the paint on every frame (#30677).
        restore if crate::dialogs::restore_all_frames_prompt::asks(app, restore, params) => {
            crate::dialogs::restore_all_frames_prompt::open(app).map(|opened| opened.map(dialog_reply))
        }
        // Convert to Layers on a smart object with smart filters asks whether to keep them (#18469).
        "layer.smartObjects.convertToLayers" if params.as_object().is_none_or(|object| object.is_empty()) => {
            use crate::dialogs::convert_layers_filters_prompt::{Before, before};
            before(app).map(|r| {
                r.map(|b| match b {
                    Before::Asked(id) => dialog_reply(id),
                    Before::Ran(reply) => reply,
                })
            })
        }
        fl if crate::filter_dialog::has_dialog(fl)
            && !crate::filter_dialog::menu_runs_at_once(fl)
            && params.as_object().is_none_or(|object| object.is_empty()) =>
        {
            Some(crate::filter_dialog::open(app, fl).map(dialog_reply))
        }
        a if crate::adjust_dialog::has_dialog(a) && params.as_object().is_none_or(|object| object.is_empty()) => {
            Some(crate::adjust_dialog::open(app, a).map(dialog_reply))
        }
        _ => None,
    }
}

/// Appearance › Sync with System, Light or Dark, a theme in a mode, the next mode, Import Theme… or Appearance
/// Settings….
fn theme_command(app: &mut PhotocraftApp, ctx: &egui::Context, params: &Value) -> Result<Value, String> {
    match ThemeChoice::from_command(&CommandRef::with_params(THEME_COMMAND, params.clone())) {
        Some(ThemeChoice::Mode(mode)) => {
            let value = match mode {
                ModeChoice::System => "auto",
                ModeChoice::Light => "light",
                ModeChoice::Dark => "dark",
            };
            app.run("prefs.set", json!({"path": "interface.appearanceMode", "value": value}))?;
            crate::prefs_ui::sync_appearance(app, ctx);
            Ok(Value::Null)
        }
        Some(ThemeChoice::Theme { id, dark, .. }) => {
            app.check_theme(&id)?;
            Ok(app.pick_theme(ctx, &id, dark).map_or(Value::Null, |note| json!({"note": note})))
        }
        Some(ThemeChoice::NextMode) => {
            crate::prefs_ui::cycle_appearance(app, ctx);
            Ok(Value::Null)
        }
        // The menu greys the row; a script that runs it hears why.
        Some(ThemeChoice::Import) => Err("PhotoCraft can't import theme files yet".into()),
        Some(ThemeChoice::Settings) => {
            crate::prefs_ui::invoke(app, ctx, "edit.preferences.interface", &json!({})).unwrap_or_else(|| Err("no Interface preferences".into()))
        }
        _ => Err(format!("unknown theme parameters {params}")),
    }
}

/// A Language row: Automatic or a language code.
fn language_command(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let code = match LanguageChoice::from_command(&CommandRef::with_params(LANGUAGE_COMMAND, params.clone())) {
        Some(LanguageChoice::Automatic) => "auto".to_string(),
        // Serbian was `sr` before the catalogs moved to craft-i18n; old scripts still switch.
        Some(LanguageChoice::Code(code)) if code.eq_ignore_ascii_case("sr") => "sr-latn".to_string(),
        Some(LanguageChoice::Code(code)) => code,
        _ => return Err(format!("unknown language parameters {params}")),
    };
    if code != "auto" && !crate::i18n::Lang::all().any(|lang| lang.code() == code) {
        return Err(format!("unknown UI language `{code}`"));
    }
    app.run("prefs.set", json!({"values": {"interface.language": code}}))
}

fn invoke_window_command(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    match id {
        "view.darkenInterface" | "view.lightenInterface" => {
            // The theme it saved: an unsaved pick of the open Preferences window can be the one on screen (#25942).
            let stepped = crate::prefs_ui::step_brightness(app, ctx, id == "view.lightenInterface");
            Some(stepped.map(|()| json!({"theme": crate::prefs_ui::saved_look(app, ctx).id().as_str()})))
        }
        THEME_COMMAND => Some(theme_command(app, ctx, params)),
        LANGUAGE_COMMAND => Some(language_command(app, params)),
        "window.home" => {
            crate::canvas::start_screen::toggle_home(app);
            Some(Ok(Value::Null))
        }
        "window.nextDocument" | "window.previousDocument" => Some((|| {
            let active = app.session.active_index().ok_or("no document open")?;
            let current = app.session.active().ok_or("no document open")?.doc.id;
            // Step through the documents in the order they opened, which dragging a tab does not change (#27775).
            let order = app.session.document_opening_order();
            let count = order.len();
            let opened = order.iter().position(|&open| open == current).ok_or("no document open")?;
            let step = if id == "window.nextDocument" { 1 } else { count - 1 };
            let target = *order.get((opened + step) % count).ok_or("no such document")?;
            let next = app.session.documents().iter().position(|st| st.doc.id == target).ok_or("no such document")?;
            if next != active {
                app.run("document.activate", json!({"document": next}))?;
                crate::canvas::document_windows::request_raise(app, ctx, false);
            }
            app.jobs.focus = None;
            // Next and Previous Document show the document they choose, so they leave Home too (#16802).
            app.ui.chrome.home = None;
            Ok(json!({"document": next}))
        })()),
        _ if id.starts_with(super::SHOW_ALL_ITEM) => Some(show_all_items(app, ctx, id)),
        _ if id.starts_with(DOCUMENT_ITEM) => Some((|| {
            let count = app.session.documents().len();
            let next =
                id.strip_prefix(DOCUMENT_ITEM).ok_or("no such document")?.parse::<usize>().ok().filter(|index| *index < count).ok_or("no such document")?;
            let before = crate::view_cmds::BeforeActivation::capture(app);
            app.session.set_active(next);
            // A file opened next, with no frame in between, starts with this document's Snap To targets and Pattern
            // Preview (#19610, #32397).
            crate::view_cmds::sync_snap_to(app);
            crate::view_cmds::limit_activated_tab(app, &before);
            // Switching back before the next frame must not bring the comparison back.
            crate::canvas::compare_split::settle(app);
            crate::canvas::document_windows::request_raise(app, ctx, true);
            app.jobs.focus = None;
            // Choosing a document shows it, so it leaves the Home screen opened over the documents (#16802).
            app.ui.chrome.home = None;
            Ok(json!({"document": next}))
        })()),
        _ => None,
    }
}

/// Show All Menu Items (#14333): the top-level menu of the row's path shows every item, the hidden ones too, and the
/// in-window bar opens it again (choosing the row closed it). The result lists the rows of the row's menu as they show
/// now, so an agent sees what was hidden.
fn show_all_items(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) -> Result<Value, String> {
    let path = super::show_all_path(id).filter(|path| super::TOP_MENUS.contains(&path[0].as_str())).ok_or("no such menu")?;
    app.menu_show_all = super::ShowAll { full: Some(path[0].clone()), reopen: Some(ctx.cumulative_pass_nr() + 4), shown_as_title: false };
    ctx.request_repaint();
    // The row's id keeps the catalogue's titles; the rows carry the shown ones.
    let path = super::items::shown_path(app, path);
    let items: Vec<Value> = super::menu_rows(app)
        .into_iter()
        .filter(|row| row.path.starts_with(&path))
        .map(|row| json!({"id": row.command.id, "label": row.label, "path": row.path, "enabled": row.enabled}))
        .collect();
    Ok(json!({"menu": path, "items": items}))
}

/// Pointer-dependent shell command; pixel picking and selection remain engine commands. A gesture in progress needs
/// no clause here: the tool host owns presses while it runs.
fn select_layer_under_cursor(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<Value, String> {
    if app.brush_resize.active() {
        return Ok(json!({"layer": null}));
    }
    let under = ctx.pointer_hover_pos().and_then(|pointer| crate::canvas::document_display::doc_point_at(app, pointer));
    let Some(doc) = under else { return Ok(json!({"layer": null})) };
    let (x, y) = (doc.x, doc.y);
    let inside = app
        .session
        .active()
        .is_some_and(|st| x.is_finite() && y.is_finite() && x >= 0.0 && y >= 0.0 && x < f64::from(st.doc.size.width) && y < f64::from(st.doc.size.height));
    if !inside {
        return Ok(json!({"layer": null}));
    }
    let picked = app.run("layer.pickAt", json!({"x": x, "y": y, "target": "layer", "select": false}))?;
    if let Some(layer) = picked.get("layer").and_then(Value::as_u64) {
        app.run("layer.select", json!({"layer": layer, "mode": "replace"}))?;
        crate::layer_filter_ui::settle::refuse_hidden_pick(app);
    }
    Ok(picked)
}

/// Show Previous / Next Layer Boundary at the point the parameters name (`x`, `y`, document px),
/// else at the pointer over the active canvas (#18432). A non-null `from` steps from that layer
/// instead of the stored cycle.
fn boundary_step(app: &mut PhotocraftApp, ctx: &egui::Context, params: &Value, up: bool) -> Result<Value, String> {
    let from = match params.get("from") {
        None | Some(Value::Null) => None,
        Some(v) => Some(photocraft_doc::LayerId(v.as_u64().ok_or_else(|| "`from` must be a layer id".to_string())?)),
    };
    let given = params.get("x").and_then(Value::as_f64).zip(params.get("y").and_then(Value::as_f64));
    let at = given.map(|(x, y)| [x, y]).or_else(|| {
        let pointer = ctx.pointer_hover_pos()?;
        crate::canvas::document_display::doc_point_at(app, pointer).map(|p| [p.x, p.y])
    });
    crate::move_hover::step(app, at, from, up)
}

#[cfg(test)]
#[path = "select_sky_status_tests.rs"]
mod select_sky_status_tests;

#[cfg(test)]
#[path = "subject_confirm_tests.rs"]
mod subject_confirm_tests;
#[cfg(test)]
#[path = "view_extras_off_grid_tests.rs"]
mod view_extras_off_grid_tests;
#[cfg(test)]
#[path = "view_show_grid_extras_off_tests.rs"]
mod view_show_grid_extras_off_tests;

#[cfg(test)]
#[path = "invoke/frame_convert_dialog_tests.rs"]
mod frame_convert_dialog_tests;

#[cfg(test)]
#[path = "transform_presets_on_path_tests.rs"]
mod transform_presets_on_path_tests;

#[cfg(test)]
#[path = "type_edit_paste_automation_tests.rs"]
mod type_edit_paste_automation_tests;

#[cfg(test)]
#[path = "type_anti_alias_edit_history_tests.rs"]
mod type_anti_alias_edit_history_tests;
