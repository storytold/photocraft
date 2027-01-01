//! Ctrl+Tab and Ctrl+Shift+Tab step through documents in the order they opened, wherever their tabs were dragged.

use egui_kittest::Harness;
use photocraft_engine::jobs::{JobEvent, JobId, JobOutcome, OPEN_JOB};
use serde_json::json;

use crate::PhotocraftApp;
use crate::jobs_ui::{self, OpenOrder, OpenTab};

/// #27775: with A C D E opened in that order and E dragged to second place, the cycle stays C, D, E, A.
#[test]
fn ctrl_tab_follows_opening_order_after_a_tab_is_dragged() {
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 700.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for name in ["A", "C", "D", "E"] {
            app.run("file.new", json!({"width": 40, "height": 30, "name": name})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h.state_mut().session.move_document(3, 1);
    h.state_mut().session.set_active(0);
    h.run_steps(2);

    // Ctrl is also the command key everywhere but macOS.
    let ctrl = egui::Modifiers { ctrl: true, command: !cfg!(target_os = "macos"), ..egui::Modifiers::NONE };
    for (modifiers, expected) in [(ctrl, ["C", "D", "E", "A"]), (ctrl | egui::Modifiers::SHIFT, ["E", "D", "C", "A"])] {
        for name in expected {
            h.key_press_modifiers(modifiers, egui::Key::Tab);
            h.run_steps(2);
            assert_eq!(h.state().session.active().unwrap().doc.name, name, "shift: {}", modifiers.shift);
        }
    }
}

/// Files opened together count as opened in the set's order, not the order their loads finish in: a load that
/// finishes last still goes next to its neighbours, also after another file opened, one of the set was closed (and
/// perhaps opened again on its own) or a raw of the set was replaced by its re-developed document.
#[test]
fn files_opened_together_are_cycled_in_the_order_of_the_set() {
    let app = || {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 4, "height": 4, "name": "first"})).unwrap();
        app
    };
    let finish = |app: &mut PhotocraftApp, batch: u64, seq: usize| {
        let name = format!("f{seq}");
        app.run("file.new", json!({"width": 4, "height": 4, "name": name})).unwrap();
        let (index, id) = (app.session.active_index().unwrap(), app.session.active().unwrap().doc.id);
        let order = Some(OpenOrder { batch, seq });
        let tab =
            OpenTab { job: JobId(100 + seq as u64), name, path: None, error_source: None, slot: None, order, may_be_raw: crate::jobs_ui::RawGuess::not_raw() };
        app.jobs.opens.retain(|open| open.order != order);
        jobs_ui::finish_open_tab(app, &tab, &json!({"document": index, "docId": id.0})).unwrap();
        id
    };
    let begin = |app: &mut PhotocraftApp, count: usize| {
        let batch = jobs_ui::begin_batch(app);
        app.jobs.opens.extend((0..count).map(|seq| OpenTab {
            job: JobId(100 + seq as u64),
            name: format!("f{seq}"),
            path: None,
            error_source: None,
            slot: None,
            order: Some(OpenOrder { batch, seq }),
            may_be_raw: crate::jobs_ui::RawGuess::not_raw(),
        }));
        batch
    };
    // The documents Ctrl+Tab goes through from the first one, until it is back there.
    let cycle = |app: &mut PhotocraftApp| {
        app.session.set_active(0);
        let ctx = egui::Context::default();
        (0..app.session.documents().len())
            .map(|_| {
                crate::menus::invoke(app, &ctx, "window.nextDocument", json!({})).unwrap();
                app.session.active().unwrap().doc.name.clone()
            })
            .collect::<Vec<_>>()
    };

    let mut a = app();
    let batch = begin(&mut a, 3);
    for seq in [2, 0, 1] {
        finish(&mut a, batch, seq);
    }
    assert_eq!(cycle(&mut a), ["f0", "f1", "f2", "first"]);

    // Another document opens while the set is still loading, and a member that opened is closed again.
    let mut a = app();
    let batch = begin(&mut a, 4);
    finish(&mut a, batch, 0);
    let closed = finish(&mut a, batch, 1);
    a.run("file.new", json!({"width": 4, "height": 4, "name": "other"})).unwrap();
    let at = a.session.documents().iter().position(|st| st.doc.id == closed).unwrap();
    a.session.close(at);
    finish(&mut a, batch, 3);
    finish(&mut a, batch, 2);
    assert_eq!(cycle(&mut a), ["f0", "f2", "f3", "other", "first"]);

    // A member that was closed is no longer one when its document is opened again, even under the same id.
    let mut a = app();
    let batch = begin(&mut a, 2);
    let closed = finish(&mut a, batch, 0);
    let at = a.session.documents().iter().position(|st| st.doc.id == closed).unwrap();
    let state = a.session.close(at).unwrap();
    a.session.add_document((*state.doc).clone(), None);
    assert_eq!(a.session.active().unwrap().doc.id, closed);
    a.run("file.new", json!({"width": 4, "height": 4, "name": "other"})).unwrap();
    finish(&mut a, batch, 1);
    assert_eq!(cycle(&mut a), ["f0", "other", "f1", "first"]);

    // A member's document is replaced in the poll that ends another member's load, whose event comes first.
    let mut a = app();
    let batch = begin(&mut a, 2);
    let old = finish(&mut a, batch, 1);
    let at = a.session.documents().iter().position(|st| st.doc.id == old).unwrap();
    a.session.close(at);
    a.run("file.new", json!({"width": 4, "height": 4, "name": "f1 developed"})).unwrap();
    let new = a.session.active().unwrap().doc.id;
    a.run("file.new", json!({"width": 4, "height": 4, "name": "f0"})).unwrap();
    let (index, id) = (a.session.active_index().unwrap(), a.session.active().unwrap().doc.id);
    let done = |job: u64, command: &str, value: serde_json::Value| JobEvent {
        id: JobId(job),
        command: command.into(),
        label: String::new(),
        document: None,
        outcome: JobOutcome::Done(value),
        error: None,
    };
    let events = vec![done(100, OPEN_JOB, json!({"document": index, "docId": id.0})), done(900, "raw.redevelop", json!({"docId": new.0, "previous": old.0}))];
    jobs_ui::on_events(&mut a, &egui::Context::default(), events);
    assert_eq!(cycle(&mut a), ["f0", "f1 developed", "first"]);
}
