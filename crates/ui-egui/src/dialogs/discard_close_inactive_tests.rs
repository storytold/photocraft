//! Closing a modified background tab shows that document before asking about it (#27772).

use photocraft_doc::DocId;
use photocraft_engine::jobs::JobId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

type Prompted = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn active(h: &Prompted) -> Option<DocId> {
    h.state().session.active().map(|d| d.doc.id)
}

/// Two documents with the second active, and a close of the first (modified if `dirty`).
fn close_background_tab(dirty: bool) -> (Prompted, DocId, DocId) {
    close_first(dirty, |_| {})
}

/// [`close_background_tab`], with `arrange` run right before the close.
fn close_first(dirty: bool, arrange: impl FnOnce(&mut PhotocraftApp)) -> (Prompted, DocId, DocId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for _ in 0..2 {
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    }
    app.sync_views();
    if dirty {
        app.session.set_active(0);
        app.run("layer.new.layer", json!({})).unwrap();
        app.session.set_active(1);
    }
    let first = app.session.documents()[0].doc.id;
    let second = app.session.documents()[1].doc.id;
    arrange(&mut app);
    let ctx = app.ctx().clone();
    let mut h = egui_kittest::Harness::builder()
        .with_context(ctx.clone())
        .with_size(egui::vec2(800.0, 600.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({"document": 0})).unwrap();
    h.run_steps(3);
    (h, first, second)
}

fn answer(h: &mut Prompted, choice: &str) {
    give(h.state_mut(), choice);
    h.run_steps(2);
}

/// Answers the open question with `choice`; the next frame acts on it.
fn give(app: &mut PhotocraftApp, choice: &str) {
    let ctx = app.ctx().clone();
    let id = crate::discard_ui::host_id(app).expect("the question is open");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).expect("the question takes the answer");
}

#[test]
fn the_document_asked_about_is_shown_and_stays_after_cancel() {
    let (mut h, first, _) = close_background_tab(true);
    assert_eq!(active(&h), Some(first));
    answer(&mut h, "cancel");
    assert!(h.state().discard.is_none());
    assert_eq!(h.state().session.documents().len(), 2);
    assert_eq!(active(&h), Some(first));
}

#[test]
fn dont_save_gives_the_previous_document_back() {
    // A third document in front: closing the first alone would make its neighbour, the second, active.
    let mut previous = None;
    let (mut h, _, _) = close_first(true, |app| {
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.sync_views();
        previous = app.session.active().map(|d| d.doc.id);
    });
    answer(&mut h, "dontSave");
    assert_eq!(h.state().session.documents().len(), 2);
    assert_eq!(active(&h), previous);
}

#[test]
fn an_unmodified_background_tab_closes_without_changing_the_active_one() {
    let (h, _, second) = close_background_tab(false);
    assert!(h.state().discard.is_none());
    assert_eq!(h.state().session.documents().len(), 1);
    assert_eq!(active(&h), Some(second));
}

/// Puts the first document in a floating window.
fn float_first(app: &mut PhotocraftApp) {
    let key = crate::state::ViewKey::first(app.session.documents()[0].doc.id);
    let mut group = craft::behavior::dock::DocumentGroup::new(7, vec![key]);
    group.shown = Some(key);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 200.0));
    app.ui.document_windows.floating.push((group, rect));
}

/// The card of a file still opening covers the document in the canvas, so it must not stay in front.
#[test]
fn the_document_asked_about_is_shown_over_an_opening_files_card() {
    let (mut h, first, second) = close_first(true, |app| {
        let open = crate::jobs_ui::OpenTab {
            job: JobId(42),
            name: "opening.psd".into(),
            path: None,
            error_source: None,
            slot: None,
            order: None,
            may_be_raw: crate::jobs_ui::RawGuess::not_raw(),
        };
        app.jobs.opens.push(open);
        app.jobs.focus = Some(JobId(42));
    });
    assert_eq!(active(&h), Some(first));
    assert_eq!(h.state().jobs.focus, None);
    // Don't Save gives the card back with the tab that was active.
    answer(&mut h, "dontSave");
    assert_eq!(active(&h), Some(second));
    assert_eq!(h.state().jobs.focus, Some(JobId(42)));
}

/// A file opened while the question was up has its card in front: the earlier card does not take its place.
#[test]
fn dont_save_keeps_the_card_of_a_file_opened_meanwhile() {
    let tab = |job| crate::jobs_ui::OpenTab {
        job,
        name: "opening.psd".into(),
        path: None,
        error_source: None,
        slot: None,
        order: None,
        may_be_raw: crate::jobs_ui::RawGuess::not_raw(),
    };
    let (mut h, _, second) = close_first(true, |app| {
        app.jobs.opens.push(tab(JobId(42)));
        app.jobs.focus = Some(JobId(42));
    });
    h.state_mut().jobs.opens.push(tab(JobId(43)));
    h.state_mut().jobs.focus = Some(JobId(43));
    answer(&mut h, "dontSave");
    assert_eq!(active(&h), Some(second));
    assert_eq!(h.state().jobs.focus, Some(JobId(43)));
}

/// The open ended while the question was up: there is no card to give back.
#[test]
fn dont_save_does_not_bring_back_the_card_of_an_open_that_ended() {
    let (mut h, _, second) = close_first(true, |app| {
        let open = crate::jobs_ui::OpenTab {
            job: JobId(42),
            name: "opening.psd".into(),
            path: None,
            error_source: None,
            slot: None,
            order: None,
            may_be_raw: crate::jobs_ui::RawGuess::not_raw(),
        };
        app.jobs.opens.push(open);
        app.jobs.focus = Some(JobId(42));
    });
    h.state_mut().jobs.opens.clear();
    answer(&mut h, "dontSave");
    assert_eq!(active(&h), Some(second));
    assert_eq!(h.state().jobs.focus, None);
}

#[test]
fn closing_a_floating_document_keeps_what_the_main_window_shows() {
    for first_active in [false, true] {
        let (mut h, first, second) = close_first(true, |app| {
            float_first(app);
            app.session.set_active(usize::from(!first_active));
            app.jobs.focus = Some(JobId(42));
        });
        assert_eq!(active(&h), Some(if first_active { first } else { second }));
        assert_eq!(h.state().jobs.focus, Some(JobId(42)), "the question leaves the card, first_active={first_active}");
        answer(&mut h, "dontSave");
        assert_eq!(active(&h), Some(second));
        assert_eq!(h.state().jobs.focus, Some(JobId(42)), "the answer leaves the card, first_active={first_active}");
    }
}

/// Another document becoming active applies or drops an open edit, which Cancel could not take back.
#[test]
fn an_edit_open_in_the_active_document_stays_open() {
    for edit in ["text", "transform", "edit.puppetWarp", "edit.perspectiveWarp"] {
        let (mut h, _, second) = close_first(true, |app| {
            app.run("type.create", json!({"text": "A", "size": 8, "x": 0, "y": 8})).unwrap();
            app.sync_views();
            let ctx = app.ctx().clone();
            match edit {
                "text" => {
                    app.ui.tool = crate::state::Tool::Type;
                    crate::type_tool::edit_active(app, &ctx).unwrap();
                }
                "transform" => crate::transform_tool::begin(app, &ctx).unwrap(),
                warp => {
                    // The warps need pixels.
                    app.run("layer.new.layer", json!({})).unwrap();
                    app.run("edit.fill", json!({"contents": "black"})).unwrap();
                    app.sync_views();
                    crate::distort_ui::menu(app, &ctx, warp, &json!({})).unwrap().unwrap();
                }
            }
        });
        answer(&mut h, "cancel");
        let app = h.state_mut();
        // What the next frame does to an edit whose document is no longer active.
        app.sync_views();
        crate::type_tool::end_if_left(app);
        crate::transform_tool::end_if_left(app);
        let open = match edit {
            "text" => app.ui.text_edit.is_some(),
            "transform" => app.ui.transform.is_some(),
            _ => app.distort.active(),
        };
        assert!(open, "the edit is still open: {edit}");
        assert_eq!(active(&h), Some(second), "{edit}");
    }
}

/// A Lasso outline belongs to the canvas it was begun on, so a tab switch drops it.
#[test]
fn a_lasso_outline_open_in_the_active_document_stays_open() {
    for tool in [Tool::PolygonLasso, Tool::OutlineFill] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        for _ in 0..2 {
            app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        }
        app.session.set_active(0);
        app.run("layer.new.layer", json!({})).unwrap();
        app.session.set_active(1);
        app.ui.tool = tool;
        let second = app.session.documents()[1].doc.id;
        let open = |app: &PhotocraftApp| app.canvas_tools.selection.outline_open() || app.canvas_tools.outline_fill.outline_open();
        // Outline Fill's outline stays open between clicks while Alt is held; the Polygonal Lasso's needs no key.
        let mods = if tool == Tool::OutlineFill { egui::Modifiers::ALT } else { egui::Modifiers::NONE };
        testing::modifiers(&mut app, mods);
        testing::press(&mut app, [8.0, 8.0], mods);
        testing::release(&mut app, [8.0, 8.0], mods);
        assert!(open(&app), "an outline is open: {tool:?}");

        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "file.close", json!({"document": 0})).unwrap();
        for _ in 0..3 {
            testing::frame(&mut app);
        }
        give(&mut app, "cancel");
        for _ in 0..3 {
            testing::frame(&mut app);
        }
        assert!(open(&app), "the outline is still open: {tool:?}");
        assert_eq!(app.session.active().map(|d| d.doc.id), Some(second), "{tool:?}");
    }
}

/// Remove's waiting strokes are bound to their document, so a tab switch drops them.
#[test]
fn waiting_remove_strokes_in_the_active_document_stay() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for _ in 0..2 {
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    }
    app.session.set_active(0);
    app.run("layer.new.layer", json!({})).unwrap();
    app.session.set_active(1);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    let second = app.session.documents()[1].doc.id;
    app.ui.tool = Tool::Remove;
    app.ui.tool_options.remove_after_each_stroke = false;
    testing::frame(&mut app);
    crate::retouch_ui::remove_pending_add(&mut app, &[[10.0, 10.0, 1.0], [30.0, 30.0, 1.0]]);
    assert_eq!(app.remove_pending.len(), 1, "a stroke waits");

    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "file.close", json!({"document": 0})).unwrap();
    for _ in 0..3 {
        testing::frame(&mut app);
    }
    give(&mut app, "cancel");
    for _ in 0..3 {
        testing::frame(&mut app);
    }
    assert_eq!(app.remove_pending.len(), 1, "the stroke still waits");
    assert_eq!(app.session.active().map(|d| d.doc.id), Some(second));
}

/// The Notes bar reloads over an Author typed and not committed once another document is active.
#[test]
fn a_notes_author_draft_in_the_active_document_stays() {
    // The draft stays in the bar's field when another tool is selected meanwhile.
    for tool_at_close in [Tool::Note, Tool::RectMarquee] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        for _ in 0..2 {
            app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        }
        app.session.set_active(0);
        app.run("layer.new.layer", json!({})).unwrap();
        app.session.set_active(1);
        app.run("notes.add", json!({"x": 20, "y": 20, "author": "Ann", "color": [1.0, 0.5, 0.75]})).unwrap();
        let second = app.session.documents()[1].doc.id;
        app.ui.tool = Tool::Note;
        crate::analysis::select_note(&mut app, Some(0));
        crate::analysis::show_note_options(&mut app, 0);
        app.ui.analysis.note_author = "Draft".into();
        testing::frame(&mut app);
        assert_eq!(app.ui.analysis.note_author, "Draft", "the bar keeps the draft");
        app.ui.tool = tool_at_close;

        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "file.close", json!({"document": 0})).unwrap();
        for _ in 0..3 {
            testing::frame(&mut app);
        }
        give(&mut app, "cancel");
        for _ in 0..3 {
            testing::frame(&mut app);
        }
        assert_eq!(app.session.active().map(|d| d.doc.id), Some(second), "{tool_at_close:?}");
        assert_eq!(app.ui.analysis.note_author, "Draft", "{tool_at_close:?}");
    }
}

/// While the active document floats, the main window shows another tab, and Don't Save gives that one back too.
#[test]
fn dont_save_gives_the_main_windows_tab_back_while_the_active_document_floats() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for _ in 0..4 {
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    }
    app.session.set_active(0);
    app.run("layer.new.layer", json!({})).unwrap();
    testing::frame(&mut app);
    let ids: Vec<DocId> = app.session.documents().iter().map(|d| d.doc.id).collect();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.floatInWindow", json!({"document": ids[3].0})).unwrap();
    for shown in [2, 3] {
        app.session.set_active(shown);
        testing::frame(&mut app);
    }
    let state = |app: &PhotocraftApp| (app.session.active().map(|d| d.doc.id), crate::canvas::tabs::main_canvas_key(app).map(|key| key.doc));
    assert_eq!(state(&app), (Some(ids[3]), Some(ids[2])));

    crate::menus::invoke(&mut app, &ctx, "file.close", json!({"document": 0})).unwrap();
    for _ in 0..3 {
        testing::frame(&mut app);
    }
    assert_eq!(state(&app), (Some(ids[0]), Some(ids[0])), "the document asked about is shown");
    give(&mut app, "dontSave");
    for _ in 0..3 {
        testing::frame(&mut app);
    }
    assert_eq!(app.session.documents().len(), 3);
    assert_eq!(state(&app), (Some(ids[3]), Some(ids[2])));
}
