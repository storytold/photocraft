//! #27779: the last entry of a document tab's menu turns Content Credentials on or off for that tab's document (real app).

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

const ENABLE: &str = "Enable Content Credentials";
const DISABLE: &str = "Disable Content Credentials";
const COMMAND: &str = "file.setContentCredentials";

/// The app with documents docA, docB and docC; docC is active.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for name in ["docA", "docB", "docC"] {
            app.run("file.new", json!({"width": 400, "height": 300, "name": name})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h
}

fn click(h: &mut H, at: Pos2, button: PointerButton) {
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.run_steps(2);
}

fn open_menu(h: &mut H, name: &str) {
    let at = h
        .query_all_by_role(Role::Tab)
        .find(|n| n.accesskit_node().label().is_some_and(|label| label.contains(name)))
        .expect("the document's tab")
        .rect()
        .center();
    click(h, at, PointerButton::Secondary);
}

/// The open menu's entries from top to bottom: label, whether it is enabled, and where it is.
fn rows(h: &H) -> Vec<(String, bool, egui::Rect)> {
    let mut rows: Vec<_> = h
        .query_all_by_role(Role::MenuItem)
        .filter(|n| std::iter::successors(n.accesskit_node().parent(), |p| p.parent()).any(|p| p.role() == Role::Menu))
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), !n.accesskit_node().is_disabled(), n.rect()))
        .collect();
    rows.sort_by(|a, b| a.2.top().total_cmp(&b.2.top()));
    rows
}

/// The label of the last entry of the tab menu of `name`; the menu is closed again.
fn entry(h: &mut H, name: &str) -> String {
    open_menu(h, name);
    let label = rows(h).last().expect("the tab menu").0.clone();
    h.key_press(Key::Escape);
    h.run_steps(4);
    label
}

fn pick_last(h: &mut H, name: &str) {
    open_menu(h, name);
    let at = rows(h).last().expect("the tab menu").2.center();
    click(h, at, PointerButton::Primary);
}

fn press(h: &mut H, button: &str) {
    let at = h.get_by_role_and_label(Role::Button, button).rect().center();
    click(h, at, PointerButton::Primary);
}

fn asked(h: &H) -> bool {
    h.query_by_role_and_label(Role::Button, "Yes").is_some()
}

fn flags(h: &H) -> Vec<bool> {
    h.state().session.documents().iter().map(|st| st.doc.content_credentials).collect()
}

fn steps(h: &H) -> Vec<usize> {
    h.state().session.documents().iter().map(|st| st.history.entries().len()).collect()
}

#[test]
fn the_entry_is_last_in_its_own_group_and_enables_the_clicked_document_at_once() {
    let mut h = harness();
    let before = steps(&h);
    let dirty = |h: &H| h.state().session.documents()[0].is_dirty();
    assert!(!dirty(&h));
    open_menu(&mut h, "docA");
    let menu = rows(&h);
    let gap = |at: usize| menu[at].2.top() - menu[at - 1].2.bottom();
    assert_eq!(menu.last().unwrap().0, ENABLE);
    assert!(gap(menu.len() - 1) > gap(1), "a separator is above the entry");
    h.key_press(Key::Escape);
    h.run_steps(4);

    // docA is not the active document.
    pick_last(&mut h, "docA");
    assert!(!asked(&h), "enabling asks nothing");
    assert_eq!(flags(&h), [true, false, false]);
    assert!(dirty(&h), "a .pcraft stores the setting, so closing asks to save");
    assert_eq!(h.state().session.active_index(), Some(2));
    assert_eq!(entry(&mut h, "docA"), DISABLE);
    assert_eq!(entry(&mut h, "docC"), ENABLE);
    assert_eq!(steps(&h), before);
}

#[test]
fn disabling_asks_first_and_only_yes_disables() {
    let mut h = harness();
    for document in 0..3 {
        h.state_mut().run(COMMAND, json!({"document": document, "enabled": true})).unwrap();
    }
    let before = steps(&h);
    pick_last(&mut h, "docB");
    assert!(asked(&h));
    press(&mut h, "No");
    assert!(!asked(&h));
    assert_eq!(flags(&h), [true; 3]);

    pick_last(&mut h, "docB");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(!asked(&h));
    assert_eq!(flags(&h), [true; 3], "Escape is No");

    pick_last(&mut h, "docB");
    press(&mut h, "Yes");
    assert_eq!(flags(&h), [true, false, true]);
    assert_eq!(entry(&mut h, "docB"), ENABLE);
    assert_eq!(steps(&h), before);
}

#[test]
fn a_free_transform_greys_the_entry_alone() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    open_menu(&mut h, "docC");
    let states = |h: &H| rows(h).into_iter().map(|(label, enabled, _)| (label, enabled)).collect::<Vec<_>>();
    let mut greyed = states(&h);
    greyed.last_mut().unwrap().1 = false;
    h.key_press(Key::Escape);
    h.run_steps(4);
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": [1.0, 0.0, 0.0, 1.0]})).unwrap();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "the box is open");
    for name in ["docC", "docA"] {
        open_menu(&mut h, name);
        assert_eq!(states(&h), greyed, "{name}");
        h.key_press(Key::Escape);
        h.run_steps(4);
        if h.state().ui.transform.is_none() {
            crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
            h.run_steps(4);
        }
    }
    assert!(h.state_mut().run(COMMAND, json!({"enabled": true})).is_err());
    assert_eq!(flags(&h), [false; 3]);
}

/// The command runs without the question, and no state or snapshot brings the other setting back.
#[test]
fn the_command_sets_every_state_of_the_document_and_checks_its_parameters() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("history.newSnapshot", json!({"name": "kept"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    let layers = |app: &PhotocraftApp| app.session.active().unwrap().doc.layers.len();
    let on = |app: &PhotocraftApp| app.session.active().unwrap().doc.content_credentials;
    let count = layers(app);
    app.run(COMMAND, json!({"enabled": true})).unwrap();
    assert!(on(app));
    app.run("edit.redo", json!({})).unwrap();
    assert!(layers(app) > count && on(app), "redo keeps them on");
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert!(layers(app) < count && on(app), "undo keeps them on");
    assert!(app.session.active().unwrap().snapshots().iter().all(|snap| snap.doc.content_credentials));

    app.run(COMMAND, json!({"document": 2, "enabled": false})).unwrap();
    assert!(!on(app));
    app.run(COMMAND, json!({"document": null, "enabled": true})).unwrap();
    assert!(on(app), "null is the active document");
    app.run(COMMAND, json!({"enabled": false})).unwrap();
    for bad in [json!({}), json!({"enabled": 1}), json!({"enabled": true, "document": 3}), json!({"enabled": true, "document": -1})] {
        assert!(app.run(COMMAND, bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(flags(&h), [false; 3]);
}
