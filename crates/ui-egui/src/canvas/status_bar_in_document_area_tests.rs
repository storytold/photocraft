//! The single Status Bar follows the document area's dock bounds (#19805).

use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn invoke(h: &mut AppHarness, command: &str, params: Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, params).expect("apply the workspace command");
    h.run_steps(6);
}

fn assert_document_status_bounds(h: &AppHarness) -> Rect {
    let pane = h.query_by_role_and_label(Role::Group, "Status").expect("the status pane is visible");
    assert!(pane.query_by_role_and_label(Role::Status, "Status").is_some(), "the pane contains the accessible status bar");
    let status = pane.rect();
    let canvas = h.state().last_canvas_rect;
    let window = h.ctx.content_rect();
    assert!((status.left() - canvas.left()).abs() <= 1.0, "Status starts at the document edge: {status:?}, {canvas:?}");
    assert!((status.right() - canvas.right()).abs() <= 1.0, "Status ends at the document edge: {status:?}, {canvas:?}");
    assert!((status.bottom() - window.bottom()).abs() <= 1.0, "the dock fills the height available below the title and options bars");
    assert!(status.left() > window.left() && status.right() < window.right(), "Status does not underlay the side docks");
    assert!(canvas.bottom() <= status.top() + 1.0, "Status has its own room below the document");
    status
}

#[test]
fn the_status_bar_follows_the_document_area_with_an_expanded_or_icon_only_left_dock() {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 400, "height": 300})).expect("create a document in the Essentials workspace");
        app
    });
    h.run_steps(8);
    let essentials = assert_document_status_bounds(&h);

    invoke(&mut h, "window.panel.character", json!({"show": true}));
    invoke(&mut h, "window.panel.dock", json!({"panel": "character", "side": "start"}));
    let expanded = assert_document_status_bounds(&h);
    assert!(expanded.left() > essentials.left() + 10.0, "the extra expanded column takes its own width");

    invoke(&mut h, "window.panel.iconic", json!({"panel": "character", "iconic": true}));
    let icons = assert_document_status_bounds(&h);
    assert!(icons.left() > essentials.left() && icons.left() < expanded.left(), "the collapsed column still has its own width");
}

#[test]
fn the_dimensions_readout_uses_the_matching_local_file_stamp() {
    use craft::ui::bars::StatusItem;

    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.services.file_stamp = Some(Box::new(|path| {
            let len = match path {
                "opened.png" => 163,
                "saved.png" => 297,
                _ => return None,
            };
            Some(crate::services::FileStamp { len, modified: None })
        }));
        app.run("file.new", json!({"width": 400, "height": 300})).expect("create a document");
        let active = app.session.active().map(|st| st.doc.id);
        crate::panels::chrome_ui::set_status_item(&mut app.ui.chrome, active, StatusItem::DocumentDimensions);
        app
    });
    h.run_steps(8);
    assert!(h.query_by_label("163 bytes on disk").is_none(), "an untitled document has no file size");

    h.state_mut().opened_from("opened.png");
    h.run_steps(6);
    assert!(h.query_by_label("163 bytes on disk").is_some(), "dimensions show the recorded file size");

    let doc = h.state().session.active().unwrap().doc.id;
    let revision = h.state().session.active().unwrap().revision;
    h.state_mut().saved(doc, revision, "saved.png", &[], true);
    h.run_steps(6);
    assert!(h.query_by_label("163 bytes on disk").is_some(), "a copy keeps the original size");
    assert!(h.query_by_label("297 bytes on disk").is_none());

    h.state_mut().saved(doc, revision, "saved.png", &[], false);
    h.run_steps(6);
    assert!(h.query_by_label("163 bytes on disk").is_none());
    assert!(h.query_by_label("297 bytes on disk").is_some(), "Save As shows the new file size");

    h.state_mut().services.file_stamp = Some(Box::new(|_| Some(crate::services::FileStamp { len: 293, modified: None })));
    h.state_mut().saved(doc, revision, "saved.png", &[], false);
    h.run_steps(6);
    assert!(h.query_by_label("297 bytes on disk").is_none());
    assert!(h.query_by_label("293 bytes on disk").is_some(), "saving the same revision and path refreshes the size");

    let active = h.state().session.active().map(|st| st.doc.id);
    crate::panels::chrome_ui::set_status_item(&mut h.state_mut().ui.chrome, active, StatusItem::DocumentSizes);
    h.run_steps(6);
    assert!(h.query_by_label("293 bytes on disk").is_none(), "the estimated sizes are a different readout");

    let active = h.state().session.active().map(|st| st.doc.id);
    crate::panels::chrome_ui::set_status_item(&mut h.state_mut().ui.chrome, active, StatusItem::DocumentDimensions);
    h.state_mut().session.active_mut().unwrap().path = None;
    h.run_steps(6);
    assert!(h.query_by_label("293 bytes on disk").is_none(), "a detached document cannot show the old stamp");
}
