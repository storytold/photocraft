//! The order in which Close All, Close Others and quitting go through the open documents: from the File menu, the
//! shortcuts and Exit (#30329), and from the document tab's menu (#27771).

use super::*;

/// Seven documents opened as A, K1, B, C, K2, D, E: K1 and K2 are unchanged, the others modified. C is active.
fn seven_documents() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["A", "K1", "B", "C", "K2", "D", "E"] {
        app.run("file.new", json!({"width": 8, "height": 8, "name": name})).unwrap();
        if !name.starts_with('K') {
            app.run("layer.new.layer", json!({})).unwrap();
        }
    }
    app.sync_views();
    activate(&mut app, "C");
    app
}

fn tab(app: &PhotocraftApp, name: &str) -> usize {
    app.session.documents().iter().position(|d| d.doc.name == name).unwrap()
}

fn activate(app: &mut PhotocraftApp, name: &str) {
    let i = tab(app, name);
    app.session.set_active(i);
}

fn open(app: &PhotocraftApp) -> Vec<String> {
    app.session.documents().iter().map(|d| d.doc.name.clone()).collect()
}

/// The document the prompt asks about.
fn asked(app: &PhotocraftApp) -> Option<String> {
    let doc = *app.discard.as_ref()?.docs.first()?;
    index_of(app, doc).map(|i| app.session.documents()[i].doc.name.clone())
}

fn invoke(app: &mut PhotocraftApp, command: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, command, params).unwrap();
}

/// Runs `command` from the menu of the tab `name`.
fn tab_menu(app: &mut PhotocraftApp, name: &str, command: &'static str) {
    let ctx = app.ctx().clone();
    let index = tab(app, name);
    let view = crate::state::ViewKey::first(app.session.documents()[index].doc.id);
    let params = if command == "file.closeAll" { json!({}) } else { json!({"document": index}) };
    crate::canvas::tabs::tab_item(app, &ctx, view, command, params);
}

/// Answers every question with Don't Save; the documents asked about, in order.
fn answer_all(app: &mut PhotocraftApp) -> Vec<String> {
    let ctx = app.ctx().clone();
    let mut order = Vec::new();
    while let Some(name) = asked(app) {
        assert_eq!(app.session.active().map(|d| d.doc.name.as_str()), Some(name.as_str()), "the document asked about is shown");
        order.push(name);
        advance(app, &ctx);
    }
    order
}

#[test]
fn the_file_menu_and_exit_ask_about_the_document_opened_last_first() {
    for moved in [false, true] {
        for (command, want) in
            [("file.closeAll", vec!["E", "D", "C", "B", "A"]), ("file.closeOthers", vec!["E", "D", "B", "A"]), (EXIT, vec!["E", "D", "C", "B", "A"])]
        {
            let mut app = seven_documents();
            if moved {
                // Dragging a tab does not change the order.
                let last = tab(&app, "E");
                app.session.move_document(last, 0);
            }
            invoke(&mut app, command, json!({}));
            assert_eq!(answer_all(&mut app), want, "{command}, tab moved: {moved}");
        }
    }
}

#[test]
fn unchanged_documents_close_when_their_turn_comes() {
    for command in ["file.closeAll", EXIT] {
        let mut app = seven_documents();
        let ctx = app.ctx().clone();
        invoke(&mut app, command, json!({}));
        advance(&mut app, &ctx);
        assert_eq!((asked(&app).as_deref(), open(&app)), (Some("D"), ["A", "K1", "B", "C", "K2", "D"].map(String::from).to_vec()), "{command}");
        advance(&mut app, &ctx);
        // K2 was opened after C, K1 before it.
        apply(&mut app, &ctx, DocId(0), Answer::Cancel, false).unwrap();
        assert_eq!(open(&app), ["A", "K1", "B", "C"], "{command}: Cancel keeps the document asked about and those not reached");
        assert!(!app.allow_close, "{command}");
    }
    // An unchanged document opened last closes before the first question.
    let mut app = seven_documents();
    app.run("file.new", json!({"width": 8, "height": 8, "name": "K3"})).unwrap();
    invoke(&mut app, "file.closeAll", json!({}));
    assert_eq!((asked(&app).as_deref(), open(&app).last().map(String::as_str)), (Some("E"), Some("E")));
}

#[test]
fn the_tab_menu_goes_left_from_the_active_tab_then_right() {
    for (active, want) in [("C", ["C", "B", "A", "D", "E"]), ("D", ["D", "C", "B", "A", "E"]), ("B", ["B", "A", "C", "D", "E"])] {
        let mut app = seven_documents();
        activate(&mut app, active);
        tab_menu(&mut app, "C", "file.closeAll");
        assert_eq!(answer_all(&mut app), want, "{active} active");
    }
    // It goes by the tabs, not by when the documents were opened.
    let mut app = seven_documents();
    let last = tab(&app, "E");
    app.session.move_document(last, 0);
    tab_menu(&mut app, "C", "file.closeAll");
    assert_eq!(answer_all(&mut app), ["C", "B", "A", "E", "D"]);
    // Close Others leaves out the clicked document, active or not, and makes it active at the end.
    for (active, clicked, want) in [("C", "C", ["B", "A", "D", "E"]), ("B", "D", ["B", "A", "C", "E"])] {
        let mut app = seven_documents();
        activate(&mut app, active);
        tab_menu(&mut app, clicked, "file.closeOthers");
        assert_eq!(answer_all(&mut app), want, "{clicked} clicked, {active} active");
        assert_eq!(open(&app), [clicked]);
    }
    // The File menu keeps its own order afterwards.
    let mut app = seven_documents();
    tab_menu(&mut app, "C", "file.closeAll");
    app.discard = None;
    invoke(&mut app, "file.closeAll", json!({}));
    assert_eq!(asked(&app).as_deref(), Some("E"));
}

/// Adds a layer to the document `name`, so it has unsaved changes.
fn dirty(app: &mut PhotocraftApp, name: &str) {
    activate(app, name);
    app.run("layer.new.layer", json!({})).unwrap();
}

#[test]
fn a_document_changed_before_its_turn_is_asked_about_not_closed() {
    let mut app = seven_documents();
    invoke(&mut app, "file.closeAll", json!({}));
    assert_eq!(asked(&app).as_deref(), Some("E"));
    // What a Close Document script can do to a document that is still to be passed.
    dirty(&mut app, "K2");
    activate(&mut app, "E");
    assert_eq!(answer_all(&mut app), ["E", "D", "C", "B", "A", "K2"]);
}

#[test]
fn a_document_held_for_a_save_stays_open_when_the_save_did_not_close_it() {
    let mut app = seven_documents();
    invoke(&mut app, "file.closeAll", json!({}));
    let ctx = app.ctx().clone();
    let k2 = app.session.documents()[tab(&app, "K2")].doc.id;
    // Its save ended without closing it (failed or cancelled): no job holds it any more.
    app.discard.as_mut().unwrap().held.push(k2);
    advance(&mut app, &ctx);
    advance(&mut app, &ctx);
    assert_eq!(asked(&app).as_deref(), Some("C"));
    assert!(open(&app).contains(&"K2".to_string()));
}

#[test]
fn a_smart_object_parent_stays_open_until_its_contents_tab_is_answered() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "name": "Parent"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("paint.stroke", json!({"points": [[2, 2], [5, 2]], "size": 3, "hardness": 1.0, "color": "#ff0000"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("layer.smartObjects.editContents", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let child = app.session.active().unwrap().doc.name.clone();
    activate(&mut app, "Parent");
    let st = app.session.active_mut().unwrap();
    st.saved_revision = st.revision;
    app.sync_views();
    // The tab menu starts with the active tab: the unchanged parent comes before its changed contents tab.
    tab_menu(&mut app, "Parent", "file.closeAll");
    assert_eq!(asked(&app).as_deref(), Some(child.as_str()));
    assert!(open(&app).contains(&"Parent".to_string()), "the parent stays while its contents tab is unanswered");
    assert_eq!(app.session.smart_links.len(), 1);
    assert_eq!(answer_all(&mut app), [child]);
}

#[test]
fn a_clean_grandparent_stays_open_until_a_nested_contents_tab_is_answered() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "name": "Grand"})).unwrap();
    // Each document holds a smart object whose contents are opened in the next tab.
    for _ in 0..2 {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("paint.stroke", json!({"points": [[2, 2], [5, 2]], "size": 3, "hardness": 1.0, "color": "#ff0000"})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("layer.smartObjects.editContents", json!({})).unwrap();
    }
    app.run("layer.new.layer", json!({})).unwrap();
    let names: Vec<String> = open(&app);
    assert_eq!(app.session.smart_links.len(), 2);
    let (grand, middle, child) = (names[0].clone(), names[1].clone(), names[2].clone());
    for name in [&grand, &middle] {
        activate(&mut app, name);
        let st = app.session.active_mut().unwrap();
        st.saved_revision = st.revision;
    }
    app.sync_views();
    activate(&mut app, &grand);
    // The tab menu starts with the active tab: both unchanged parents come before the changed contents tab.
    tab_menu(&mut app, &grand, "file.closeAll");
    assert_eq!(asked(&app).as_deref(), Some(child.as_str()));
    assert!(open(&app).contains(&grand), "the grandparent stays while the nested contents tab is unanswered");
    assert_eq!(app.session.smart_links.len(), 2);
}
