//! #33131: a save while the Curvature Pen is drawing writes the path drawn so far, and drawing carries on.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Key, Modifiers};
use photocraft_doc::vector::{Knot, Subpath};
use serde_json::json;

use crate::canvas::testing;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// A document with the Curvature Pen in `mode`, and the bytes the last save wrote.
fn app(mode: craft::draw::ui::VectorMode) -> (Box<PhotocraftApp>, Rc<RefCell<Vec<u8>>>) {
    let file = Rc::new(RefCell::new(Vec::new()));
    let (menu, automation) = (file.clone(), file.clone());
    let services = Services {
        export: Some(Box::new(|doc, path, _| photocraft_io::export(doc, path, &Default::default()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string()))),
        write: Some(Box::new(move |_, bytes| {
            *menu.borrow_mut() = bytes.to_vec();
            Ok(())
        })),
        automation_write: Some(Box::new(move |_, bytes| {
            *automation.borrow_mut() = bytes.to_vec();
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.session.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::CurvaturePen;
    app.ui.tool_options.vector_mode = mode;
    (app, file)
}

fn click(app: &mut PhotocraftApp, x: f64, y: f64) {
    testing::click(app, [x, y], Modifiers::NONE);
}

fn three_anchors(app: &mut PhotocraftApp) {
    for (x, y) in [(10.0, 30.0), (25.0, 15.0), (40.0, 30.0)] {
        click(app, x, y);
    }
}

/// The anchor count of each subpath of the Work Path in the written file.
fn saved_anchors(file: &RefCell<Vec<u8>>) -> Vec<usize> {
    let doc = photocraft_io::import("x.psd", &file.borrow()).unwrap().document;
    doc.work_path.map_or_else(Vec::new, |p| counts(&p.subpaths))
}

fn counts(subpaths: &[Subpath]) -> Vec<usize> {
    subpaths.iter().map(|s| s.knots.len()).collect()
}

fn work(app: &PhotocraftApp) -> Vec<Subpath> {
    app.session.active().unwrap().doc.work_path.as_ref().map_or_else(Vec::new, |p| p.subpaths.clone())
}

fn menu(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap();
}

#[test]
fn a_save_writes_the_path_being_drawn_and_drawing_carries_on() {
    // The curve as drawn without a save.
    let (mut plain, _) = app(craft::draw::ui::VectorMode::Path);
    three_anchors(&mut plain);
    click(&mut plain, 55.0, 15.0);
    testing::key(&mut plain, Key::Escape, Modifiers::NONE);

    for automation in [true, false] {
        let (mut app, file) = app(craft::draw::ui::VectorMode::Path);
        three_anchors(&mut app);
        if automation {
            app.save_automation(Some("x.psd".into())).unwrap();
        } else {
            menu(&mut app, "file.save", json!({"path": "x.psd"}));
        }
        assert_eq!(saved_anchors(&file), [3], "automation {automation}");
        assert!(!app.session.active().unwrap().is_dirty(), "the document is what the file holds");

        // The next anchor joins the same path, which bends as if it had not been saved.
        click(&mut app, 55.0, 15.0);
        let shown = super::overlay::shown_paths(&app, &app.session.active().unwrap().doc, super::overlay::shows_anchors(app.ui.tool), false);
        let anchors: usize = shown.iter().flat_map(|(_, p)| &p.subpaths).map(|s| s.knots.len()).sum();
        assert_eq!(anchors, 4, "the saved curve does not show under the one being drawn");
        testing::key(&mut app, Key::Escape, Modifiers::NONE);
        assert!(!app.ui.status_error, "{}", app.ui.status);
        assert_eq!(work(&app), work(&plain), "automation {automation}");
    }
}

#[test]
fn undo_after_a_save_takes_back_one_anchor_at_a_time() {
    let (mut app, file) = app(craft::draw::ui::VectorMode::Path);
    three_anchors(&mut app);
    app.save_automation(Some("x.psd".into())).unwrap();
    click(&mut app, 55.0, 15.0);
    for left in [3, 2] {
        menu(&mut app, "edit.undo", json!({}));
        assert_eq!(app.ui.pen.as_ref().map(|p| p.draft.knots.len()), Some(left));
    }
    // Saved again, the file has what is left, and ending the path unchanged adds no step.
    app.save_automation(Some("x.psd".into())).unwrap();
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    assert_eq!((saved_anchors(&file), counts(&work(&app))), (vec![2], vec![2]));
    assert!(!app.session.active().unwrap().is_dirty());
}

/// A save under another name renames the document, so Undo hands earlier states back as copies: the earlier save's step
/// is still the Pen's, also after a further anchor and save.
#[test]
fn undo_goes_past_a_save_made_under_another_name() {
    let (mut app, _) = app(craft::draw::ui::VectorMode::Path);
    three_anchors(&mut app);
    app.save_automation(Some("one.psd".into())).unwrap();
    click(&mut app, 55.0, 15.0);
    app.save_automation(Some("two.psd".into())).unwrap();
    let drawn = |app: &PhotocraftApp| app.ui.pen.as_ref().map(|p| p.draft.knots.len());
    menu(&mut app, "edit.undo", json!({}));
    assert_eq!(drawn(&app), Some(3));
    // This save's step must not make the Pen forget the first one.
    click(&mut app, 65.0, 30.0);
    app.save_automation(Some("two.psd".into())).unwrap();
    for left in [3, 2] {
        menu(&mut app, "edit.undo", json!({}));
        assert_eq!(drawn(&app), Some(left));
    }
}

/// Cancelling the save dialog leaves the document alone, and removing every anchor removes what was drawn and saved.
#[test]
fn a_save_that_does_not_happen_and_a_removed_path_leave_nothing_behind() {
    let (mut app, _) = app(craft::draw::ui::VectorMode::Path);
    three_anchors(&mut app);
    let ctx = app.ctx().clone();
    // The anchors are in the document as they are placed (#12752): the cancelled save must leave it as it was.
    let state = |app: &PhotocraftApp| (counts(&work(app)), app.session.active().unwrap().history.past_len());
    let before = state(&app);
    // No file picker here: the save ends before it has a path.
    let _ = crate::menus::invoke(&mut app, &ctx, "file.saveAs", json!({}));
    assert_eq!(state(&app), before);
    assert_eq!(app.ui.pen.as_ref().map(|p| p.draft.knots.len()), Some(3), "drawing goes on");
    app.save_automation(Some("x.psd".into())).unwrap();
    assert_eq!(counts(&work(&app)), [3]);
    for _ in 0..3 {
        testing::key(&mut app, Key::Backspace, Modifiers::NONE);
    }
    assert!(app.ui.pen.is_none());
    assert_eq!(counts(&work(&app)), Vec::<usize>::new());
}

/// A path the document refuses stops the save: no file is written without it.
#[test]
fn a_refused_path_stops_the_save_and_stays_with_the_pen() {
    let (mut app, file) = app(craft::draw::ui::VectorMode::Path);
    three_anchors(&mut app);
    app.ui.pen.as_mut().unwrap().draft.knots[1].anchor.x = 1e40;
    let steps = app.session.active().unwrap().history.past_len();
    assert!(app.save_automation(Some("x.psd".into())).is_err());
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    assert!(file.borrow().is_empty());
    assert_eq!(app.ui.pen.as_ref().map(|p| p.draft.knots.len()), Some(3));
}

/// A save with no `path` of a document with no file, or with a flat one, is refused whatever the document holds: the
/// drawing stays the Pen's.
#[test]
fn a_save_without_a_path_or_a_file_leaves_the_drawing_alone() {
    for mode in [craft::draw::ui::VectorMode::Path, craft::draw::ui::VectorMode::Shape] {
        for own in [None, Some("flat.png")] {
            let (mut app, file) = app(mode);
            app.session.active_mut().unwrap().path = own.map(String::from);
            three_anchors(&mut app);
            let (steps, layers) = (app.session.active().unwrap().history.past_len(), app.session.active().unwrap().doc.layers.len());
            assert!(app.save_automation(None).is_err());
            let st = app.session.active().unwrap();
            assert_eq!((st.history.past_len(), st.doc.layers.len()), (steps, layers), "{own:?}");
            assert!(file.borrow().is_empty());
            assert_eq!(app.ui.pen.as_ref().map(|p| (p.draft.knots.len(), p.saved)), Some((3, false)));
        }
    }
}

/// The control API's format options dialog is a Save As too: what it writes has the path being drawn.
#[test]
fn a_save_through_the_format_options_dialog_writes_the_path_being_drawn() {
    let (mut app, file) = app(craft::draw::ui::VectorMode::Path);
    three_anchors(&mut app);
    let ctx = app.ctx().clone();
    crate::dialogs::format_prompts::open(&mut app, &ctx, &json!({"format": "tiff", "path": "x.tif"})).unwrap();
    crate::dialogs::format_prompts::confirm(&mut app, &ctx);
    assert!(!file.borrow().is_empty());
    assert_eq!(counts(&work(&app)), [3]);
}

/// A draft another document's tab has open is not committed or cancelled by a save that refocused its own document.
#[test]
fn a_save_leaves_the_drawing_of_another_document_alone() {
    let (mut app, _) = app(craft::draw::ui::VectorMode::Path);
    three_anchors(&mut app);
    let drawn = app.session.active().unwrap().doc.id;
    app.session.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    assert_ne!(app.session.active().unwrap().doc.id, drawn);
    let steps: Vec<usize> = app.session.documents().iter().map(|st| st.history.past_len()).collect();
    crate::vector_ui::save_draft(&mut app).unwrap();
    assert_eq!(app.ui.pen.as_ref().map(|p| (p.draft.knots.len(), p.saved)), Some((3, false)));
    assert_eq!(app.session.documents().iter().map(|st| st.history.past_len()).collect::<Vec<_>>(), steps);
}

/// Anchors a live Work Path refused are in the draft only: the save stops with the refusal rather than write without them.
#[test]
fn a_refused_live_anchor_stops_the_save() {
    let (mut app, file) = app(craft::draw::ui::VectorMode::Path);
    app.ui.tool = Tool::Pen;
    three_anchors(&mut app);
    assert!(app.ui.pen.as_ref().is_some_and(|p| p.live_path), "the Pen draws the Work Path live");
    app.ui.pen.as_mut().unwrap().draft.knots[1].anchor.x = 1e40;
    let steps = app.session.active().unwrap().history.past_len();
    assert!(app.save_automation(Some("x.psd".into())).is_err());
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    assert!(file.borrow().is_empty());
}

/// In Shape mode the drawn path is a shape layer in the file, and closing it later changes that layer.
#[test]
fn a_shape_being_drawn_stays_one_layer_across_a_save() {
    let (mut app, file) = app(craft::draw::ui::VectorMode::Shape);
    let layers = app.session.active().unwrap().doc.layers.len();
    three_anchors(&mut app);
    app.save_automation(Some("x.psd".into())).unwrap();
    let saved = photocraft_io::import("x.psd", &file.borrow()).unwrap().document;
    let anchors = saved.layers.iter().find_map(|l| if let photocraft_doc::LayerContent::Shape(s) = &l.content { Some(counts(&s.path.subpaths)) } else { None });
    assert_eq!((saved.layers.len(), anchors), (layers + 1, Some(vec![3])), "the file has the shape layer");
    click(&mut app, 10.0, 30.0);
    let st = app.session.active().unwrap();
    assert!(app.ui.pen.is_none(), "the click on the first anchor closed the path");
    assert_eq!(st.doc.layers.len(), layers + 1);
    let photocraft_doc::LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("no shape layer") };
    assert_eq!(shape.path.subpaths.iter().map(|s| (s.closed, s.knots.len())).collect::<Vec<_>>(), [(true, 3)]);
}

/// Saving the contents of a smart object, by Save or by Save Contents, holds the path and keeps it being drawn.
#[test]
fn saving_smart_object_contents_keeps_the_path_being_drawn() {
    for id in ["file.save", photocraft_engine::actions_cmds::SAVE_CONTENTS] {
        let (mut app, _) = app(craft::draw::ui::VectorMode::Path);
        menu(&mut app, "layer.smartObjects.convertToSmartObject", json!({}));
        app.session.execute("layer.smartObjects.editContents", json!({})).unwrap();
        app.sync_views();
        three_anchors(&mut app);
        assert_eq!(app.ui.pen.as_ref().map(|p| p.draft.knots.len()), Some(3));
        menu(&mut app, id, json!({}));
        assert_eq!(counts(&work(&app)), [3], "{id}");
        click(&mut app, 55.0, 15.0);
        testing::key(&mut app, Key::Escape, Modifiers::NONE);
        assert_eq!(counts(&work(&app)), [4], "{id}");
    }
}

/// A Save a Copy over the document's own PSD can change the choice of a merged image, which leaves the document another
/// allocation: the path being drawn follows it there, and the next click joins it. Also when the engine runs the copy as
/// a step of a script file, started by itself or by an action.
#[test]
fn a_scripted_copy_over_the_documents_own_psd_keeps_the_path_being_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("own.psd").to_string_lossy().into_owned();
    std::fs::write(&own, b"").unwrap();
    let copy = json!({"path": own, "overwrite": true, "maximizeCompatibility": false});
    let script = dir.path().join("copy.json").to_string_lossy().into_owned();
    std::fs::write(&script, json!([["file.saveACopy", copy]]).to_string()).unwrap();
    let routes = [("file.saveACopy", copy.clone()), ("file.scripts.browse", json!({"path": script})), ("actions.play", json!({"action": "Copy"}))];
    for (id, params) in routes {
        let (mut app, _) = app(craft::draw::ui::VectorMode::Path);
        app.session.active_mut().unwrap().path = Some(own.clone());
        if id == "actions.play" {
            app.run("actions.record", json!({"name": "Copy"})).unwrap();
            app.run("file.scripts.browse", json!({"path": script})).unwrap();
            app.run("actions.stop", json!({})).unwrap();
        }
        app.session.active_mut().unwrap().note_merged_image(&own, true);
        app.sync_views();
        three_anchors(&mut app);
        app.run(id, params).unwrap();
        assert_eq!(app.session.active().unwrap().doc.file_encoding.psd_merged_image, Some(false), "{id}: the copy changed the choice");
        app.sync_views();
        assert!(!app.ui.status_error, "{id}: {}", app.ui.status);
        assert_eq!(app.ui.pen.as_ref().map(|p| p.draft.knots.len()), Some(3), "{id}: the path is still the Pen's");
        click(&mut app, 55.0, 15.0);
        testing::key(&mut app, Key::Escape, Modifiers::NONE);
        assert_eq!(counts(&work(&app)), [4], "{id}");
        assert!(!app.ui.status_error, "{id}: {}", app.ui.status);
    }
}

/// A save over the document's own PSD that changes the choice of a merged image leaves the document another allocation
/// at the same revision: it is still the same open document, so the Paths panel keeps the selected saved path and
/// Direct Selection keeps its anchors.
#[test]
fn a_save_over_the_documents_own_psd_keeps_the_selected_saved_path() {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("own.psd").to_string_lossy().into_owned();
    std::fs::write(&own, b"").unwrap();
    let routes = [
        ("file.save", json!({"path": own, "maximizeCompatibility": false})),
        ("file.saveACopy", json!({"path": own, "overwrite": true, "maximizeCompatibility": false})),
    ];
    for (id, params) in routes {
        let (mut app, _) = app(craft::draw::ui::VectorMode::Path);
        app.session.active_mut().unwrap().path = Some(own.clone());
        let path = photocraft_doc::vector::Path {
            subpaths: vec![Subpath {
                closed: true,
                knots: vec![Knot::corner(10.0, 10.0), Knot::corner(60.0, 10.0), Knot::corner(60.0, 40.0)],
                ..Default::default()
            }],
            ..Default::default()
        };
        app.session
            .edit("paths", |doc, _| {
                doc.paths.push(photocraft_doc::vector::NamedPath { name: "Kept".into(), path, psd_raw: None, symmetry: None });
                Ok(())
            })
            .unwrap();
        app.session.active_mut().unwrap().note_merged_image(&own, true);
        app.sync_views();
        app.ui.tool = Tool::DirectSelection;
        app.ui.selected_path = Some("Kept".into());
        app.ui.selected_path_saved = true;
        click(&mut app, 10.0, 10.0);
        assert!(!app.ui.direct_selection.anchors.is_empty(), "{id}: an anchor is selected");
        let (before, document) = (app.ui.direct_selection.anchors.clone(), app.session.active().unwrap().doc.clone());
        if id == "file.save" {
            menu(&mut app, id, params);
        } else {
            app.run(id, params).unwrap();
        }
        app.sync_views();
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.file_encoding.psd_merged_image, Some(false), "{id}: the save changed the choice");
        assert!(!std::sync::Arc::ptr_eq(&document, &st.doc), "{id}: the document has a new allocation");
        assert_eq!((app.ui.selected_path.as_deref(), app.ui.selected_path_saved), (Some("Kept"), true), "{id}: the path stays selected");
        assert_eq!(app.ui.direct_selection.anchors, before, "{id}: the anchors stay selected");
    }
}
