//! #30375: the History panel keeps its three buttons in place, as the reference does: with no document open they
//! show greyed, and with only the first state the trash shows greyed instead of disappearing.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const DELETE: &str = "Delete Current State";
const SNAPSHOT: &str = "Create New Snapshot";
const DOCUMENT: &str = "Create New Document from Current State";
const BUTTONS: [&str; 3] = [DOCUMENT, SNAPSHOT, DELETE];

fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(320.0, 480.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::history::history(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

/// Each button's name with whether it is live, and its place.
fn buttons(h: &H) -> Vec<(&'static str, bool, egui::Rect)> {
    BUTTONS
        .iter()
        .map(|name| {
            let node = h.get_by_label(name);
            (*name, !node.accesskit_node().is_disabled(), node.rect())
        })
        .collect()
}

fn live(h: &H) -> Vec<(&'static str, bool)> {
    buttons(h).into_iter().map(|(name, on, _)| (name, on)).collect()
}

#[test]
fn with_no_document_the_three_buttons_show_greyed() {
    let mut h = harness(app());
    assert_eq!(live(&h), BUTTONS.map(|name| (name, false)), "all three in place, greyed");
    // A click on a greyed button does nothing.
    let status = h.state().ui.status.clone();
    for name in BUTTONS {
        h.get_by_label(name).click();
        h.run_steps(2);
    }
    assert!(h.state().session.active().is_none(), "no document was made");
    assert_eq!(h.state().ui.status, status, "the clicks reported nothing");
    assert_eq!(live(&h), BUTTONS.map(|name| (name, false)), "the buttons are still greyed after the clicks");
}

#[test]
fn with_only_the_first_state_the_trash_shows_greyed_and_the_buttons_keep_their_places() {
    let mut h = harness(app());
    let closed: Vec<egui::Rect> = buttons(&h).into_iter().map(|(_, _, rect)| rect).collect();
    h.state_mut().run("file.new", json!({"width": 32, "height": 24})).unwrap();
    h.run_steps(4);
    assert_eq!(live(&h), [(DOCUMENT, true), (SNAPSHOT, true), (DELETE, false)], "only the first state: the trash is greyed");
    let opened: Vec<egui::Rect> = buttons(&h).into_iter().map(|(_, _, rect)| rect).collect();
    assert_eq!(opened, closed, "opening a document moves no button");

    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(live(&h), BUTTONS.map(|name| (name, true)), "a later state can be deleted");
    let edited: Vec<egui::Rect> = buttons(&h).into_iter().map(|(_, _, rect)| rect).collect();
    assert_eq!(edited, closed, "an edit moves no button");
}
