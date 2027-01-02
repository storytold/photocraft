//! #31361: the frame page's Command section edits, links and embeds the frame's content without selecting it.

use super::*;
use craft::host::{PickKind, Picked, ScriptedFiles};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use std::sync::Arc;

type PageHarness = Harness<'static, Box<PhotocraftApp>>;

const EDIT: &str = "Edit Contents";
const LINK: &str = "Convert to Linked…";
const EMBED: &str = "Embed";

/// The page of a frame, `filled` with a red picture or empty. File dialogs wait for the test's answer.
fn page(filled: bool) -> (PageHarness, LayerId, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = crate::Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    let mut frame = json!({"x": 20, "y": 20, "width": 100, "height": 80});
    if filled {
        app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        frame["layer"] = json!(app.session.active().unwrap().active_layer.unwrap().0);
    }
    let id = LayerId(app.run("layer.new.frame", frame).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 800.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
            let layer = app.session.active().and_then(|st| st.doc.layer(id)).cloned();
            if let Some(layer) = layer {
                properties(app, ui, &layer);
            }
        },
        app,
    );
    h.run_steps(3);
    (h, id, files)
}

/// Whether the button `label` can be clicked; `None` when it is not shown.
fn button(h: &PageHarness, label: &str) -> Option<bool> {
    h.query_by_label(label).map(|node| !node.accesskit_node().is_disabled())
}

fn click(h: &mut PageHarness, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn last_step(app: &PhotocraftApp) -> String {
    app.session.active().unwrap().history.entries().last().unwrap().to_string()
}

#[test]
fn linking_and_embedding_work_from_the_frame_and_change_the_button() {
    let folder = tempfile::tempdir().unwrap();
    let (mut h, id, files) = page(true);
    assert_eq!([EDIT, LINK, EMBED].map(|label| button(&h, label)), [Some(true), Some(true), None]);
    click(&mut h, LINK);
    let request = files.requests().pop().expect("the save dialog");
    assert_eq!(request.kind, PickKind::Save);
    let path = folder.path().join("red.pcraft");
    files.answer(Picked::Paths(vec![path.clone()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    assert!(path.exists(), "{}", h.state().ui.status);
    assert_eq!(last_step(h.state()), "Convert Smart Object to Linked");
    assert_eq!([EDIT, LINK, EMBED].map(|label| button(&h, label)), [Some(true), None, Some(true)]);

    click(&mut h, EMBED);
    assert_eq!([EDIT, LINK, EMBED].map(|label| button(&h, label)), [Some(true), Some(true), None], "{}", h.state().ui.status);
    assert_eq!(last_step(h.state()), "Embed Linked Smart Object");
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(id), "the frame stays selected");
}

#[test]
fn linking_opens_no_file_dialog_while_a_job_holds_the_document() {
    let (mut h, _, files) = page(true);
    let app = h.state_mut();
    // The page stays on the frame while a blur of the background runs; nothing here applies its result.
    let background = app.session.active().unwrap().doc.layers[0].id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    app.session.start("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    assert!(app.session.has_jobs());
    click(&mut h, LINK);
    assert!(files.requests().is_empty(), "no save dialog for a run that would be refused");
}

#[test]
fn edit_contents_opens_the_frames_picture() {
    let (mut h, _, _) = page(true);
    let before = h.state().session.documents().len();
    click(&mut h, EDIT);
    assert_eq!(h.state().session.documents().len(), before + 1, "{}", h.state().ui.status);
}

#[test]
fn an_empty_and_a_locked_frame_grey_the_buttons() {
    let (h, ..) = page(false);
    assert_eq!([EDIT, EMBED].map(|label| button(&h, label)), [Some(false); 2], "empty");
    let (mut h, id, _) = page(true);
    h.state_mut().run("layer.setProps", json!({"layer": id.0, "locks": {"all": true}})).unwrap();
    h.run_steps(3);
    let shown: Vec<bool> = [EDIT, LINK, EMBED].iter().filter_map(|label| button(&h, label)).collect();
    assert_eq!(shown, [false; 2], "locked");
}
