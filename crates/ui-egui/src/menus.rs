//! Menu model generated from the engine command registry plus UI-level commands.

use std::sync::Arc;

use craft::keymap::CommandRef;
use craft::menu::{Gate, ModalRules, PendingRule};
use craft::ui::contract::MemoProps;
use craft::ui::runtime::commands::{CommandGate, CommandSet as _, EditCommands};
use craft::ui::runtime::derived::derived;
use serde_json::{Value, json};

use crate::PhotocraftApp;

mod bar;
#[cfg(test)]
mod create_layer_warning_tests;
pub mod enable_rules;
pub(crate) mod facts;
#[cfg(test)]
mod fade_label_tests;
#[cfg(test)]
mod image_assets_location_tests;
#[cfg(test)]
mod image_menu_type_edit_tests;
pub(crate) mod invoke;
mod items;
#[cfg(test)]
mod last_filter_name_tests;
pub mod native_menu;
pub mod parity;
#[cfg(test)]
mod plugin_manage_tests;
pub mod plugin_ui;
#[cfg(test)]
mod revert_unchanged_file_tests;
#[cfg(test)]
mod show_all_effects_tests;
mod state;
#[cfg(test)]
mod type_anti_alias_locked_alert_tests;
#[cfg(test)]
mod type_convert_editing_greyed_tests;
#[cfg(test)]
mod type_menu_convert_slot_tests;
pub mod view_cmds;
pub mod workspace_ui;

pub(crate) use bar::help_entries;
pub use bar::menu_bar;
pub use invoke::invoke;
pub(crate) use invoke::{
    dialog_reply, draft_before_save, drop_unchanged_frame_size, frame_convert_row, held_by_mode, invoke_typed, invoke_unguarded, keep_frame_opened_size,
    panel_alias, paste_clipboard_text_into_type_edit, seed_frame_size,
};
pub use items::{MenuModel, base_rows, is_live, menu_rows, model, row};
pub(crate) use items::{SHOW_ALL_ITEM, ShowAll, holdings, menu_tint, show_all_path};
#[cfg(test)]
pub(crate) use items::{fresh_bar, model_id};
#[cfg(test)]
use state::translated_menu_label;
pub(crate) use state::{
    can_run, image_menu_greyed_by_type_edit, is_enabled_after_transform, is_enabled_outside_the_menu, missing_file_refusal, nothing_to_save, own_file_moved_on,
    revert_changes_nothing,
};
pub use state::{fade_label, is_enabled, last_filter_label};
pub(crate) use state::{remember_type_convert, retain_transform_modes, reveal_label, targeted_custom_shape_path};

/// What may run from the menus now: the gate (a dialog, the shortcut recorder) and the per-command
/// rules (a full-window workspace, a pending crop, waiting Remove strokes). Both bars, the runtime's command gate and
/// [`allows`] read this one function.
pub(crate) fn menu_gate(app: &PhotocraftApp) -> (Gate, ModalRules) {
    let inputs = MenuGateInputs::of(app);
    (inputs.gate, inputs.rules())
}

/// The modal state shared by the command gate and the browser's Search shortcut.
#[derive(MemoProps)]
struct MenuGateInputs {
    gate: Gate,
    workspace: bool,
    pending_crop: bool,
    remove_strokes: bool,
    perspective_document: Option<usize>,
}

impl MenuGateInputs {
    fn of(app: &PhotocraftApp) -> Self {
        Self {
            gate: Gate::default().modal(app.dialog_open() || crate::prefs_ui::shortcuts_open(app)).recording_shortcut(crate::prefs_ui::recording(app)),
            workspace: app.smart_svg.modal_open() || crate::distort_ui::modal_workspace(app).is_some(),
            pending_crop: crate::crop_ui::pending(app),
            remove_strokes: crate::retouch_ui::bar::strokes_wait(app),
            perspective_document: crate::perspective_crop_ui::menu_document(app),
        }
    }

    fn rules(&self) -> ModalRules {
        let pending = self.pending_crop;
        let strokes = self.remove_strokes;
        let perspective = self.perspective_document;
        let rule = (pending || strokes || perspective.is_some()).then(|| {
            Arc::new(move |c: &CommandRef| {
                (!pending || crate::crop_ui::available_while_pending(&c.id))
                    && (!strokes || crate::retouch_ui::wait::available(&c.id))
                    && perspective.is_none_or(|active| crate::perspective_crop_ui::menu_available(&c.id, active))
            }) as PendingRule
        });
        // The active document's Window entry stays available during Perspective Crop.
        let revision = u64::from(self.workspace) | u64::from(pending) << 1 | u64::from(strokes) << 2 | perspective.map_or(0, |active| (active as u64 + 1) << 3);
        ModalRules::default()
            .in_dialogs(crate::shortcuts::NAV_COMMANDS.iter().copied().chain(["updates.status"]))
            .workspace(self.workspace)
            .pending(rule)
            .with_revision(revision)
    }
}

pub(crate) fn search_allowed(app: &PhotocraftApp) -> bool {
    let inputs = MenuGateInputs::of(app);
    *derived(app.ctx(), egui::Id::unique("photocraft-search-allowed"), &inputs, || {
        // Search is an app command. The screen-mode aliases and framework refusals in `gated` do not apply.
        inputs.gate.allows_under(&inputs.rules(), &CommandRef::new(crate::shortcuts::SEARCH_COMMAND))
    })
}

/// The runtime's gate over commands. Only PhotoCraft's catalogue commands are gated here: framework
/// command sets and dialog-scoped commands pass, and the runtime's own modal rule decides them. The shell's
/// screen-mode commands are judged as their View › Screen Mode rows, and the rows' own rules
/// ([`refused`]) apply to them: their keys and menu items are one command. The framework's edit commands
/// carry PhotoCraft's ids (`edit.cut`), so while a dialog is open they pass too: the runtime gives them to the
/// focused text field, whose own selection and clipboard enable them, or refuses them (#18268).
pub(crate) fn command_gate(app: &PhotocraftApp) -> CommandGate {
    if app.splash.is_some() {
        let ctx = app.ctx();
        if app.splash_shortcuts_blocked(ctx, ctx.input(|i| i.time)) {
            return CommandGate::new((), |_, _| false);
        }
    }
    let (gate, rules) = menu_gate(app);
    // The refusals follow the rows' rules, so they are derived from the facts the menu model is built from.
    let refused = derived(app.ctx(), egui::Id::unique("photocraft-refused-commands"), &facts::MenuFacts::of(app), || refused(app));
    // Under a dialog, Undo and Redo are the framework's edit commands that a dialog or workspace with a history of its
    // own declares (`take_step`); the runtime's declared rule delivers them to it, or refuses them when none declares
    // them, so they never reach the document's history (#18553). Edit › Undo in the menus still reads `allows`.
    let dialog_steps = app.dialog_open() && !crate::prefs_ui::recording(app);
    let perspective = crate::perspective_crop_ui::menu_document(app).is_some();
    let dialog = app.dialog_open();
    CommandGate::new(GateProps { gate, rules, refused, dialog_steps, perspective, dialog }, |props, command| {
        (props.dialog_steps && is_dialog_step(command))
            || (props.dialog && !is_dialog_step(command) && EditCommands::ALL.iter().any(|edit| edit.id() == command.id.as_str()))
            || gated(&props.gate, &props.rules, &props.refused, props.perspective, command)
    })
}

/// What the runtime's gate reads: the runtime asks it again only when these change.
#[derive(MemoProps)]
struct GateProps {
    gate: Gate,
    rules: ModalRules,
    refused: Arc<Vec<CommandRef>>,
    dialog_steps: bool,
    perspective: bool,
    /// A dialog is open: the framework's edit commands are the focused text field's or refused by the runtime.
    dialog: bool,
}

/// Whether `command` is the framework's Undo or Redo, which a dialog's own history takes.
fn is_dialog_step(command: &CommandRef) -> bool {
    command.params.is_null() && [EditCommands::Undo, EditCommands::Redo].iter().any(|step| command.id == step.id())
}

/// [`command_gate`]'s test for one command, for callers that hold no gate.
pub(crate) fn allows(app: &PhotocraftApp, command: &CommandRef) -> bool {
    // A pending crop, or waiting Remove strokes, grey the catalogue rows that have no command yet too (#17622): the
    // gate passes ids nothing runs, so their rules are asked here (#1918).
    let held = |id: &str| crate::crop_ui::blocks(app, id) || crate::retouch_ui::wait::blocks(app, id);
    if !is_live(&command.id) && held(&command.id) && crate::menu_catalog::CATALOG.iter().any(|entry| entry.3 == command.id) {
        return false;
    }
    let (gate, rules) = menu_gate(app);
    let perspective = crate::perspective_crop_ui::menu_document(app).is_some();
    gated(&gate, &rules, &refused(app), perspective, command)
}

fn gated(gate: &Gate, rules: &ModalRules, refused: &[CommandRef], perspective: bool, command: &CommandRef) -> bool {
    if refused.contains(command) {
        return false;
    }
    if command.id == "updates.status" {
        return !gate.recording_shortcut;
    }
    let row = crate::shortcut_dispatch::screen_mode_row(command).map(CommandRef::new);
    let command = row.as_ref().unwrap_or(command);
    // Open Recent's entries and Clear action are assembled outside the registered commands.
    let recent = perspective && (command.id == "file.clearRecent" || command.id.starts_with("file.openRecent."));
    !(is_live(&command.id) || recent) || gate.allows_under(rules, command)
}

pub(crate) use state::{
    clipboard_kinds, clipboard_purged, clipboard_text_may_be_newer, forget_clipboard_kinds, forget_clipboard_kinds_after_copy, note_clipboard_exported,
    note_clipboard_purged, os_clipboard_may_be_newer, type_edit_paste_enabled, zoom_in_at_maximum, zoom_out_at_minimum,
};

/// The framework commands PhotoCraft's state turns off now: the shell's screen modes its View › Screen Mode rows
/// grey (no full screen without a document, #9349; none while type is edited), and the canvas colour keys of the
/// held Hand while type is edited, the document canvas's Zoom Out at its minimum and Zoom In at its maximum, and New
/// Style of the styles panels without a document to add it to.
fn refused(app: &PhotocraftApp) -> Vec<CommandRef> {
    let screen_modes = crate::shortcut_dispatch::RUNTIME_COMMANDS
        .iter()
        .filter(|(id, _)| crate::shortcut_dispatch::is_screen_mode(id) && crate::view_cmds::is_enabled(app, id) == Some(false))
        .map(|(_, bridged)| bridged.command());
    let colors = crate::canvas_tool_menu::CanvasColorCommands::ALL.into_iter().filter(|_| app.ui.text_edit.is_some()).map(CommandRef::from);
    // Full-window workspaces have their own canvas and zoom range.
    let on_document = crate::distort_ui::modal_workspace(app).is_none();
    let zoom_out = (on_document && zoom_out_at_minimum(app)).then(|| CommandRef::from(craft::ui::canvas::ViewCommands::ZoomOut));
    let zoom_in = (on_document && zoom_in_at_maximum(app)).then(|| CommandRef::from(craft::ui::canvas::ViewCommands::ZoomIn));
    let new_style = app.session.active().is_none().then(|| CommandRef::from(craft::text::ui::style_panel::TextStyleCommand::New));
    screen_modes.chain(colors).chain(zoom_out).chain(zoom_in).chain(new_style).collect()
}

/// Top-level menus in Photoshop order.
pub const TOP_MENUS: [&str; 11] = ["File", "Edit", "Image", "Layer", "Type", "Select", "Filter", "View", "Plugins", "Window", "Help"];

/// UI-level commands (handled by the shell rather than the engine): id, label, menu, shortcut.
/// The table is the engine's ([`photocraft_engine::shell_commands::SHELL_COMMANDS`]), so the
/// commands and their keys exist without this UI (headless shortcut sets, lists, conflicts).
pub const UI_COMMANDS: &[(&str, &str, &[&str], Option<&str>)] = photocraft_engine::shell_commands::SHELL_COMMANDS;

/// Window › <document>: the open documents, listed at the end of the Window menu as in Photoshop.
/// The id ends in the document's index, which is its tab's position.
pub(crate) const DOCUMENT_ITEM: &str = "window.document.";

#[cfg(test)]
mod tests;

#[cfg(test)]
mod appearance_menu_trials;

#[cfg(test)]
mod open_recent_position_tests;

#[cfg(test)]
mod file_menu_package_block_tests;

#[cfg(test)]
mod dynamic_text_menu_tests;

#[cfg(test)]
mod layer_mask_block_order_tests;

#[cfg(test)]
mod rasterize_layers_label_tests;

#[cfg(test)]
mod altered_video_label_tests;

#[cfg(test)]
mod equalize_label_tests;

#[cfg(test)]
mod language_options_text_entries_tests;

#[cfg(test)]
mod rasterize_all_layers_enabled_tests;

#[cfg(test)]
mod rasterize_menu_missing_rows_tests;
#[cfg(test)]
mod rasterize_menu_rows_tests;

#[cfg(test)]
mod layer_style_check_marks_tests;

#[cfg(test)]
mod quick_mask_check_tests;

#[cfg(test)]
mod menu_colors_greyed_rows_tests;

#[cfg(test)]
mod export_submenu_separator_tests;

#[cfg(test)]
mod smart_objects_separator_tests;

#[cfg(test)]
mod view_show_extras_dash_tests;

#[cfg(test)]
mod type_opentype_mixed_mark_tests;

#[cfg(test)]
mod view_show_guides_dash_tests;

#[cfg(test)]
mod arrange_menu_order_tests;

#[cfg(test)]
mod view_show_guides_master_tests;

#[cfg(test)]
#[cfg(test)]
mod view_show_mesh_edit_pins_tests;

#[cfg(test)]
mod type_point_overflow_prompt_tests;

#[cfg(test)]
mod video_frames_limit_prompt_tests;

#[cfg(test)]
mod type_work_path_ends_edit_tests;

#[cfg(test)]
mod arrange_menu_icons_tests;

#[cfg(test)]
mod distribute_menu_icons_tests;

#[cfg(test)]
mod workspace_menu_entries_tests;

#[cfg(test)]
mod combine_shapes_menu_entries_tests;

#[cfg(test)]
mod bar_cursor_tests;

#[cfg(test)]
mod press_drag_release_tests;

#[cfg(test)]
mod bar_mnemonic_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod zoom_out_at_minimum_tests;

#[cfg(test)]
mod rasterize_shape_multi_selection_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod view_zoom_in_maximum_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod proof_keys_in_dialog_tests;

#[cfg(test)]
mod transform_presets_background_alert_tests;
#[cfg(test)]
mod wia_no_device_tests;

#[cfg(test)]
mod workspace_saved_order_tests;

#[cfg(test)]
mod workspace_alternate_shortcuts_tests;

#[cfg(test)]
mod open_recent_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tracks_dedupes_caps_and_lists() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.push_recent("/tmp/a.png");
        app.push_recent("/tmp/b.psd");
        app.push_recent("/tmp/a.png"); // de-dupe → moves to front
        assert_eq!(*app.ui.recent_files, vec!["/tmp/a.png".to_string(), "/tmp/b.psd".to_string()]);
        for i in 0..15 {
            app.push_recent(&format!("/tmp/f{i}.png"));
        }
        assert_eq!(app.ui.recent_files.len(), 17, "all kept below the default cap of 20");
        for i in 15..30 {
            app.push_recent(&format!("/tmp/f{i}.png"));
        }
        assert_eq!(app.ui.recent_files.len(), 20, "capped at Recent File List Contains (20)");
        assert_eq!(app.session.prefs().file_handling.recent_files, *app.ui.recent_files, "stored in the preferences");

        // Menu lists them under File › Open Recent, with basenames, plus Clear Recent Files.
        *app.ui.recent_files = vec!["/tmp/a.png".into(), "/dir/b.psd".into()];
        let rows = menu_rows(&app);
        let labels: Vec<&str> = rows.iter().filter(|r| r.command.id.starts_with("file.openRecent.")).map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["0 a.png", "1 b.psd"]);
        assert!(rows.iter().any(|r| r.command.id == "file.clearRecent" && r.path == ["File", "Open Recent"]));

        let keymap = crate::prefs_ui::shortcuts::draft_keymap(&app);
        assert!(!keymap.catalog().iter().any(|def| def.command.id.starts_with("file.openRecent.")));
        assert!(keymap.catalog().iter().any(|def| def.command.id == "file.open"));
        // The rows the live menus are made from keep the slots.
        assert!(crate::menus::base_rows(&app).iter().any(|r| r.command.id == "file.openRecent.0"));

        // Clear Recent Files empties the list.
        let ctx = app.ctx().clone();
        invoke(&mut app, &ctx, "file.clearRecent", json!({})).unwrap();
        assert!(app.ui.recent_files.is_empty());
        assert!(app.session.prefs().file_handling.recent_files.is_empty(), "cleared in the preferences too");
        assert!(!menu_rows(&app).iter().any(|r| r.command.id.starts_with("file.openRecent.")));
        // A bad recent index errors gracefully (no panic).
        assert!(invoke(&mut app, &ctx, "file.openRecent.5", json!({})).is_err());

        // Remove one entry (the Home screen's ×, #2691): the others keep their order.
        for p in ["/tmp/c.tif", "/tmp/b.psd", "/tmp/a.png"] {
            app.push_recent(p);
        }
        invoke(&mut app, &ctx, "file.removeRecent", json!({"path": "/tmp/b.psd"})).unwrap();
        assert_eq!(*app.ui.recent_files, vec!["/tmp/a.png".to_string(), "/tmp/c.tif".to_string()]);
        assert_eq!(app.session.prefs().file_handling.recent_files, *app.ui.recent_files, "removed in the preferences too");
        invoke(&mut app, &ctx, "file.removeRecent", json!({"path": "/tmp/not-listed.png"})).unwrap();
        assert_eq!(app.ui.recent_files.len(), 2, "a path that isn't listed changes nothing");
        assert!(invoke(&mut app, &ctx, "file.removeRecent", json!({})).is_err(), "needs a path");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn opening_a_file_records_it_as_recent() {
        use photocraft_color::{ColorMode, SampleType};
        use photocraft_geom::Size;
        let services = crate::Services {
            import: Some(Box::new(|_n: &str, _b: &[u8], _opts: &photocraft_io::ImportOptions| {
                Ok((photocraft_doc::Document::new("t", Size::new(4, 4), ColorMode::Rgb, SampleType::U8), Vec::new()))
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        let path = std::env::temp_dir().join("photocraft_recent_test.pcraft");
        std::fs::write(&path, b"x").unwrap();
        let p = path.to_string_lossy().to_string();
        let ctx = app.ctx().clone();
        invoke(&mut app, &ctx, "file.open", json!({ "path": p })).unwrap();
        assert_eq!(app.ui.recent_files.first().map(String::as_str), Some(p.as_str()));
        // Re-open via the recent entry once closed (an open file shows its tab instead, #6598).
        app.session.close(0);
        invoke(&mut app, &ctx, "file.openRecent.0", json!({})).unwrap();
        assert_eq!(app.session.documents().len(), 1);
        assert_eq!(app.session.active().and_then(|d| d.path.as_deref()), Some(p.as_str()));
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod quick_export_label_tests {
    use super::*;

    #[test]
    fn file_quick_export_menu_reflects_selected_format_without_renaming_layer_export() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let de = crate::i18n::fixture_lang("de", "@id\tfile.export.quickExportAsPng\tSchnellexport als PNG\n");
        for (value, expected) in [("png", "PNG"), ("jpg", "JPG"), ("gif", "GIF"), ("webp", "WebP"), ("exr", "EXR")] {
            app.run("prefs.set", json!({"values": {"export.quickExportFormat": value}})).unwrap();
            let rows = menu_rows(&app);
            let quick: Vec<_> = rows.iter().filter(|r| r.command.id == "file.export.quickExportAsPng").collect();
            assert_eq!(quick.len(), 1, "the catalogue and UI command must not create duplicate items");
            let shown_format = if cfg!(target_arch = "wasm32") { "PNG" } else { expected };
            let ellipsis = if cfg!(target_arch = "wasm32") { "" } else { "…" };
            assert_eq!(quick[0].label, format!("Quick Export as {shown_format}{ellipsis}"));
            let localized = translated_menu_label(de, &quick[0].command.id, &quick[0].label);
            assert_eq!(localized, format!("Schnellexport als {shown_format}{ellipsis}"));
            let layer = row(&rows, "layer.quickExportAsPng").unwrap();
            assert_eq!(layer.label, "Quick Export as PNG", "layer export always creates PNG");
        }
    }

    /// CodeRabbit on #15076: the web's Quick Export never writes a palette PNG (it exports through the Export
    /// As path with PNG settings), so its label stays PNG with Smaller File on; desktop names the format.
    /// (The browser flag is passed in, as this is not a wasm build.)
    #[test]
    fn the_web_label_stays_png_and_desktop_names_the_format() {
        use photocraft_engine::prefs::QuickExportFormat as F;
        let name = items::quick_export_format_name;
        for (format, smaller) in [(F::Png, true), (F::Png, false), (F::Jpg, true), (F::Jpg, false)] {
            assert_eq!(name(true, format, smaller), "PNG", "{format:?} {smaller}");
        }
        assert_eq!(name(false, F::Png, true), "PNG-8");
        assert_eq!(name(false, F::Jpg, true), "JPG", "Smaller File is a PNG option");
        assert_eq!([name(false, F::Gif, false), name(false, F::Webp, false), name(false, F::Exr, false)], ["GIF", "WebP", "EXR"]);
    }
}

#[cfg(test)]
mod reveal_label_tests {
    use super::*;

    #[test]
    fn smart_objects_reveal_item_names_the_platform_file_manager() {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let id = "layer.smartObjects.revealInFinder";
        let rows = menu_rows(&app);
        let reveal: Vec<_> = rows.iter().filter(|r| r.command.id == id).collect();
        assert_eq!(reveal.len(), 1);
        assert_eq!(reveal[0].path, ["Layer", "Smart Objects"]);
        assert_eq!(reveal[0].label, reveal_label());
        let catalog = crate::shortcut_dispatch::command_rows(&app);
        assert!(catalog.iter().any(|d| d.command.id == id && d.label == reveal_label()), "the shortcut list shows the menu label");
        // The menu catalogue (and docs/parity-checklist.md) keeps Photoshop's macOS name.
        assert!(crate::menu_catalog::CATALOG.iter().any(|(_, label, _, i)| *i == id && *label == "Reveal in Finder"));
    }
}

#[cfg(test)]
mod window_documents_tests {
    use super::*;
    use serde_json::json;

    fn app(docs: usize) -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        for _ in 0..docs {
            app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        }
        app.sync_views();
        app
    }

    /// The rows after Window's last own item: a separator and the documents.
    fn listed(app: &PhotocraftApp) -> Vec<(String, String, bool)> {
        let rows = menu_rows(app);
        let window: Vec<_> = rows.iter().filter(|r| r.path == ["Window"]).collect();
        let at = window.iter().position(|r| r.command.id.starts_with(DOCUMENT_ITEM)).unwrap_or(window.len());
        if at > 0 && at < window.len() {
            assert_eq!(window[at - 1].label, "---", "a separator comes before the documents");
        }
        window[at..].iter().map(|r| (r.command.id.clone(), r.label.clone(), matches!(r.kind, craft::menu::ItemKind::Check(true)))).collect()
    }

    /// #2991: Window ends with the open documents, the front one checked, as in
    /// Photoshop; choosing one brings it to the front, through `invoke` and through the control
    /// channel's `ui.menu.invoke`.
    #[test]
    fn window_menu_lists_documents_and_switches() {
        for docs in [0usize, 3] {
            let mut app = app(docs);
            let ctx = app.ctx().clone();
            let names: Vec<String> = app.session.documents().iter().map(|d| d.doc.name.clone()).collect();
            let front = docs.checked_sub(1);
            let want: Vec<_> = (0..docs).map(|i| (format!("window.document.{i}"), format!("{} {}", i + 1, names[i]), Some(i) == front)).collect();
            assert_eq!(listed(&app), want, "{docs} documents");
            if docs < 2 {
                continue;
            }
            // It stays last in Window, after the panels.
            let rows = menu_rows(&app);
            let last = rows.iter().rposition(|r| r.path.first().map(String::as_str) == Some("Window")).unwrap();
            assert_eq!(rows[last].command.id, format!("window.document.{}", docs - 1));

            assert_eq!(invoke(&mut app, &ctx, "window.document.0", json!({})).unwrap(), json!({"document": 0}));
            assert_eq!(app.session.active_index(), Some(0));
            assert!(listed(&app)[0].2);
            invoke(&mut app, &ctx, &format!("window.document.{}", docs - 1), json!({})).unwrap();
            let (req, _rx) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": "window.document.0"}));
            let crate::control::Reply::Done(r) = crate::control::handle(&mut app, &ctx, &req) else { panic!("expected an immediate reply") };
            assert_eq!(r["ok"], true, "{r}");
            assert_eq!(app.session.active_index(), Some(0), "the control channel chooses like a click");

            // A stale or malformed id (a document closed since the menu was built) is an error.
            for id in ["window.document.3", "window.document.", "window.document.x", "window.document.-1"] {
                assert!(is_enabled(&app, id), "{id}: rows are always enabled");
                assert!(invoke(&mut app, &ctx, id, json!({})).is_err(), "{id}");
            }
            assert_eq!(app.session.active_index(), Some(0));
        }

        // A rename shows the new name, never a translation of it.
        if crate::i18n::needs_catalogs() {
            let mut app = app(1);
            let ctx = app.ctx().clone();
            app.session.saved_to("/tmp/Layers".into());
            let de = crate::i18n::Lang::from_code("de").unwrap();
            let _lang = crate::i18n::language_scope(de);
            let shown = model(&mut app, &ctx);
            assert_eq!(row(shown.rows(), "window.document.0").map(|r| r.label.as_str()), Some("1 Layers"));
        }
    }
}

#[cfg(test)]
mod window_document_numbers_tests;

#[cfg(test)]
mod perspective_crop_menu_states_tests;

#[cfg(test)]
mod view_snap_per_document_tests;

#[cfg(test)]
mod view_show_per_document_tests;

#[cfg(test)]
mod new_video_layer_error_tests;

#[cfg(test)]
mod file_menu_close_save_block_tests;

#[cfg(test)]
mod new_video_layer_panel_tests;

#[cfg(test)]
pub(crate) mod restore_all_frames_confirm_tests;
