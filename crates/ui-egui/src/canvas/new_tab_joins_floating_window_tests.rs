//! #19797: with Open Documents as Tabs on, a new document opens as a tab next to the active document, wherever its
//! window is: in the active floating window when that document floats, in the docked tabs when it is docked.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{DocId, Document};
use photocraft_geom::Size;
use serde_json::json;

use crate::PhotocraftApp;

/// An app with Open Documents as Tabs on (the default) and a document per name in `names`, the last one active, that
/// opens any file as a small RGB document.
fn app_with(names: &[&str]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.services.import = Some(Box::new(|name: &str, _: &[u8], _: &photocraft_io::ImportOptions| {
        Ok((Document::new(name, Size::new(40, 30), ColorMode::Rgb, SampleType::U8), Vec::new()))
    }));
    assert!(app.session.prefs().workspace.open_documents_as_tabs, "the preference is on");
    for name in names {
        app.run("file.new", json!({"width": 400, "height": 300, "name": name})).unwrap();
    }
    app.sync_views();
    app
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap();
}

fn active(app: &PhotocraftApp) -> DocId {
    app.session.active().expect("a document is active").doc.id
}

/// The floating window holding `doc`, when one does.
fn window_of(app: &PhotocraftApp, doc: DocId) -> Option<u64> {
    app.ui.document_windows.floating.iter().find(|(group, _)| group.documents.contains(&doc)).map(|(group, _)| group.id)
}

fn docked(app: &PhotocraftApp) -> Vec<DocId> {
    app.ui.document_windows.docked.iter().flat_map(|group| group.documents.iter().copied()).collect()
}

/// A way to open a document.
type Open = fn(&mut PhotocraftApp);

/// File > New, File > Open and Image > Duplicate, each with every document floating: the new document becomes the
/// active tab of the window the active document floats in, and the docked area stays empty.
#[test]
fn new_documents_join_the_active_floating_window_as_tabs() {
    let mut app = app_with(&["N1", "N2", "N3"]);
    invoke(&mut app, "window.arrange.floatAllInWindows", json!({}));
    let window = window_of(&app, active(&app)).expect("the active document floats");
    let windows = app.ui.document_windows.floating.len();
    let opens: [(&str, Open); 3] = [
        ("File > New", |app| {
            app.run("file.new", json!({"width": 200, "height": 100, "name": "M1"})).unwrap();
        }),
        ("File > Open", |app| {
            app.open_bytes("opened.png", b"x").unwrap();
        }),
        ("Image > Duplicate", |app| {
            app.run("image.duplicate", json!({})).unwrap();
        }),
    ];
    for (how, open) in opens {
        let before = active(&app);
        open(&mut app);
        app.sync_views();
        let new = active(&app);
        assert_ne!(new, before, "{how} makes the new document active");
        assert_eq!(window_of(&app, new), Some(window), "{how}: the new document is a tab of the active window");
        let group = &app.ui.document_windows.floating.iter().find(|(group, _)| group.id == window).expect("the window stays").0;
        assert_eq!(group.shown, Some(new), "{how}: the window shows the new tab");
        assert!(docked(&app).is_empty(), "{how}: nothing lands in the docked area behind the windows");
        assert_eq!(app.ui.document_windows.floating.len(), windows, "{how}: no window opens or closes");
    }
}

/// With the active document docked beside a floating one, a new document joins the docked tabs as before.
#[test]
fn a_new_document_joins_the_docked_tabs_when_the_active_document_is_docked() {
    let mut app = app_with(&["Floating", "Docked"]);
    let floating = app.session.documents()[0].doc.id;
    invoke(&mut app, "window.arrange.floatInWindow", json!({"document": floating.0}));
    app.session.set_active(1);
    app.sync_views();
    assert!(docked(&app).contains(&active(&app)), "the active document is docked");
    app.run("file.new", json!({"width": 200, "height": 100, "name": "New"})).unwrap();
    app.sync_views();
    let new = active(&app);
    assert!(docked(&app).contains(&new), "the new document is a docked tab");
    assert_eq!(window_of(&app, new), None, "and floats in no window");
}

/// The window a new document joined shows a tab row with both documents; picking the other tab activates its
/// document, and the window shows it.
#[test]
fn the_joined_window_shows_a_tab_row_whose_tabs_switch_documents() {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "name": "Before"})).unwrap();
        app.sync_views();
        invoke(&mut app, "window.arrange.floatAllInWindows", json!({}));
        app.run("file.new", json!({"width": 400, "height": 300, "name": "Joined"})).unwrap();
        app
    });
    h.run_steps(6);
    let tab = |h: &Harness<'_, Box<PhotocraftApp>>, name: &str| {
        h.query_all_by_role(Role::Tab).filter(|n| n.accesskit_node().label().is_some_and(|label| label.contains(name))).count()
    };
    assert_eq!(h.state().ui.document_windows.floating.len(), 1, "one floating window holds both documents");
    assert_eq!((tab(&h, "Before"), tab(&h, "Joined")), (1, 1), "its tab row has a tab for each document");
    h.query_all_by_role(Role::Tab).find(|n| n.accesskit_node().label().is_some_and(|label| label.contains("Before"))).expect("the first tab").click();
    h.run_steps(4);
    let state = h.state();
    let before = state.session.documents().iter().find(|st| st.doc.name.starts_with("Before")).expect("Before is open").doc.id;
    assert_eq!(active(state), before, "picking a tab activates its document");
    assert_eq!(state.ui.document_windows.floating[0].0.shown, Some(before), "and the window shows it");
}
