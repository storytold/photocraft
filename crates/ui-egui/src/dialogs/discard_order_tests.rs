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
    let view = crate::canvas::document_windows::ViewKey::first(app.session.documents()[index].doc.id);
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
