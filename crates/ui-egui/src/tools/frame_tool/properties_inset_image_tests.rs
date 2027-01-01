//! #31355: the frame page's Inset Image menu places a file from disk into the frame, embedded or linked.

use super::*;
use craft::host::{Picked, ScriptedFiles};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::SmartSource;
use std::sync::Arc;

type PageHarness = Harness<'static, Box<PhotocraftApp>>;

const EMBEDDED: &str = "Place from Local Disk - Embedded";
const LINKED: &str = "Place from Local Disk - Linked";

/// The page of an empty frame, and a picture on disk. File dialogs wait for the test's answer.
struct Page {
    h: PageHarness,
    id: LayerId,
    files: Arc<ScriptedFiles>,
    folder: tempfile::TempDir,
}

fn page() -> Page {
    let folder = tempfile::tempdir().unwrap();
    let files = Arc::new(ScriptedFiles::held());
    let services = crate::Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = false;
    app.run("file.new", json!({"width": 30, "height": 20, "background": "white"})).unwrap();
    let png = photocraft_io::export(&app.session.active().unwrap().doc, "png", &Default::default()).unwrap().bytes;
    std::fs::write(folder.path().join("photo.png"), png).unwrap();
    app.run("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    let id = LayerId(app.run("layer.new.frame", json!({"x": 20, "y": 20, "width": 100, "height": 80})).unwrap()["layer"].as_u64().unwrap());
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
    Page { h, id, files, folder }
}

impl Page {
    /// Opens the menu, whose closed face reads `shown`, picks `entry` and answers the dialog; `false` cancels it.
    fn place(&mut self, shown: &str, entry: &str, choose: bool) {
        self.open(shown);
        self.h.get_by_role_and_label(Role::MenuItem, entry).click();
        self.h.run_steps(3);
        let photo = self.folder.path().join("photo.png");
        self.files.answer(if choose { Picked::Paths(vec![photo]) } else { Picked::Cancelled }).expect("a dialog is open");
        self.h.state_mut().poll_file_dialog();
        self.h.run_steps(3);
    }

    fn open(&mut self, shown: &str) {
        self.h.get_by_role_and_label(Role::Button, shown).click();
        self.h.run_steps(3);
    }

    fn steps(&self) -> Vec<String> {
        self.h.state().session.active().unwrap().history.entries().iter().map(|e| e.to_string()).collect()
    }

    /// The frame's rectangle, and whether its content is linked.
    fn frame(&self) -> ([f64; 6], Option<bool>) {
        let st = self.h.state().session.active().unwrap();
        let layer = st.doc.layer(self.id).unwrap();
        let content = layer.children().and_then(|c| c.first()).map(|content| match &content.content {
            photocraft_doc::LayerContent::Smart(smart) => matches!(smart.source, SmartSource::Linked { .. }),
            _ => panic!("a smart object"),
        });
        (layer.frame.as_ref().unwrap().transform.m, content)
    }
}

#[test]
fn both_entries_place_into_the_frame_and_the_menu_shows_the_last_one() {
    let mut page = page();
    let (rectangle, before) = (page.frame().0, page.steps());
    page.place(EMBEDDED, EMBEDDED, true);
    assert_eq!(page.frame(), (rectangle, Some(false)), "{}", page.h.state().ui.status);
    // The frame has content now, and the step is a place all the same.
    page.place(EMBEDDED, LINKED, true);
    assert_eq!(page.frame(), (rectangle, Some(true)), "{}", page.h.state().ui.status);
    page.place(LINKED, EMBEDDED, true);
    assert_eq!(page.frame(), (rectangle, Some(false)));
    let [embedded, linked] = ["Place Embedded Smart Object", "Place Linked Smart Object"];
    assert_eq!(page.steps()[before.len()..], [embedded, linked, embedded]);
    assert!(page.h.query_by_role_and_label(Role::Button, EMBEDDED).is_some());

    // The command alone, which the task bar runs, keeps its name.
    let photo = page.folder.path().join("photo.png");
    page.h.state_mut().run("file.placeEmbedded", json!({"path": photo.to_str().unwrap(), "frame": page.id.0})).unwrap();
    assert_eq!(page.steps().last().map(String::as_str), Some("Replace Frame Content"));
}

#[test]
fn cancel_and_escape_change_nothing() {
    let mut page = page();
    let before = (page.frame(), page.steps());
    page.place(EMBEDDED, LINKED, false);
    page.open(EMBEDDED);
    page.h.key_press(egui::Key::Escape);
    page.h.run_steps(3);
    assert_eq!(page.h.query_all_by_role(Role::MenuItem).count(), 0);
    assert_eq!((page.frame(), page.steps()), before);
    assert_eq!(page.files.requests().len(), 1, "Escape asked for no file");
}

#[test]
fn a_locked_frame_greys_the_menu() {
    for lock in ["all", "position"] {
        let mut page = page();
        let id = page.id.0;
        let greyed = |page: &Page| page.h.get_by_role_and_label(Role::Button, EMBEDDED).accesskit_node().is_disabled();
        assert!(!greyed(&page));
        page.h.state_mut().run("layer.setProps", json!({"layer": id, "locks": {lock: true}})).unwrap();
        page.h.run_steps(3);
        assert!(greyed(&page), "{lock}");
    }
}

/// As File › Place Embedded is.
#[test]
fn a_pending_perspective_crop_holds_the_menu() {
    let mut page = page();
    let greyed = |page: &Page| page.h.get_by_role_and_label(Role::Button, EMBEDDED).accesskit_node().is_disabled();
    page.open(EMBEDDED);
    page.h.get_by_role_and_label(Role::MenuItem, EMBEDDED).click();
    page.h.run_steps(3);
    let before = (page.frame(), page.steps());
    let app = page.h.state_mut();
    app.ui.tool = crate::state::Tool::PerspectiveCrop;
    let corners = [[10.0, 10.0], [90.0, 10.0], [90.0, 90.0], [10.0, 90.0]];
    app.canvas_tools.perspective.tool.set(Some(corners.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
    page.h.run_steps(3);
    assert!(greyed(&page));

    // The file chosen in a dialog that was open before is not placed either.
    page.files.answer(Picked::Paths(vec![page.folder.path().join("photo.png")])).expect("a dialog is open");
    page.h.state_mut().poll_file_dialog();
    page.h.run_steps(3);
    assert_eq!((page.frame(), page.steps()), before);
    assert!(page.h.state().ui.status_error, "{}", page.h.state().ui.status);
}
