//! #28418: Float in Window on a document in one pane of a split layout leaves the other panes standing. Measured in
//! the reference application: from 3-up Vertical's W1 W2 | W4 | W3 with W4 active, W4 floats and W1 W2 | W3 stay as
//! two columns of equal width. The other layouts were not measured: their panes stay and fill the document area.

use egui::{Rect, vec2};
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with documents W1..W`n` tabbed in one strip, W1 active.
fn documents(n: usize) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for i in 1..=n {
            app.run("file.new", json!({"width": 300, "height": 200, "name": format!("W{i}")})).unwrap();
        }
        app
    });
    h.run_steps(4);
    activate(&mut h, "W1");
    h
}

fn index(h: &H, name: &str) -> usize {
    h.state().session.documents().iter().position(|st| st.doc.name == name).expect("the document is open")
}

fn activate(h: &mut H, name: &str) {
    let i = index(h, name);
    h.state_mut().session.set_active(i);
    h.run_steps(2);
}

fn run(h: &mut H, command: &str, params: Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, &format!("window.arrange.{command}"), params).unwrap();
    h.run_steps(4);
}

fn name(app: &PhotocraftApp, id: photocraft_doc::DocId) -> String {
    app.session.documents().iter().find(|st| st.doc.id == id).map(|st| st.doc.name.clone()).unwrap_or_default()
}

/// The tabs of each docked pane.
fn tabs(h: &H) -> Vec<Vec<String>> {
    let app = h.state();
    app.ui.document_windows.docked.iter().map(|group| group.documents.iter().map(|key| name(app, key.doc)).collect()).collect()
}

/// The document each pane shows and the pane's rect; empty while one strip shows.
fn panes(h: &H) -> Vec<(String, Rect)> {
    let app = h.state();
    let panes = crate::canvas::document_area::pane_views(app, app.last_canvas_rect).unwrap_or_default();
    panes.into_iter().map(|(key, _, pane)| (name(app, key.doc), pane)).collect()
}

fn pane(h: &H, name: &str) -> Rect {
    panes(h).into_iter().find(|(shown, _)| shown == name).map(|(_, rect)| rect).expect("a pane shows the document")
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 2.0
}

/// The panes lie side by side or stacked with no part of the document area left empty.
fn assert_filled(h: &H, case: &str) {
    let area = h.state().last_canvas_rect;
    let panes = panes(h);
    let covered: f32 = panes.iter().map(|(_, pane)| pane.area()).sum();
    assert!(panes.iter().all(|(_, pane)| area.expand(0.5).contains_rect(*pane)), "{case}: {panes:?} in {area:?}");
    assert!((covered - area.area()).abs() < area.area() * 0.01, "{case}: the panes fill {area:?}: {panes:?}");
}

#[test]
fn the_other_panes_stay_as_two_even_columns() {
    let mut h = documents(4);
    run(&mut h, "threeUpVertical", json!({}));
    assert_eq!(tabs(&h), [vec!["W1", "W2"], vec!["W4"], vec!["W3"]]);
    activate(&mut h, "W4");
    run(&mut h, "floatInWindow", json!({}));

    assert_eq!(tabs(&h), [vec!["W1", "W2"], vec!["W3"]]);
    let (left, right) = (pane(&h, "W1"), pane(&h, "W3"));
    assert!(near(left.width(), right.width()) && left.right() <= right.left() + 0.5, "two even columns: {left:?} {right:?}");
    assert_filled(&h, "3-up Vertical");
    let app = h.state();
    let floating: Vec<String> = app.ui.document_windows.floating.iter().map(|(group, _)| name(app, group.documents[0].doc)).collect();
    assert_eq!(floating, ["W4"]);
    assert_eq!(app.session.active_index(), Some(index(&h, "W4")), "W4 stays active");
}

/// The floated document stays the active one, so no pane is: a click on the first pane's canvas activates its document.
#[test]
fn a_click_on_the_first_pane_activates_it_while_the_active_document_floats() {
    let mut h = documents(4);
    run(&mut h, "threeUpVertical", json!({}));
    activate(&mut h, "W4");
    let area = h.state().last_canvas_rect;
    // The window floats over the right pane, clear of the pane the click goes to.
    run(&mut h, "floatInWindow", json!({"position": [area.center().x + 60.0, area.top() + 60.0]}));
    assert_eq!(h.state().session.active_index(), Some(index(&h, "W4")));
    let first = pane(&h, "W1").center();
    h.event(egui::Event::PointerMoved(first));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: first, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(2);
    }
    assert_eq!(h.state().session.active_index(), Some(index(&h, "W1")), "the clicked pane's document is active");
}

/// A pane that still holds tabs keeps its place and size, and the other panes keep the tab they show, also when the
/// tab is dragged off.
#[test]
fn a_pane_with_tabs_left_keeps_the_layout() {
    for params in [json!({}), json!({"position": [300.0, 200.0]})] {
        let mut h = documents(5);
        run(&mut h, "twoUpHorizontal", json!({}));
        assert_eq!(tabs(&h), [vec!["W1", "W2", "W3", "W4"], vec!["W5"]]);
        h.state_mut().ui.split_at.rows = vec![0.7];
        h.run_steps(2);
        let before = pane(&h, "W5");
        run(&mut h, "floatInWindow", params.clone());

        assert_eq!(tabs(&h), [vec!["W2", "W3", "W4"], vec!["W5"]], "{params}");
        assert_eq!(pane(&h, "W5"), before, "{params}: the other pane does not move");
        assert_filled(&h, "2-up Horizontal");
    }
}

/// Whichever pane of whichever layout floats, the other documents keep a pane each and leave no part of the area empty.
#[test]
fn every_layout_keeps_its_other_panes() {
    for (layout, count) in
        [("threeUpVertical", 3), ("threeUpHorizontal", 3), ("threeUpStacked", 3), ("fourUp", 4), ("sixUp", 6), ("tileAllHorizontally", 4), ("tile", 6)]
    {
        for gone in 1..=count {
            let mut h = documents(count);
            run(&mut h, layout, json!({}));
            let gone = format!("W{gone}");
            activate(&mut h, &gone);
            run(&mut h, "floatInWindow", json!({}));
            let mut shown: Vec<String> = panes(&h).into_iter().map(|(name, _)| name).collect();
            shown.sort();
            let left: Vec<String> = (1..=count).map(|i| format!("W{i}")).filter(|name| *name != gone).collect();
            assert_eq!(shown, left, "{layout} without {gone}");
            assert_filled(&h, &format!("{layout} without {gone}"));
        }
    }
}

/// 4-up: the pane below takes the left column, the right column does not move.
#[test]
fn four_up_gives_the_space_to_the_pane_in_the_same_column() {
    let mut h = documents(4);
    run(&mut h, "fourUp", json!({}));
    let before = panes(&h);
    let area = h.state().last_canvas_rect;
    let at = |left: bool, top: bool| {
        let found = before.iter().find(|(_, pane)| (pane.center().x < area.center().x) == left && (pane.center().y < area.center().y) == top);
        found.expect("4-up has a pane in each corner").clone()
    };
    let (gone, below) = (at(true, true).0, at(true, false).0);
    let right = [at(false, true), at(false, false)];
    activate(&mut h, &gone);
    run(&mut h, "floatInWindow", json!({}));
    assert!(near(pane(&h, &below).height(), area.height()), "{below} takes the left column: {:?}", panes(&h));
    for (name, rect) in right {
        assert!(pane(&h, &name).center().distance(rect.center()) < 2.0, "{name} does not move: {:?}", panes(&h));
    }
}

/// With one pane left there is nothing to split: the ordinary tab strip shows, as from one tab strip.
#[test]
fn a_last_pane_is_the_tab_strip() {
    let mut h = documents(3);
    run(&mut h, "twoUpVertical", json!({}));
    activate(&mut h, "W3");
    run(&mut h, "floatInWindow", json!({}));
    assert_eq!(tabs(&h), [["W1", "W2"]]);
    assert!(panes(&h).is_empty(), "one strip shows");
    assert_eq!(h.state().ui.document_windows.arrangement, None);
}

/// A second document floats out of what the first one left, and the window that floats already moves without ending
/// the split.
#[test]
fn panes_stay_split_as_more_documents_float() {
    let mut h = documents(4);
    run(&mut h, "fourUp", json!({}));
    let two = panes(&h);
    for i in [0, 1] {
        activate(&mut h, &two[i].0);
        run(&mut h, "floatInWindow", json!({}));
    }
    assert_eq!(panes(&h).len(), 2, "{:?}", panes(&h));
    assert_filled(&h, "4-up without its top row");
    let moved = h.state().session.documents()[index(&h, &two[1].0)].doc.id;
    run(&mut h, "floatInWindow", json!({"document": moved.0, "position": [300.0, 200.0]}));
    assert_eq!(panes(&h).len(), 2, "moving a floating window leaves the panes: {:?}", panes(&h));
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);
    let window = |h: &H| h.state().ui.document_windows.floating.iter().find(|(group, _)| group.documents[0].doc == moved).map(|(_, rect)| *rect);
    assert_eq!(window(&h).map(|rect| rect.min), Some(egui::pos2(300.0, 200.0)), "the window that floats already moves to the position");
    run(&mut h, "floatInWindow", json!({"document": moved.0, "position": [420.0, 260.0]}));
    assert_eq!(window(&h).map(|rect| rect.min), Some(egui::pos2(420.0, 260.0)), "and moves again");
    assert_eq!(h.state().ui.document_windows.floating.len(), 2);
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
    let mut h = documents(5);
    run(&mut h, "twoUpHorizontal", json!({}));
    assert_eq!(tabs(&h), [vec!["W1", "W2", "W3", "W4"], vec!["W5"]]);
    h.state_mut().ui.split_at.rows = vec![0.7];
    h.run_steps(2);
    let before = pane(&h, "W5");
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

    assert_eq!(tabs(&h), [vec!["W1", "W2", "W4"], vec!["W5"]]);
    assert_eq!(pane(&h, "W5"), before, "the other pane does not move");
    assert_filled(&h, "2-up Horizontal");
    let app = h.state();
    let floating: Vec<String> = app.ui.document_windows.floating.iter().map(|(group, _)| name(app, group.documents[0].doc)).collect();
    assert_eq!(floating, ["W3"]);
    assert_eq!(app.session.active_index(), Some(index(&h, "W3")), "the torn-off document is the active one");
}

/// The command a torn-off tab sends names the tab's document and view: a document that is not the active one floats,
/// not the active document, and the panes stay.
#[test]
fn floating_a_named_document_and_view_leaves_the_active_document_and_the_panes() {
    let mut h = documents(5);
    run(&mut h, "twoUpHorizontal", json!({}));
    let id = h.state().session.documents()[index(&h, "W3")].doc.id;
    assert_ne!(h.state().session.active_index(), Some(index(&h, "W3")));
    run(&mut h, "floatInWindow", json!({"document": id.0, "view": 0, "position": [300.0, 200.0]}));

    assert_eq!(tabs(&h), [vec!["W1", "W2", "W4"], vec!["W5"]]);
    assert_filled(&h, "2-up Horizontal");
    let app = h.state();
    let floating: Vec<(String, egui::Pos2)> =
        app.ui.document_windows.floating.iter().map(|(group, rect)| (name(app, group.documents[0].doc), rect.min)).collect();
    assert_eq!(floating, [("W3".to_string(), egui::pos2(300.0, 200.0))]);
}
