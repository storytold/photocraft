//! #28418: Float in Window on a document in one pane of a split layout leaves the other panes standing. Measured in
//! the reference application: from 3-up Vertical's W1 W2 | W4 | W3 with W4 active, W4 floats and W1 W2 | W3 stay as
//! two columns of equal width. The other layouts were not measured: their panes stay and fill the document area.

use egui::{Rect, vec2};
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::ViewKey;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Where the document area of the undrawn app lies.
const AREA: Rect = Rect::from_min_max(egui::pos2(60.0, 80.0), egui::pos2(1160.0, 860.0));

fn open(app: &mut PhotocraftApp, n: usize) {
    for i in 1..=n {
        app.run("file.new", json!({"width": 300, "height": 200, "name": format!("W{i}")})).unwrap();
    }
}

/// An app that draws nothing, with documents W1..W`n` tabbed in one strip, W1 active. The panes are read from the
/// layout over [`AREA`].
fn documents(n: usize) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    open(&mut app, n);
    app.last_canvas_rect = AREA;
    app.document_arrange_area = Some(AREA);
    app.sync_views();
    activate(&mut app, "W1");
    app
}

/// [`documents`] in an app that draws its document area, for the tests that use the pointer.
fn drawn(n: usize) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        open(&mut app, n);
        app
    });
    h.run_steps(4);
    set_active(h.state_mut(), "W1");
    h.run_steps(2);
    h
}

fn index(app: &PhotocraftApp, name: &str) -> usize {
    app.session.documents().iter().position(|st| st.doc.name == name).expect("the document is open")
}

fn set_active(app: &mut PhotocraftApp, name: &str) {
    let i = index(app, name);
    app.session.set_active(i);
}

/// [`set_active`] in the undrawn app, with what the next frame does.
fn activate(app: &mut PhotocraftApp, name: &str) {
    set_active(app, name);
    let key = ViewKey::first(app.session.documents()[index(app, name)].doc.id);
    app.sync_views();
    // The pane shows it, as the document area's next pass does.
    if let Some(group) = app.ui.document_windows.docked.iter_mut().find(|group| group.documents.contains(&key)) {
        group.shown = Some(key);
    }
}

fn arrange(app: &mut PhotocraftApp, command: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, &format!("window.arrange.{command}"), params).unwrap();
}

/// [`arrange`] in the undrawn app, with the view sync of the next frame.
fn run(app: &mut PhotocraftApp, command: &str, params: Value) {
    arrange(app, command, params);
    app.sync_views();
}

fn name(app: &PhotocraftApp, id: photocraft_doc::DocId) -> String {
    app.session.documents().iter().find(|st| st.doc.id == id).map(|st| st.doc.name.clone()).unwrap_or_default()
}

/// The tabs of each docked pane.
fn tabs(app: &PhotocraftApp) -> Vec<Vec<String>> {
    app.ui.document_windows.docked.iter().map(|group| group.documents.iter().map(|key| name(app, key.doc)).collect()).collect()
}

/// The first document of each floating window.
fn floating(app: &PhotocraftApp) -> Vec<String> {
    app.ui.document_windows.floating.iter().map(|(group, _)| name(app, group.documents[0].doc)).collect()
}

/// The document each pane shows and the pane's rect; empty while one strip shows.
fn panes(app: &PhotocraftApp) -> Vec<(String, Rect)> {
    let panes = crate::canvas::document_area::pane_views(app, app.last_canvas_rect).unwrap_or_default();
    panes.into_iter().map(|(key, _, pane)| (name(app, key.doc), pane)).collect()
}

fn pane(app: &PhotocraftApp, name: &str) -> Rect {
    panes(app).into_iter().find(|(shown, _)| shown == name).map(|(_, rect)| rect).expect("a pane shows the document")
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 2.0
}

/// The panes lie side by side or stacked with no part of the document area left empty.
fn assert_filled(app: &PhotocraftApp, case: &str) {
    let area = app.last_canvas_rect;
    let panes = panes(app);
    let covered: f32 = panes.iter().map(|(_, pane)| pane.area()).sum();
    assert!(panes.iter().all(|(_, pane)| area.expand(0.5).contains_rect(*pane)), "{case}: {panes:?} in {area:?}");
    assert!((covered - area.area()).abs() < area.area() * 0.01, "{case}: the panes fill {area:?}: {panes:?}");
}

#[test]
fn the_other_panes_stay_as_two_even_columns() {
    let mut app = documents(4);
    run(&mut app, "threeUpVertical", json!({}));
    assert_eq!(tabs(&app), [vec!["W1", "W2"], vec!["W4"], vec!["W3"]]);
    activate(&mut app, "W4");
    run(&mut app, "floatInWindow", json!({}));

    assert_eq!(tabs(&app), [vec!["W1", "W2"], vec!["W3"]]);
    let (left, right) = (pane(&app, "W1"), pane(&app, "W3"));
    assert!(near(left.width(), right.width()) && left.right() <= right.left() + 0.5, "two even columns: {left:?} {right:?}");
    assert_filled(&app, "3-up Vertical");
    assert_eq!(floating(&app), ["W4"]);
    assert_eq!(app.session.active_index(), Some(index(&app, "W4")), "W4 stays active");
}

/// The floated document stays the active one, so no pane is: a click on the first pane's canvas activates its document.
#[test]
fn a_click_on_the_first_pane_activates_it_while_the_active_document_floats() {
    let mut h = drawn(4);
    arrange(h.state_mut(), "threeUpVertical", json!({}));
    h.run_steps(4);
    set_active(h.state_mut(), "W4");
    h.run_steps(2);
    let area = h.state().last_canvas_rect;
    // The window floats over the right pane, clear of the pane the click goes to.
    arrange(h.state_mut(), "floatInWindow", json!({"position": [area.center().x + 60.0, area.top() + 60.0]}));
    h.run_steps(4);
    assert_eq!(h.state().session.active_index(), Some(index(h.state(), "W4")));
    let first = pane(h.state(), "W1").center();
    h.event(egui::Event::PointerMoved(first));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: first, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(2);
    }
    assert_eq!(h.state().session.active_index(), Some(index(h.state(), "W1")), "the clicked pane's document is active");
}

/// A pane that still holds tabs keeps its place and size, and the other panes keep the tab they show.
#[test]
fn a_pane_with_tabs_left_keeps_the_layout() {
    let mut app = documents(5);
    run(&mut app, "twoUpHorizontal", json!({}));
    assert_eq!(tabs(&app), [vec!["W1", "W2", "W3", "W4"], vec!["W5"]]);
    app.ui.split_at.rows = vec![0.7];
    let before = pane(&app, "W5");
    run(&mut app, "floatInWindow", json!({}));

    assert_eq!(tabs(&app), [vec!["W2", "W3", "W4"], vec!["W5"]]);
    assert_eq!(pane(&app, "W5"), before, "the other pane does not move");
    assert_filled(&app, "2-up Horizontal");
}

/// In Tile too the other documents keep a pane each, and the panes fill the area. craft-libs checks the filled area for
/// every layout of three or more panes, whichever goes (`the_panes_left_after_a_close_fill_the_area`).
#[test]
fn tile_keeps_its_other_panes() {
    let mut app = documents(4);
    run(&mut app, "tile", json!({}));
    activate(&mut app, "W2");
    run(&mut app, "floatInWindow", json!({}));
    let mut shown: Vec<String> = panes(&app).into_iter().map(|(name, _)| name).collect();
    shown.sort();
    assert_eq!(shown, ["W1", "W3", "W4"]);
    assert_filled(&app, "Tile without W2");
}

/// 4-up: the pane below takes the left column, the right column does not move.
#[test]
fn four_up_gives_the_space_to_the_pane_in_the_same_column() {
    let mut app = documents(4);
    run(&mut app, "fourUp", json!({}));
    let before = panes(&app);
    let area = app.last_canvas_rect;
    let at = |left: bool, top: bool| {
        let found = before.iter().find(|(_, pane)| (pane.center().x < area.center().x) == left && (pane.center().y < area.center().y) == top);
        found.expect("4-up has a pane in each corner").clone()
    };
    let (gone, below) = (at(true, true).0, at(true, false).0);
    let right = [at(false, true), at(false, false)];
    activate(&mut app, &gone);
    run(&mut app, "floatInWindow", json!({}));
    assert!(near(pane(&app, &below).height(), area.height()), "{below} takes the left column: {:?}", panes(&app));
    for (name, rect) in right {
        assert!(pane(&app, &name).center().distance(rect.center()) < 2.0, "{name} does not move: {:?}", panes(&app));
    }
}

/// With one pane left there is nothing to split: the ordinary tab strip shows, as from one tab strip.
#[test]
fn a_last_pane_is_the_tab_strip() {
    let mut app = documents(3);
    run(&mut app, "twoUpVertical", json!({}));
    activate(&mut app, "W3");
    run(&mut app, "floatInWindow", json!({}));
    assert_eq!(tabs(&app), [["W1", "W2"]]);
    assert!(panes(&app).is_empty(), "one strip shows");
    assert_eq!(app.ui.document_windows.arrangement, None);
}

/// A second document floats out of what the first one left, and the window that floats already moves without ending
/// the split.
#[test]
fn panes_stay_split_as_more_documents_float() {
    let mut app = documents(4);
    run(&mut app, "fourUp", json!({}));
    let two = panes(&app);
    for i in [0, 1] {
        activate(&mut app, &two[i].0);
        run(&mut app, "floatInWindow", json!({}));
    }
    assert_eq!(panes(&app).len(), 2, "{:?}", panes(&app));
    assert_filled(&app, "4-up without its top row");
    let moved = app.session.documents()[index(&app, &two[1].0)].doc.id;
    run(&mut app, "floatInWindow", json!({"document": moved.0, "position": [300.0, 200.0]}));
    assert_eq!(panes(&app).len(), 2, "moving a floating window leaves the panes: {:?}", panes(&app));
    assert_eq!(app.ui.document_windows.floating.len(), 2);
    let window = |app: &PhotocraftApp| app.ui.document_windows.floating.iter().find(|(group, _)| group.documents[0].doc == moved).map(|(_, rect)| *rect);
    assert_eq!(window(&app).map(|rect| rect.min), Some(egui::pos2(300.0, 200.0)), "the window that floats already moves to the position");
    run(&mut app, "floatInWindow", json!({"document": moved.0, "position": [420.0, 260.0]}));
    assert_eq!(window(&app).map(|rect| rect.min), Some(egui::pos2(420.0, 260.0)), "and moves again");
    assert_eq!(app.ui.document_windows.floating.len(), 2);
}

/// The rect of the tab of document `name` in a pane's tab strip, found by the tab's label.
fn tab_rect(h: &H, name: &str) -> Rect {
    use egui_kittest::kittest::{NodeT, Queryable};
    let area = h.state().last_canvas_rect;
    let found = h.query_all_by_role(egui::accesskit::Role::Tab).find(|node| {
        let label = node.accesskit_node().label().unwrap_or_default().to_string();
        label.starts_with(name) && area.contains(node.rect().center())
    });
    found.expect("a tab strip shows the document").rect()
}

/// Dragging a tab that is not the active document off its strip, as the tab bar reports it (`TornOff`: the document, its
/// view and where it was released), floats that document and keeps the panes.
#[test]
fn a_tab_that_is_not_active_torn_off_the_strip_floats_and_keeps_the_panes() {
    let mut h = drawn(5);
    arrange(h.state_mut(), "twoUpHorizontal", json!({}));
    h.run_steps(4);
    assert_eq!(tabs(h.state()), [vec!["W1", "W2", "W3", "W4"], vec!["W5"]]);
    h.state_mut().ui.split_at.rows = vec![0.7];
    h.run_steps(2);
    let before = pane(h.state(), "W5");
    let from = tab_rect(&h, "W3").center();
    let to = egui::pos2(from.x, 4.0);
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    for step in 1..=8 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (step as f32 / 8.0)));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(4);

    assert_eq!(tabs(h.state()), [vec!["W1", "W2", "W4"], vec!["W5"]]);
    assert_eq!(pane(h.state(), "W5"), before, "the other pane does not move");
    assert_filled(h.state(), "2-up Horizontal");
    assert_eq!(floating(h.state()), ["W3"]);
    assert_eq!(h.state().session.active_index(), Some(index(h.state(), "W3")), "the torn-off document is the active one");

    // The window moves to a place it is given, and drawing it leaves it there.
    let moved = h.state().session.documents()[index(h.state(), "W3")].doc.id;
    arrange(h.state_mut(), "floatInWindow", json!({"document": moved.0, "position": [420.0, 260.0]}));
    h.run_steps(4);
    assert_eq!(h.state().ui.document_windows.floating[0].1.min, egui::pos2(420.0, 260.0));
}
