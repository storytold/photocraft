use super::dialogs::params_for;
use super::*;
use crate::menus::{invoke as menu, is_live, menu_rows, row};
use craft::automation::actions::{Action, ActionStep};
use craft::automation::ui::actions::ActionSelection;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog, ParamKind};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use photocraft_engine::actions_cmds::ActionsExt;

#[path = "print_size_whole_ppi_tests.rs"]
mod print_size_whole_ppi_tests;

fn app_with(n: usize) -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for i in 0..n {
        app.run("file.new", json!({"width": 100 + i as u32 * 10, "height": 80})).unwrap();
    }
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

fn checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    row(&menu_rows(app), id).and_then(|r| r.kind.checked())
}

/// The dialog a command's reply names.
fn opened(app: &PhotocraftApp, reply: &Value) -> DialogId {
    let want = reply["dialog"].as_str().expect("the reply names a dialog");
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the named dialog is open")
}

/// Runs a menu command that opens a form and returns the form's dialog, after the frame that shows it: a hosted
/// form loads its remembered values and defaults when it first shows.
fn open_form(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) -> DialogId {
    let reply = menu(app, ctx, id, json!({})).unwrap();
    let dialog = opened(app, &reply);
    frame(app, ctx);
    dialog
}

/// The most recently opened dialog.
fn last_dialog(app: &PhotocraftApp) -> DialogId {
    app.framework.dialogs.open_dialogs().last().expect("a dialog is open").id
}

/// The values the open dialog `id` lists (a hosted form or the guide layout dialog).
fn fields(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).expect("an open dialog that lists its fields")
}

/// Sets a form value as the user editing that row would.
fn set(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, key: &str, value: Value) {
    app.framework.dialogs.set_json_field(ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

fn confirm(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) -> Result<(), String> {
    crate::dialogs::confirm(app, ctx, id)
}

fn cancel(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) {
    crate::dialogs::cancel(app, ctx, id).unwrap();
}

/// The option ids of choice row `key` of command `command`'s form.
fn choice_ids(app: &mut PhotocraftApp, command: &str, key: &str) -> Vec<String> {
    let (params, _) = params_for(app, command).expect("the command has a form");
    match &params.iter().find(|p| p.key == key).unwrap_or_else(|| panic!("no row {key}")).kind {
        ParamKind::Choice { options, .. } => options.iter().map(|(id, _)| id.clone()).collect(),
        other => panic!("{key} is not a choice: {other:?}"),
    }
}

fn label_of(app: &mut PhotocraftApp, command: &str, key: &str) -> String {
    let (params, _) = params_for(app, command).expect("the command has a form");
    params.iter().find(|p| p.key == key).unwrap_or_else(|| panic!("no row {key}")).label.as_str().to_owned()
}

fn assert_mode(app: &PhotocraftApp, mode: &str) {
    assert_eq!(checked(app, &format!("view.screenMode.{mode}")), Some(true), "{mode}");
}

/// The names of the files directly in `dir`, sorted.
fn names_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// One frame of the app on `ctx`.
fn frame(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let mut frame = eframe::Frame::_new_kittest();
        app.logic_frame(ui.ctx(), &mut frame);
        app.ui_frame(ui, &mut frame);
    });
    // No renderer takes the frame's texture uploads.
    output.textures_delta.clear();
}

/// Fires a view command on the canvas and runs the frame that drains it. The canvas takes the command once a frame
/// has shown it, so one runs first.
fn fire(app: &mut PhotocraftApp, ctx: &egui::Context, command: craft::ui::canvas::ViewCommands) {
    frame(app, ctx);
    assert!(craft::ui::runtime::commands::fire(ctx, command, craft::ui::runtime::commands::FireSource::Menu), "the canvas takes {command:?}");
    frame(app, ctx);
}

/// Runs a View › Screen Mode command as its menu item does, with the frames around it: the window's shell takes the
/// command once a frame has shown the shell, and applies it in that pass.
fn screen_mode(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) {
    frame(app, ctx);
    let reply = menu(app, ctx, id, json!({})).unwrap();
    if let Some(dialog) = reply.get("dialog") {
        assert_eq!(id, "view.screenMode.fullScreen");
        let dialog = opened(app, &json!({"dialog": dialog}));
        crate::dialogs::confirm(app, ctx, dialog).unwrap();
    }
    frame(app, ctx);
}

/// The interactive form defaults to Folder; old automation sources remain accepted explicitly.
#[test]
fn image_processor_source_defaults_to_folder_and_preserves_legacy_current() {
    for n in [0, 2] {
        let (mut app, ctx) = app_with(n);
        let id = open_form(&mut app, &ctx, "file.scripts.imageProcessor");
        assert_eq!(fields(&app, id)["source"], json!("folder"));
        assert_eq!(fields(&app, id)["input"], json!(""));
        set(&mut app, &ctx, id, "source", json!("current"));
        assert_eq!(fields(&app, id)["source"], json!("current"));
        assert!(app.framework.dialogs.set_json_field(&ctx, id, "source", json!("unsupported")).is_err());
        assert_eq!(fields(&app, id)["source"], json!("current"));
    }
}

/// #1209: the browser picker supplies bytes even when the engine cannot read native paths.
#[test]
fn place_embedded_enablement_does_not_require_native_doc() {
    for has_doc in [true, false] {
        for has_picker in [true, false] {
            let (mut app, _) = app_with(usize::from(has_doc));
            if has_picker {
                app.services.files = Some(std::sync::Arc::new(craft::host::ScriptedFiles::new()));
            }
            for native_filesystem in [false, true] {
                let native_doc = native_filesystem && has_doc;
                assert_eq!(
                    is_enabled_with_engine(&app, "file.placeEmbedded", || native_doc),
                    Some(has_doc && has_picker),
                    "Place Embedded: doc={has_doc}, picker={has_picker}, native_doc={native_doc}"
                );
                assert_eq!(
                    is_enabled_with_engine(&app, "file.placeLinked", || native_doc),
                    Some(native_doc),
                    "Place Linked must retain the engine's native_doc guard"
                );
            }
        }
    }
}

/// Menu ids that open a form: the hosted form's key is the command, a refusal says why, and nothing edits the
/// document before OK.
#[test]
fn command_dialogs_open_and_refuse() {
    type Setup = fn(&mut PhotocraftApp);
    let nothing: Setup = |_| {};
    let type_layer: Setup = |app| {
        app.run("type.create", json!({"x": 5, "y": 40, "text": "Warp", "size": 20})).unwrap();
    };
    let data_sets: Setup = |app| {
        app.run("image.variables.dataSets", json!({"dataSets": [{"name": "Set 1", "values": []}]})).unwrap();
    };
    let sets_open = if cfg!(target_arch = "wasm32") { Err("unavailable on the web") } else { Ok(()) };
    let cases: [(&str, Setup, Result<(), &str>); 9] = [
        ("file.automate.fitImage", nothing, Ok(())),
        ("file.fileInfo", nothing, Ok(())),
        ("layer.videoLayers.interpretFootage", nothing, Ok(())),
        ("image.applyImage", nothing, Ok(())),
        ("image.calculations", nothing, Ok(())),
        ("view.newGuideLayout", nothing, Ok(())),
        ("type.warpText", type_layer, Ok(())),
        ("file.automate.batch", nothing, Err("record an action")),
        ("file.export.dataSetsAsFiles", data_sets, sets_open),
    ];
    for (id, setup, want) in cases {
        let (mut app, ctx) = app_with(2);
        setup(&mut app);
        let revision = app.session.active().unwrap().revision;
        let reply = menu(&mut app, &ctx, id, json!({}));
        match want {
            Ok(()) => {
                let dialog = opened(&app, &reply.unwrap_or_else(|e| panic!("{id}: {e}")));
                assert_eq!(app.session.active().unwrap().revision, revision, "{id} edited before confirmation");
                if super::dialogs::is_form(id) {
                    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog).is_some(), "{id} opens a hosted parameter form");
                }
            }
            Err(text) => assert!(reply.unwrap_err().contains(text), "{id}"),
        }
    }
    // OK runs the command with the form's values.
    let (mut app, ctx) = app_with(2);
    let id = open_form(&mut app, &ctx, "file.automate.fitImage");
    assert_eq!(fields(&app, id)["width"], 110);
    set(&mut app, &ctx, id, "width", json!(55));
    set(&mut app, &ctx, id, "height", json!(1000));
    confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.size.width, 55);
    let id = open_form(&mut app, &ctx, "file.fileInfo");
    set(&mut app, &ctx, id, "title", json!("Wheat Field"));
    confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.run("file.fileInfo", json!({})).unwrap()["title"], "Wheat Field");
    // Close Others keeps the active document's view (the documents are dirty; the unsaved-changes prompt is covered in discard_ui).
    app.ui.views[1].zoom = 4.0;
    crate::menus::invoke_unguarded(&mut app, &ctx, "file.closeOthers", json!({})).unwrap();
    assert_eq!(app.ui.views.len(), 1);
    assert_eq!(app.ui.views[0].zoom, 4.0);
    crate::menus::invoke_unguarded(&mut app, &ctx, "file.closeAll", json!({})).unwrap();
    assert!(app.ui.views.is_empty() && app.session.documents().is_empty());
}

/// Fit Image's dialog bounds apply before the command, where a zero side would mean unconstrained.
#[test]
fn fit_image_validates_dialog_bounds_before_one_undoable_resize() {
    let (mut app, ctx) = app_with(1);
    let id = open_form(&mut app, &ctx, "file.automate.fitImage");
    let opening = fields(&app, id);
    let original = app.session.active().unwrap();
    let (size, steps, revision) = (original.doc.size, original.history.past_len(), original.revision);

    for key in ["width", "height"] {
        for value in [json!(0), json!(300_001), json!("abc")] {
            assert!(app.framework.dialogs.set_json_field(&ctx, id, key, value.clone()).is_err(), "{key} accepted {value}");
            assert_eq!(fields(&app, id), opening);
        }
    }

    set(&mut app, &ctx, id, "width", json!(1));
    set(&mut app, &ctx, id, "height", json!(300_000));
    let accepted = fields(&app, id);
    assert_eq!(accepted["width"].as_f64(), Some(1.0));
    assert_eq!(accepted["height"].as_f64(), Some(300_000.0));
    set(&mut app, &ctx, id, "width", json!(80));
    set(&mut app, &ctx, id, "height", json!(40));
    let staged = app.session.active().unwrap();
    assert_eq!((staged.doc.size, staged.history.past_len(), staged.revision), (size, steps, revision));

    confirm(&mut app, &ctx, id).unwrap();
    let resized = app.session.active().unwrap();
    assert_eq!((resized.doc.size.width, resized.doc.size.height), (50, 40));
    assert_eq!(resized.history.past_len(), steps + 1);
    assert_eq!(resized.history.undo_label(), Some("Image Size"));

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.size, size);
}

#[test]
fn data_sets_as_files_enablement_respects_target_platform() {
    let (app, _) = app_with(1);
    let enabled = is_enabled_with_engine(&app, "file.export.dataSetsAsFiles", || true);
    assert_eq!(enabled, Some(!cfg!(target_arch = "wasm32")));
}

#[test]
fn show_snap_extras_and_screen_modes_are_state() {
    let (mut app, ctx) = app_with(1);
    for id in [
        "view.show.layerEdges",
        "view.show.pixelGrid",
        "view.snapTo.layers",
        "view.extras",
        "view.screenMode.fullScreen",
        "view.flipHorizontal",
        "window.arrange.fourUp",
        "type.fontPreviewSize.huge",
        "type.languageOptions.eastAsianFeatures",
    ] {
        assert!(is_live(id), "{id}");
    }
    assert_eq!(checked(&app, "view.show.layerEdges"), Some(false));
    menu(&mut app, &ctx, "view.show.layerEdges", json!({})).unwrap();
    assert_eq!(checked(&app, "view.show.layerEdges"), Some(true));
    // Hiding Extras hides the edges; showing any item turns Extras back on. Slices starts
    // off, so the toggle shows rather than hides (Mesh now starts on, #18535).
    menu(&mut app, &ctx, "view.extras", json!({})).unwrap();
    assert!(!app.ui.view.extras && !app.ui.view.shows(app.ui.view.show.layer_edges));
    menu(&mut app, &ctx, "view.show.slices", json!({})).unwrap();
    assert!(app.ui.view.extras);
    // F cycles the screen modes.
    for want in ["fullScreenWithMenuBar", "fullScreen", "standard"] {
        screen_mode(&mut app, &ctx, "view.screenMode.cycle");
        assert_mode(&app, want);
    }
}

#[test]
fn zoom_presets_and_fit_layers() {
    use craft::ui::canvas::ViewCommands;
    let (mut app, ctx) = app_with(1);
    fire(&mut app, &ctx, ViewCommands::TwoHundredPercent);
    assert_eq!(app.ui.views[0].zoom, 2.0);
    app.run("image.imageSize", json!({"resolution": 144, "resample": "none"})).unwrap();
    fire(&mut app, &ctx, ViewCommands::PrintSize);
    assert_eq!(app.ui.views[0].zoom, 0.5);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 20, "width": 10, "height": 10})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    fire(&mut app, &ctx, ViewCommands::FitLayers);
    // The content is centred in the part of the canvas the scroll bars leave: the canvas's centre shows a point right
    // of and below the content's centre (15, 25) by the same amount.
    let [dx, dy] = [app.ui.views[0].center[0] - 15.0, app.ui.views[0].center[1] - 25.0];
    assert!(dx > 0.0 && (dx - dy).abs() < 1e-3, "centred clear of the scroll bars: {:?}", app.ui.views[0].center);
    assert!(app.ui.views[0].zoom > 10.0);
}

/// Print Size divides the document's ppi into the Screen Resolution preference
/// (Units & Rulers), not into a constant 72 ppi.
#[test]
fn print_size_uses_the_screen_resolution_preference() {
    let (mut app, ctx) = app_with(1);
    app.run("image.imageSize", json!({"resolution": 1, "resample": "none"})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.screenResolution", "value": 96.0})).unwrap();
    fire(&mut app, &ctx, craft::ui::canvas::ViewCommands::PrintSize);
    assert_eq!(app.ui.views[0].zoom, 96.0, "96 ppi screen / 1 ppi document = 9600 %");
}

/// Window › Arrange works in the document area (the canvas panel's), not the app's whole content.
#[test]
fn the_arrange_space_is_the_document_area() {
    let (mut app, ctx) = app_with(2);
    let area = egui::Rect::from_min_size(egui::pos2(210.0, 64.0), egui::vec2(500.0, 400.0));
    assert_ne!(area, ctx.content_rect());
    app.last_canvas_rect = area;
    let space = super::arrange::space(&app);
    assert_eq!(space.area, area);
    assert_eq!(space.size, area.size() * 0.5);
}

#[test]
fn arrange_layouts_floating_windows_and_matching() {
    let (mut app, ctx) = app_with(3);
    menu(&mut app, &ctx, "window.arrange.threeUpStacked", json!({})).unwrap();
    assert_eq!(checked(&app, "window.arrange.threeUpStacked"), Some(true));
    menu(&mut app, &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
    assert_eq!(app.ui.document_windows.floating.len(), 3);
    app.ui.views[2].zoom = 3.0;
    app.ui.views[2].center = [1.0, 2.0];
    menu(&mut app, &ctx, "window.arrange.matchAll", json!({})).unwrap();
    for (view, width) in app.ui.views.iter().zip([100.0, 110.0, 120.0]) {
        assert_eq!(view.zoom, 3.0);
        assert_eq!(view.center, [width / 120.0, 2.0]);
    }
    menu(&mut app, &ctx, "window.arrange.consolidateAllToTabs", json!({})).unwrap();
    assert!(app.ui.document_windows.floating.is_empty());
    let active = app.session.active_index().unwrap();
    menu(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    // The second view is a tab beside the first (#16893), and Match All matches the view no tab shows now too.
    assert!(app.ui.document_windows.floating.is_empty());
    let first = crate::state::ViewKey::first(app.session.documents()[active].doc.id);
    assert_ne!(crate::canvas::document_windows::front_key(&app, active), Some(first), "the new view is in front");
    app.ui.views[active].zoom = 5.0;
    menu(&mut app, &ctx, "window.arrange.matchAll", json!({})).unwrap();
    assert_eq!(app.ui.extra_views.get(first).unwrap().zoom, 5.0);
}

/// Match Zoom clamps the matched zoom to each document's own range: a 10 x 10 document can't go
/// below the zoom at which its shorter side is 2 px, even when the source view is lower.
#[test]
fn match_zoom_clamps_to_each_documents_zoom_range() {
    let lowest = craft::behavior::canvas::ZoomScheme::PHOTOSHOP.min(craft::behavior::kurbo::Size::new(10.0, 10.0)) as f32;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 10, "height": 10})).unwrap();
    app.run("file.new", json!({"width": 2000, "height": 2000})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    assert_eq!(app.session.active_index(), Some(1));
    app.ui.views[1].zoom = 0.05;
    menu(&mut app, &ctx, "window.arrange.matchZoom", json!({})).unwrap();
    assert_eq!(app.ui.views[1].zoom, 0.05);
    assert_eq!(app.ui.views[0].zoom, lowest);
    // A window with its own view too, before its first frame (no `doc_size` yet).
    app.session.set_active(0);
    menu(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let first = crate::state::ViewKey::first(app.session.documents()[0].doc.id);
    app.session.set_active(1);
    app.ui.views[1].zoom = 0.05;
    menu(&mut app, &ctx, "window.arrange.matchZoom", json!({})).unwrap();
    assert_eq!(app.ui.extra_views.get(first).unwrap().zoom, lowest);
    assert_eq!(app.ui.views[0].zoom, lowest, "the second view too");
    assert_eq!(app.ui.views[1].zoom, 0.05);
}

#[test]
fn type_menu_checkmarks_follow_the_layer() {
    let (mut app, ctx) = app_with(1);
    assert!(!crate::menus::is_enabled(&app, "type.antiAlias.crisp"));
    app.run("type.create", json!({"x": 10, "y": 50, "text": "Type", "size": 24})).unwrap();
    menu(&mut app, &ctx, "type.antiAlias.crisp", json!({})).unwrap();
    assert_eq!(checked(&app, "type.antiAlias.crisp"), Some(true));
    assert_eq!(checked(&app, "type.antiAlias.smooth"), Some(false));
    menu(&mut app, &ctx, "type.openType.fractions", json!({})).unwrap();
    assert_eq!(checked(&app, "type.openType.fractions"), Some(true));
    assert_eq!(checked(&app, "type.openType.standardLigatures"), Some(true));
    // Justification Alternates stays greyed and unchecked, as measured in the reference, also
    // after a headless call turns `jalt` on (#18313).
    let jalt = "type.openType.justificationAlternates";
    let jalt_row = |app: &PhotocraftApp| row(&menu_rows(app), jalt).map(|r| (r.enabled, r.kind.checked()));
    assert_eq!(jalt_row(&app), Some((false, Some(false))));
    app.run(jalt, json!({})).unwrap();
    let on = crate::type_tool::target_text(&app).is_some_and(|t| photocraft_engine::type_extra_cmds::feature_on_at(t, 0, "jalt"));
    assert!(on, "the engine command still turns jalt on");
    assert_eq!(jalt_row(&app), Some((false, Some(false))));
    assert_eq!(checked(&app, "type.orientation.horizontal"), Some(true));
}

/// Type › OpenType follows the features the run's font has for the run's script and language (#18314). The test
/// face is the bundled JetBrains Mono under a family name of its own (an installed copy can't stand in for it): its
/// default Latin language system has Fractions, Ordinals and Set 1 but no Swash, and its Dutch one nothing a row sets.
#[test]
fn opentype_rows_follow_the_runs_language() {
    const FAMILY: &str = "OpenType Language Rows Mono";
    let (mut app, _ctx) = app_with(1);
    // The rows read the shared font engine; build it here (the font scan included) so they never find it busy.
    photocraft_text::shared().lock().unwrap().register_font_data_as(photocraft_text::fonts::JETBRAINS_MONO_REGULAR.to_vec(), FAMILY);
    let layer = app.run("type.create", json!({"x": 10, "y": 50, "text": "Breuk 1/2", "size": 24, "font": FAMILY})).unwrap()["layer"].as_u64().unwrap();
    let enabled = |app: &PhotocraftApp, id: &str| settled(|| crate::menus::is_enabled(app, id));
    let rows =
        ["type.openType.fractions", "type.openType.ordinals", "type.openType.swash", "type.openType.numerals.default", "type.openType.stylisticSets.set1"];
    // No language: the rows stay as they were, Swash included.
    for id in rows {
        assert!(enabled(&app, id), "{id} without a language");
    }
    // English has no entry of its own in the face: its default language system decides.
    app.run("type.setStyle", json!({"layer": layer, "language": "en"})).unwrap();
    for id in ["type.openType.fractions", "type.openType.ordinals", "type.openType.numerals.default", "type.openType.stylisticSets.set1"] {
        assert!(enabled(&app, id), "{id} in English");
    }
    assert!(!enabled(&app, "type.openType.swash"), "the face has no Swash for English");
    assert!(!enabled(&app, "type.openType.numerals.tabular"), "the face has no tabular figures for English");
    assert_eq!(opentype_submenu_enabled(&app), Some(true), "rows are left in English");
    // Dutch: nothing a row sets, so every row of the submenu is greyed, and with them the submenu.
    app.run("type.setStyle", json!({"layer": layer, "language": "nl"})).unwrap();
    let opentype: Vec<_> = settled(|| menu_rows(&app)).into_iter().filter(|r| r.command.id.starts_with("type.openType.") && r.label != "---").collect();
    assert!(opentype.len() >= rows.len(), "the submenu's rows are listed");
    for row in &opentype {
        assert!(!row.enabled, "{} in Dutch", row.command.id);
    }
    // The native menu reads only the submenu's own state, so the submenu itself must be greyed too.
    assert_eq!(opentype_submenu_enabled(&app), Some(false), "the OpenType submenu in Dutch");
    // Back to no language: today's rows again.
    app.run("type.setStyle", json!({"layer": layer, "language": null})).unwrap();
    assert!(enabled(&app, "type.openType.swash"));
    assert_eq!(opentype_submenu_enabled(&app), Some(true));
}

/// The held menu model follows the font engine: a run whose face is not registered yet leaves the rows to the
/// engine, and once the face is registered the model is built again with the face's language system, without any
/// other change to the document or the shell (#18314).
#[test]
fn the_held_menu_follows_fonts_registered_after_it_was_built() {
    const FAMILY: &str = "OpenType Late Registered Mono";
    let (mut app, ctx) = app_with(1);
    let _ = photocraft_text::shared();
    let layer = app.run("type.create", json!({"x": 10, "y": 50, "text": "Breuk 1/2", "size": 24})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.setStyle", json!({"layer": layer, "font": FAMILY, "language": "nl"})).unwrap();
    let held = |app: &mut PhotocraftApp| settled(|| submenu_enabled_in(&crate::menus::model(app, &ctx).bar));
    assert_eq!(held(&mut app), Some(true), "a face that is not registered leaves the rows to the engine");
    photocraft_text::shared().lock().unwrap().register_font_data_as(photocraft_text::fonts::JETBRAINS_MONO_REGULAR.to_vec(), FAMILY);
    assert_eq!(opentype_submenu_enabled(&app), Some(false), "a fresh build reads the face's Dutch entry");
    assert_eq!(held(&mut app), Some(false), "the held model is built again once the face is registered");
}

/// A control-channel menu click on a Type › OpenType row the menu greys for the run's language is refused and leaves
/// the text as it was, as a click on the greyed row does; the same row applies once the language offers its feature,
/// and `engine.execute` still runs the command directly (#18314).
#[test]
fn a_menu_click_over_the_control_channel_respects_the_language_greying() {
    const FAMILY: &str = "OpenType Control Click Mono";
    let (mut app, ctx) = app_with(1);
    photocraft_text::shared().lock().unwrap().register_font_data_as(photocraft_text::fonts::JETBRAINS_MONO_REGULAR.to_vec(), FAMILY);
    let layer = app.run("type.create", json!({"x": 10, "y": 50, "text": "Breuk 1/2", "size": 24, "font": FAMILY})).unwrap()["layer"].as_u64().unwrap();
    let call = |app: &mut PhotocraftApp, method: &str| fractions_click(app, &ctx, method, json!({}));
    app.run("type.setStyle", json!({"layer": layer, "language": "nl"})).unwrap();
    assert!(!settled(|| crate::menus::is_enabled(&app, "type.openType.fractions")), "the face has no Fractions for Dutch");
    let refused = call(&mut app, "ui.menu.invoke");
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(checked(&app, "type.openType.fractions"), Some(false), "the refused click leaves Fractions off");
    app.run("type.setStyle", json!({"layer": layer, "language": "en"})).unwrap();
    let applied = call(&mut app, "ui.menu.invoke");
    assert_ne!(applied["ok"], false, "{applied}");
    assert_eq!(checked(&app, "type.openType.fractions"), Some(true), "English offers Fractions");
    app.run("type.setStyle", json!({"layer": layer, "language": "nl"})).unwrap();
    let direct = call(&mut app, "engine.execute");
    assert_ne!(direct["ok"], false, "{direct}");
    assert_eq!(checked(&app, "type.openType.fractions"), Some(false), "engine.execute toggles Fractions back off");
}

#[test]
fn a_menu_click_that_names_its_layer_is_checked_against_that_layer_not_the_selection() {
    const FAMILY: &str = "OpenType Targeted Click Mono";
    let (mut app, ctx) = app_with(1);
    photocraft_text::shared().lock().unwrap().register_font_data_as(photocraft_text::fonts::JETBRAINS_MONO_REGULAR.to_vec(), FAMILY);
    let english = app.run("type.create", json!({"x": 10, "y": 50, "text": "Fraction 1/2", "size": 24, "font": FAMILY})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.setStyle", json!({"layer": english, "language": "en"})).unwrap();
    // The Dutch layer is created last, so it is the active one the menu describes.
    let dutch = app.run("type.create", json!({"x": 10, "y": 150, "text": "Breuk 1/2", "size": 24, "font": FAMILY})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.setStyle", json!({"layer": dutch, "language": "nl"})).unwrap();
    assert!(!settled(|| crate::menus::is_enabled(&app, "type.openType.fractions")), "the active Dutch run greys Fractions");
    let invoke = |app: &mut PhotocraftApp, id: &str, params: Value| {
        let (request, _response) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": id, "params": params}));
        let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("ui.menu.invoke replies immediately") };
        reply
    };
    let applied = invoke(&mut app, "type.openType.fractions", json!({"layer": english}));
    assert_ne!(applied["ok"], false, "a click that names the English layer is not refused for the Dutch selection: {applied}");
    let english_text = match &app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(english)).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => t.clone(),
        _ => panic!("a type layer"),
    };
    assert!(photocraft_engine::type_extra_cmds::feature_on_at(&english_text, 0, "frac"), "Fractions is on in the English layer");
    // A misspelled row is an unknown command, not a greyed one.
    let typo = invoke(&mut app, "type.openType.notARealRow", json!({}));
    assert_eq!(typo["ok"], false, "{typo}");
    assert_ne!(typo["errorCode"], "command_disabled", "{typo}");
}

/// A selection that mixes languages keeps a row that any of its runs has the feature for, since the command formats all
/// of them: two selected layers, one Dutch (the active one) and one English; and one layer with a Dutch run before an
/// English one (#18314).
#[test]
fn a_selection_that_mixes_languages_keeps_the_rows_any_run_offers() {
    const FAMILY: &str = "OpenType Mixed Languages Mono";
    let (mut app, ctx) = app_with(1);
    photocraft_text::shared().lock().unwrap().register_font_data_as(photocraft_text::fonts::JETBRAINS_MONO_REGULAR.to_vec(), FAMILY);
    let make = |app: &mut PhotocraftApp, y: u32, text: &str, language: &str| {
        let layer = app.run("type.create", json!({"x": 10, "y": y, "text": text, "size": 24, "font": FAMILY})).unwrap()["layer"].as_u64().unwrap();
        app.run("type.setStyle", json!({"layer": layer, "language": language})).unwrap();
        layer
    };
    let english = make(&mut app, 50, "Fraction 1/2", "en");
    let dutch = make(&mut app, 150, "Breuk 1/2", "nl");
    let enabled = |app: &PhotocraftApp| settled(|| crate::menus::is_enabled(app, "type.openType.fractions"));
    assert!(!enabled(&app), "the Dutch layer alone greys Fractions");
    // Both selected, the Dutch one active: the command formats both, and English has Fractions.
    app.run("layer.select", json!({"layer": english})).unwrap();
    app.run("layer.select", json!({"layer": dutch, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().active_layer, Some(photocraft_doc::LayerId(dutch)));
    assert!(enabled(&app), "a selected English layer keeps Fractions");
    assert_eq!(opentype_submenu_enabled(&app), Some(true));
    wait_for_free_font_engine();
    let (request, _response) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": "type.openType.fractions", "params": {}}));
    let crate::control::Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &request) else { panic!("ui.menu.invoke replies immediately") };
    assert_ne!(reply["ok"], false, "{reply}");
    let frac_in = |app: &PhotocraftApp, id: u64| match &app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => photocraft_engine::type_extra_cmds::feature_on_at(t, 0, "frac"),
        _ => panic!("a type layer"),
    };
    assert!(frac_in(&app, english), "the English layer got Fractions");
    // Only the Dutch layer selected again: greyed.
    app.run("layer.select", json!({"layer": dutch})).unwrap();
    assert!(!enabled(&app));
    // One layer in two languages: Dutch first, English after.
    let mixed = make(&mut app, 250, "Breuk Fraction", "nl");
    app.run("type.setStyle", json!({"layer": mixed, "range": [6, 14], "language": "en"})).unwrap();
    assert!(enabled(&app), "a layer that starts in Dutch and continues in English keeps Fractions");
}

/// A `null` `layer` names no layer, as the engine reads it: the click is bound to the selection and refused for a greyed
/// row, as one with no `layer` is (#18314).
#[test]
fn a_menu_click_with_a_null_layer_is_checked_against_the_selection() {
    const FAMILY: &str = "OpenType Null Layer Mono";
    let (mut app, ctx) = app_with(1);
    photocraft_text::shared().lock().unwrap().register_font_data_as(photocraft_text::fonts::JETBRAINS_MONO_REGULAR.to_vec(), FAMILY);
    let layer = app.run("type.create", json!({"x": 10, "y": 50, "text": "Breuk 1/2", "size": 24, "font": FAMILY})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.setStyle", json!({"layer": layer, "language": "nl"})).unwrap();
    assert!(!settled(|| crate::menus::is_enabled(&app, "type.openType.fractions")));
    for params in [json!({}), json!({"layer": null}), json!({"layers": null, "range": null})] {
        let reply = fractions_click(&mut app, &ctx, "ui.menu.invoke", params.clone());
        assert_eq!(reply["errorCode"], "command_disabled", "{params}: {reply}");
    }
    assert_eq!(checked(&app, "type.openType.fractions"), Some(false), "no refused click formatted the layer");
}

/// The rows never wait for the font engine: while a job holds it they are left to the engine, and the held menu is
/// built again once it is free (#18314).
#[test]
fn the_rows_do_not_wait_for_a_busy_font_engine() {
    const FAMILY: &str = "OpenType Busy Engine Mono";
    let (mut app, ctx) = app_with(1);
    photocraft_text::shared().lock().unwrap().register_font_data_as(photocraft_text::fonts::JETBRAINS_MONO_REGULAR.to_vec(), FAMILY);
    let layer = app.run("type.create", json!({"x": 10, "y": 50, "text": "Breuk 1/2", "size": 24, "font": FAMILY})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.setStyle", json!({"layer": layer, "language": "nl"})).unwrap();
    assert!(!settled(|| crate::menus::is_enabled(&app, "type.openType.fractions")), "Dutch greys Fractions");
    // Read with no deferral pending: one that another test left behind would already be in the key.
    let before = loop {
        wait_for_free_font_engine();
        let deferral = super::dispatch::opentype_deferral();
        let key = crate::menus::facts::key(&app);
        if deferral.is_multiple_of(2) && super::dispatch::opentype_deferral() == deferral {
            break key;
        }
    };
    let busy = photocraft_text::shared().lock().unwrap();
    // The same thread holds the engine: a blocking lock would never return here.
    assert!(crate::menus::is_enabled(&app, "type.openType.fractions"), "left to the engine while the font engine is busy");
    assert_ne!(crate::menus::facts::key(&app), before, "the menu is built again after a row was left to the engine");
    let pending = super::dispatch::opentype_deferral();
    for _ in 0..4 {
        crate::menus::model(&mut app, &ctx);
        assert_eq!(super::dispatch::opentype_deferral(), pending, "builds while the engine stays busy do not move the facts");
    }
    drop(busy);
    for _ in 0..5000 {
        wait_for_free_font_engine();
        if super::dispatch::opentype_deferral() != pending {
            break;
        }
    }
    assert_ne!(super::dispatch::opentype_deferral(), pending, "the menu is built again once the engine is free");
    assert!(!settled(|| crate::menus::is_enabled(&app, "type.openType.fractions")), "greyed again once the engine is free");
    assert_eq!(settled(|| submenu_enabled_in(&crate::menus::model(&mut app, &ctx).bar)), Some(false), "the held menu is built with the face's Dutch entry");
}

/// Whether the Type › OpenType submenu itself is enabled in the bar both menu renderers lay out.
fn opentype_submenu_enabled(app: &PhotocraftApp) -> Option<bool> {
    settled(|| submenu_enabled_in(&crate::menus::fresh_bar(app)))
}

/// Waits until the shared font engine is free. The OpenType rows never wait for it (they leave the row to the engine
/// while a job holds it), and other tests lay out type through it at the same time.
fn wait_for_free_font_engine() {
    for _ in 0..5000 {
        if photocraft_text::try_shared().is_some_and(|engine| engine.try_lock().is_ok()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Reads the rows again until no row was left to the engine for a busy font engine meanwhile.
fn settled<T>(mut read: impl FnMut() -> T) -> T {
    for _ in 0..5000 {
        wait_for_free_font_engine();
        let before = super::dispatch::opentype_deferred();
        let value = read();
        if super::dispatch::opentype_deferred() == before {
            return value;
        }
    }
    read()
}

/// Sends `method` for the Type › OpenType Fractions row with `params` over the control channel, again while a busy font
/// engine left the row to the engine meanwhile (such a click is not judged by the language; one that went through is
/// undone first).
fn fractions_click(app: &mut PhotocraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let send = |app: &mut PhotocraftApp, method: &str, params: &Value| {
        let (request, _response) = crate::control::ControlRequest::new(method, json!({"id": "type.openType.fractions", "params": params}));
        let crate::control::Reply::Done(reply) = crate::control::handle(app, ctx, &request) else { panic!("{method} replies immediately") };
        reply
    };
    for _ in 0..500 {
        wait_for_free_font_engine();
        let before = super::dispatch::opentype_deferred();
        let reply = send(app, method, &params);
        if super::dispatch::opentype_deferred() == before {
            return reply;
        }
        if reply["ok"] != false {
            send(app, "engine.execute", &json!({}));
        }
    }
    panic!("the font engine stayed busy");
}

/// Whether the Type › OpenType submenu is enabled in `bar`.
fn submenu_enabled_in(bar: &craft::menu::MenuBar) -> Option<bool> {
    bar.menus.iter().find(|menu| menu.title == "Type")?.children.iter().find_map(|node| match node {
        craft::menu::Node::Submenu { label, english, enabled, .. } if english.as_deref().unwrap_or(label) == "OpenType" => Some(*enabled),
        _ => None,
    })
}

#[test]
fn numerals_checkmark_follows_the_selection() {
    let (mut app, ctx) = app_with(1);
    let id = "type.openType.numerals.tabularLining";
    assert!(!crate::menus::is_enabled(&app, id));
    assert_eq!(checked(&app, id), None, "no type layer");
    app.run("type.create", json!({"x": 10, "y": 50, "text": "Type", "size": 24})).unwrap();
    assert!(crate::menus::is_enabled(&app, id));
    assert_eq!(checked(&app, "type.openType.numerals.default"), Some(true));
    assert_eq!(checked(&app, id), Some(false));
    menu(&mut app, &ctx, id, json!({})).unwrap();
    assert_eq!(checked(&app, id), Some(true));
    assert_eq!(checked(&app, "type.openType.numerals.default"), Some(false));
    assert_eq!(checked(&app, "type.openType.numerals.lining"), Some(false));
    menu(&mut app, &ctx, "type.openType.numerals.default", json!({})).unwrap();
    assert_eq!(checked(&app, "type.openType.numerals.default"), Some(true));
    assert_eq!(checked(&app, id), Some(false));
    assert_eq!(checked(&app, "type.openType.numerals.notAStyle"), None);
}

#[test]
fn stylistic_set_checkmark_follows_the_toggle() {
    let (mut app, ctx) = app_with(1);
    let id = "type.openType.stylisticSets.set4";
    assert!(!crate::menus::is_enabled(&app, id));
    assert_eq!(checked(&app, id), None, "no type layer");
    app.run("type.create", json!({"x": 10, "y": 50, "text": "Type", "size": 24})).unwrap();
    assert!(crate::menus::is_enabled(&app, id));
    assert_eq!(checked(&app, id), Some(false));
    menu(&mut app, &ctx, id, json!({})).unwrap();
    assert_eq!(checked(&app, id), Some(true));
    assert_eq!(checked(&app, "type.openType.stylisticSets.set5"), Some(false));
    menu(&mut app, &ctx, id, json!({})).unwrap();
    assert_eq!(checked(&app, id), Some(false));
    for bad in ["set0", "set21", "set04", "set", "set-1", "setx", "set100"] {
        // Not through `checked`, which only finds catalog items: these ids must reach the resolver.
        assert_eq!(super::dispatch::checked(&app, &format!("type.openType.stylisticSets.{bad}")), None, "{bad}");
    }
}

/// Actions of two sets: the Batch form lists both sets, starts on the selected action's set and that action, and
/// runs it.
#[test]
fn batch_menu_starts_on_the_selected_actions_set_and_runs_its_action() {
    let (mut app, ctx) = app_with(0);
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("source.png").to_string_lossy().into_owned();
    let output = dir.path().join("out");
    app.run("file.new", json!({"width": 2, "height": 1})).unwrap();
    app.run("file.saveACopy", json!({"path": input})).unwrap();
    for (set, name, step) in [("A", "Retouch", "image.adjustments.invert"), ("B", "Turn", "image.imageRotation.90cw")] {
        let mut action = Action::new(name, vec![ActionStep::new(step, json!({}))]);
        action.set = Some(set.into());
        app.session.actions_mut().list.push(action).unwrap();
    }
    app.ui.actions.panel.selected = Some(ActionSelection::Action(1));
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert_eq!(choice_ids(&mut app, "file.automate.batch", "set"), ["A", "B"]);
    let shown = fields(&app, id);
    assert_eq!((&shown["action"], &shown["set"]), (&json!("Turn"), &json!("B")));
    set(&mut app, &ctx, id, "input", json!(dir.path().to_string_lossy()));
    // The form opens on Destination None (#13659); this run wants its copy written into `output`.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(output.to_string_lossy()));
    confirm(&mut app, &ctx, id).unwrap();
    let saved = names_in(&output).into_iter().next().unwrap();
    let image = photocraft_io::import("out.png", &std::fs::read(output.join(saved)).unwrap()).unwrap().document;
    assert_eq!((image.size.width, image.size.height), (1, 2), "set B's action (a rotation) ran");
}

/// Choosing a different action changes the output; cancelled or deleted choices write nothing.
#[test]
fn batch_menu_runs_the_action_chosen_in_the_form() {
    let (mut app, ctx) = app_with(0);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("in");
    std::fs::create_dir(&source).unwrap();
    let output = dir.path().join("out");
    app.run("file.new", json!({"width": 2, "height": 1})).unwrap();
    app.run("file.saveACopy", json!({"path": source.join("source.png").to_string_lossy()})).unwrap();
    for (name, step) in [("Invert", "image.adjustments.invert"), ("RotateRGB", "image.imageRotation.90cw")] {
        app.session.actions_mut().list.push(Action::new(name, vec![ActionStep::new(step, json!({}))])).unwrap();
    }
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert!(!fields(&app, id).as_object().unwrap().contains_key("steps"));
    set(&mut app, &ctx, id, "input", json!(source.to_string_lossy()));
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(output.to_string_lossy()));
    set(&mut app, &ctx, id, "action", json!("RotateRGB"));
    assert_eq!(fields(&app, id)["action"], "RotateRGB");
    confirm(&mut app, &ctx, id).unwrap();
    let written = names_in(&output);
    assert_eq!(written.len(), 1);
    let image = photocraft_io::import("source.png", &std::fs::read(output.join(&written[0])).unwrap()).unwrap().document;
    assert_eq!((image.size.width, image.size.height), (1, 2));

    let cancelled = dir.path().join("cancelled");
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(cancelled.to_string_lossy()));
    cancel(&mut app, &ctx, id);
    assert!(!cancelled.exists());

    let id = open_form(&mut app, &ctx, "file.automate.batch");
    // The Source folder is a Choose… row now (#13668): a reopened form starts with no path, so this
    // run names its folder again rather than leaning on the first form's remembered one.
    set(&mut app, &ctx, id, "input", json!(source.to_string_lossy()));
    set(&mut app, &ctx, id, "action", json!("RotateRGB"));
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(cancelled.to_string_lossy()));
    let rotate = app.session.actions().list.actions().iter().position(|action| action.name == "RotateRGB").unwrap();
    app.session.actions_mut().list.delete_action(rotate).unwrap();
    // The run's refusal reaches the user through the status bar and a notice, as a failed filter's does.
    confirm(&mut app, &ctx, id).unwrap();
    assert!(app.ui.status_error && app.ui.status.contains("no action named"), "{}", app.ui.status);
    assert!(!cancelled.exists());
}

/// A fresh Batch form follows one unambiguous recorded PDF save until the user chooses a File Type.
#[test]
fn batch_form_infers_recorded_pdf_and_keeps_an_explicit_same_choice() {
    let services = crate::Services {
        export: Some(Box::new(|doc, path, settings| {
            photocraft_io::export(doc, path, &settings.io_options()).map(|result| (result.bytes, result.warnings)).map_err(|error| error.to_string())
        })),
        write: Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|error| error.to_string()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.sync_views();
    let ctx = app.ctx().clone();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("in");
    std::fs::create_dir(&source).unwrap();
    app.run("file.new", json!({"width": 8, "height": 6})).unwrap();
    app.run("channel.newSpot", json!({"name": "Underbase", "color": "#ffffff"})).unwrap();
    app.run("file.saveACopy", json!({"path": source.join("source.psd").to_string_lossy()})).unwrap();
    let manual_pdf = dir.path().join("manual.pdf");
    app.session
        .actions_mut()
        .list
        .push(Action::new("Export PDF", vec![ActionStep::new("file.saveAs", json!({"path": manual_pdf.to_string_lossy(), "pdfSpotPlates": false}))]))
        .unwrap();
    app.session.actions_mut().list.push(Action::new("Rotate", vec![ActionStep::new("image.imageRotation.90cw", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));

    let first_output = dir.path().join("pdf-output");
    // Shell Action playback dispatches a recorded Save As through the UI save path.
    let manual = app.run("actions.play", json!({"action": "Export PDF"})).unwrap();
    assert!(manual.get("failed").is_none(), "{manual}");
    let manual_bytes = std::fs::read(&manual_pdf).unwrap();
    assert!(manual_bytes.starts_with(b"%PDF-"));
    assert!(!manual_bytes.windows(b"/Separation".len()).any(|window| window == b"/Separation"), "manual playback keeps recorded PDF options");
    let manual_doc = photocraft_io::import_with_options("manual.pdf", &manual_bytes, &photocraft_io::ImportOptions { pdf_dpi: 72.0, ..Default::default() })
        .unwrap()
        .document;
    assert_eq!((manual_doc.size.width, manual_doc.size.height), (8, 6));

    // A recorded PDF without an explicit answer keeps the usual Save As default.
    let default_pdf = dir.path().join("manual-default.pdf");
    app.session
        .actions_mut()
        .list
        .push(Action::new("Export PDF Default", vec![ActionStep::new("file.saveAs", json!({"path": default_pdf.to_string_lossy()}))]))
        .unwrap();
    app.run("actions.play", json!({"action": "Export PDF Default"})).unwrap();
    let default_bytes = std::fs::read(&default_pdf).unwrap();
    assert!(default_bytes.starts_with(b"%PDF-"));
    assert!(default_bytes.windows(b"/Separation".len()).any(|window| window == b"/Separation"), "an omitted PDF option keeps spot plates");

    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert_eq!(fields(&app, id)["format"], "pdf", "the only Save As is an explicit PDF destination");
    // The form opens on Destination None (#13659); this run writes its copy into `output`.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "input", json!(source.to_string_lossy()));
    set(&mut app, &ctx, id, "output", json!(first_output.to_string_lossy()));
    confirm(&mut app, &ctx, id).unwrap();
    let bytes = std::fs::read(first_output.join("source.pdf")).unwrap();
    assert!(bytes.starts_with(b"%PDF-"), "the inferred format selects PDF encoding");
    assert!(!bytes.windows(b"/Separation".len()).any(|window| window == b"/Separation"), "recorded PDF options reach Batch");

    let reopen_source = |app: &mut PhotocraftApp| {
        while !app.session.documents().is_empty() {
            app.session.close(0).unwrap();
        }
        let path = source.join("source.psd");
        let bytes = std::fs::read(&path).unwrap();
        let document = photocraft_io::import("source.psd", &bytes).unwrap().document;
        app.session.add_document(document, Some(path.to_string_lossy().into_owned()));
        app.sync_views();
        assert_eq!(app.session.active().and_then(|state| state.path.as_deref()), Some(path.to_string_lossy().as_ref()));
    };
    reopen_source(&mut app);

    // Changing to Opened Files and confirming without another frame recalculates the untouched
    // default and does not carry Folder-only PDF options into the sibling mode.
    let open_output = dir.path().join("open-output");
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    // The form opens on Destination None (#13659); this run writes its copy into `output`.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "source", json!("open"));
    set(&mut app, &ctx, id, "output", json!(open_output.to_string_lossy()));
    confirm(&mut app, &ctx, id).unwrap();
    assert!(std::fs::read(open_output.join("source.psd")).unwrap().starts_with(b"8BPS"), "Opened Files retains Same as Source");

    let second_output = dir.path().join("same-output");
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    // The form opens on Destination None (#13659); this run edits the File Type row.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "source", json!("folder"));
    frame(&mut app, &ctx);
    assert_eq!(fields(&app, id)["format"], "pdf", "the untouched inferred default remains recognizable");
    set(&mut app, &ctx, id, "format", json!("same"));
    cancel(&mut app, &ctx, id);
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    // The form opens on Destination None (#13659); this run edits the File Type row.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "source", json!("folder"));
    frame(&mut app, &ctx);
    assert_eq!(fields(&app, id)["format"], "pdf", "a cancelled programmatic edit does not persist Same");
    set(&mut app, &ctx, id, "format", json!("same"));
    set(&mut app, &ctx, id, "action", json!("Rotate"));
    set(&mut app, &ctx, id, "action", json!("Export PDF"));
    assert_eq!(fields(&app, id)["format"], "same", "an explicit choice survives action reselection");
    set(&mut app, &ctx, id, "input", json!(source.to_string_lossy()));
    set(&mut app, &ctx, id, "output", json!(second_output.to_string_lossy()));
    confirm(&mut app, &ctx, id).unwrap();
    assert!(std::fs::read(second_output.join("source.psd")).unwrap().starts_with(b"8BPS"), "explicit Same as Source keeps the PSD bytes");
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert_eq!(fields(&app, id)["format"], "same", "the programmatic explicit choice is remembered");
    cancel(&mut app, &ctx, id);

    reopen_source(&mut app);
    let open_pdf_output = dir.path().join("open-pdf-output");
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    // The form opens on Destination None (#13659); this run writes its copy into `output`.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "source", json!("open"));
    set(&mut app, &ctx, id, "format", json!("pdf"));
    set(&mut app, &ctx, id, "output", json!(open_pdf_output.to_string_lossy()));
    confirm(&mut app, &ctx, id).unwrap();
    let open_pdf = std::fs::read(open_pdf_output.join("source.pdf")).unwrap();
    assert!(open_pdf.starts_with(b"%PDF-"));
    assert!(open_pdf.windows(b"/Separation".len()).any(|window| window == b"/Separation"), "sibling source mode keeps Batch's ordinary PDF spot-plate default");
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert_eq!(fields(&app, id)["format"], "pdf", "the explicit setter choice survives another open");
    cancel(&mut app, &ctx, id);
}

/// A custom File Type row carries a valid choice from the generic remembered fields used by older versions,
/// then a successful newer choice takes precedence over that legacy value on the next opening.
#[test]
fn batch_form_restores_a_legacy_file_type_until_a_confirmed_choice_replaces_it() {
    let (mut app, ctx) = app_with(0);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("in");
    std::fs::create_dir(&source).unwrap();
    app.run("file.new", json!({"width": 8, "height": 6})).unwrap();
    app.run("file.saveACopy", json!({"path": source.join("source.psd").to_string_lossy()})).unwrap();
    app.session.actions_mut().list.push(Action::new("Rotate", vec![ActionStep::new("image.imageRotation.90cw", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    app.sync_views();

    let legacy_key = SaveKey::named(crate::dialogs::params::memory_scope("file.automate.batch"));
    set_saved_value(&ctx, &legacy_key, Some(json!({"format": "png"})));
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert_eq!(fields(&app, id)["format"], "png", "an old valid remembered value initializes the custom row");

    let output = dir.path().join("out");
    // The form opens on Destination None (#13659); this run writes its copy into `output`.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "format", json!("jpg"));
    set(&mut app, &ctx, id, "input", json!(source.to_string_lossy()));
    set(&mut app, &ctx, id, "output", json!(output.to_string_lossy()));
    confirm(&mut app, &ctx, id).unwrap();
    assert!(output.join("source.jpg").is_file(), "the confirmed File Type is used for the output");

    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert_eq!(fields(&app, id)["format"], "jpg", "the current typed value wins over the untouched legacy value");
    cancel(&mut app, &ctx, id);
}

/// Folder Batch carries a recorded PDF option through explicit Same, while Opened Files stays separate.
#[test]
fn batch_pdf_save_option_is_forwarded_for_same_folder_format_only() {
    let (mut app, _) = app_with(0);
    app.session
        .actions_mut()
        .list
        .push(Action::new("Export PDF", vec![ActionStep::new("file.saveAs", json!({"path": "recorded.pdf", "pdfSpotPlates": false}))]))
        .unwrap();
    let fields_for_source = |source: &str| {
        craft::ui::patterns::form_dialogs::DialogFields::from_pairs([("source", FieldValue::from(source)), ("__batchFormatExplicit", FieldValue::Bool(true))])
    };
    let mut folder_params = serde_json::Map::new();
    folder_params.insert("action".into(), json!("Export PDF"));
    folder_params.insert("format".into(), json!("same"));
    super::dialogs::batch_playback_params(&app, &fields_for_source("folder"), &mut folder_params);
    assert_eq!(folder_params.get("format"), Some(&json!("same")), "the explicit format is unchanged");
    assert_eq!(folder_params.get("pdfSpotPlates"), Some(&json!(false)), "the recorded PDF choice reaches Same-format Folder Batch");
    assert_eq!(folder_params.get("overrideSaveAs"), Some(&json!(true)));

    let mut opened_params = serde_json::Map::new();
    opened_params.insert("action".into(), json!("Export PDF"));
    opened_params.insert("format".into(), json!("same"));
    super::dialogs::batch_playback_params(&app, &fields_for_source("open"), &mut opened_params);
    assert!(!opened_params.contains_key("pdfSpotPlates"), "Opened Files does not inherit the folder-only option");
    assert!(!opened_params.contains_key("overrideSaveAs"), "Opened Files does not redirect recorded Save As");
}

/// A fresh form leaves the documented `same` default when an action has multiple save points.
#[test]
fn batch_form_does_not_infer_pdf_from_multiple_recorded_saves() {
    let (mut app, ctx) = app_with(0);
    app.session
        .actions_mut()
        .list
        .push(Action::new(
            "Two Saves",
            vec![ActionStep::new("file.saveAs", json!({"path": "first.pdf"})), ActionStep::new("file.saveAs", json!({"path": "second.png"}))],
        ))
        .unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert_eq!(fields(&app, id)["format"], "same", "multiple save intents are ambiguous");

    app.session.actions_mut().list.push(Action::new("Nested PDF Save", vec![ActionStep::new("file.saveAs", json!({"path": "nested.pdf"}))])).unwrap();
    app.session
        .actions_mut()
        .list
        .push(Action::new(
            "PDF Plus Nested Save",
            vec![ActionStep::new("actions.play", json!({"action": "Nested PDF Save"})), ActionStep::new("file.saveAs", json!({"path": "direct.pdf"}))],
        ))
        .unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(2));
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert_eq!(fields(&app, id)["format"], "same", "nested save execution makes the direct PDF save ambiguous");

    app.session
        .actions_mut()
        .list
        .push(Action::new(
            "PDF Plus Conditional Save",
            vec![
                ActionStep::new("actions.conditional", json!({"if": "always", "then": "Nested PDF Save", "else": "Nested PDF Save"})),
                ActionStep::new("file.saveAs", json!({"path": "direct.pdf"})),
            ],
        ))
        .unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(3));
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert_eq!(fields(&app, id)["format"], "same", "conditional save execution also makes the direct PDF save ambiguous");

    app.session
        .actions_mut()
        .list
        .push(Action::new(
            "Script Plus PDF Save",
            vec![ActionStep::new("file.scripts.browse", json!({"path": "batch.jsx"})), ActionStep::new("file.saveAs", json!({"path": "direct.pdf"}))],
        ))
        .unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(4));
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    assert_eq!(fields(&app, id)["format"], "same", "an opaque script can add saves, so its sibling PDF is not a unique intent");
}

/// Previewing another Batch File Type with ArrowUp and cancelling the Select with Escape keeps the inferred PDF.
#[test]
fn batch_file_type_escape_restores_the_inferred_pdf_choice() {
    use egui::Key;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut app = app_with(0).0;
    app.session.actions_mut().list.push(Action::new("Export PDF", vec![ActionStep::new("file.saveAs", json!({"path": "recorded.pdf"}))])).unwrap();
    app.session.actions_mut().list.push(Action::new("Rotate", vec![ActionStep::new("image.imageRotation.90cw", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    let ctx = app.ctx().clone();
    let reply = menu(&mut app, &ctx, "file.automate.batch", json!({})).unwrap();
    let dialog = opened(&app, &reply);
    // The form opens on Destination None (#13659); this test drives the File Type row, a folder-run row.
    set(&mut app, &ctx, dialog, "destination", json!("folder"));
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_max_steps(64)
        .with_context(ctx.clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&harness.ctx, Default::default());
    harness.run_steps(4);

    let file_type = harness.get_by_role_and_label(Role::ComboBox, "File Type");
    assert_eq!(file_type.accesskit_node().value().as_deref(), Some("PDF"));
    file_type.click();
    harness.run_steps(3);
    harness.key_press(Key::ArrowUp);
    harness.run_steps(2);
    assert_ne!(harness.get_by_role_and_label(Role::ComboBox, "File Type").accesskit_node().value().as_deref(), Some("PDF"));
    harness.key_press(Key::Escape);
    harness.run_steps(3);
    assert_eq!(harness.get_by_role_and_label(Role::ComboBox, "File Type").accesskit_node().value().as_deref(), Some("PDF"));
    assert_eq!(fields(harness.state(), dialog)["format"], "pdf", "Escape leaves the inferred form value untouched");

    set(harness.state_mut(), &ctx, dialog, "action", json!("Rotate"));
    harness.run_steps(3);
    assert_eq!(fields(harness.state(), dialog)["format"], "same", "a cancelled preview does not set the explicit-choice marker");
}

/// #14479 review: a literal "---" is a name like any other in the lists the user's own names fill, never a
/// separator. An action and a set named "---" are offered in Batch and run when chosen; a layer and an alpha channel
/// named "---" are offered in Apply Image and are its source when chosen.
#[test]
fn a_literal_triple_dash_is_kept_in_the_batch_and_apply_image_lists() {
    let (mut app, ctx) = app_with(0);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("in");
    std::fs::create_dir(&source).unwrap();
    let output = dir.path().join("out");
    app.run("file.new", json!({"width": 2, "height": 1})).unwrap();
    app.run("file.saveACopy", json!({"path": source.join("source.png").to_string_lossy()})).unwrap();
    for (set, name, step) in [("A", "Invert", "image.adjustments.invert"), ("---", "---", "image.imageRotation.90cw")] {
        let mut action = Action::new(name, vec![ActionStep::new(step, json!({}))]);
        action.set = Some(set.into());
        app.session.actions_mut().list.push(action).unwrap();
    }
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    // The Set row lists every set, and the Action row only the chosen set's actions (#13672).
    let choices = crate::actions::action_form_choices(&app);
    assert_eq!(choices.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["A", "---"]);
    let names = |c: &crate::actions::ActionSetChoices| c.actions.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
    assert_eq!((names(&choices[0]), names(&choices[1])), (vec!["Invert".to_owned()], vec!["---".to_owned()]));
    set(&mut app, &ctx, id, "set", json!("---"));
    set(&mut app, &ctx, id, "action", json!("---"));
    let shown = fields(&app, id);
    assert_eq!((&shown["action"], &shown["set"]), (&json!("---"), &json!("---")), "the literal rows are selected");
    set(&mut app, &ctx, id, "input", json!(source.to_string_lossy()));
    // The form opens on Destination None (#13659); this run writes its copy into `output`.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(output.to_string_lossy()));
    confirm(&mut app, &ctx, id).unwrap();
    let written = names_in(&output);
    assert_eq!(written.len(), 1);
    let image = photocraft_io::import("source.png", &std::fs::read(output.join(&written[0])).unwrap()).unwrap().document;
    assert_eq!((image.size.width, image.size.height), (1, 2), "the action named --- (a rotation) ran");

    // Apply Image: a layer "---" under an opaque black target, and an alpha channel "---" of the whole canvas.
    let (mut app, ctx) = app_with(0);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("edit.fill", json!({"color": "#c08040"})).unwrap();
    app.run("layer.new.layer", json!({"name": "---"})).unwrap();
    app.run("edit.fill", json!({"color": "#406080"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Target"})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("select.saveSelection", json!({"name": "---"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    let pixel = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(3, 3)
    };
    let d = open_form(&mut app, &ctx, "image.applyImage");
    assert!(choice_ids(&mut app, "image.applyImage", "sourceLayer").contains(&"---".to_owned()));
    assert!(choice_ids(&mut app, "image.applyImage", "sourceChannel").contains(&"---".to_owned()));
    set(&mut app, &ctx, d, "sourceLayer", json!("---"));
    set(&mut app, &ctx, d, "blending", json!("normal"));
    assert_eq!(fields(&app, d)["sourceLayer"], "---", "the literal layer row is selected");
    confirm(&mut app, &ctx, d).unwrap();
    let p = pixel(&app);
    let want = [0x40_u8, 0x60, 0x80].map(|v| f32::from(v) / 255.0);
    assert!(p[..3].iter().zip(want).all(|(v, w)| (v - w).abs() < 0.003), "the layer named --- is the source: {p:?}");
    app.run("edit.undo", json!({})).unwrap();

    // The dialog reopens on the layer chosen last; the Merged source's Channel row is `sourceChannel` (#14484).
    let d = open_form(&mut app, &ctx, "image.applyImage");
    set(&mut app, &ctx, d, "sourceLayer", json!("merged"));
    set(&mut app, &ctx, d, "sourceChannel", json!("---"));
    set(&mut app, &ctx, d, "blending", json!("normal"));
    assert_eq!(fields(&app, d)["sourceChannel"], "---", "the literal channel row is selected");
    confirm(&mut app, &ctx, d).unwrap();
    let p = pixel(&app);
    assert!(p[..3].iter().all(|v| (v - 1.0).abs() < 0.003), "the alpha channel named --- (all white) is the source, not the black merged image: {p:?}");
}

#[test]
fn apply_image_dialog_offers_source_layer_scale_and_offset() {
    let (mut app, ctx) = app_with(0);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("edit.fill", json!({"color": "#c08040"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Skin High"})).unwrap();
    app.run("edit.fill", json!({"color": "#406080"})).unwrap();
    app.sync_views();
    let background = app.session.active().unwrap().doc.walk()[0].2.name.clone();
    let d = open_form(&mut app, &ctx, "image.applyImage");
    let shown = fields(&app, d);
    assert_eq!(shown["sourceLayer"], "merged");
    assert_eq!(shown["scale"], 1.0);
    assert_eq!(shown["offset"], 0);
    // Merged first, then the layers top to bottom, shown by their own names.
    assert_eq!(choice_ids(&mut app, "image.applyImage", "sourceLayer"), ["merged", "Skin High", &background]);
    // The frequency separation recipe: a layer subtracted from itself at Scale 2, Offset 128 is mid grey.
    for (k, v) in [("sourceLayer", json!("Skin High")), ("blending", json!("subtract")), ("scale", json!(2.0)), ("offset", json!(128))] {
        set(&mut app, &ctx, d, k, v);
    }
    confirm(&mut app, &ctx, d).unwrap();
    let st = app.session.active().unwrap();
    let p = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(3, 3);
    assert!(p[..3].iter().all(|v| (v - 128.0 / 255.0).abs() < 0.003), "{p:?}");
    app.run("edit.undo", json!({})).unwrap();
    // The chosen layer is the source, not the merged image.
    let d = open_form(&mut app, &ctx, "image.applyImage");
    for (k, v) in [("sourceLayer", json!(background)), ("blending", json!("subtract")), ("scale", json!(2.0)), ("offset", json!(128))] {
        set(&mut app, &ctx, d, k, v);
    }
    confirm(&mut app, &ctx, d).unwrap();
    let st = app.session.active().unwrap();
    let p = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(3, 3);
    let want = (64.0 - 192.0) / 255.0 / 2.0 + 128.0 / 255.0;
    assert!((p[0] - want).abs() < 0.003, "{p:?} vs {want}");
}

#[test]
fn apply_image_dialog_edits_the_targeted_mask_of_an_adjustment_layer() {
    let (mut app, ctx) = app_with(0);
    let apply = "image.applyImage";
    app.run("file.new", json!({"width": 8, "height": 8, "background": "#000000"})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 0, "width": 4, "height": 8})).unwrap();
    app.run("edit.fill", json!({"color": "#ffffff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let state = app.session.active().unwrap();
    let source = state.active_layer.unwrap();
    let source_name = state.doc.layer(source).unwrap().name.clone();
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();

    assert!(!app.session.is_enabled_with(apply, &json!({"target": "pixels"})), "the adjustment still has no pixel target");
    photocraft_engine::channel_cmds::target_layer_mask(&mut app.session);
    assert!(crate::menus::is_enabled(&app, apply), "the targeted layer mask enables Apply Image");
    let dialog = open_form(&mut app, &ctx, apply);
    set(&mut app, &ctx, dialog, "sourceLayer", json!(source_name));
    set(&mut app, &ctx, dialog, "blending", json!("normal"));
    confirm(&mut app, &ctx, dialog).unwrap();

    let mask_values = |app: &PhotocraftApp| {
        let state = app.session.active().unwrap();
        let adjustment = state.doc.layer(state.active_layer.unwrap()).unwrap();
        assert!(matches!(&adjustment.content, photocraft_doc::LayerContent::Adjustment(_)));
        let mask = &adjustment.mask.as_ref().unwrap().surface;
        [mask.sample_channel(2, 3, 0), mask.sample_channel(6, 3, 0), mask.sample_channel(-10, -10, 0)]
    };
    assert_eq!(mask_values(&app), [0.0, 1.0, 1.0]);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Apply Image"));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(mask_values(&app), [1.0, 1.0, 1.0]);
}

/// The `columns` or `rows` value of the guide layout dialog with the count and gutter edited.
fn guide_group(shown: &Value, key: &str, number: u64, gutter: f64) -> Value {
    let mut group = shown[key].clone();
    group["enabled"] = json!(true);
    group["number"] = json!(number);
    group["gutter"]["value"] = json!(gutter);
    group
}

#[test]
fn new_guide_layout_remembers_successful_values_not_cancelled_edits() {
    let (mut app, ctx) = app_with(1);
    let first = open_form(&mut app, &ctx, "view.newGuideLayout");
    let shown = fields(&app, first);
    assert_eq!(shown["columns"]["number"], 8);
    assert_eq!(shown["columns"]["gutter"]["value"], 20.0);
    set(&mut app, &ctx, first, "columns", guide_group(&shown, "columns", 2, 0.0));
    set(&mut app, &ctx, first, "rows", guide_group(&shown, "rows", 2, 0.0));
    confirm(&mut app, &ctx, first).unwrap();

    let second = open_form(&mut app, &ctx, "view.newGuideLayout");
    let shown = fields(&app, second);
    for key in ["columns", "rows"] {
        assert_eq!(shown[key]["number"], 2, "{key}");
        assert_eq!(shown[key]["gutter"]["value"], 0.0, "{key}");
    }
    assert_eq!(shown["clearExisting"], false);
    // A cancelled edit must not replace the last successfully used values.
    set(&mut app, &ctx, second, "columns", guide_group(&shown, "columns", 9, 0.0));
    cancel(&mut app, &ctx, second);
    let third = open_form(&mut app, &ctx, "view.newGuideLayout");
    assert_eq!(fields(&app, third)["columns"]["number"], 2);
}

/// A layout that the command refuses (the dialog's document is no longer the active one) is not remembered.
#[test]
fn new_guide_layout_does_not_remember_a_failed_command() {
    let (mut app, ctx) = app_with(2);
    let id = open_form(&mut app, &ctx, "view.newGuideLayout");
    let shown = fields(&app, id);
    set(&mut app, &ctx, id, "columns", guide_group(&shown, "columns", 3, 20.0));
    app.session.set_active(0);
    confirm(&mut app, &ctx, id).unwrap();
    assert!(app.ui.status.contains("another document"), "{}", app.ui.status);
    let again = open_form(&mut app, &ctx, "view.newGuideLayout");
    assert_eq!(fields(&app, again)["columns"]["number"], 8);
}

#[test]
fn lookup_export_dialog_uses_the_current_adjustment_selection() {
    let (mut app, ctx) = app_with(1);
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let current = app.session.active().unwrap().active_layer.unwrap();
    let id = open_form(&mut app, &ctx, "file.export.colorLookupTables");
    let shown = fields(&app, id);
    assert_eq!(shown["scope"], "selected");
    assert_eq!(shown["size"].as_f64(), Some(32.0));
    assert_eq!(choice_ids(&mut app, "file.export.colorLookupTables", "scope"), ["all", "selected"]);
    cancel(&mut app, &ctx, id);

    app.run("layer.new.layer", json!({"name": "Unrelated pixels"})).unwrap();
    let id = open_form(&mut app, &ctx, "file.export.colorLookupTables");
    assert_eq!(fields(&app, id)["scope"], "all");
    cancel(&mut app, &ctx, id);

    app.run("layer.select", json!({"layer": current})).unwrap();
    let direct = app.run("file.export.colorLookupTables", json!({"size": 7, "scope": "selected"})).unwrap();
    assert_eq!(direct["layerCount"], 1);
    assert!(direct["cube"].as_str().unwrap().contains("LUT_3D_SIZE 7"));
}

/// Batch and Image Processor carry Photoshop's "Include All Subfolders" checkbox (AUTO-219-5,
/// #3753): off by default, and confirming it on processes a subfolder's images too.
#[test]
fn batch_dialogs_include_all_subfolders() {
    let (mut app, ctx) = app_with(1);
    let dir = std::env::temp_dir().join(format!("photocraft-ui-batch-subfolders-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in/sub")).unwrap();
    let input = dir.join("in").to_string_lossy().into_owned();
    app.run("file.saveACopy", json!({"path": dir.join("in/sub/a.png").to_string_lossy()})).unwrap();
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    for (command, out) in [("file.automate.batch", "batch"), ("file.scripts.imageProcessor", "processed")] {
        let d = open_form(&mut app, &ctx, command);
        let shown = fields(&app, d);
        // Batch keeps its check box inside the Source options row (#13668), so only Image Processor has a row of its own.
        if command == "file.scripts.imageProcessor" {
            assert_eq!(shown["includeSubfolders"], json!(false), "{command}");
            assert_eq!(label_of(&mut app, command, "includeSubfolders"), "Include All sub-folders", "{command}");
        }
        if command == "file.automate.batch" {
            assert_eq!(shown["source"], json!("folder"));
            assert_eq!(shown["destination"], json!("none"), "the Batch form opens on Destination None (#13659)");
            assert_eq!(shown["__batchErrors"], "stop");
            let sent = crate::filter_dialog::command_params(command, app.framework.dialogs.get_by_id::<HostedParamDialog>(d).unwrap().fields());
            assert_eq!(sent["stopOnError"], true);
            assert_eq!(sent["includeNonImages"], false);
            assert!(sent.get("errorLog").is_none());
        }
        // Select the folder source before supplying folder inputs.
        set(&mut app, &ctx, d, "source", json!("folder"));
        if command == "file.automate.batch" {
            // The subfolder walk here is the copy run's, so the form picks Folder (#13659).
            set(&mut app, &ctx, d, "destination", json!("folder"));
        }
        set(&mut app, &ctx, d, "input", json!(input));
        set(&mut app, &ctx, d, "output", json!(dir.join(out).to_string_lossy()));
        set(&mut app, &ctx, d, "includeSubfolders", json!(true));
        confirm(&mut app, &ctx, d).unwrap();
        if command == "file.automate.batch" {
            assert!(dir.join(out).join("a.png").is_file(), "{command} writes subfolder inputs flat");
            assert!(!dir.join(out).join("sub").exists());
        } else {
            assert!(dir.join(out).join("sub").is_dir(), "{command} keeps the subfolder");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #10682 / #10113: an action recorded with the Type tool (a new type layer, typed in key by key)
/// runs in Batch on every file of the folder and saves each into the destination.
#[test]
fn batch_runs_an_action_recorded_with_the_type_tool() {
    let (mut app, ctx) = app_with(1);
    let dir = std::env::temp_dir().join(format!("photocraft-ui-batch-type-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in")).unwrap();
    for name in ["a.png", "b.png"] {
        app.run("file.saveACopy", json!({"path": dir.join("in").join(name).to_string_lossy()})).unwrap();
    }
    app.run("actions.record", json!({"name": "Caption"})).unwrap();
    let id = app.run("type.create", json!({"x": 10, "y": 40, "text": "", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    for (i, c) in "Hi".chars().enumerate() {
        app.run("type.edit", json!({"layer": id, "replace": {"start": i, "end": i, "text": c.to_string()}, "coalesce": "typing"})).unwrap();
    }
    app.run("actions.stop", json!({})).unwrap();
    app.run("file.saveACopy", json!({"path": dir.join("ref.png").to_string_lossy()})).unwrap();
    assert_eq!(crate::actions::selected_action(&app).map(|a| a.steps.len()), Some(1), "one step for the typing");
    // CodeRabbit on #10730: and that step makes the layer with the text typed.
    assert_eq!(crate::actions::selected_action(&app).and_then(|a| a.steps.first()).map(|step| step.params["text"].clone()), Some(json!("Hi")));
    let d = open_form(&mut app, &ctx, "file.automate.batch");
    set(&mut app, &ctx, d, "input", json!(dir.join("in").to_string_lossy()));
    set(&mut app, &ctx, d, "destination", json!("folder"));
    set(&mut app, &ctx, d, "output", json!(dir.join("out").to_string_lossy()));
    confirm(&mut app, &ctx, d).unwrap();
    assert_eq!(names_in(&dir.join("out")), ["a.png", "b.png"]);
    for name in ["a.png", "b.png"] {
        // CodeRabbit on #10730: the action ran on each file: the typed text is in its pixels.
        let pixels = |folder: &str| photocraft_codecs::decode(&std::fs::read(dir.join(folder).join(name)).unwrap()).unwrap().data().to_vec();
        assert_ne!(pixels("out"), pixels("in"), "{name}: the text was laid on it");
    }
    // CodeRabbit on #10730: all of it, as typed by hand: the document the action was recorded
    // on (the same image, with the text typed into it) has the pixels Batch wrote.
    let decoded = |path: std::path::PathBuf| photocraft_codecs::decode(&std::fs::read(path).unwrap()).unwrap().data().to_vec();
    for name in ["a.png", "b.png"] {
        assert_eq!(decoded(dir.join("out").join(name)), decoded(dir.join("ref.png")), "{name}: Batch laid the whole text, as it was typed by hand");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #10682: a Batch whose action fails on every file said nothing; the status bar and a notice now
/// name each file that failed and why.
#[test]
fn a_batch_that_fails_on_its_files_says_which_and_why() {
    let (mut app, ctx) = app_with(1);
    let dir = std::env::temp_dir().join(format!("photocraft-ui-batch-fails-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in")).unwrap();
    for name in ["a.png", "b.png"] {
        app.run("file.saveACopy", json!({"path": dir.join("in").join(name).to_string_lossy()})).unwrap();
    }
    // A step for a layer that only the recording document has.
    app.session.actions_mut().list.push(Action::new("Stale", vec![ActionStep::new("layer.setProps", json!({"layer": 424_242, "opacity": 50}))])).unwrap();
    let d = open_form(&mut app, &ctx, "file.automate.batch");
    // Continue through both failures so the original per-file notice assertions still exercise both inputs.
    set(&mut app, &ctx, d, "__batchErrors", json!("log"));
    set(&mut app, &ctx, d, "errorLog", json!(dir.join("errors.txt").to_string_lossy()));
    set(&mut app, &ctx, d, "input", json!(dir.join("in").to_string_lossy()));
    set(&mut app, &ctx, d, "destination", json!("folder"));
    set(&mut app, &ctx, d, "output", json!(dir.join("out").to_string_lossy()));
    let notices = app.ui.notices.len();
    confirm(&mut app, &ctx, d).unwrap();
    assert!(app.ui.status_error, "the status bar reports it: {}", app.ui.status);
    let notice = app.ui.notices.get(notices).expect("a notice lists the files");
    assert_eq!(notice.lines.len(), 2);
    // CodeRabbit on #10730: a failure, not a warning, and each file by its whole path.
    assert!(notice.tone == craft::theme::variant::Tone::Bad && notice.title.ends_with("2 files failed"), "{}", notice.title);
    let path = |name: &str| format!("{}: ", dir.join("in").join(name).to_string_lossy());
    assert!(notice.lines[0].starts_with(&path("a.png")) && notice.lines[1].starts_with(&path("b.png")), "{:?}", notice.lines);
    // CodeRabbit on #10730: each line is its file's path, then a reason.
    for (line, name) in notice.lines.iter().zip(["a.png", "b.png"]) {
        assert!(!line.strip_prefix(&path(name)).unwrap_or_default().trim().is_empty(), "{line}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `(id, caption)` pairs of choice row `key` of command `command`'s form, in the order the
/// dropdown lists them.
fn choice_captions(app: &mut PhotocraftApp, command: &str, key: &str) -> Vec<(String, String)> {
    let (params, _) = params_for(app, command).expect("the command has a form");
    match &params.iter().find(|p| p.key == key).unwrap_or_else(|| panic!("no row {key}")).kind {
        ParamKind::Choice { options, .. } => options.iter().map(|(id, label)| (id.clone(), label.as_str().to_owned())).collect(),
        other => panic!("{key} is not a choice: {other:?}"),
    }
}

/// The keys of command `command`'s form, in the order its rows are built.
fn row_keys(app: &mut PhotocraftApp, command: &str) -> Vec<String> {
    let (params, _) = params_for(app, command).expect("the command has a form");
    params.iter().map(|param| param.key.clone()).collect()
}

/// #13659: Batch's Destination dropdown carries the reference application's three values, in its
/// order, opening on None, with the Override Action "Save As" Commands box beside it.
#[test]
fn batch_dialog_offers_destination_none_save_and_close_and_folder() {
    let (mut app, ctx) = app_with(0);
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    let shown = fields(&app, id);
    assert_eq!(shown["destination"], json!("none"), "the default is None");
    assert_eq!(choice_ids(&mut app, "file.automate.batch", "destination"), ["none", "saveAndClose", "folder"], "listed in the reference order");
    assert_eq!(
        choice_captions(&mut app, "file.automate.batch", "destination"),
        [("none".to_owned(), "None".to_owned()), ("saveAndClose".to_owned(), "Save and Close".to_owned()), ("folder".to_owned(), "Folder".to_owned())],
        "the captions are the reference application's, over the command's own values"
    );
    assert_eq!(label_of(&mut app, "file.automate.batch", "destination"), "Destination", "the row is labelled Destination");
    assert_eq!(shown["overrideSaveAs"], json!(false), "Override Action \"Save As\" Commands starts off");
    assert_eq!(label_of(&mut app, "file.automate.batch", "overrideSaveAs"), "Override Action \"Save As\" Commands", "with the reference caption");
    let keys = row_keys(&mut app, "file.automate.batch");
    let at = |key: &str| keys.iter().position(|k| k == key).unwrap_or_else(|| panic!("{key} is a Batch field: {keys:?}"));
    assert!(at("source") < at("destination"), "Destination sits under the Source block: {keys:?}");
    assert!(at("destination") < at("output"), "and the folder fields follow it: {keys:?}");
}

/// #13659: OK on Destination None runs the folder's files into open tabs. The form keeps the
/// Output path typed for a folder run, so the run must send none: nothing is written and each file
/// is left open and changed.
#[test]
fn batch_dialog_on_destination_none_opens_the_folder_files_and_writes_nothing() {
    let (mut app, ctx) = app_with(1);
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    std::fs::create_dir_all(&input).unwrap();
    for name in ["a.png", "b.png"] {
        app.run("file.saveACopy", json!({"path": input.join(name).to_string_lossy()})).unwrap();
    }
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    let out = dir.path().join("batch").to_string_lossy().into_owned();
    set(&mut app, &ctx, id, "input", json!(input.to_string_lossy()));
    // The Output row takes no input while Destination is None, so the path is typed as if for a
    // folder run and the choice moved back to None: the form keeps it on screen (#13659).
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "output", json!(out.clone()));
    set(&mut app, &ctx, id, "destination", json!("none"));
    assert_eq!(fields(&app, id)["output"], json!(out.clone()), "the typed path stays in the form");
    let notices = app.ui.notices.len();
    confirm(&mut app, &ctx, id).unwrap();
    assert!(!app.ui.status_error, "the run asked for no output folder: {}", app.ui.status);
    assert_eq!(app.ui.notices.len(), notices, "no file failed, so no failure notice: {:?}", app.ui.notices.get(notices..));
    assert!(!std::path::Path::new(&out).exists(), "None writes nothing: the run took no output folder at all");
    assert_eq!(app.session.documents().len(), 3, "both folder files opened as tabs");
    assert!(app.session.documents().iter().skip(1).all(|st| st.is_dirty()), "each tab shows the changed mark");
}

/// #13659: Choose... and the File Naming controls are enabled only with Folder, and Override
/// Action "Save As" Commands is greyed with None.
#[test]
fn batch_dialog_greys_the_folder_fields_until_folder_is_picked() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let (mut app, _) = app_with(0);
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    menu(h.state_mut(), &ctx, "file.automate.batch", json!({})).unwrap();
    h.run_steps(4);
    let rows = [
        (egui::accesskit::Role::TextInput, "File Naming"),
        (egui::accesskit::Role::CheckBox, "Custom"),
        (egui::accesskit::Role::CheckBox, "Override Action \"Save As\" Commands"),
        (egui::accesskit::Role::ComboBox, "File Type"),
    ];
    let greyed =
        |h: &Harness<'_, Box<PhotocraftApp>>, role: egui::accesskit::Role, label: &str| h.get_by_role_and_label(role, label).accesskit_node().is_disabled();
    for (role, label) in rows {
        assert!(greyed(&h, role, label), "{label} is greyed with Destination None");
    }
    // The Source folder's Choose… (#13668) stays live; the destination's Browse… is greyed.
    let live = |h: &Harness<'_, Box<PhotocraftApp>>, label: &str| !h.get_by_label(label).accesskit_node().is_disabled();
    assert!(live(&h, "Choose…"), "the Source folder keeps its Choose…");
    assert!(!live(&h, "Browse…"), "the destination's Browse… is greyed with None");
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Destination").click();
    h.run_steps(2);
    h.get_by_label("Folder").click();
    h.run_steps(2);
    for (role, label) in rows {
        assert!(!greyed(&h, role, label), "{label} is live again with Folder");
    }
    assert!(live(&h, "Choose…") && live(&h, "Browse…"), "with Folder both folder buttons are live");
}

/// #13659: ticking Override Action "Save As" Commands explains what it does, with OK; the note
/// closes and the box stays ticked.
#[test]
fn ticking_override_save_as_shows_the_reference_note_with_ok() {
    use craft::ui::dialog::{StackDialog, StandardPrompt};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    const NOTE: &str = "When this option is on, files will be saved to the destination folder only by \"save as\" steps in the action. \
                        If there are no \"save\" or \"save as\" steps, no files will be saved.";
    let (mut app, _) = app_with(0);
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    let reply = menu(h.state_mut(), &ctx, "file.automate.batch", json!({})).unwrap();
    let id = opened(h.state(), &reply);
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Destination").click();
    h.run_steps(2);
    h.get_by_label("Folder").click();
    h.run_steps(2);
    assert_eq!(fields(h.state(), id)["destination"], json!("folder"), "Folder is chosen");
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Override Action \"Save As\" Commands").click();
    h.run_steps(4);
    let open = crate::dialogs::alerts::alerts(h.state());
    assert_eq!(open.len(), 1, "one note opened over the dialog: {open:?}");
    let note = h.state().framework.dialogs.get::<StandardPrompt>().expect("the reference note opened over the dialog");
    assert!(note.tag_as::<crate::dialogs::alerts::AlertOnce>().is_some(), "the note is the app's own alert, with a \"Don't show again\" box");
    assert_eq!(crate::view_cmds::dialogs::BATCH_OVERRIDE_NOTE, NOTE, "it carries the reference application's sentence");
    let shown = note.json_fields().expect("the note lists its fields");
    assert_eq!(shown["skip"], json!(false), "the \"Don't show again\" box starts unticked");
    let buttons: Vec<String> =
        h.query_all_by_role(egui::accesskit::Role::Button).filter_map(|node| node.accesskit_node().label().map(|label| label.to_string())).collect();
    assert_eq!(buttons.iter().filter(|label| *label == "OK").count(), 2, "the note has an OK of its own beside the dialog's: {buttons:?}");
    h.query_all_by_label("OK").last().expect("the note's OK button").click();
    h.run_steps(3);
    assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none(), "OK closed the note (buttons {buttons:?})");
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some(), "the Batch dialog stayed open");
    assert_eq!(fields(h.state(), id)["overrideSaveAs"], json!(true), "the box stayed ticked");
}

/// #13659 review (major): the Override note's seen state has to survive the frames between two
/// passes of the open dialog. An `egui::Id::unique` key incorporates a counter that differs on
/// every call, so the per-frame `get_temp` never finds the previous frame's tick: the note reopens
/// on every pass while the box stays ticked, and a new temp entry is inserted every frame the
/// dialog is open. The note opens once per tick: after its OK it stays closed while the box stays
/// ticked, and a box cleared and ticked anew opens it again.
#[test]
fn ticking_override_note_stays_closed_after_ok_until_the_box_is_cleared() {
    use craft::ui::dialog::StandardPrompt;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let (mut app, _) = app_with(0);
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    let reply = menu(h.state_mut(), &ctx, "file.automate.batch", json!({})).unwrap();
    let id = opened(h.state(), &reply);
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Destination").click();
    h.run_steps(2);
    h.get_by_label("Folder").click();
    h.run_steps(2);
    let checkbox = "Override Action \"Save As\" Commands";
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, checkbox).click();
    h.run_steps(4);
    let _note = h.state().framework.dialogs.get::<StandardPrompt>().expect("the tick opened the note");
    let buttons: Vec<String> =
        h.query_all_by_role(egui::accesskit::Role::Button).filter_map(|node| node.accesskit_node().label().map(|label| label.to_string())).collect();
    h.query_all_by_label("OK").last().expect("the note's OK button").click();
    h.run_steps(3);
    assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none(), "OK closed the note (buttons {buttons:?})");
    assert_eq!(fields(h.state(), id)["overrideSaveAs"], json!(true), "the box stayed ticked");
    // More frames with the box still ticked: the seen state has to find the last pass's tick and
    // keep the note closed, and a temp entry per frame would leak while the dialog is open.
    h.run_steps(8);
    assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none(), "the note stays closed while the box stays ticked");
    // A box cleared and ticked anew opens the note again.
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, checkbox).click();
    h.run_steps(3);
    assert_eq!(fields(h.state(), id)["overrideSaveAs"], json!(false), "the click unticked the box");
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, checkbox).click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_some(), "a box cleared and ticked anew opens the note again");
}

/// #13659 review: Save and Close writes each source in its own format and does not represent the
/// Override box. A File Type and an Override tick left on screen by an earlier folder run must
/// not reach the command, which refuses either beside Save and Close.
#[test]
fn batch_dialog_save_and_close_ignores_the_stale_file_type_and_override_tick() {
    let (mut app, ctx) = app_with(1);
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    std::fs::create_dir_all(&input).unwrap();
    let source = input.join("a.png");
    app.run("file.saveACopy", json!({"path": source.to_string_lossy()})).unwrap();
    let bytes_before = std::fs::read(&source).unwrap();
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    set(&mut app, &ctx, id, "input", json!(input.to_string_lossy()));
    // Type the folder-run values while Folder is picked, then move back to Save and Close: the
    // greyed rows keep them on screen, the run must not see them.
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "format", json!("jpg"));
    set(&mut app, &ctx, id, "overrideSaveAs", json!(true));
    set(&mut app, &ctx, id, "destination", json!("saveAndClose"));
    assert_eq!(fields(&app, id)["format"], json!("jpg"), "the File Type row keeps its value on screen");
    let notices = app.ui.notices.len();
    confirm(&mut app, &ctx, id).unwrap();
    assert!(!app.ui.status_error, "the stale folder values do not reach the command: {}", app.ui.status);
    assert_eq!(app.ui.notices.len(), notices, "no failure notice: {:?}", app.ui.notices.get(notices..));
    assert_ne!(std::fs::read(&source).unwrap(), bytes_before, "the source was rewritten in place");
    assert_eq!(names_in(&input), ["a.png"], "still in its own format, nothing else written");
    assert_eq!(app.session.documents().len(), 1, "Save and Close leaves no tab open");
}

/// #13659 review: the Override box is greyed for Destination None, but a tick left by a folder
/// run stays in the form. The command refuses an Override whose action has no Save step, so the
/// retained tick must not reach a None run.
#[test]
fn batch_dialog_none_ignores_a_retained_override_tick() {
    let (mut app, ctx) = app_with(1);
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    std::fs::create_dir_all(&input).unwrap();
    let source = input.join("a.png");
    app.run("file.saveACopy", json!({"path": source.to_string_lossy()})).unwrap();
    let bytes_before = std::fs::read(&source).unwrap();
    // An Invert-only action: the very action the command's rule refuses an Override with.
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    let id = open_form(&mut app, &ctx, "file.automate.batch");
    set(&mut app, &ctx, id, "input", json!(input.to_string_lossy()));
    set(&mut app, &ctx, id, "destination", json!("folder"));
    set(&mut app, &ctx, id, "overrideSaveAs", json!(true));
    set(&mut app, &ctx, id, "destination", json!("none"));
    assert_eq!(fields(&app, id)["overrideSaveAs"], json!(true), "the tick stays in the form while the row is greyed");
    let notices = app.ui.notices.len();
    confirm(&mut app, &ctx, id).unwrap();
    assert!(!app.ui.status_error, "the greyed tick does not reach the command: {}", app.ui.status);
    assert_eq!(app.ui.notices.len(), notices, "no failure notice: {:?}", app.ui.notices.get(notices..));
    assert_eq!(app.session.documents().len(), 2, "the folder's file opened as a tab");
    assert!(app.session.documents().iter().skip(1).all(|st| st.is_dirty()), "and reads as edited");
    assert_eq!(std::fs::read(&source).unwrap(), bytes_before, "None still writes nothing");
}

/// #13659 review: Override Action "Save As" Commands is live for Folder only - Save and Close
/// does not represent it, and the command refuses a tick beside that destination.
#[test]
fn batch_dialog_greys_override_save_as_for_save_and_close() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let (mut app, _) = app_with(0);
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    menu(h.state_mut(), &ctx, "file.automate.batch", json!({})).unwrap();
    h.run_steps(4);
    let greyed = |h: &Harness<'_, Box<PhotocraftApp>>| {
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Override Action \"Save As\" Commands").accesskit_node().is_disabled()
    };
    assert!(greyed(&h), "greyed with the default None");
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Destination").click();
    h.run_steps(2);
    h.get_by_label("Save and Close").click();
    h.run_steps(2);
    assert!(greyed(&h), "greyed with Save and Close, which the command refuses an Override beside");
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Destination").click();
    h.run_steps(2);
    h.get_by_label("Folder").click();
    h.run_steps(2);
    assert!(!greyed(&h), "live again with Folder");
}

/// Float in Window takes the document and the screen position a dragged-off tab was dropped at
/// (#3733); bad params are errors, not panics.
#[test]
fn float_in_window_takes_a_document_and_position() {
    let (mut app, ctx) = app_with(3);
    let doc = app.session.documents()[1].doc.id;
    let r = menu(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": doc.0, "position": [1950.0, 40.5]})).unwrap();
    let (group, rect) = app.ui.document_windows.floating.last().unwrap();
    assert_eq!(r, json!({"window": group.id}));
    assert_eq!((group.documents.clone(), rect.min), (vec![crate::state::ViewKey::first(doc)], egui::pos2(1950.0, 40.5)));
    assert_eq!(app.session.active_index(), Some(1), "the floated document stays active");
    let again = menu(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": doc.0})).unwrap();
    assert_eq!(again, r, "tearing off the same document reuses its window");
    assert_eq!(app.ui.document_windows.floating.len(), 1);
    assert_eq!(app.ui.document_windows.floating[0].1.min, egui::pos2(1950.0, 40.5));
    let unknown = app.session.documents().iter().map(|st| st.doc.id.0).max().unwrap() + 1;
    for bad in [
        json!({"document": unknown}),
        json!({"document": -1}),
        json!({"document": "b"}),
        json!({"position": [1.0]}),
        json!({"position": [1.0, "x"]}),
        json!({"position": [1.0e30, 0.0]}),
        json!({"position": 5}),
    ] {
        assert!(menu(&mut app, &ctx, "window.arrange.floatInWindow", bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(app.ui.document_windows.floating.len(), 1, "rejected params open no window");
    let window = app.ui.document_windows.floating[0].0.id;
    app.ui.document_windows.close_window(window);
    let reopened = menu(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": doc.0})).unwrap();
    assert_ne!(reopened, r, "a closed window can be floated again");
    assert_eq!(app.ui.document_windows.floating.last().map(|(group, _)| group.documents.clone()), Some(vec![crate::state::ViewKey::first(doc)]));
}

#[test]
fn float_all_in_windows_gives_each_document_its_own_view() {
    let (mut app, ctx) = app_with(3);
    menu(&mut app, &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
    let ids: Vec<_> = app.session.documents().iter().map(|st| st.doc.id).collect();
    let floated: Vec<_> = app.ui.document_windows.floating.iter().map(|(group, _)| group.documents.clone()).collect();
    assert_eq!(floated, ids.iter().map(|id| vec![crate::state::ViewKey::first(*id)]).collect::<Vec<_>>());
    assert!(app.ui.document_windows.docked.is_empty());
}

#[test]
fn new_floating_windows_follow_their_document_proportions() {
    let (mut app, ctx) = app_with(0);
    let area = egui::Rect::from_min_size(egui::pos2(40.0, 60.0), egui::vec2(1200.0, 600.0));
    app.last_canvas_rect = area;
    app.session.edit_prefs(|p| p.workspace.open_documents_as_tabs = false);
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    let (group, square) = &app.ui.document_windows.floating[0];
    assert!((square.width() - square.height()).abs() < 1.0, "the small square image opened in {square:?}");
    let square_id = group.documents[0];
    let square_window = group.id;

    app.session.edit_prefs(|p| p.workspace.open_documents_as_tabs = true);
    app.run("file.new", json!({"width": 400, "height": 800})).unwrap();
    let portrait_doc = app.session.active().unwrap().doc.id;
    let portrait_id = crate::state::ViewKey::first(portrait_doc);
    // New tabs join the active floating window. Detach the portrait before checking
    // that Float All keeps the original single-document window's identity.
    assert_eq!(app.ui.document_windows.floating[0].0.documents, [square_id, portrait_id]);
    menu(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": portrait_doc.0})).unwrap();
    assert_eq!(app.ui.document_windows.floating[0].0.documents, [square_id]);
    assert_eq!(app.ui.document_windows.floating[0].0.id, square_window);
    // The portrait's front view floats, so New Window opens its second view in a floating window of its own (#16893).
    menu(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    let (_, portrait) = app.ui.document_windows.floating.last().unwrap();
    assert!((portrait.width() * 2.0 - portrait.height()).abs() < 1.0, "the portrait image opened in {portrait:?}");
    assert!(area.contains_rect(*portrait));

    menu(&mut app, &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
    for (group, rect) in &app.ui.document_windows.floating {
        // Float All sizes the window's picture to the document, inside the window's chrome (#16892).
        let idx = crate::canvas::tabs::document_index(&app, group.documents[0].doc).unwrap();
        let picture = rect.size() - super::arrange::window_chrome(&app, idx);
        if group.documents == [square_id] {
            assert_eq!(group.id, square_window);
            assert!((picture.x - picture.y).abs() < 1.0, "the square's picture {picture:?}");
        } else {
            assert!(matches!(group.documents.as_slice(), [key] if key.doc == portrait_doc), "{:?}", group.documents);
            assert!((picture.x * 2.0 - picture.y).abs() < 1.0, "the portrait's picture {picture:?}");
        }
        assert!(area.contains_rect(*rect));
    }
}

#[test]
fn save_selection_opens_its_dialog_and_saves_on_confirm() {
    // #3713: Select › Save Selection… asks for the channel, name and operation first.
    let (mut app, ctx) = app_with(1);
    app.run("select.all", json!({})).unwrap();
    let revision = app.session.active().unwrap().revision;
    let dialog = open_form(&mut app, &ctx, "select.saveSelection");
    assert_eq!(app.session.active().unwrap().revision, revision, "saved before confirmation");
    assert!(app.session.active().unwrap().doc.channels.is_empty());
    assert_eq!(fields(&app, dialog)["channel"], "new");
    assert_eq!(choice_ids(&mut app, "select.saveSelection", "operation"), ["new", "replace", "add", "subtract", "intersect"]);
    set(&mut app, &ctx, dialog, "name", json!("Keep"));
    confirm(&mut app, &ctx, dialog).unwrap();
    let names: Vec<_> = app.session.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["Keep"]);
    // A second save lists the new channel as a destination.
    open_form(&mut app, &ctx, "select.saveSelection");
    assert_eq!(choice_ids(&mut app, "select.saveSelection", "channel"), ["new", "Keep"]);
}

#[test]
fn load_selection_opens_its_dialog_and_loads_on_confirm() {
    // #3713: Select › Load Selection… used to fail with "missing `channel`".
    let (mut app, ctx) = app_with(1);
    app.run("select.all", json!({})).unwrap();
    app.run("select.saveSelection", json!({"name": "Keep"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let dialog = open_form(&mut app, &ctx, "select.loadSelection");
    assert!(app.session.active().unwrap().doc.selection.is_none(), "loaded before confirmation");
    let shown = fields(&app, dialog);
    assert_eq!(shown["channel"], "Keep");
    assert_eq!(shown["invert"], false);
    assert_eq!(shown["operation"], "new");
    let channels = choice_ids(&mut app, "select.loadSelection", "channel");
    assert!(channels.contains(&"Keep".to_owned()) && channels.contains(&"transparency".to_owned()));
    // The layer has no mask, so its mask is not offered.
    assert!(!channels.contains(&"mask".to_owned()), "{channels:?}");
    confirm(&mut app, &ctx, dialog).unwrap();
    assert!(app.session.active().unwrap().doc.selection.is_some());
}

#[test]
fn load_selection_without_alpha_channels_offers_the_composite() {
    let (mut app, ctx) = app_with(1);
    let dialog = open_form(&mut app, &ctx, "select.loadSelection");
    assert_eq!(fields(&app, dialog)["channel"], "RGB");
    confirm(&mut app, &ctx, dialog).unwrap();
}

/// A plain Esc press, through the canvas passes: the tool host claims it first where a gesture, a transform or a
/// straighten line owns it, then the app's key route.
fn press_esc(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    crate::canvas::testing::key(app, egui::Key::Escape, egui::Modifiers::NONE);
}

#[test]
fn esc_leaves_full_screen_with_the_crop_tool_showing_its_default_frame() {
    let (mut app, ctx) = app_with(1);
    app.ui.tool = crate::Tool::Crop;
    crate::canvas::testing::frame(&mut app);
    let default_frame = |app: &PhotocraftApp| crate::crop_ui::frame(app).is_some() && crate::crop_ui::is_default_frame(app);
    assert!(default_frame(&app));
    for mode in ["fullScreen", "fullScreenWithMenuBar"] {
        screen_mode(&mut app, &ctx, &format!("view.screenMode.{mode}"));
        press_esc(&mut app, &ctx);
        assert_mode(&app, "standard");
        assert!(default_frame(&app), "{mode}: the default frame stays");
    }
    // With Straighten armed, Esc drops it first and the mode stays.
    screen_mode(&mut app, &ctx, "view.screenMode.fullScreen");
    crate::crop_ui::toggle_straighten(&mut app);
    assert!(crate::crop_ui::straightening(&app));
    press_esc(&mut app, &ctx);
    assert!(!crate::crop_ui::straightening(&app));
    assert_mode(&app, "fullScreen");
    crate::canvas::testing::frame(&mut app);
    press_esc(&mut app, &ctx);
    assert_mode(&app, "standard");
}

#[test]
fn esc_leaves_full_screen_modes_unless_something_else_owns_it() {
    let (mut app, ctx) = app_with(1);
    // Both full screen modes return to Standard, and the menu check follows (#4116).
    for mode in ["fullScreen", "fullScreenWithMenuBar"] {
        screen_mode(&mut app, &ctx, &format!("view.screenMode.{mode}"));
        press_esc(&mut app, &ctx);
        assert_mode(&app, "standard");
    }
    // In Standard, Esc leaves the mode alone.
    press_esc(&mut app, &ctx);
    assert_mode(&app, "standard");
    // An open dialog takes Esc first.
    screen_mode(&mut app, &ctx, "view.screenMode.fullScreen");
    menu(&mut app, &ctx, "image.canvasSize", json!({})).unwrap();
    assert_eq!(app.framework.dialogs.open_dialogs().len(), 1);
    press_esc(&mut app, &ctx);
    assert_mode(&app, "fullScreen");
    let dialog = last_dialog(&app);
    cancel(&mut app, &ctx, dialog);
    // So does Free Transform: Esc cancels it and the mode stays.
    app.run("select.all", json!({})).unwrap();
    crate::transform_tool::begin(&mut app, &ctx).unwrap();
    assert!(app.ui.transform.is_some());
    // The tool host claims Esc for the transform in a pass after the transform opens.
    crate::canvas::testing::frame(&mut app);
    press_esc(&mut app, &ctx);
    assert!(app.ui.transform.is_none());
    assert_mode(&app, "fullScreen");
    // A selection stays while Esc leaves full screen; the next Esc deselects.
    press_esc(&mut app, &ctx);
    assert_mode(&app, "standard");
    assert!(app.session.active().unwrap().doc.selection.is_some());
}

/// A selection command that makes a new selection shows Extras again; anything else leaves them as the user set
/// them, and a new selection keeps the individual Show choices.
#[test]
fn selection_outcomes_restore_hidden_extras() {
    type Setup = fn(&mut PhotocraftApp);
    let fill: Setup = |app| {
        app.run("edit.fill", json!({"color": "#cc4422"})).unwrap();
    };
    let selected: Setup = |app| {
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    };
    let white_selected: Setup = |app| {
        app.run("edit.fill", json!({"color": "#ffffff"})).unwrap();
        // A uniform Background click now selects the whole canvas (#12863), so this "finds
        // nothing" fixture needs an object on the layer: the click at 3,3 stays off it.
        app.run("paint.pencil", json!({"points": [[80, 60]], "size": 6, "color": "#000000"})).unwrap();
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    };
    let object_scene: Setup = |app| {
        app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
        app.run("edit.fill", json!({"color": "#4073b3"})).unwrap();
        app.run("select.rect", json!({"x": 55, "y": 35, "width": 90, "height": 90, "ellipse": true})).unwrap();
        app.run("edit.fill", json!({"color": "#e64d26"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
    };
    let edges_off: Setup = |app| {
        app.ui.view.show.selection_edges = false;
        app.ui.view.show.pixel_grid = false;
    };
    let tri = json!([[10, 10], [30, 10], [20, 30]]);
    // (name, prepare, command, params, Extras shown after, selection edges shown after)
    let cases: Vec<(&str, Setup, &str, Value, bool, bool)> = vec![
        ("rect", fill, "select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20}), true, true),
        ("ellipse", fill, "select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20, "ellipse": true}), true, true),
        ("lasso", fill, "select.lasso", json!({"points": tri}), true, true),
        ("wand", fill, "select.magicWand", json!({"x": 10, "y": 10}), true, true),
        ("load", fill, "select.loadSelection", json!({"channel": "transparency"}), true, true),
        ("luminosity", fill, "select.loadLuminosity", json!({}), true, true),
        ("failed", selected, "select.rect", json!({"x": "invalid"}), false, false),
        ("fill under selection", selected, "edit.fill", json!({"color": "#cc4422"}), false, false),
        ("deselect", selected, "select.deselect", json!({}), false, false),
        ("object finds nothing", white_selected, "select.object", json!({"point": [3, 3]}), false, false),
        ("object finds one", object_scene, "select.object", json!({"rect": [45, 25, 110, 110]}), true, true),
        ("show choices kept", edges_off, "select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20}), true, false),
    ];
    for (name, prepare, command, params, extras, edges) in cases {
        let (mut app, ctx) = app_with(1);
        prepare(&mut app);
        menu(&mut app, &ctx, "view.extras", json!({})).unwrap();
        assert!(!app.ui.view.extras, "{name}: Extras hidden before the command");
        let _ = app.run(command, params);
        assert_eq!(app.ui.view.extras, extras, "{name}");
        assert_eq!(app.ui.view.shows(app.ui.view.show.selection_edges), edges, "{name}");
        if name == "show choices kept" {
            assert!(!app.ui.view.show.pixel_grid, "{name}: the pixel grid stays off");
        }
        if name == "object finds one" {
            let selection = app.session.active().unwrap().doc.selection.as_ref().unwrap();
            assert!(selection.sample_channel(100, 80, 0) > 0.5, "the central object is selected");
        }
    }
}

/// `view.rotateView` takes an angle, a delta or a reset; anything else, or a number that is not finite, is refused
/// and leaves the view as it was. A finite f64 that overflows f32 is refused, not wrapped to 0, which would reset a
/// rotated view.
#[test]
fn rotate_view_params_set_add_reset_and_reject() {
    let (mut app, ctx) = app_with(1);
    // PLAN: assumed the document's view keeps its rotation in degrees as `views[0].rotation`
    let angle = |app: &PhotocraftApp| f64::from(app.ui.views[0].rotation);
    let run = |app: &mut PhotocraftApp, p: Value| menu(app, &ctx, "view.rotateView", p);
    run(&mut app, json!({"angle": 30.0})).unwrap();
    assert_eq!(angle(&app), 30.0);
    run(&mut app, json!({"delta": 15.0})).unwrap();
    assert_eq!(angle(&app), 45.0);
    run(&mut app, json!({"reset": true})).unwrap();
    assert_eq!(angle(&app), 0.0);
    run(&mut app, json!({"angle": 170.0})).unwrap();
    run(&mut app, json!({"delta": 20.0})).unwrap();
    assert_eq!(angle(&app), -170.0, "the angle wraps at 180");
    for kept in [-180.0, 180.0] {
        run(&mut app, json!({"angle": kept})).unwrap();
        assert_eq!(angle(&app), kept, "an angle at either end of the range is kept as given");
    }
    run(&mut app, json!({"angle": 32.0})).unwrap();
    for bad in [
        json!({}),
        Value::Null,
        json!("30"),
        json!({"angle": f64::NAN}),
        json!({"angle": f64::INFINITY}),
        json!({"delta": f64::INFINITY}),
        json!({"angle": 1.0e100}),
        json!({"delta": -1.0e100}),
        json!({"reset": "yes"}),
        json!({"zoom": 1}),
    ] {
        assert!(run(&mut app, bad.clone()).is_err(), "{bad}");
        assert_eq!(angle(&app), 32.0, "{bad}: the view stays");
    }
    run(&mut app, json!({"angle": 1.0e20})).unwrap();
    assert!(angle(&app).is_finite() && angle(&app).abs() <= 180.0);
}

/// #18312: a face with the Kana and Roman Italics features (`hkna`, `ital`), registered once in the
/// shared font library: Inter with `ss01` and `ss02` renamed.
fn kana_italics_font() -> &'static str {
    const FAMILY: &str = "Kana Italics Menu Test";
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let face =
            photocraft_testkit::fonts::face_with_features(&photocraft_text::fonts::INTER_REGULAR, FAMILY, &[(b"ss01", b"hkna"), (b"ss02", b"ital")]).unwrap();
        photocraft_text::shared().lock().unwrap().fonts.register_font_data(face);
    });
    FAMILY
}

/// #18312: the Japanese OpenType rows read the characters the menu would write.
#[test]
fn japanese_opentype_rows_follow_the_edit_range() {
    let (mut app, ctx) = app_with(1);
    let id = "type.openType.kana";
    assert!(!crate::menus::is_enabled(&app, id), "no type layer");
    let r = app.run("type.create", json!({"x": 10, "y": 50, "text": "abc kana", "size": 24, "language": "en-US", "font": kana_italics_font()})).unwrap();
    let layer = r["layer"].as_u64().unwrap();
    app.run("type.setStyle", json!({"layer": layer, "range": [4, 8], "language": "ja"})).unwrap();
    app.ui.text_edit =
        Some(crate::state::TextEdit { layer, document: None, caret: 3, anchor: 0, session: "s".into(), created: false, mask: false, mask_start_mode: None });
    assert!(!crate::menus::is_enabled(&app, id), "the selection is the English run");
    assert_eq!(checked(&app, id), Some(false));
    app.ui.text_edit =
        Some(crate::state::TextEdit { layer, document: None, caret: 8, anchor: 4, session: "s".into(), created: false, mask: false, mask_start_mode: None });
    assert!(crate::menus::is_enabled(&app, id), "the selection is the Japanese run");
    menu(&mut app, &ctx, id, json!({})).unwrap();
    assert_eq!(checked(&app, id), Some(true), "the checkmark follows the edit range");
    assert_eq!(checked(&app, "type.openType.romanItalics"), Some(false), "the other row is untouched");
    app.ui.text_edit =
        Some(crate::state::TextEdit { layer, document: None, caret: 3, anchor: 0, session: "s".into(), created: false, mask: false, mask_start_mode: None });
    assert_eq!(checked(&app, id), Some(false), "the English run was not written");
    // The Japanese run in a font without the feature: the selection offers nothing to write.
    app.run("type.setStyle", json!({"layer": layer, "range": [4, 8], "font": "Inter"})).unwrap();
    app.ui.text_edit =
        Some(crate::state::TextEdit { layer, document: None, caret: 8, anchor: 4, session: "s".into(), created: false, mask: false, mask_start_mode: None });
    assert!(!crate::menus::is_enabled(&app, id), "the selected Japanese run's font has no hkna");
}

/// #18312: Proportional Metrics is greyed and checked in the menu, in every state measured.
#[test]
fn proportional_metrics_row_is_greyed_and_checked() {
    let (mut app, _ctx) = app_with(1);
    let id = "type.openType.proportionalMetrics";
    assert!(!crate::menus::is_enabled(&app, id), "greyed without a document target");
    assert_eq!(checked(&app, id), Some(true), "checked with no type layer");
    app.run("type.create", json!({"x": 10, "y": 50, "text": "kana", "size": 24, "language": "ja", "font": kana_italics_font()})).unwrap();
    assert!(!crate::menus::is_enabled(&app, id), "greyed with a Japanese type layer");
    assert_eq!(checked(&app, id), Some(true));
    assert!(crate::menus::is_enabled(&app, "type.openType.kana"), "the neighbour is enabled here");
    assert_eq!(checked(&app, "type.openType.kana"), Some(false));
    assert_eq!(checked(&app, "type.openType.romanItalics"), Some(false));
}

/// #18312 review: the Kana and Roman Italics checkmarks read the SAME run the command writes: the
/// first Japanese run, not the selection start or the layer's first run. A mixed selection that
/// starts on Latin characters, and a target whose first run is English with a bare caret, both
/// show the Japanese run's state, so a click turns the feature off where the row shows checked.
#[test]
fn japanese_opentype_checkmark_matches_the_toggle_run() {
    let (mut app, ctx) = app_with(1);
    let kana = "type.openType.kana";
    let italics = "type.openType.romanItalics";
    // "abcdef": characters 2..5 are Japanese, so the selection 1..4 starts in the English run.
    let r = app.run("type.create", json!({"x": 10, "y": 50, "text": "abcdef", "size": 24, "language": "en-US", "font": kana_italics_font()})).unwrap();
    let layer = r["layer"].as_u64().unwrap();
    app.run("type.setStyle", json!({"layer": layer, "range": [2, 5], "language": "ja"})).unwrap();
    app.run("type.openType.kana", json!({"layer": layer, "on": true})).unwrap();
    let edit = |caret: usize, anchor: usize| crate::state::TextEdit {
        layer,
        document: None,
        caret,
        anchor,
        session: "s".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
    };
    app.ui.text_edit = Some(edit(4, 1));
    assert!(crate::menus::is_enabled(&app, kana), "the selection holds a Japanese run");
    assert_eq!(checked(&app, kana), Some(true), "checked: the selection's first Japanese run has Kana on, even though it starts on Latin characters");
    assert_eq!(checked(&app, italics), Some(false), "the other row is off in the same run");
    menu(&mut app, &ctx, kana, json!({})).unwrap();
    assert_eq!(checked(&app, kana), Some(false), "the click turned the Japanese run off, as the checked row announced");
    app.ui.text_edit = Some(edit(0, 0));
    assert!(crate::menus::is_enabled(&app, kana), "a bare caret keeps the engine's layer rule");
    menu(&mut app, &ctx, kana, json!({})).unwrap();
    assert_eq!(checked(&app, kana), Some(true), "bare caret on a target whose first run is English: the checkmark reads the first Japanese run");
}

/// #18312 review: outside an inline edit the click writes every selected type layer, so the
/// checkmark reads the run the click reads, not only the active layer: an English active layer
/// with a selected Japanese layer whose Kana is on shows checked, and the click turns it off.
#[test]
fn japanese_opentype_checkmark_reads_every_selected_type_layer() {
    let (mut app, ctx) = app_with(1);
    let kana = "type.openType.kana";
    let r = app.run("type.create", json!({"x": 10, "y": 50, "text": "kana", "size": 24, "language": "ja", "font": kana_italics_font()})).unwrap();
    let ja = r["layer"].as_u64().unwrap();
    app.run(kana, json!({"layer": ja, "on": true})).unwrap();
    let r = app.run("type.create", json!({"x": 10, "y": 90, "text": "abc", "size": 24, "language": "en-US", "font": kana_italics_font()})).unwrap();
    let en = r["layer"].as_u64().unwrap();
    app.run("select.allLayers", json!({})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.active_layer.map(|id| id.0), Some(en), "the English layer is the active one");
    assert!(st.selected_layers().iter().any(|id| id.0 == ja), "the Japanese layer is selected too");
    assert!(crate::menus::is_enabled(&app, kana));
    assert_eq!(checked(&app, kana), Some(true), "checked: the selected Japanese layer has Kana on");
    menu(&mut app, &ctx, kana, json!({})).unwrap();
    assert_eq!(checked(&app, kana), Some(false), "the click turned it off, and the row says so");
    menu(&mut app, &ctx, kana, json!({})).unwrap();
    assert_eq!(checked(&app, kana), Some(true), "and the next click back on");
}
