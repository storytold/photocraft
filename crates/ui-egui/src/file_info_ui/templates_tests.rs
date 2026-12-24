//! #13842 native File Info drafts, authored metadata, and scripted platform pickers.
#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;

use craft::host::ScriptedFiles;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::app::framework::BuildApp as _;

fn packet(title: &str, extra: &str) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:test="https://example.invalid/file-info-template/"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">{title}</rdf:li></rdf:Alt></dc:title>{extra}</rdf:Description></rdf:RDF></x:xmpmeta>"#
    )
}

fn app() -> (Box<PhotocraftApp>, tempfile::TempDir, Arc<ScriptedFiles>) {
    let dir = tempfile::tempdir().unwrap();
    let files = Arc::new(ScriptedFiles::held());
    let services = crate::Services { settings: Some(craft::settings::SettingsStore::open_at(dir.path())), files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width":16,"height":12,"name":"Template sample.psd"})).unwrap();
    app.session
        .edit("Synthetic metadata", |doc, _| {
            doc.metadata.xmp = Some(packet("Opening", "<test:opaque>Retain unknown</test:opaque>").into());
            Ok(())
        })
        .unwrap();
    app.sync_views();
    crate::file_info_ui::open(&mut app).unwrap();
    (app, dir, files)
}

fn draft(app: &PhotocraftApp) -> &FileInfoDialog {
    app.framework.dialogs.get::<FileInfoDialog>().unwrap()
}

fn set_title(app: &mut PhotocraftApp, title: &str) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, dialog_id(COMMAND), "title", json!(title)).unwrap();
}

#[test]
fn file_info_templates_export_uses_unsaved_draft_picker_folder_and_full_packet() {
    let (mut app, dir, files) = app();
    let opening = app.session.active().unwrap().doc.metadata.xmp.clone();
    let steps = app.session.active().unwrap().history.past_len();
    let recorded = app.session.journal.len();
    set_title(&mut app, "Unsaved title");
    let owner = owner(&app).unwrap();
    choose(&mut app, owner, Choice::Export).unwrap();
    let request = files.requests().pop().unwrap();
    assert_eq!(request.title.as_deref(), Some("Export Template"));
    assert_eq!(request.file_name.as_deref(), Some("Template sample.xmp"));
    assert_eq!(request.directory, Some(dir.path().join("Metadata Templates")));
    assert_eq!(request.filters[0].extensions, ["xmp"]);
    let path = dir.path().join("Metadata Templates").join("Exported.xmp");
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    app.poll_file_dialog();
    let exported = std::fs::read_to_string(&path).unwrap();
    assert_eq!(photocraft_engine::file_cmds::read_file_info(Some(&exported))["title"], "Unsaved title");
    assert!(exported.contains("Retain unknown"));
    assert_eq!(draft(&app).templates.files, [("Exported".to_owned(), path.to_str().unwrap().to_owned())]);
    assert_eq!(app.session.active().unwrap().doc.metadata.xmp, opening);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    assert_eq!(app.session.journal.len(), recorded, "an export writes a file and is never a replayable step");
}

#[test]
fn an_export_is_not_reported_as_failed_when_the_list_cannot_be_refreshed_after_it() {
    let (mut app, dir, files) = app();
    let owner = owner(&app).unwrap();
    choose(&mut app, owner, Choice::Export).unwrap();
    // The folder cannot be listed any more by the time the file is written elsewhere.
    let folder = dir.path().join("Metadata Templates");
    std::fs::remove_dir(&folder).unwrap();
    std::fs::write(&folder, "not a folder").unwrap();
    let path = dir.path().join("Elsewhere.xmp");
    app.ui.status_error = false;
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    app.poll_file_dialog();
    assert!(path.exists(), "the template was written");
    assert!(draft(&app).templates.error.is_none());
    assert!(!app.ui.status_error);
}

#[test]
fn file_info_templates_import_cancel_keeps_the_draft_and_ok_waits_for_parent_ok() {
    let (mut app, dir, files) = app();
    let ctx = app.ctx().clone();
    let opening = app.session.active().unwrap().doc.metadata.xmp.clone();
    let steps = app.session.active().unwrap().history.past_len();
    let path = dir.path().join("Imported.xmp");
    std::fs::write(&path, packet("Imported", "<test:other>Template property</test:other>")).unwrap();
    set_title(&mut app, "Unsaved title");
    let opening_owner = owner(&app).unwrap();
    choose(&mut app, opening_owner, Choice::Import).unwrap();
    assert_eq!(files.requests().last().unwrap().title.as_deref(), Some("Import Template"));
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    app.poll_file_dialog();
    assert_eq!(app.framework.dialogs.get::<ImportOptions>().unwrap().fields.text("mode"), Some("replaceAll"));
    crate::dialogs::cancel(&mut app, &ctx, dialog_id(IMPORT)).unwrap();
    assert_eq!(draft(&app).fields.text("title"), Some("Unsaved title"));
    assert!(draft(&app).templates.packet.is_none());
    import_path(&mut app, opening_owner, path.to_str().unwrap().into()).unwrap();
    app.framework.dialogs.set_json_field(&ctx, dialog_id(IMPORT), "mode", json!("replaceMatching")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog_id(IMPORT)).unwrap();
    assert_eq!(draft(&app).fields.text("title"), Some("Imported"));
    assert!(draft(&app).templates.packet.as_deref().unwrap().contains("Retain unknown"));
    assert_eq!(app.session.active().unwrap().doc.metadata.xmp, opening);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    crate::dialogs::cancel(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
    assert_eq!(app.session.active().unwrap().doc.metadata.xmp, opening, "parent Cancel discards imported unknown properties too");

    crate::file_info_ui::open(&mut app).unwrap();
    let owner = owner(&app).unwrap();
    import_path(&mut app, owner, path.to_str().unwrap().into()).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog_id(IMPORT)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
    assert!(!app.framework.dialogs.is_open::<FileInfoDialog>());
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("File Info"));
    assert_eq!(app.run(COMMAND, json!({})).unwrap()["title"], "Imported");
    assert!(!app.session.active().unwrap().doc.metadata.xmp.as_deref().unwrap().contains("Retain unknown"), "default replace-all clears old properties");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.metadata.xmp, opening);
}

#[test]
fn file_info_templates_delayed_export_cannot_write_for_a_reopened_dialog() {
    let (mut app, dir, files) = app();
    let ctx = app.ctx().clone();
    let owner = owner(&app).unwrap();
    choose(&mut app, owner, Choice::Export).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
    crate::file_info_ui::open(&mut app).unwrap();
    let path = dir.path().join("must-not-write.xmp");
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    app.poll_file_dialog();
    assert!(!path.exists());
    assert_eq!(draft(&app).fields.text("title"), Some("Opening"));
}

#[test]
fn file_info_templates_delayed_export_rechecks_current_command_authority() {
    let (mut app, dir, files) = app();
    let owner = owner(&app).unwrap();
    choose(&mut app, owner, Choice::Export).unwrap();
    app.session.authorize = Some(|_, _| Err(photocraft_engine::EngineError::Other("template access denied".into())));
    let path = dir.path().join("denied.xmp");
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    app.poll_file_dialog();
    assert!(!path.exists());
    assert!(draft(&app).templates.error.as_deref().unwrap().contains("template access denied"));
    assert_eq!(draft(&app).fields.text("title"), Some("Opening"));
}

#[test]
fn file_info_templates_denied_directory_write_leaves_no_folder_or_picker_request() {
    let (mut app, dir, files) = app();
    let folder = dir.path().join("Metadata Templates");
    assert!(!folder.exists());
    app.session.authorize =
        Some(
            |_, params| {
                if params["template"]["action"] == "export" { Err(photocraft_engine::EngineError::Other("template write denied".into())) } else { Ok(()) }
            },
        );
    let owner = owner(&app).unwrap();
    assert!(choose(&mut app, owner, Choice::Export).unwrap_err().contains("template write denied"));
    assert!(!folder.exists());
    assert!(files.requests().is_empty());
    assert_eq!(draft(&app).fields.text("title"), Some("Opening"));
}

#[test]
fn file_info_templates_directory_permission_does_not_replace_destination_permission() {
    let (mut app, dir, files) = app();
    app.session.authorize = Some(|_, params| {
        if params["template"]["path"].as_str().is_some_and(|path| path.ends_with(".xmp")) {
            Err(photocraft_engine::EngineError::Other("destination denied".into()))
        } else {
            Ok(())
        }
    });
    let owner = owner(&app).unwrap();
    choose(&mut app, owner, Choice::Export).unwrap();
    assert!(dir.path().join("Metadata Templates").is_dir());
    let path = dir.path().join("denied.xmp");
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    app.poll_file_dialog();
    assert!(!path.exists());
    assert!(draft(&app).templates.error.as_deref().unwrap().contains("destination denied"));
}

fn capture(h: &mut Harness<'_, Box<PhotocraftApp>>, name: &str) {
    if let Some(dir) = std::env::var_os("PHOTOCRAFT_FILE_INFO_TEMPLATE_SNAPSHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
        std::fs::write(dir.join(format!("{name}.tree.txt")), format!("{h:#?}")).unwrap();
    }
}

#[test]
fn file_info_templates_footer_exposes_unavailable_empty_entry_and_three_import_radios() {
    let (app, dir, _) = app();
    let snapshots = std::env::var_os("PHOTOCRAFT_FILE_INFO_TEMPLATE_SNAPSHOTS").is_some();
    let _gpu = snapshots.then(photocraft_testkit::gpu_lock);
    let builder = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).with_max_steps(64);
    let builder = if snapshots { builder.wgpu() } else { builder };
    let mut h = builder.build_app(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, "Template Folder").click();
    h.run_steps(4);
    assert!(h.get_by_label("No Templates Found").accesskit_node().is_disabled());
    capture(&mut h, "01-no-templates");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, dialog_id(COMMAND)).unwrap();
    let folder = dir.path().join("Metadata Templates");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("fixture.xmp");
    std::fs::write(&path, packet("Picked", "")).unwrap();
    crate::file_info_ui::open(h.state_mut()).unwrap();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, "Template Folder").click();
    h.run_steps(4);
    capture(&mut h, "02-saved-template-menu");
    h.get_by_label("fixture").click();
    h.run_steps(4);
    for label in [
        "Clear existing properties and replace with template properties",
        "Keep original metadata, but replace matching properties from template",
        "Keep original metadata, but append matching properties from template",
    ] {
        h.get_by_role_and_label(Role::RadioButton, label);
    }
    assert!(h.state().framework.dialogs.is_open::<FileInfoDialog>());
    capture(&mut h, "03-import-options");
    crate::dialogs::cancel(h.state_mut(), &ctx, dialog_id(IMPORT)).unwrap();
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Template Folder").accesskit_node().value().as_deref(), Some("fixture"));
    assert_eq!(draft(h.state()).fields.text("title"), Some("Opening"), "Import Options Cancel keeps the pending fields");
    capture(&mut h, "04-last-picked-template");
    crate::dialogs::cancel(h.state_mut(), &ctx, dialog_id(COMMAND)).unwrap();
    crate::file_info_ui::open(h.state_mut()).unwrap();
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Template Folder").accesskit_node().value().as_deref(), Some("fixture"));
    assert!(!h.state().framework.dialogs.is_open::<ImportOptions>(), "restoring a selection does not import it again");
    assert_eq!(draft(h.state()).fields.text("title"), Some("Opening"));
    assert!(draft(h.state()).templates.packet.is_none());
    crate::dialogs::cancel(h.state_mut(), &ctx, dialog_id(COMMAND)).unwrap();
    std::fs::remove_file(&path).unwrap();
    crate::file_info_ui::open(h.state_mut()).unwrap();
    h.run_steps(4);
    let shown = h.get_by_role_and_label(Role::ComboBox, "Template Folder").accesskit_node().value();
    assert_eq!(shown.as_deref(), Some("Template Folder"), "a deleted template is not shown as the last pick");
}

#[test]
fn keyboard_preview_does_not_open_a_template_picker_until_committed() {
    let (app, _, files) = app();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .build_app(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, "Template Folder").focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    assert!(files.requests().is_empty(), "closed-field stepping must not open a picker");
    h.get_by_role_and_label(Role::ComboBox, "Template Folder").click();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    assert!(files.requests().is_empty(), "the keyboard proposal must not open an importer");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let requests = files.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].title.as_deref(), Some("Import Template"));
    files.answer(Picked::Paths(Vec::new())).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, "Template Folder").click();
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(files.requests().len(), 2, "picking the entry the dropdown already shows runs it again");
}

#[test]
fn undoing_an_import_with_identical_basic_fields_restores_the_whole_packet() {
    let (app, dir, _) = app();
    let opening = app.session.active().unwrap().doc.metadata.xmp.clone();
    let path = dir.path().join("Opaque.xmp");
    std::fs::write(&path, packet("Opening", "<test:other>Imported only</test:other>")).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .build_app(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let ctx = h.ctx.clone();
    let owner = owner(h.state()).unwrap();
    import_path(h.state_mut(), owner, path.to_str().unwrap().into()).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog_id(IMPORT)).unwrap();
    h.run_steps(4);
    assert!(draft(h.state()).templates.packet.as_deref().unwrap().contains("Imported only"));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(4);
    assert!(draft(h.state()).templates.packet.is_none());
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog_id(COMMAND)).unwrap();
    assert_eq!(h.state().session.active().unwrap().doc.metadata.xmp, opening);
}

/// A template whose keywords are a list of another kind than the document's cannot be appended.
fn keywords(list: &str) -> String {
    packet("Opening", &format!("<dc:subject><rdf:{list}><rdf:li>word</rdf:li></rdf:{list}></dc:subject>"))
}

#[test]
fn a_refused_import_keeps_import_options_open_and_tells_the_caller() {
    let (mut app, dir, _) = app();
    let ctx = app.ctx().clone();
    app.session
        .edit("Keywords", |doc, _| {
            doc.metadata.xmp = Some(keywords("Bag").into());
            Ok(())
        })
        .unwrap();
    let path = dir.path().join("Sequence.xmp");
    std::fs::write(&path, keywords("Seq")).unwrap();
    let owner = owner(&app).unwrap();
    import_path(&mut app, owner, path.to_str().unwrap().into()).unwrap();
    app.framework.dialogs.set_json_field(&ctx, dialog_id(IMPORT), "mode", json!("append")).unwrap();
    assert!(crate::dialogs::confirm(&mut app, &ctx, dialog_id(IMPORT)).is_err());
    assert!(app.framework.dialogs.is_open::<ImportOptions>());
    assert!(draft(&app).templates.packet.is_none());
    app.framework.dialogs.set_json_field(&ctx, dialog_id(IMPORT), "mode", json!("replaceMatching")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog_id(IMPORT)).unwrap();
    assert!(!app.framework.dialogs.is_open::<ImportOptions>());
    assert!(draft(&app).templates.packet.is_some());
}

#[test]
fn a_new_choice_drops_the_error_of_the_last_one() {
    let (mut app, dir, _) = app();
    let bad = dir.path().join("bad.xmp");
    std::fs::write(&bad, "not XML").unwrap();
    let pick = |app: &mut PhotocraftApp, choice| {
        app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(dialog_id(COMMAND)).unwrap().templates.pending = Some(choice);
        take(app);
    };
    pick(&mut app, Choice::Saved(bad.to_str().unwrap().into()));
    assert!(draft(&app).templates.error.is_some());
    pick(&mut app, Choice::Import);
    assert!(draft(&app).templates.error.is_none());
}

#[test]
fn opening_file_info_and_importing_records_no_action_steps() {
    let (mut app, dir, _) = app();
    let ctx = app.ctx().clone();
    let path = dir.path().join("Imported.xmp");
    std::fs::write(&path, packet("Imported", "")).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
    let recorded = app.session.journal.len();
    crate::file_info_ui::open(&mut app).unwrap();
    let owner = owner(&app).unwrap();
    import_path(&mut app, owner, path.to_str().unwrap().into()).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog_id(IMPORT)).unwrap();
    assert_eq!(app.session.journal.len(), recorded, "only the accepted File Info edit is a step");
    crate::dialogs::confirm(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
    assert_eq!(app.session.journal.len(), recorded + 1);
    // The step names what was imported, never the packet it made: played on another document it
    // merges into that document's own metadata.
    let (id, params) = app.session.journal.last().unwrap();
    assert_eq!(id, COMMAND);
    assert!(params.get("packet").is_none());
    assert_eq!(params["imports"][0]["mode"], "replaceAll");
    assert!(params["imports"][0]["packet"].as_str().unwrap().contains("Imported"));
}

/// A document's packet with an author and one keyword.
fn person(author: &str, keyword: &str) -> String {
    packet(
        "Opening",
        &format!("<dc:creator><rdf:Seq><rdf:li>{author}</rdf:li></rdf:Seq></dc:creator><dc:subject><rdf:Bag><rdf:li>{keyword}</rdf:li></rdf:Bag></dc:subject>"),
    )
}

/// Records importing `template` in `mode` on a document by Ann, then plays the step on one by Bob:
/// the author, keywords and title the import does not set stay Bob's own, and the step does not
/// carry Ann's.
fn record_on_ann_and_play_on_bob(mode: &str, template: &str) -> (Value, Value) {
    let (mut app, dir, _) = app();
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
    app.session
        .edit("Ann", |doc, _| {
            doc.metadata.xmp = Some(person("Ann", "a").into());
            Ok(())
        })
        .unwrap();
    app.sync_views();
    let path = dir.path().join("Template.xmp");
    std::fs::write(&path, template).unwrap();
    crate::file_info_ui::open(&mut app).unwrap();
    let owner = owner(&app).unwrap();
    import_path(&mut app, owner, path.to_str().unwrap().into()).unwrap();
    app.framework.dialogs.set_json_field(&ctx, dialog_id(IMPORT), "mode", json!(mode)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog_id(IMPORT)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
    let (_, params) = app.session.journal.last().unwrap().clone();
    for key in ["title", "author", "description", "authorTitle"] {
        assert!(params.get(key).is_none(), "{key} is not part of the recorded step: {params}");
    }
    app.run("file.new", json!({"width":16,"height":12,"name":"Bob.psd"})).unwrap();
    app.session
        .edit("Bob", |doc, _| {
            doc.metadata.xmp = Some(person("Bob", "b").into());
            Ok(())
        })
        .unwrap();
    app.run(COMMAND, params).unwrap();
    let played = app.run(COMMAND, json!({})).unwrap();
    (played["author"].clone(), played["keywords"].clone())
}

const COPYRIGHT_ONLY: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:rights><rdf:Alt><rdf:li xml:lang="x-default">Template notice</rdf:li></rdf:Alt></dc:rights><dc:subject><rdf:Bag><rdf:li>t</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>"#;

#[test]
fn a_recorded_import_that_keeps_the_original_metadata_keeps_the_played_documents_own() {
    let (author, keywords) = record_on_ann_and_play_on_bob("replaceMatching", COPYRIGHT_ONLY);
    assert_eq!(author, "Bob");
    assert_eq!(keywords, json!(["t"]), "the template's keywords replace the matching property, Ann's never arrive");
    let (author, keywords) = record_on_ann_and_play_on_bob("append", COPYRIGHT_ONLY);
    assert_eq!(author, "Bob");
    assert_eq!(keywords, json!(["b", "t"]), "the template's keywords extend Bob's, Ann's never arrive");
}

#[test]
fn ok_after_an_import_keeps_a_value_the_document_got_while_the_dialog_was_open() {
    for changed_before_import in [true, false] {
        for mode in ["replaceMatching", "append"] {
            let (mut app, dir, _) = app();
            let ctx = app.ctx().clone();
            let path = dir.path().join("Template.xmp");
            std::fs::write(&path, COPYRIGHT_ONLY).unwrap();
            let change = json!({"author":"Newer","title":"Newer title"});
            if changed_before_import {
                app.run(COMMAND, change.clone()).unwrap();
            }
            let owner = owner(&app).unwrap();
            app.framework.dialogs.set_json_field(&ctx, dialog_id(COMMAND), "authorTitle", json!("Typed first")).unwrap();
            import_path(&mut app, owner, path.to_str().unwrap().into()).unwrap();
            app.framework.dialogs.set_json_field(&ctx, dialog_id(IMPORT), "mode", json!(mode)).unwrap();
            crate::dialogs::confirm(&mut app, &ctx, dialog_id(IMPORT)).unwrap();
            if !changed_before_import {
                app.run(COMMAND, change).unwrap();
            }
            app.framework.dialogs.set_json_field(&ctx, dialog_id(COMMAND), "description", json!("Typed")).unwrap();
            crate::dialogs::confirm(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
            let case = format!("{mode}, changed before the import: {changed_before_import}");
            let (_, params) = app.session.journal.last().unwrap();
            assert!(params.get("author").is_none() && params.get("title").is_none(), "{case}: {params}");
            let info = app.run(COMMAND, json!({})).unwrap();
            assert_eq!(info["authorTitle"], "Typed first", "{case}: the user's own edit is written");
            assert_eq!((&info["author"], &info["title"]), (&json!("Newer"), &json!("Newer title")), "{case}");
            assert_eq!(info["description"], "Typed", "{case}: the user's own edit is written");
            assert_eq!(info["copyright"], "Template notice", "{case}");
        }
    }
}

/// The opening document's metadata with Photoshop History text, which a template may not have.
fn history_packet() -> String {
    packet("Opening", "<photoshop:History>Old history</photoshop:History>")
        .replace("xmlns:test=", "xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\" xmlns:test=")
}

#[test]
fn an_import_and_its_undo_move_the_history_page_with_the_draft() {
    let (mut app, dir, _) = app();
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
    app.session
        .edit("History text", |doc, _| {
            doc.metadata.xmp = Some(history_packet().into());
            Ok(())
        })
        .unwrap();
    crate::file_info_ui::open(&mut app).unwrap();
    assert_eq!(draft(&app).history, "Old history");
    let path = dir.path().join("Without history.xmp");
    std::fs::write(&path, packet("Imported", "")).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .build_app(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let ctx = h.ctx.clone();
    let owner = owner(h.state()).unwrap();
    import_path(h.state_mut(), owner, path.to_str().unwrap().into()).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog_id(IMPORT)).unwrap();
    h.run_steps(4);
    assert_eq!(draft(h.state()).history, "", "Clear existing properties leaves no History text to show");
    assert_eq!(draft(h.state()).json_fields().unwrap()["history"], "");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run_steps(4);
    assert!(draft(h.state()).templates.imports.is_empty());
    assert_eq!(draft(h.state()).history, "Old history", "Undo goes back to the document's own pages");
}

#[test]
fn a_client_that_may_not_list_templates_opens_file_info_without_an_error() {
    let (mut app, _, _) = app();
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
    app.services.automation_command =
        Some(Box::new(
            |_, params| {
                if params.get("template").is_some() { Err(photocraft_engine::EngineError::Other("templates denied".into())) } else { Ok(()) }
            },
        ));
    app.automation_input = true;
    app.ui.status_error = false;
    crate::file_info_ui::open(&mut app).unwrap();
    assert!(draft(&app).templates.error.is_none());
    assert!(!app.ui.status_error, "the refused listing is not reported in the status bar");
}

fn deny_templates(_: &str, params: &Value) -> photocraft_engine::Result<()> {
    if params.get("template").is_some() { Err(photocraft_engine::EngineError::Other("ambient filesystem paths".into())) } else { Ok(()) }
}

#[test]
fn a_control_client_whose_session_gate_refuses_the_listing_leaves_no_status_error() {
    let (mut app, _, _) = app();
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, dialog_id(COMMAND)).unwrap();
    // A control request installs the gate on the session without marking the input as automated.
    app.session.authorize = Some(deny_templates);
    app.automation_input = false;
    app.ui.status_error = false;
    crate::file_info_ui::open(&mut app).unwrap();
    app.session.authorize = None;
    assert!(draft(&app).templates.files.is_empty());
    assert!(draft(&app).templates.error.is_none());
    assert!(!app.ui.status_error);
}
