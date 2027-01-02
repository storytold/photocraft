//! The hosted-dialog glue: one pass of the framework's dialog host per frame ([`run`]), the
//! results it hands back ([`take_results`]: parameter dialogs through [`params`], prompts through
//! [`PROMPTS`], every other family through [`TAKERS`]), the command opener
//! ([`open_command_dialog`]) and the one-time move of the dialogs' remembered values
//! ([`move_memories`]). Each dialog family owns its module below; this file only routes to it.

use craft::host::Host;
use craft::settings::Remembered;
use craft::ui::dialog::{DialogId, DialogResult, HeldOk, PromptAnswer, StandardPrompt};
use photocraft_doc::DocId;
use photocraft_engine::prefs::{Preferences, WARNING_DIALOG_KEYS};
use serde_json::Value;

use crate::PhotocraftApp;

/// The File Info dialog's title: the active document's name without its extension (#13824).
pub(crate) fn file_info_title(app: &PhotocraftApp) -> String {
    app.session.active().map_or_else(
        || tl!("File Info").to_string(),
        |st| match st.doc.name.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem.to_owned(),
            _ => st.doc.name.clone(),
        },
    )
}

/// Batch's completed reply, whether its form, a script, or a background job started it.
/// A failed log write is a failure in its own right, even when every image succeeded.
pub(crate) fn batch_result(app: &mut PhotocraftApp, result: &Value) {
    use craft::theme::variant::Tone;
    use craft::ui::dialog::Alert;
    use craft::ui::runtime::env::Label;
    if result.get("pending").and_then(Value::as_bool) == Some(true) {
        return;
    }
    // What the written files could not hold, also of a canceled run; the notices about opening the
    // inputs stay in the reply.
    let files = result["files"].as_array();
    let written = |notice: &&Value| files.is_some_and(|files| files.contains(&notice["file"]));
    let lost: Vec<String> = result["notices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(written)
        .flat_map(|notice| {
            let file = notice["file"].as_str().unwrap_or_default();
            notice["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(move |warning| format!("{file}: {warning}"))
        })
        .collect();
    crate::notices::io_warnings(app, tl!("Batch"), &lost);
    if result.get("cancelled").and_then(Value::as_bool) == Some(true) {
        // The notice stays; a stop the user asked for isn't an error.
        app.ui.status = crate::i18n::fmt(tl!("Canceled {label}"), &[("label", tl!("Batch"))]);
        app.ui.status_error = false;
        return;
    }
    if let Some(error) = result.get("errorLogError").and_then(Value::as_str) {
        crate::notices::error(app, error.to_owned());
        alerts::show(
            app,
            Alert::new(tl!("PhotoCraft"), tl!("Batch finished, but the error log could not be saved.")).tone(Tone::Bad, Label::from(error.to_owned())),
        );
    } else if result.get("errorLog").and_then(Value::as_str).is_some_and(|path| !path.trim().is_empty())
        && result.get("errors").and_then(Value::as_array).is_some_and(|errors| !errors.is_empty())
    {
        // One authored message is translated once and shared by the alert and status.
        let message = tl!("Batch completed with errors. See the error log for details.");
        app.ui.status_error = true;
        app.ui.status = message.into();
        // The tone line names the error icon's inline notice in the accessibility tree.
        alerts::show(app, Alert::new(tl!("PhotoCraft"), message).tone(Tone::Bad, tl!("Error")));
    }
}

/// What a family of the hosted dialogs does with each result, and who owns which dialog key.
pub(crate) mod params {
    use std::path::{Path, PathBuf};

    use craft::host::{FileFilter, PickId, PickRequest};
    use craft::ui::contract::Bind;
    use craft::ui::dialog::{DialogId, DialogResult, StackDialog, dialog_id};
    use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamResult};
    use craft::ui::runtime::env::Label;
    use craft::ui::runtime::memory::SaveKey;
    use craft::ui::runtime::requests::{PathKind, PathRequest};
    use photocraft_doc::DocId;
    use serde_json::Value;

    use super::history_copy;
    use super::{
        PhotocraftApp, alerts, brush_preset_dialog, canvas_input, channel_options_ui, color_picker_ui, color_table_ui, conditional_mode_change_dialog,
        contact_sheet_ui, count_group_name_ui, duplicate_image_ui, duplicate_layer_ui, equalize_ui, file_forms, fill_script_ui, fill_ui, filter_dialog,
        history_options_ui, image_processor_ui, layer_from_background_ui, lens_batch_sources, lens_batch_ui, merge_channels_ui, new_group_ui, new_layer_ui,
        paragraph_text_size, paste_vector_ui, raw_options_ui, rename_layers_ui, smart_filter_dialog, snapshot_dialog, stack_dialog, stroke_ui,
    };
    use crate::canvas::document_display::CanvasHost;
    use crate::type_tool::hyphenation_dialog;
    use crate::type_tool::justification_dialog;

    /// Judges a held OK: a refusal's label, or `Ok`.
    type OkCheck = fn(&mut PhotocraftApp, &ParamResult) -> Result<(), Label>;

    /// One family of parameter dialogs: the dialogs whose key it owns, and what it does with their answers.
    #[derive(Clone, Copy)]
    pub(crate) struct ParamFamily {
        /// Whether the family opens the dialog with this key. The first family that owns a key wins.
        pub owns: fn(&str) -> bool,
        /// What OK does: runs the family's command with the confirmed values. The family reads its per-open state with
        /// [`captured`].
        pub run: fn(&mut PhotocraftApp, &egui::Context, ParamResult),
        /// Judges a held OK before the dialog closes; a refusal shows under the rows and keeps the dialog open.
        pub check: Option<OkCheck>,
        /// The files of a folder, for a files row of the family's dialogs.
        pub listing: Option<fn(&PhotocraftApp, &Path) -> Vec<PathBuf>>,
        /// A footer button the dialog reported (the button's id comes last).
        pub footer: Option<fn(&mut PhotocraftApp, &egui::Context, DialogId, &str)>,
        /// What a cancelled dialog of the family leaves to undo (a live preview, a guide edit).
        pub cancel: Option<fn(&mut PhotocraftApp, &egui::Context, DialogId)>,
        /// The document a dialog is about, read from its captured value: the dialog closes with the document.
        pub document: Option<fn(&Value) -> Option<DocId>>,
    }

    impl ParamFamily {
        /// A family with only the two required hooks.
        pub(crate) const fn new(owns: fn(&str) -> bool, run: fn(&mut PhotocraftApp, &egui::Context, ParamResult)) -> Self {
            ParamFamily { owns, run, check: None, listing: None, footer: None, cancel: None, document: None }
        }
    }

    /// The File Info dialog's document, captured when it opened (#13824).
    fn file_info_document(captured: &Value) -> Option<DocId> {
        captured.get("document").and_then(Value::as_u64).map(DocId)
    }

    /// File Info's OK: run it on the document it opened on, even when another tab is active (#13824).
    fn run_file_info(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
        let doc = file_info_document(&captured(app, "file.fileInfo"));
        let outcome = match doc {
            Some(doc) => app.with_document(doc, |app| filter_dialog::run_command(app, ctx, "file.fileInfo", result)),
            None => filter_dialog::run_command(app, ctx, "file.fileInfo", result),
        };
        if let Err(error) = outcome {
            crate::notices::error(app, error);
        }
    }

    /// Every family of parameter dialogs, first match wins; the generic filter family owns what is left.
    pub(crate) const PARAM_FAMILIES: &[ParamFamily] = &[
        ParamFamily { check: Some(fill_ui::check), ..ParamFamily::new(fill_ui::owns, fill_ui::run) },
        ParamFamily { check: Some(fill_ui::check), footer: Some(fill_script_ui::footer), ..ParamFamily::new(fill_script_ui::owns, fill_script_ui::run) },
        ParamFamily { check: Some(stroke_ui::check), ..ParamFamily::new(stroke_ui::owns, stroke_ui::run) },
        ParamFamily {
            check: Some(smart_filter_dialog::check),
            cancel: Some(filter_dialog::cancel),
            document: Some(smart_filter_dialog::document),
            ..ParamFamily::new(smart_filter_dialog::owns, smart_filter_dialog::run)
        },
        ParamFamily {
            footer: Some(crate::import_data_set_dialog::footer),
            cancel: Some(crate::import_data_set_dialog::cancel),
            document: Some(crate::import_data_set_dialog::document),
            ..ParamFamily::new(crate::import_data_set_dialog::owns, crate::import_data_set_dialog::run)
        },
        ParamFamily { check: Some(new_layer_ui::check), document: Some(new_layer_ui::document), ..ParamFamily::new(new_layer_ui::owns, new_layer_ui::run) },
        ParamFamily { cancel: Some(layer_from_background_ui::cancel), ..ParamFamily::new(layer_from_background_ui::owns, layer_from_background_ui::run) },
        ParamFamily::new(new_group_ui::owns, new_group_ui::run),
        ParamFamily { check: Some(count_group_name_ui::check), ..ParamFamily::new(count_group_name_ui::owns, count_group_name_ui::run) },
        ParamFamily {
            check: Some(super::save_as_icc_ui::check),
            cancel: Some(super::save_as_icc_ui::cancel),
            document: Some(super::save_as_icc_ui::document),
            ..ParamFamily::new(super::save_as_icc_ui::owns, super::save_as_icc_ui::run)
        },
        ParamFamily {
            check: Some(rename_layers_ui::check),
            document: Some(rename_layers_ui::document),
            ..ParamFamily::new(rename_layers_ui::owns, rename_layers_ui::run)
        },
        ParamFamily::new(crate::tools::symmetry_ui::owns_segments, crate::tools::symmetry_ui::run_segments),
        ParamFamily {
            check: Some(duplicate_image_ui::check),
            cancel: Some(duplicate_image_ui::cancel),
            ..ParamFamily::new(duplicate_image_ui::owns, duplicate_image_ui::run)
        },
        ParamFamily { check: Some(duplicate_layer_ui::check), ..ParamFamily::new(duplicate_layer_ui::owns, duplicate_layer_ui::run) },
        ParamFamily::new(snapshot_dialog::owns, snapshot_dialog::run),
        ParamFamily {
            check: Some(crate::dialogs::bitmap_to_gray_dialog::check),
            cancel: Some(filter_dialog::cancel),
            document: Some(crate::dialogs::bitmap_to_gray_dialog::document),
            ..ParamFamily::new(crate::dialogs::bitmap_to_gray_dialog::owns, crate::dialogs::bitmap_to_gray_dialog::run)
        },
        ParamFamily {
            document: Some(super::manage_missing_fonts::document),
            ..ParamFamily::new(super::manage_missing_fonts::owns, super::manage_missing_fonts::run)
        },
        ParamFamily { check: Some(history_copy::check), document: Some(history_copy::document), ..ParamFamily::new(history_copy::owns, history_copy::run) },
        ParamFamily { check: Some(raw_options_ui::check), ..ParamFamily::new(raw_options_ui::owns, raw_options_ui::run) },
        ParamFamily::new(history_options_ui::owns, history_options_ui::run),
        ParamFamily { check: Some(brush_preset_dialog::check), ..ParamFamily::new(brush_preset_dialog::owns, brush_preset_dialog::run) },
        ParamFamily::new(crate::panels::preset_panels::new_tool_preset::owns, crate::panels::preset_panels::new_tool_preset::run_ok),
        ParamFamily::new(crate::panels::preset_panels::new_gradient_preset::owns, crate::panels::preset_panels::new_gradient_preset::run_ok),
        ParamFamily {
            footer: Some(crate::dialogs::convert_tool_presets_dialog::footer),
            ..ParamFamily::new(crate::dialogs::convert_tool_presets_dialog::owns, crate::dialogs::convert_tool_presets_dialog::run_ok)
        },
        ParamFamily { check: Some(equalize_ui::check), cancel: Some(equalize_ui::cancel), ..ParamFamily::new(equalize_ui::owns, equalize_ui::run) },
        ParamFamily { check: Some(paste_vector_ui::check), ..ParamFamily::new(paste_vector_ui::owns, paste_vector_ui::run) },
        ParamFamily { check: Some(paragraph_text_size::check), ..ParamFamily::new(paragraph_text_size::owns, paragraph_text_size::run) },
        ParamFamily { document: Some(hyphenation_dialog::document), ..ParamFamily::new(hyphenation_dialog::owns, hyphenation_dialog::run) },
        ParamFamily {
            check: Some(justification_dialog::check),
            document: Some(justification_dialog::document),
            ..ParamFamily::new(justification_dialog::owns, justification_dialog::run)
        },
        ParamFamily {
            check: Some(crate::transform_tool::check_custom_grid),
            ..ParamFamily::new(crate::transform_tool::owns_custom_grid, crate::transform_tool::run_custom_grid)
        },
        ParamFamily::new(channel_options_ui::owns, channel_options_ui::run),
        ParamFamily { check: Some(merge_channels_ui::check), ..ParamFamily::new(merge_channels_ui::owns, merge_channels_ui::run) },
        // Shadows/Highlights' Load… and Save… read and write .SHH files (#26568).
        ParamFamily {
            check: Some(filter_dialog::check),
            footer: Some(filter_dialog::shadows_highlights_presets),
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| key == "image.adjustments.shadowsHighlights", filter_dialog::run)
        },
        ParamFamily {
            check: Some(filter_dialog::check),
            footer: Some(color_table_ui::footer_action),
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| key == "image.mode.colorTable", filter_dialog::run)
        },
        ParamFamily {
            check: Some(contact_sheet_ui::check),
            footer: Some(contact_sheet_ui::footer),
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| key == contact_sheet_ui::COMMAND, contact_sheet_ui::run)
        },
        ParamFamily { check: Some(file_forms::check), cancel: Some(filter_dialog::cancel), ..ParamFamily::new(file_forms::owns, file_forms::run) },
        ParamFamily { listing: Some(stack_dialog::listing), ..ParamFamily::new(stack_dialog::owns, stack_dialog::run) },
        ParamFamily { footer: Some(super::hdr_sources_dialog::footer), ..ParamFamily::new(super::hdr_sources_dialog::owns, super::hdr_sources_dialog::run) },
        ParamFamily::new(super::hdr_manual_ev::owns, super::hdr_manual_ev::run),
        ParamFamily {
            check: Some(crate::canvas_tool_menu::pen_dialogs::check),
            ..ParamFamily::new(crate::canvas_tool_menu::pen_dialogs::owns, crate::canvas_tool_menu::pen_dialogs::run)
        },
        ParamFamily {
            cancel: Some(crate::analysis::dialogs::cancel),
            document: Some(crate::analysis::dialogs::document),
            ..ParamFamily::new(crate::analysis::dialogs::owns, crate::analysis::dialogs::run)
        },
        ParamFamily::new(crate::layers_panel_ui::owns, crate::layers_panel_ui::run),
        ParamFamily {
            check: Some(image_processor_ui::check),
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| key == image_processor_ui::COMMAND, filter_dialog::run)
        },
        ParamFamily {
            check: Some(crate::view_cmds::dialogs::batch_check),
            footer: Some(crate::view_cmds::dialogs::batch_error_action),
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| key == "file.automate.batch", filter_dialog::run)
        },
        ParamFamily { document: Some(file_info_document), ..ParamFamily::new(|key| key == "file.fileInfo", run_file_info) },
        ParamFamily {
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| key == crate::view_cmds::dialogs::DATA_SETS, crate::view_cmds::dialogs::data_sets_run)
        },
        ParamFamily {
            check: Some(lens_batch_ui::check),
            footer: Some(lens_batch_sources::action),
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| key == lens_batch_ui::COMMAND, filter_dialog::run)
        },
        // Layer Comps to Files holds OK until its destination is judged, so a refusal leaves the dialog open (#13953);
        // Layers to Files the same (#13969).
        ParamFamily {
            check: Some(crate::view_cmds::dialogs::comps_destination_check),
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| matches!(key, "file.export.layerCompsToFiles" | "file.export.layersToFiles"), filter_dialog::run)
        },
        ParamFamily {
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| key == conditional_mode_change_dialog::COMMAND, conditional_mode_change_dialog::run)
        },
        // Artboards to PDF keeps its dialog open on a destination that does not exist (#13657).
        ParamFamily {
            check: Some(crate::view_cmds::dialogs::artboards_pdf_destination_check),
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| key == "file.export.artboardsToPdf", filter_dialog::run)
        },
        ParamFamily {
            check: Some(filter_dialog::check),
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(|key| key == crate::dialogs::calculations_ui::COMMAND, filter_dialog::run)
        },
        ParamFamily { cancel: Some(filter_dialog::cancel), ..ParamFamily::new(crate::view_cmds::dialogs::is_form, filter_dialog::run) },
        crate::prefs_ui::PRESETS_FAMILY,
        crate::swatches_ui::SWATCH_NAME_FAMILY,
        crate::panels::preset_browser::TOOL_PRESET_NAME_FAMILY,
        ParamFamily { check: Some(crate::crop_presets::check), ..ParamFamily::new(crate::crop_presets::owns, crate::crop_presets::run) },
        crate::actions::dialogs::NEW_SET_FAMILY,
        crate::actions::dialogs::INSERT_STOP_FAMILY,
        crate::actions::playback::FAMILY,
        crate::actions::menu_item::FAMILY,
        crate::smart_svg_ui::family(),
        crate::svg_open_ui::family(),
        ParamFamily { check: Some(crate::workspace_ui::check_param), ..ParamFamily::new(crate::workspace_ui::owns_param, crate::workspace_ui::run_param) },
        ParamFamily {
            check: Some(filter_dialog::check),
            footer: Some(filter_dialog::profile_load),
            cancel: Some(filter_dialog::cancel),
            ..ParamFamily::new(filter_dialog::offers_profile_load, filter_dialog::run)
        },
        ParamFamily { check: Some(filter_dialog::check), cancel: Some(filter_dialog::cancel), ..ParamFamily::new(filter_dialog::owns, filter_dialog::run) },
    ];

    /// The family that owns the dialog `key`.
    fn family_for(key: &str) -> Option<&'static ParamFamily> {
        PARAM_FAMILIES.iter().find(|family| (family.owns)(key))
    }

    /// The scope a family's dialog remembers its values under, and the scope [`move_memories`] moves the old value to.
    pub(crate) fn memory_scope(key: &str) -> String {
        format!("photocraft.{key}")
    }

    /// Opens the parameter dialog `key` over `fields`, built by `build`. The dialog edits its own history (Cmd+Z steps
    /// its values), remembers its values under [`memory_scope`] and lets its colour rows sample the active document's
    /// canvas. `captured` is the per-open state the family needs when the answer comes back (Smart Filter's target,
    /// Duplicate's layer; `Value::Null` for none): it stays in the app until [`take`] has run the family on the result or
    /// the dialog was cancelled, and the family reads it with [`captured`].
    pub(crate) fn open_param(
        app: &mut PhotocraftApp,
        key: &str,
        fields: DialogFields,
        captured: Value,
        build: impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static,
    ) -> DialogId {
        open_with(app, key, fields, captured, Some(SaveKey::named(memory_scope(key))), None, build)
    }

    /// [`open_param`] for a dialog that remembers nothing (a spec dialog, a smart edit).
    pub(crate) fn open_param_unsaved(
        app: &mut PhotocraftApp,
        key: &str,
        fields: DialogFields,
        captured: Value,
        build: impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static,
    ) -> DialogId {
        open_with(app, key, fields, captured, None, None, build)
    }

    /// [`open_param_unsaved`] for a sub-dialog of the open dialog `parent`: closing the parent closes it too.
    pub(crate) fn open_param_child(
        app: &mut PhotocraftApp,
        key: &str,
        fields: DialogFields,
        parent: DialogId,
        build: impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static,
    ) -> DialogId {
        open_with(app, key, fields, Value::Null, None, Some(parent), build)
    }

    /// The one body of the openers: `save` is the remember key, when the dialog has one, and `parent` the dialog it is
    /// a sub-dialog of.
    fn open_with(
        app: &mut PhotocraftApp,
        key: &str,
        fields: DialogFields,
        captured: Value,
        save: Option<SaveKey>,
        parent: Option<DialogId>,
        build: impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static,
    ) -> DialogId {
        let captured = if matches!(key, "layer.new.frameFromLayers" | "layer.frame.convert" | "view.proofSetup") {
            // These forms describe the opening document; switching tabs must not redirect OK. Proof Setup's
            // values and its kept profile are that document's setup (#27936).
            let mut captured = captured.as_object().cloned().unwrap_or_default();
            captured.insert("frameDocument".into(), serde_json::json!(app.session.active().map(|st| st.doc.id.0)));
            Value::Object(captured)
        } else {
            captured
        };
        let remembers = save.is_some();
        let canvas = app.session.active_index().map(|idx| CanvasHost::primary(app, idx).canvas_id());
        let dialog = HostedParamDialog::new(app.ctx(), key, fields, move |fields| {
            let mut dialog = build(fields).history(true);
            if let Some(save) = &save {
                dialog = dialog.remember(save.clone());
            }
            match canvas {
                Some(canvas) => dialog.canvas(canvas),
                None => dialog,
            }
        });
        let dialog = if key == "edit.assignProfile" { filter_dialog::assign_profile_host(app, dialog) } else { dialog };
        // Color Settings remembers its Preview box across opens (#14230).
        let dialog = if key == "edit.colorSettings" { filter_dialog::color_settings_host(app, dialog) } else { dialog };
        // Bitmap remembers the chosen method even when the dialog is cancelled (#28997).
        let dialog = if key == crate::bitmap_dialog::COMMAND { crate::bitmap_dialog::keep_method_on_close(app.ctx(), dialog) } else { dialog };
        // Shadows/Highlights remembers its Show more options box across opens, set by automation or not (#26567).
        let dialog = if key == crate::dialogs::shadows_highlights_dialog::COMMAND {
            crate::dialogs::shadows_highlights_dialog::remember_on_close(dialog)
        } else {
            dialog
        };
        // Keep Scale Effects' and Global Light's Preview within this app run, including when the dialog is cancelled
        // (#14994, #14674). Global Light with no document has no Preview box, so it neither reads nor writes the choice.
        let dialog = if let Some(preview) = sticky_preview(key).filter(|_| !filter_dialog::global_light_without_document(app, key)) {
            let ctx = app.ctx();
            let dialog = if ctx.data(|data| data.get_temp(preview)).unwrap_or(true) { dialog } else { dialog.preview_off() };
            dialog.on_close_values(move |ctx, _, on| {
                ctx.data_mut(|data| data.insert_temp(preview, on));
            })
        } else {
            dialog
        };
        // Diffuse opens with the Preview box of its last successful OK (#29475); a smart edit remembers nothing.
        let dialog = if key != filter_dialog::DIFFUSE {
            dialog
        } else if remembers {
            filter_dialog::diffuse_host(app, dialog)
        } else {
            // This form notes no box: one an earlier Diffuse dialog noted must not be stored at its OK.
            filter_dialog::forget_diffuse_closing_preview(app.ctx());
            dialog
        };
        // A family without a check closes at OK; one with a check holds OK until `answer_held` judged it.
        let dialog = if family_for(key).is_some_and(|family| family.check.is_some()) { dialog.held_ok() } else { dialog };
        app.framework.captured.insert(key.to_owned(), captured);
        match parent {
            Some(parent) => app.framework.dialogs.open_child(dialog, parent),
            None => app.framework.dialogs.open(dialog),
        }
    }

    /// The id the dialog `key` keeps its last Preview choice under for this app run, when it keeps one: each dialog
    /// keeps its own, and a restart opens them with Preview on again.
    fn sticky_preview(key: &str) -> Option<egui::Id> {
        match key {
            crate::filter_dialog::SCALE_EFFECTS => Some(egui::Id::unique("scale effects preview")),
            crate::filter_dialog::GLOBAL_LIGHT => Some(egui::Id::unique("global light preview")),
            _ => None,
        }
    }

    /// The per-open state the dialog `key` was opened with, `Value::Null` when it had none.
    pub(crate) fn captured(app: &PhotocraftApp, key: &str) -> Value {
        app.framework.captured.get(key).cloned().unwrap_or(Value::Null)
    }

    /// Frame forms, Paste, New Channel from a selection, Levels Auto Options, and Warp Text that removes Faux Bold
    /// keep their opening document, captured as `frameDocument`. Other families retain their own targeting policies:
    /// File Info, for example, can edit an inactive document.
    fn check_frame_document(app: &PhotocraftApp, key: &str) -> Result<(), Label> {
        let captured = captured(app, key);
        if let Some(document) = captured.get("frameDocument")
            && !document.as_u64().is_some_and(|id| app.session.active().is_some_and(|st| st.doc.id.0 == id))
        {
            return Err(Label::from(tl!("The active document changed. Return to the original document or reopen the dialog.")));
        }
        Ok(())
    }

    pub(crate) fn check_frame_dialog(app: &PhotocraftApp, id: DialogId) -> Result<(), Label> {
        key_of(app, id).map_or(Ok(()), |key| check_frame_document(app, &key))
    }

    /// Runs the families on the parameter dialogs that finished, then answers the held OKs and the requests the open
    /// dialogs filed. A result is taken once, so a second pass of a frame finds nothing to run.
    pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
        while let Some((result, key)) = app.framework.dialogs.take_keyed::<HostedParamDialog>() {
            let key = key.unwrap_or_default();
            let family = family_for(&key);
            let id = match &result {
                DialogResult::Ok(result) => result.id,
                _ => dialog_id(key.as_str()),
            };
            match result {
                DialogResult::Ok(result) => {
                    if let Err(error) = check_frame_document(app, &key) {
                        crate::notices::error(app, error.as_str().to_owned());
                    } else if let Some(family) = family {
                        (family.run)(app, ctx, result);
                    }
                }
                _ => {
                    if let Some(cancel) = family.and_then(|family| family.cancel) {
                        cancel(app, ctx, id);
                    }
                }
            }
            // The dialog is gone: its eyedropper and its file pickers have nobody to answer.
            canvas_input::disarm_dropper(app);
            drop_picks(app, ctx, id);
            if key == image_processor_ui::COMMAND {
                app.forget_image_processor_source_folder(id);
            }
            // A dialog opened again under the same key replaced this one and holds its own capture (#27936). An OK that went
            // on with an Action can have opened the next step's dialog under the same key: that one keeps the state it
            // was opened with.
            if !app.framework.dialogs.stack().contains(id) && !hosted(app).into_iter().any(|open| key_of(app, open).as_deref() == Some(key.as_str())) {
                app.framework.captured.remove(&key);
            }
        }
        answer_held(app);
        answer_requests(app, ctx);
    }

    /// Place Scale Marker's Length follows the active document's width and scale while it is open (#25870). It runs
    /// before the host shows the rows, so the pass that takes a typed Length checks it against the document as it is.
    pub(crate) fn feed_scale_marker_length(app: &PhotocraftApp) {
        if hosted(app).into_iter().any(|id| is_scale_marker(app, id)) {
            crate::analysis::dialogs::publish_length_top(app);
        }
    }

    /// Whether dialog `id` is Place Scale Marker.
    pub(super) fn is_scale_marker(app: &PhotocraftApp, id: DialogId) -> bool {
        key_of(app, id).as_deref() == Some("image.analysis.placeScaleMarker")
    }

    /// The Length Place Scale Marker `id` holds in its form now.
    pub(super) fn scale_marker_length(app: &PhotocraftApp, id: DialogId) -> Option<f64> {
        app.framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id)?.fields?.get("length")?.as_f64()
    }

    /// The ids of the open hosted parameter dialogs.
    fn hosted(app: &PhotocraftApp) -> Vec<DialogId> {
        let dialogs = &app.framework.dialogs;
        dialogs.stack().ids().filter(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some()).collect()
    }

    fn dialog_mut(app: &mut PhotocraftApp, id: DialogId) -> Option<&mut HostedParamDialog> {
        app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id)
    }

    fn key_of(app: &PhotocraftApp, id: DialogId) -> Option<String> {
        app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|dialog| StackDialog::key(dialog).map(str::to_owned))
    }

    /// Judges the OK each held dialog filed with its family's `check` (no check accepts) and answers the dialog.
    fn answer_held(app: &mut PhotocraftApp) {
        for id in hosted(app) {
            let Some(result) = dialog_mut(app, id).and_then(HostedParamDialog::take_ok) else { continue };
            let answer = check_frame_document(app, &result.key).and_then(|()| {
                if crate::actions::is_editor(app, id) {
                    // An editor of Record Again or of a paused menu step: its answer is judged as the step requires, with the
                    // values OK runs.
                    let params = crate::filter_dialog::command_params(&result.key, &result.fields);
                    let params = crate::dialogs::convert_profile_smart_alert::with_recorded(app, &result.key, params);
                    // Refuse blank Define Pattern and Brush Preset names before checking the step.
                    let named = params.as_object().map_or(Ok(()), |fields| crate::dialogs::define_name::check(app, &result.key, fields));
                    named.and_then(|()| crate::actions::check_editor(app, id, &result.key, &params).map_err(Label::from))
                } else {
                    match family_for(&result.key).and_then(|family| family.check) {
                        Some(check) => check(app, &result),
                        None => Ok(()),
                    }
                }
            });
            // An adjustment's OK runs as a background job that keeps the stored preview on screen. With Preview
            // unticked that preview is an old one the canvas no longer shows, so it goes.
            if answer.is_ok()
                && result.key.starts_with("image.adjustments.")
                && dialog_mut(app, id).is_some_and(|dialog| !dialog.is_previewing())
                && app.filter_preview.as_ref().is_some_and(|p| p.key.dialog == id)
            {
                app.filter_preview = None;
            }
            if let Some(dialog) = dialog_mut(app, id) {
                dialog.answer_ok(answer);
            }
        }
    }

    /// The file pickers started for a dialog and not answered yet, in the frame's memory: a pick answers on a later pass.
    #[derive(Clone, Default)]
    struct Picks(Vec<(PickId, DialogId, String)>);

    fn picks_id() -> egui::Id {
        egui::Id::unique("pc-param-picks")
    }

    /// Only Amount has these limits. Center X and Y keep their own alert even when Amount is at an end (#30137).
    fn radial_blur_alert(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, alert: craft::ui::dialog::Alert<'static>) {
        use craft::behavior::IconId;
        use craft::ui::dialog::{Alert, HostedAlert, PromptChoice, StandardPrompt};

        let env = craft::ui::runtime::env::Env::of_root(ctx);
        let mut amount = craft::ui::text::RangeAlert::new(0.0, 1.0, 1.0..=100.0);
        amount.whole = true;
        let original = HostedAlert::new(alert);
        let expected = HostedAlert::new(Alert::range(tl!("PhotoCraft"), &amount, &env));
        if original.json_fields() != expected.json_fields() {
            alerts::show_hosted_under(app, original, None);
            return;
        }
        let text = contact_sheet_ui::value_message(&env, &amount.range);
        let prompt = StandardPrompt::custom(text.clone()).title(tl!("Radial Blur")).icon(IconId::new("error")).button(PromptChoice::Proceed, tl!("OK"));
        if alerts::open_prompt_under(app, prompt, Some(id)).is_err() {
            alerts::show_under(app, Alert::new(tl!("Radial Blur"), text), Some(id));
        }
    }

    /// Only Threshold's bounds lose their unit. Radius can be at its limit at the same time (#32142).
    fn surface_blur_alert(ctx: &egui::Context, alert: craft::ui::dialog::Alert<'static>) -> Option<craft::ui::dialog::Alert<'static>> {
        use craft::ui::dialog::{Alert, HostedAlert, StackDialog};
        let env = craft::ui::runtime::env::Env::of_root(ctx);
        let message = |alert| HostedAlert::new(alert).json_fields().and_then(|v| v.get("message")?.as_str().map(str::to_owned));
        let mut bounds = craft::ui::text::RangeAlert::new(0.0, 2.0, 2.0..=255.0);
        bounds.whole = true;
        bounds.unit = Some(tl!("levels").into());
        let text = message(alert)?;
        Some(if Some(&text) == message(Alert::range(tl!("PhotoCraft"), &bounds, &env)).as_ref() {
            bounds.unit = None;
            Alert::range(tl!("PhotoCraft"), &bounds, &env)
        } else {
            Alert::new(tl!("PhotoCraft"), text)
        })
    }

    /// Answers the dialogs' requests of this pass: colours through a Color Picker child, paths through the host's file
    /// service, the eyedropper through the canvas, listings and footer buttons through the family. Each request is filed
    /// by the pass that took the input, so a second pass of the frame answers nothing twice.
    pub(crate) fn answer_requests(app: &mut PhotocraftApp, ctx: &egui::Context) {
        use craft::ui::dialog::Alert;

        // Only Cell Size gets a prompt. Seed can raise its own alert while the size is at a limit (#31657, #27715).
        fn cell_size_alert(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, key: Option<&str>, alert: Alert<'static>) -> Option<Alert<'static>> {
            use craft::behavior::IconId;
            use craft::ui::dialog::{HostedAlert, PromptChoice, StandardPrompt};
            let title = match key {
                Some("filter.pixelate.pointillize" | "layer.newFilterLayer.pixelate.pointillize") => tl!("Pointillize"),
                Some("filter.pixelate.crystallize" | "layer.newFilterLayer.pixelate.crystallize") => tl!("Crystallize"),
                _ => return Some(alert),
            };
            let env = craft::ui::runtime::env::Env::of_root(ctx);
            let mut size = craft::ui::text::RangeAlert::new(2.0, 3.0, 3.0..=300.0);
            size.whole = true;
            size.unit_kind = Some(craft::ui::runtime::env::UnitKind::Pixels);
            let original = HostedAlert::new(alert).json_fields()?;
            if Some(&original) != HostedAlert::new(Alert::range(tl!("PhotoCraft"), &size, &env)).json_fields().as_ref() {
                return Some(Alert::new(tl!("PhotoCraft"), original["message"].as_str()?.to_owned()));
            }
            let text = contact_sheet_ui::value_message(&env, &size.range);
            let prompt = StandardPrompt::custom(text.clone()).title(title).icon(IconId::new("error")).button(PromptChoice::Proceed, tl!("OK"));
            alerts::open_prompt_under(app, prompt, Some(id)).err().map(|_| Alert::new(title, text))
        }

        settle_picks(app, ctx);
        for id in hosted(app) {
            let key = key_of(app, id);
            let Some(dialog) = dialog_mut(app, id) else { continue };
            let (colour, path, dropper, listing, footer, mut range) = (
                dialog.take_color_request(),
                dialog.pick_path(),
                dialog.take_eyedropper(),
                dialog.take_listing(),
                dialog.take_action(),
                dialog.take_range_alert(),
            );
            // Contact Sheet II words its range alerts as the reference does (#13691), from the rows edited in the pass.
            if key.as_deref() == Some(contact_sheet_ui::COMMAND) {
                let edited = dialog.take_edited();
                if range.is_some()
                    && let Some(message) = contact_sheet_ui::range_message(ctx, dialog.fields(), &edited)
                {
                    range = Some(craft::ui::dialog::Alert::new(tl!("Contact Sheet II"), message));
                }
                // The caption size row's own alerts (#13690).
                if let Some(message) = contact_sheet_ui::take_font_size_alert(ctx) {
                    range = Some(craft::ui::dialog::Alert::new(tl!("Contact Sheet II"), message));
                }
            }
            // Place Scale Marker's Length row words its own alerts (#25870).
            if key.as_deref() == Some("image.analysis.placeScaleMarker")
                && let Some(message) = crate::analysis::dialogs::take_length_alert(ctx)
            {
                range = Some(craft::ui::dialog::Alert::new(tl!("PhotoCraft"), message));
            }
            // Paragraph Text Size words its fields' alerts itself, invalid entries included (#29450).
            if key.as_deref().is_some_and(paragraph_text_size::owns)
                && let Some(alert) = paragraph_text_size::take_alert(ctx)
            {
                range = Some(alert);
            }
            // Route Offset's range and emptied-field alerts by the same filter id as its rows (#31294).
            range = key.as_deref().and_then(|command| filter_dialog::take_offset_alert_of(ctx, command)).or(range);
            // ZigZag's number rows raise their own emptied-field and range alerts (#32479).
            range = filter_dialog::take_zigzag_alert_of(ctx, key.as_deref()).or(range);
            // Both fields may already be at a limit, with no change to identify which one raised the alert.
            // Match the form's localized bounds and write the same sentence without digit grouping (#27901).
            if matches!(key.as_deref(), Some("filter.other.custom" | "layer.newFilterLayer.other.custom"))
                && let Some(alert) = range.take()
            {
                use craft::ui::dialog::{Alert, HostedAlert};
                let env = craft::ui::runtime::env::Env::of_root(ctx);
                let raised = HostedAlert::new(alert).json_fields();
                if let Some(text) = raised.as_ref().and_then(|v| v["message"].as_str()) {
                    let words = env.words::<craft::ui::text::TextWords>();
                    let units = env.units();
                    let sentence = |low: &str, high: &str| words.range_integer.fill(&[("low", low), ("high", high)]);
                    let ungrouped = [1.0, -9999.0]
                        .into_iter()
                        .find(|&low| sentence(&units.number(low, 0..=0), &units.number(9999.0, 0..=0)) == text)
                        .map(|low| sentence(&units.number_ungrouped(low, 0..=0), &units.number_ungrouped(9999.0, 0..=0)));
                    range = Some(Alert::new(tl!("Custom"), ungrouped.unwrap_or_else(|| text.to_owned())));
                }
            }
            // Displace's scales have no unit: their range alert goes under the filter's name, with plain ends.
            if key.as_deref() == Some("filter.distort.displace") && range.is_some() {
                let env = craft::ui::runtime::env::Env::of_root(ctx);
                let message = contact_sheet_ui::value_message(&env, &(-999.0..=999.0));
                range = Some(craft::ui::dialog::Alert::new(tl!("Displace"), message));
            }
            // Smart Blur uses the same limits in tenths for Radius and Threshold.
            if key.as_deref() == Some("filter.blur.smartBlur") && range.is_some() {
                let env = craft::ui::runtime::env::Env::of_root(ctx);
                let message = contact_sheet_ui::value_message_with_decimals(&env, &(0.1..=100.0), 1..=1);
                range = Some(craft::ui::dialog::Alert::new(tl!("Smart Blur"), message));
            }
            // These filters' alerts carry their name and plain limits, from the rows that were edited last.
            if let Some(command) = key.as_deref().filter(|command| filter_dialog::words_range_alerts(command)) {
                let edited = filter_dialog::rows_in_hand(ctx, id, dialog.take_edited());
                if range.is_some() {
                    let env = craft::ui::runtime::env::Env::of_root(ctx);
                    range = filter_dialog::rows_range_alert(&env, command, dialog.fields(), &edited).or(range);
                }
            } else if matches!(key.as_deref(), Some(filter_dialog::rows::RADIAL_BLUR | "layer.newFilterLayer.blur.radialBlur"))
                && let Some(alert) = range.take()
            {
                radial_blur_alert(app, ctx, id, alert);
            } else if matches!(key.as_deref(), Some("filter.blur.surfaceBlur" | "layer.newFilterLayer.blur.surfaceBlur"))
                && let Some(alert) = range.take()
            {
                range = surface_blur_alert(ctx, alert);
            } else if let Some(alert) = range.take() {
                range = cell_size_alert(app, ctx, id, key.as_deref(), alert);
            }
            show_range_alert(app, ctx, id, key.as_deref(), range);
            if let Some(request) = colour {
                color_picker_ui::open_for_request(app, id, request);
            }
            if key.as_deref() == Some(filter_dialog::rows::INDEXED_COLOR) {
                filter_dialog::rows::follow_pending_matte(app, ctx, id);
            }
            if let Some((row, colour)) = color_picker_ui::answer_for(app, id)
                && let Some(dialog) = dialog_mut(app, id)
            {
                dialog.answer_color(&row, colour);
            }
            if let Some(request) = path.or_else(|| file_forms::droplet_path_request(key.as_deref(), footer.as_deref())) {
                start_pick(app, ctx, id, request);
            }
            if let Some(request) = dropper {
                canvas_input::arm_dropper(app, id, request.key);
            }
            let family = key.as_deref().and_then(family_for);
            if let (Some(request), Some(listing)) = (listing, family.and_then(|family| family.listing)) {
                let files = listing(app, &request.folder);
                if let Some(dialog) = dialog_mut(app, id) {
                    dialog.answer_listing(request.key, files);
                }
            }
            if key.as_deref() == Some(super::lens_batch_ui::COMMAND) && footer.as_deref() == Some("lensProfile") {
                super::lens_batch_ui::choose(app, id);
            }
            if key.as_deref() == Some(super::file_forms::CREATE_DROPLET) && footer.as_deref() == Some(super::file_forms::CHOOSE_DROPLET_OUTPUT) {
                super::file_forms::choose_droplet_output(app, id);
            }
            // Script Events Manager's "Add an Event..." entry opens its sub-dialog (#26531).
            if key.as_deref() == Some(super::file_forms::SCRIPT_EVENTS) {
                super::file_forms::follow_script_events(app, id);
            }
            if key.as_deref() == Some(super::file_forms::SCRIPT_EVENTS) && footer.as_deref() == Some(super::file_forms::SCRIPT_PATH_PICK) {
                super::file_forms::browse_script_events_script(app, id);
            }
            if let (Some(action), Some(footer)) = (footer, family.and_then(|family| family.footer)) {
                footer(app, ctx, id, &action);
            }
            if key.as_deref() == Some(image_processor_ui::COMMAND) {
                image_processor_ui::take_settings_action(app, ctx, id);
            }
        }
        // Discard any per-pass ZigZag alert left by a dialog that closed (e.g. Cancel) in this pass (#32479).
        let _ = filter_dialog::take_zigzag_alert(ctx);
    }

    /// Shows the range alert the dialog raised, Tiles through its themed prompt.
    fn show_range_alert(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, key: Option<&str>, range: Option<craft::ui::dialog::Alert<'static>>) {
        // Defringe has only Width. The form has already clamped it, so no alert needs dismissing (#30574).
        let Some(alert) = range.filter(|_| key != Some("layer.matting.defringe")) else { return };
        let alert = filter_dialog::reworded_range_alert(ctx, key.unwrap_or_default(), alert);
        if key == Some("filter.stylize.tiles") {
            tiles_range_alert(app, ctx, id, alert);
        } else {
            let _ = alerts::show(app, alert);
        }
    }

    /// Number Of Tiles and Maximum Offset share the same plain limits. Seed keeps its own alert
    /// even when the other fields are already at a limit (#32172). Both plain fallbacks reuse
    /// an open alert with the same message.
    fn tiles_range_alert(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, alert: craft::ui::dialog::Alert<'static>) {
        use craft::behavior::IconId;
        use craft::ui::dialog::{Alert, HostedAlert, PromptChoice, StandardPrompt};
        use craft::ui::runtime::env::{Env, UnitKind};

        let env = Env::of_root(ctx);
        let mut bounds = craft::ui::text::RangeAlert::new(0.0, 1.0, 1.0..=99.0);
        bounds.whole = true;
        let raised = HostedAlert::new(alert);
        let original = raised.json_fields();
        let matches = [None, Some(UnitKind::Percent)].into_iter().any(|unit| {
            bounds.unit_kind = unit;
            HostedAlert::new(Alert::range(tl!("PhotoCraft"), &bounds, &env)).json_fields() == original
        });
        if matches {
            let text = contact_sheet_ui::value_message(&env, &bounds.range);
            let prompt = StandardPrompt::custom(text).title(tl!("Tiles")).icon(IconId::new("error")).button(PromptChoice::Proceed, tl!("OK"));
            if alerts::open_prompt_under(app, prompt, Some(id)).is_ok() {
                return;
            }
        }
        let _ = alerts::show_hosted_under(app, raised, None);
    }

    /// Starts the picker a path row asked for, in the folder the row's current path names.
    pub(crate) fn start_pick(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, request: PathRequest) {
        const PURPOSE: &str = "dialog";
        let current = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|dialog| match dialog.fields().get(&request.key) {
            Some(FieldValue::Text(text)) if !text.is_empty() => Some(PathBuf::from(text)),
            _ => None,
        });
        let start = current.and_then(|path| if path.is_dir() { Some(path) } else { path.parent().map(Path::to_path_buf) }).filter(|dir| dir.is_dir());
        let mut pick = match &request.kind {
            PathKind::SaveFile => {
                let mut pick = PickRequest::save(PURPOSE);
                for filter in &request.filters {
                    let extensions: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
                    pick.filters.push(FileFilter::new(filter.name.clone(), &extensions));
                }
                if let Some(name) = &request.file_name {
                    pick = pick.file_name(name.clone());
                }
                pick
            }
            PathKind::OpenFile { extensions, .. } => {
                let mut pick = PickRequest::open(PURPOSE);
                if !extensions.is_empty() {
                    let refs: Vec<&str> = extensions.iter().map(String::as_str).collect();
                    pick = pick.filter(extensions.join(", "), &refs);
                }
                pick
            }
            _ => PickRequest::folder(PURPOSE),
        };
        if let Some(dir) = start {
            pick = pick.directory(dir);
        }
        let ticket = app.framework.host().files().pick(pick);
        ctx.data_mut(|data| data.get_temp_mut_or_default::<Picks>(picks_id()).0.push((ticket, id, request.key)));
    }

    /// Hands each answered pick to its dialog. A cancelled or unavailable picker answers nothing; a pick of a dialog that
    /// closed is forgotten.
    fn settle_picks(app: &mut PhotocraftApp, ctx: &egui::Context) {
        let waiting = ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Picks>(picks_id()).0));
        if waiting.is_empty() {
            return;
        }
        let host = app.framework.host().clone();
        let mut still = Vec::new();
        for (ticket, id, key) in waiting {
            if dialog_mut(app, id).is_none() {
                host.files().forget(ticket);
                continue;
            }
            match host.files().take_answer(ticket) {
                None => still.push((ticket, id, key)),
                Some(picked) => {
                    if let (Some(path), Some(dialog)) = (picked.first_path(), dialog_mut(app, id)) {
                        dialog.answer_path(key, path);
                    }
                }
            }
        }
        ctx.data_mut(|data| {
            data.get_temp_mut_or_default::<Picks>(picks_id()).0.splice(0..0, still);
        });
    }

    /// Forgets the picks of the dialog `id`, which closed.
    fn drop_picks(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) {
        let waiting = ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Picks>(picks_id()).0));
        if waiting.is_empty() {
            return;
        }
        let host = app.framework.host().clone();
        let (closed, kept): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|(_, dialog, _)| *dialog == id);
        for (ticket, ..) in closed {
            host.files().forget(ticket);
        }
        ctx.data_mut(|data| {
            data.get_temp_mut_or_default::<Picks>(picks_id()).0.splice(0..0, kept);
        });
    }

    /// A bare command form: a dialog without rows that the generic filter family runs.
    pub(super) fn open_bare(app: &mut PhotocraftApp, command: &str, label: &str) -> DialogId {
        let (key, title) = (command.to_owned(), label.to_owned());
        open_param(app, command, DialogFields::new(), Value::Null, move |fields| {
            ParamDialog::command(key.clone(), title.clone(), Vec::<Param>::new()).values(Bind::bound(fields))
        })
    }
}

/// One entry of [`PROMPTS`]: answers the prompt when the answer's tag is its own, and says whether it did.
pub(crate) type PromptRow = fn(&mut PhotocraftApp, &egui::Context, &mut PromptAnswer) -> bool;

/// The prompts' answers, one row per family: the first row whose tag type matches takes the answer (A11). A prompt
/// family gives an `answer` function, never a `take`: the host keeps one plain result per dialog type, so a second taker
/// would take another family's answer.
pub(crate) const PROMPTS: &[PromptRow] = &[
    crate::tools::tool_reset::answer,
    crate::analysis::note_alerts::answer,
    crate::analysis::no_data_points_answer,
    crate::analysis::delete_measurements_answer,
    convert_layers_prompt::answer,
    type_styles_clash_prompt::answer,
    crate::analysis::dialogs::existing_marker_answer,
    delete_brush_group_alert::answer,
    delete_group_alert::answer,
    delete_layer_prompt::answer,
    delete_layer_prompt::answer_menu,
    delete_layer_comp_prompt::answer,
    delete_text_styles_prompt::answer,
    crate::panels::libraries_panel::answer,
    mask_trash_prompt::answer,
    disk_change_prompt::answer,
    #[cfg(not(target_arch = "wasm32"))]
    crate::doc_watch::answer,
    rasterize_prompt::answer,
    crate::tools::perspective_crop_ui::answer,
    crate::tools::perspective_crop_ui::switch_answer,
    crate::perspective_ui::answer,
    crate::tools::perspective_crop_ui::invalid_answer,
    live_shape_prompt::answer,
    full_screen_notice::answer,
    video_transform_prompt::answer,
    warp_grid_prompt::answer,
    liquify_ui::answer_transparency_warning,
    warp_text_faux_bold_prompt::answer,
    crate::tools::type_tool::missing_font_alert::answer,
    crate::menus::invoke::answer_point_overflow,
    crate::menus::invoke::answer_frame_limit,
    move_background_prompt::answer,
    replace_layer_mask_prompt::answer,
    replace_vector_mask_prompt::answer,
    assign_profile_layers_alert::answer,
    convert_profile_adjustment_alert::answer,
    convert_layers_filters_prompt::answer,
    convert_smart_filters_info::answer,
    create_layer_warning::answer,
    flatten_hidden_alert::answer,
    merge_spot_prompt::answer,
    purge_prompt::answer,
    restore_all_frames_prompt::answer,
    mode_change_vibrance::answer,
    grayscale_mode_prompt::answer,
    convert_profile_smart_alert::answer,
    preset_group_prompt::answer,
    layer_style::pattern_field::answer_delete,
    crate::panels::preset_browser::answer_tool_preset_delete,
    crate::panels::preset_browser::answer_append_default_gradients,
    crate::panels::preset_panels::new_tool_preset::answer,
    crate::panels::preset_panels::tool_preset_sets::answer,
    crate::prefs_ui::shortcuts::answer,
    crate::panels::preset_browser::answer_tool_preset_name_alert,
    convert_tool_presets_dialog::answer,
    open_prompt::answer_prompt,
    crate::type_panels_ui::spelling::answer,
    crate::type_panels_ui::character_styles_load::answer,
    alerts::answer,
    crate::view_cmds::dialogs::data_sets_answer,
    contact_sheet_ui::answer,
    content_credentials_prompt::answer,
    crate::jobs_ui::answer,
    crate::gpu_status::answer,
    #[cfg(not(target_arch = "wasm32"))]
    crate::perf_report::answer,
    crate::actions::library::answer,
    crate::workspace_ui::answer_reset_par,
    crate::workspace_ui::answer_delete,
    crate::workspace_ui::answer_replace,
];

/// [`prompts_take`] over the rows `rows`.
fn take_prompts_from(app: &mut PhotocraftApp, ctx: &egui::Context, rows: &[PromptRow]) {
    while let Some(result) = app.framework.dialogs.take::<StandardPrompt>() {
        // Only an `Ok` carries an answer: a host Cancel (a replaced prompt, a parent closed over it) reaches no row.
        let DialogResult::Ok(mut answer) = result else { continue };
        for row in rows {
            if row(app, ctx, &mut answer) {
                break;
            }
        }
    }
}

/// Hands each prompt answer to the family it is for.
pub(crate) fn prompts_take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    take_prompts_from(app, ctx, PROMPTS);
}

/// The families that take their own results (one `take(app, ctx)` each), in order.
pub(crate) const TAKERS: &[fn(&mut PhotocraftApp, &egui::Context)] = &[
    // First: a system colour dialog's answer confirms or cancels its picker, which the takers below then take.
    system_color_picker::pump,
    alerts::take,
    crate::mask_thumbs_ui::take_double_click_answer,
    crate::file_open::take_open_alerts,
    discard_ui::take,
    save_all::take,
    open_prompt::take,
    credits::take,
    crate::file_info_ui::take,
    adjust_dialog::take,
    layer_style::take,
    color_picker_ui::take,
    crate::type_panels_ui::color_picker::take,
    crate::type_panels_ui::options_dialog::take,
    crate::type_panels_ui::spelling::take,
    color_range_ui::take,
    select_mask_ui::take,
    caf_ui::take,
    liquify_ui::take,
    gallery_ui::take,
    wide_angle_ui::take,
    vp_ui::take,
    camera_raw_ui::take,
    new_doc_ui::take,
    legacy_new_dialog::take,
    sizing::take,
    shape_dialog::take,
    guide_layout_ui::take,
    new_guide_ui::take,
    svg_open_ui::pump,
    export_dialog::take,
    file_ui::take,
    format_prompts::take,
    pdf_options_ui::take,
    pattern_fill_ui::take,
    fill_script_ui::take,
    crate::workspace_ui::take,
    crate::kys_import::take,
    crate::prefs_ui::take_presets,
    save_formats_customize::take,
    crate::prefs_ui::take_window,
    crate::prefs_ui::take_scratch_launch,
    crate::prefs_ui::take_customize_toolbar,
    crate::layers_panel_ui::take,
    crate::slice_ui::take,
    crate::crop_presets::take,
    crate::panels::apply_data_set_ui::take,
    crate::variables_ui::take,
    manage_plugins::take,
    convert_profile_adjustment_alert::take_host_closes,
    crate::actions::dialogs::take_stops,
    // Not a finished dialog's result: what the open Batch form's Source check boxes changed this pass.
    crate::view_cmds::dialogs::batch_source_take,
];

/// Runs the answers of every dialog that finished: parameter dialogs, prompts, then each family's own results. It runs
/// after every host pass and at once after [`confirm`], [`cancel`] and an automation edit, so an answer acts inside the
/// request that caused it.
pub(crate) fn take_results(app: &mut PhotocraftApp, ctx: &egui::Context) {
    params::take(app, ctx);
    prompts_take(app, ctx);
    for taker in TAKERS {
        taker(app, ctx);
    }
    // Color Settings' Settings menu follows each pick and edit, a script's `ui.dialog.set` included (#14229).
    crate::filter_dialog::reconcile_color_settings(app, ctx);
    // Artboard from Layers' Preset fills the size and follows its edits (#14575).
    crate::filter_dialog::reconcile_artboard_preset(app);
    // Edit › Fade's Opacity typed past its range (#13811).
    fade_opacity::show_alert(app, ctx);
    // Emboss's or Oil Paint's Angle typed past its range (#29756, #31306).
    crate::filter_dialog::emboss_angle::show_alert(app, ctx);
    // Match Color's Luminance, Color Intensity and Fade typed past their range (#25778).
    match_color_amounts::show_alert(app, ctx);
    // Shadows/Highlights' Color or Midtone typed past its range (#26567).
    shadows_highlights_dialog::show_alert(app, ctx);
    // The Justification dialog's alerts, and its Preview, which follows its values and ends with it (#29164), and the
    // Hyphenation dialog's Preview (#29152). Both previews are one canvas state: with one of the dialogs open only its
    // follow runs, so the other's ending does not clear the preview it shows.
    let open_key = app
        .framework
        .dialogs
        .get::<craft::ui::patterns::form_dialogs::HostedParamDialog>()
        .and_then(|dialog| craft::ui::dialog::StackDialog::key(dialog).map(str::to_owned));
    let hyphenating = open_key.as_deref().is_some_and(crate::type_tool::hyphenation_dialog::owns);
    let justifying = open_key.as_deref().is_some_and(crate::type_tool::justification_dialog::owns);
    if !hyphenating {
        crate::type_tool::justification_dialog::follow(app, ctx);
    }
    if !justifying {
        crate::type_tool::hyphenation_dialog::follow(app);
    }
}

/// One pass of the dialogs: the guide edit follows its dialog, the filter preview and the Preferences window are fed, the
/// framework's host runs every open dialog, and the results are taken. A frame that runs a second pass runs this again;
/// the host applies only a pass's own input and a result is taken once, so nothing acts twice.
pub fn run(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    if crate::guide_edit::sync(app) {
        ui.ctx().request_repaint();
    }
    crate::type_panels_ui::options_dialog::check(app, ui.ctx());
    crate::type_panels_ui::color_picker::check(app, ui.ctx());
    crate::filter_dialog::reconcile_match_color(app);
    adjust_dialog::feed_gradient_map_reset(app);
    adjust_dialog::feed_levels_depth(app);
    filter_preview_ui::feed(app, ui.ctx());
    replace_color_preview::feed(app, ui.ctx());
    crate::prefs_ui::feed(app);
    raw_options_ui::poll(app);
    alerts::feed_restored_warning(app, ui.ctx());
    find_replace_ui::show(app, ui.ctx());
    match_font_ui::show(app, ui.ctx());
    image_processor_ui::feed_source_availability(app, ui.ctx());
    params::feed_scale_marker_length(app);
    new_doc_ui::with_unit_names(app, ui, history_copy::run_host);
    take_results(app, &ui.ctx().clone());
}

/// Answers dialog `id` with OK, as its default button would, and runs what OK does. A held OK is answered at once by the
/// family that holds it: an accepted one closes the dialog in this call, a refusal comes back as the error text, and one
/// that waits on a pick (Export's save dialog) is answered by the pick.
pub fn confirm(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) -> Result<(), String> {
    if app.framework.dialogs.get_dyn(id).is_none() {
        return Err(format!("no dialog {}", id.value()));
    }
    params::check_frame_dialog(app, id).map_err(|error| error.as_str().to_owned())?;
    // Place Scale Marker's Length is outside its range, typed and not yet committed by the field or set from outside (#25870).
    if params::is_scale_marker(app, id)
        && let Some(refusal) = crate::analysis::dialogs::length_refusal(app, params::scale_marker_length(app, id))
    {
        return Err(refusal);
    }
    // Automation confirming a dialog that stands for a command is judged as that command, whichever way the answer
    // arrives (a control request or synthetic input).
    #[cfg(not(target_arch = "wasm32"))]
    if app.automation_input
        && let Some(authorize) = app.services.automation_command.as_ref()
        && let Some((command, params)) = crate::control::dialogs::hosted_command(app, id)
    {
        authorize(&command, &params).map_err(|error| error.to_string())?;
    }
    // Synthetic input answering Save on the unsaved-changes prompt is judged as `file.save`, as a control answer is.
    #[cfg(not(target_arch = "wasm32"))]
    if app.automation_input && crate::control::dialogs::is_save_answer(app, id) {
        crate::discard_ui::authorize_save(app, false).map_err(|error| error.to_string())?;
    }
    if !app.framework.dialogs.confirm_by_id(ctx, id) {
        if app.framework.dialogs.held_state(id) != Some(HeldOk::Waiting) {
            take_results(app, ctx);
            return Err(format!("dialog {} cannot be confirmed now", id.value()));
        }
        // The family that holds the OK answers it among the results.
        take_results(app, ctx);
        match app.framework.dialogs.held_state(id) {
            Some(HeldOk::Accepted) => {
                app.framework.dialogs.confirm_by_id(ctx, id);
            }
            Some(HeldOk::Refused(reason)) => return Err(reason.as_str().to_owned()),
            _ => {}
        }
    }
    take_results(app, ctx);
    Ok(())
}

/// Cancels dialog `id`, as Cancel or Escape would, and runs what a cancel leaves to do.
pub fn cancel(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) -> Result<(), String> {
    // A prompt answers Escape with its escape button, as an answer its family takes; the host's own cancel is a result
    // that reaches no family (it stands for a replaced prompt).
    let mut gpu_fallback = false;
    let escape = app.framework.dialogs.get_dyn_mut(id).and_then(|dialog| dialog.downcast_mut::<StandardPrompt>()).and_then(|prompt| {
        gpu_fallback = crate::gpu_status::is_fallback_prompt(prompt);
        let choice = prompt.escape_choice()?;
        prompt.set_choice(choice);
        Some(())
    });
    if escape.is_some() && app.framework.dialogs.confirm_by_id(ctx, id) {
        take_results(app, ctx);
        return Ok(());
    }
    if !app.framework.dialogs.cancel_by_id(ctx, id) {
        return Err(format!("no dialog {}", id.value()));
    }
    if gpu_fallback {
        app.ui.gpu_fallback_notice = None;
    }
    take_results(app, ctx);
    Ok(())
}

/// Cancels every open parameter dialog whose family reports one of the `closed` documents from the dialog's captured
/// value: a dialog about a document does not outlive it.
pub(crate) fn cancel_for_closed(app: &mut PhotocraftApp, ctx: &egui::Context, closed: &[DocId]) {
    let doomed: Vec<DialogId> = app
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter_map(|open| {
            let key = open.key?;
            let document = params::PARAM_FAMILIES.iter().find(|family| (family.owns)(&key))?.document?;
            let doc = document(app.framework.captured.get(&key)?)?;
            closed.contains(&doc).then_some(open.id)
        })
        .collect();
    if doomed.is_empty() {
        return;
    }
    for id in doomed {
        app.framework.dialogs.cancel_by_id(ctx, id);
    }
    take_results(app, ctx);
}

/// Open the parameter dialog of `command`: the guide layout, Stroke, Equalize (when it asks), New Group, Color Range,
/// Slice options and Divide, the adjustment editor for `image.adjustments.*`, the schema dialog for filters, otherwise a
/// bare command form. The error is an opener's refusal text.
pub fn open_command_dialog(app: &mut PhotocraftApp, command: &str, label: &str) -> Result<DialogId, String> {
    if command == crate::import_data_set_dialog::COMMAND {
        return crate::import_data_set_dialog::open(app);
    }
    if command == crate::file_info_ui::COMMAND {
        return crate::file_info_ui::open(app);
    }
    if command == "view.newGuideLayout" {
        return guide_layout_ui::open(app).ok_or_else(|| "no document".to_string());
    }
    if command == stroke_ui::COMMAND {
        return Ok(stroke_ui::open(app));
    }
    if command == equalize_ui::COMMAND && equalize_ui::asks(app) {
        return Ok(equalize_ui::open(app));
    }
    if new_group_ui::fronts(command) {
        return Ok(new_group_ui::open(app, command));
    }
    if command == color_range_ui::COMMAND {
        return color_range_ui::open(app);
    }
    if command == "slice.set" {
        return crate::slice_ui::open_options(app);
    }
    if command == "slice.divide" {
        return crate::slice_ui::open_divide(app);
    }
    if adjust_dialog::has_dialog(command) {
        return adjust_dialog::open(app, command);
    }
    if filter_dialog::has_dialog(command) {
        return filter_dialog::open(app, command);
    }
    Ok(params::open_bare(app, command, label))
}

/// Preference entries the engine reads itself, by key: the engine has no settings store, so they cannot move.
/// Contact Sheet II keeps its folder and font there (#13695); every Color fill keeps the Fill dialog's colour (#17471).
/// Layer Comps to Files left its JPEG quality there in earlier versions (#13954). The entry is no longer read, and it stays:
/// moved, it would replace what the dialog itself remembers.
/// Conditional Mode Change keeps only the last converting dialog run here (#13680).
/// Data Sets as Files keeps only completed exports here (#13765).
/// Make Selection keeps its last Feather Radius and Anti-aliased here for its dialog, the Paths panel's load button and
/// scripts (#29272).
const ENGINE_READ: &[&str] = &[
    "ui.layersPanelOptions",
    "file.print",
    "file.export.saveForWebLegacy",
    contact_sheet_ui::COMMAND,
    conditional_mode_change_dialog::COMMAND,
    photocraft_engine::fill_cmds::REMEMBERED_COLOR,
    crate::view_cmds::dialogs::LAYER_COMPS_TO_FILES,
    crate::view_cmds::dialogs::DATA_SETS,
    photocraft_engine::vector_cmds::MAKE_SELECTION,
];

/// Preference entries a panel saves and restores itself, by key: the Brushes panel's view (#23603).
const PANEL_VIEWS: &[&str] = &[crate::brush_panel::brushes::VIEW_PREF];

/// Preference entries a dialog reads back itself from `Preferences.dialogs`, by key: the Auto Color Correction Options
/// saved defaults (#25743). Moved, they would land in a memory scope nothing reads.
const DIALOG_DEFAULTS: &[&str] = &[auto_color_options::DEFAULTS];

/// Preference entries the engine reads that a workspace also remembers in the framework's store: they stay, and are
/// copied there only while it holds none. An empty recorded Content-Aware Fill step plays with the engine's copy (#14254).
const ENGINE_READ_SHARED: &[&str] = &[photocraft_engine::atn_cmds::CAF_WORKSPACE_PREFS];

/// Where the remembered value of the preference entry `key` goes: `None` keeps it in `Preferences.dialogs`, else the
/// scope it moves to. Order: keep, then route, then the generic `photocraft.<key>`.
fn memory_destination(key: &str) -> Option<String> {
    if ENGINE_READ.contains(&key) || PANEL_VIEWS.contains(&key) || DIALOG_DEFAULTS.contains(&key) || WARNING_DIALOG_KEYS.contains(&key) {
        return None;
    }
    // The keys the app passes to a workspace or dialog (`select.refineEdge.workspace`, `edit.contentAwareFill.workspace`,
    // `filter.liquify`, `view.newGuide`, `file.export.exportAs`, `file.jpegOptions`) follow the generic naming, so only a
    // key a library crate names differently routes.
    let routed = match key {
        "filter.cameraRaw.scope" => Some("craft_imaging.raw_develop.scope".to_owned()),
        _ => key
            .strip_prefix("image.adjustments.")
            .map(|kind| format!("photocraft.adjust.last.{kind}"))
            .or_else(|| key.strip_prefix("shape.create.").map(|kind| format!("craft_draw.shape.create.{kind}"))),
    };
    Some(routed.unwrap_or_else(|| params::memory_scope(key)))
}

/// `value` without its nulls: a missing key reads as the dialog's default, and TOML has no null.
pub(crate) fn without_nulls(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(map.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, without_nulls(v))).collect()),
        Value::Array(items) => Value::Array(items.into_iter().filter(|v| !v.is_null()).map(without_nulls).collect()),
        other => other,
    }
}

/// Fill and Stroke remembered their blend mode as a `mode_key` string ("colorBurn"); the dialogs keep the layers panel's key.
fn convert_blend_mode(key: &str, value: &mut Value) {
    if !matches!(key, "edit.fill" | "edit.stroke") {
        return;
    }
    let Some(mode) = value.get_mut("mode") else { return };
    if let Some(blend) = mode.as_str().and_then(crate::panels::layers_tree::blend_of) {
        *mode = Value::String(blend.key().to_string());
    }
}

/// Moves the dialogs' last-used values out of `Preferences.dialogs` into the remembered section of `host`, once, before
/// the first frame. Entries the engine reads, the panels' own views, the defaults a dialog reads back itself and the don't-show-again entries stay; a second run finds nothing to move
/// because every moved entry left `Preferences.dialogs`. An entry that has no table form stays too, and a shared entry
/// ([`ENGINE_READ_SHARED`]) never replaces what the framework already remembers; a profile without one gets it from
/// what the framework remembers ([`carry_forward_shared`]).
pub(crate) fn move_memories(prefs: &mut Preferences, host: &Host) {
    // Preserve answers saved by versions that used a dialog memory.
    if let Some(answer) = prefs.dialogs.remove("layer.layerMask.doubleClick") {
        prefs.tools.layer_mask_double_click_answered |= answer["skip"].as_bool() == Some(true);
    }
    let keys: Vec<String> = prefs.dialogs.keys().cloned().collect();
    for key in keys {
        let Some(scope) = memory_destination(&key) else { continue };
        let Some(old) = prefs.dialogs.get(&key) else { continue };
        let mut value = without_nulls(old.clone());
        convert_blend_mode(&key, &mut value);
        if key == photocraft_engine::atn_cmds::CAF_WORKSPACE_PREFS {
            crate::caf_ui::recorded_to_workspace(&mut value);
        }
        let Ok(table) = toml::Table::try_from(&value) else { continue };
        let remembered = Remembered::<toml::Table>::new(scope);
        if ENGINE_READ_SHARED.contains(&key.as_str()) {
            // An empty entry holds no settings yet (see `carry_forward_shared`).
            if !table.is_empty() && remembered.recall(host).is_none() {
                remembered.store(host, &table);
            }
            continue;
        }
        remembered.store(host, &table);
        prefs.dialogs.remove(&key);
    }
    carry_forward_shared(prefs, host);
}

/// Gives a profile without the engine's copy of a shared entry one, once (#14254). An earlier version moved the
/// Content-Aware Fill settings into the workspace's own memory and kept no copy, so that memory is carried forward:
/// it is all such a profile has, although it also holds settings the workspace closed with and never filled. With no
/// memory the copy starts empty. From then on only a fill that ran sets the copy, so settings closed without a fill
/// are never carried forward.
fn carry_forward_shared(prefs: &mut Preferences, host: &Host) {
    for key in ENGINE_READ_SHARED {
        if prefs.dialogs.contains_key(*key) {
            continue;
        }
        let Some(scope) = memory_destination(key) else { continue };
        let memory = Remembered::<toml::Table>::new(scope).recall(host).and_then(|table| serde_json::to_value(table).ok());
        prefs.dialogs.insert((*key).into(), memory.map_or_else(|| serde_json::json!({}), crate::caf_ui::recorded_from_workspace));
    }
}

#[cfg(test)]
mod add_noise_distribution_tests;
mod add_noise_slider_scale_tests;
pub mod adjust_dialog;
pub mod adjust_editors;
pub mod adjust_preview;
pub mod alerts;
#[cfg(test)]
mod arbitrary_ruler_prefill_tests;
pub mod assign_profile_layers_alert;
#[cfg(test)]
mod assign_profile_layers_alert_tests;
#[cfg(test)]
mod auto_align_dialog_tests;
pub(crate) mod auto_align_ui;
pub(crate) mod auto_blend_ui;
pub(crate) mod auto_color_options;
pub(crate) mod bitmap_dialog;
pub(crate) mod bitmap_to_gray_dialog;
pub mod blend_options;
pub mod blur_pins;
pub mod brush_preset_dialog;
#[cfg(test)]
mod brush_preset_dialog_defaults_tests;
#[cfg(test)]
mod brush_preset_dialog_tip_name_tests;
pub mod caf_ui;
#[cfg(test)]
mod calculations_layout_tests;
#[cfg(test)]
mod calculations_mask_group_tests;
#[cfg(test)]
mod calculations_preview_tests;
pub(crate) mod create_layer_warning;
#[cfg(test)]
mod extrude_radio_buttons_tests;
#[cfg(test)]
mod fibers_scripted_run_tests;
#[cfg(test)]
mod filter_range_alert_tests;
#[cfg(test)]
mod hsb_hsl_dialog_tests;
#[cfg(test)]
mod lens_flare_remembered_tests;
#[cfg(test)]
mod new_brush_include_color_row_tests;
#[cfg(test)]
mod new_brush_include_pattern_tests;
#[cfg(test)]
mod new_brush_remember_tests;
#[cfg(test)]
mod new_brush_tip_thumbnail_tests;
#[cfg(test)]
mod proof_setup_device_list_tests;
#[cfg(test)]
mod shear_scripted_values_tests;

#[cfg(test)]
mod calculations_source2_group_tests;
pub(crate) mod calculations_ui;
pub(super) mod camera_raw_detail_ui;
pub(super) mod camera_raw_gpu;
pub(super) mod camera_raw_scope_ui;
pub mod camera_raw_ui;
pub(crate) mod canvas_input;
pub mod channel_options_ui;
#[cfg(test)]
mod color_decontaminate_reset_tests;
#[cfg(test)]
mod color_lookup_dialog_tests;
#[cfg(test)]
mod color_lookup_no_remember_tests;
#[cfg(test)]
mod color_lookup_order_ui_tests;
#[cfg(test)]
mod color_lookup_smart_edit_tests;
pub(crate) mod color_picker_preview;
pub mod color_picker_ui;
pub mod color_range_ui;
pub(crate) mod color_settings_dialog;
#[cfg(test)]
mod color_settings_policy_greying_tests;
#[cfg(test)]
mod color_table_menu_labels_tests;
pub mod color_table_ui;
pub(crate) mod conditional_mode_change_dialog;
pub(crate) mod contact_sheet_ui;
pub(crate) mod content_credentials_prompt;
pub mod convert_layers_prompt;
pub(crate) mod convert_profile_smart_alert;
#[cfg(test)]
mod convert_profile_smart_alert_tests;
pub(crate) mod convert_tool_presets_dialog;
#[cfg(test)]
mod convert_tool_presets_dialog_tests;
pub mod count_group_name_ui;
pub mod credits;
#[cfg(test)]
mod custom_filter_range_alert_tests;

#[cfg(test)]
mod custom_smart_filter_edit_tests;
pub mod dds_options_ui;
mod define_brush_dialog;
#[cfg(test)]
mod define_brush_name_dialog_tests;
mod define_name;
mod define_pattern_dialog;
#[cfg(test)]
mod define_pattern_dialog_tests;
#[cfg(test)]
mod define_pattern_empty_name_tests;
#[cfg(test)]
mod deinterlace_dialog_layout_tests;
pub(crate) mod delete_brush_group_alert;
pub mod delete_group_alert;
pub(crate) mod delete_layer_comp_prompt;
pub mod delete_layer_prompt;
pub(crate) mod delete_text_styles_prompt;
#[cfg(test)]
mod diffuse_mode_tests;
#[cfg(test)]
mod diffuse_position_tests;
#[cfg(test)]
mod diffuse_preview_remembered_tests;
#[cfg(test)]
mod discard_close_inactive_tests;
pub mod discard_ui;
pub mod disk_change_prompt;
pub mod distort_ui;
#[cfg(test)]
mod droplet_ok_validation_tests;
pub mod duplicate_image_ui;
#[cfg(test)]
mod duplicate_layer_layout_tests;
#[cfg(test)]
mod duplicate_layer_other_document_name_tests;
#[cfg(test)]
mod duplicate_layer_same_document_artboard_tests;
pub mod duplicate_layer_ui;
pub mod equalize_ui;
pub mod export_dialog;
pub(crate) mod fade_modes;
pub(crate) mod fade_opacity;
#[cfg(test)]
mod feather_selection_warning_tests;
pub mod file_forms;
pub mod file_ui;
pub mod fill_script_ui;
pub mod fill_ui;
pub mod filter_dialog;
pub(super) mod filter_preview_ui;
#[cfg(not(target_arch = "wasm32"))]
pub(super) mod filter_preview_worker;
#[cfg(test)]
mod filter_reset_tests;
pub(crate) mod find_replace_ui;
#[cfg(test)]
mod flame_color_default_tests;
#[cfg(test)]
mod flame_path_length_tests;
#[cfg(test)]
mod flame_quality_default_tests;
#[cfg(test)]
mod flame_type_order_tests;
pub(crate) mod format_prompts;
pub(crate) mod full_screen_notice;
pub mod gallery_ui;
#[cfg(test)]
mod gaussian_blur_fraction_tests;
pub(crate) mod grayscale_mode_prompt;
#[cfg(test)]
mod grayscale_mode_prompt_tests;
pub(crate) mod guide_edit;
pub mod guide_layout_ui;
pub mod hdr_manual_ev;
pub mod hdr_sources_dialog;
pub(crate) mod history_copy;
pub mod history_options_ui;
pub(crate) mod image_processor_ui;
#[cfg(test)]
mod image_size_resolution_unit_tests;
#[cfg(test)]
mod indexed_color_lists_tests;
#[cfg(test)]
mod indexed_color_matte_picker_tests;
pub mod jpeg_options_ui;
#[cfg(test)]
mod layer_delete_menu_confirm_tests;
pub mod layer_from_background_ui;
pub mod layer_picker;
pub mod layer_style;
pub(crate) mod legacy_new_dialog;
#[cfg(test)]
mod legacy_new_dialog_tests;
pub(crate) mod lens_batch_sources;
pub(crate) mod lens_batch_ui;
#[cfg(test)]
mod levels_preview_alt_p_tests;
pub mod liquify_ui;
pub mod live_shape_prompt;
pub(crate) mod manage_missing_fonts;
pub(crate) mod manage_plugins;
pub mod mask_trash_prompt;
pub(crate) mod match_color_amounts;
#[cfg(test)]
mod match_color_range_alert_tests;
pub(crate) mod match_font_ui;
#[cfg(test)]
mod merge_channels_order_tests;
pub mod merge_channels_ui;
pub(crate) mod mode_change_vibrance;
pub(crate) mod move_background_prompt;
#[cfg(test)]
mod new_brush_empty_name_tests;
#[cfg(test)]
mod new_brush_name_counter_tests;
#[cfg(test)]
mod new_brush_name_spaces_tests;
#[cfg(test)]
mod new_brush_sampled_name_tests;
pub mod new_doc_ui;
#[cfg(test)]
mod new_document_resolution_units_tests;
pub mod new_group_ui;
pub mod new_guide_ui;
pub mod new_layer_ui;
#[cfg(test)]
mod number_field_letter_filter_tests;
#[cfg(test)]
mod open_profile_modified_tests;
pub mod open_prompt;
pub mod palette;
pub mod paragraph_text_size;
pub mod paste_vector_ui;
#[cfg(test)]
mod paths_export_default_tests;
#[cfg(test)]
mod paths_export_document_bounds_tests;
pub(crate) mod pattern_fill_ui;
#[cfg(test)]
mod picture_frame_swatches_tests;
pub mod preset_group_prompt;
#[cfg(test)]
mod proof_setup_absolute_tests;
#[cfg(test)]
mod proof_setup_ok_tests;
pub mod rasterize_prompt;
pub(crate) mod raw_options_ui;
#[cfg(test)]
mod rename_layers_tests;
pub(crate) mod rename_layers_ui;
#[cfg(test)]
mod replace_color_layout_tests;
pub(crate) mod replace_color_preview;
pub(crate) mod replace_layer_mask_prompt;
pub(crate) mod replace_vector_mask_prompt;
#[cfg(test)]
mod rotate_canvas_layout_tests;
pub(crate) mod rotate_canvas_ui;
pub mod save_all;
pub(crate) mod save_as_icc_ui;
#[path = "save_formats_customize.rs"]
pub(crate) mod save_formats_customize;
#[cfg(test)]
mod scale_effects_layout_tests;

#[cfg(test)]
mod auto_align_no_match_tests;
pub mod filter_layer_dialog;
#[cfg(test)]
mod mezzotint_focus_tests;
#[cfg(test)]
mod mezzotint_type_list_tests;
pub mod pdf_options_ui;
pub mod screen_picker;
#[cfg(test)]
mod select_mask_targeted_mask_tests;
pub mod select_mask_ui;
pub(crate) mod shadows_highlights_dialog;
pub mod shape_dialog;
pub(crate) mod shape_fill_ui;
pub(crate) mod shared_picture;
pub(super) mod sizing;
pub mod smart_filter_dialog;
pub mod snapshot_dialog;
pub(crate) mod solid_fill_ui;
pub mod stack_dialog;
pub mod stroke_ui;
pub mod svg_open_ui;
pub(crate) mod system_color_picker;
pub mod targa_options_ui;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod text_field_right_click_menu_tests;
pub mod tiff_options_ui;
pub(crate) mod type_styles_clash_prompt;
#[cfg(test)]
mod vector_mask_trash_skip_tests;
pub(crate) mod video_transform_prompt;
pub mod vp_ui;
pub(crate) mod warp_grid_prompt;
pub(crate) mod warp_text_faux_bold_prompt;
#[cfg(test)]
mod warp_text_field_format_tests;
pub mod wide_angle_ui;
#[cfg(test)]
mod workspace_undo_keys_tests;

/// Confirm and cancel a dialog from a test, on the app's own context.
#[cfg(test)]
pub(crate) mod testing {
    use craft::ui::dialog::DialogId;

    use crate::PhotocraftApp;

    /// Answers dialog `id` with OK and takes the results.
    pub(crate) fn confirm(app: &mut PhotocraftApp, id: DialogId) -> Result<(), String> {
        let ctx = app.ctx().clone();
        super::confirm(app, &ctx, id)
    }

    /// Cancels dialog `id` and takes the results.
    pub(crate) fn cancel(app: &mut PhotocraftApp, id: DialogId) -> Result<(), String> {
        let ctx = app.ctx().clone();
        super::cancel(app, &ctx, id)
    }

    /// Runs one pass of the dialog host, as a frame does. A hosted parameter form loads its remembered values and
    /// defaults when it first shows, so its fields read empty until a pass has run.
    pub(crate) fn show(app: &mut PhotocraftApp) {
        let ctx = app.ctx().clone();
        crate::testing::run_ui(&ctx, Default::default(), |ui| super::run(app, ui));
    }
}

pub(crate) mod convert_layers_filters_prompt;
#[cfg(test)]
mod convert_layers_filters_prompt_tests;
mod convert_profile_adjustment_alert;
#[cfg(test)]
mod convert_profile_adjustment_alert_tests;
pub(crate) mod convert_smart_filters_info;
#[cfg(test)]
mod convert_smart_filters_info_tests;
pub(crate) mod flatten_hidden_alert;
#[cfg(test)]
mod flatten_hidden_alert_tests;
pub(crate) mod merge_spot_prompt;
#[cfg(test)]
mod mezzotint_last_type_tests;
#[cfg(test)]
mod offset_range_tests;
#[cfg(test)]
mod purge_confirmation_tests;
pub(crate) mod purge_prompt;
pub(crate) mod restore_all_frames_prompt;
#[cfg(test)]
mod wind_scripted_values_tests;
