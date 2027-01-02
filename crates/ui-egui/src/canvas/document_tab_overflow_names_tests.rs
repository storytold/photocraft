//! #27808: the list behind a document tab bar's overflow button names each document alone, without the zoom, layer,
//! mode and profile mark its tab shows; the same in the window's tab bar and in the bar of an arranged pane.

use egui::accesskit::{Role, Toggled};
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::jobs::Started;
use serde_json::json;

use crate::PhotocraftApp;

use super::tab_title_at;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The documents alone: 15 of them named Doc01, Doc02, ..., more than the tab bar holds; Doc03 is active.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for n in 1..=15 {
        app.run("file.new", json!({"width": 64, "height": 48, "name": name(n)})).unwrap();
    }
    app.session.set_active(2);
    crate::canvas::testing::documents_window(app, vec2(700.0, 600.0))
}

fn name(n: usize) -> String {
    format!("Doc{n:02}")
}

fn names(range: std::ops::RangeInclusive<usize>) -> Vec<String> {
    range.map(name).collect()
}

fn run(h: &mut H, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(4);
}

/// A file named `name` starts opening in the background and stays at it until its job is cancelled.
fn start_opening(h: &mut H, name: &str) -> photocraft_engine::jobs::JobId {
    let app = h.state_mut();
    app.background_jobs = true;
    let started = app
        .session
        .start_job(
            "test.open",
            json!({}),
            "Open",
            false,
            |ctx| loop {
                ctx.check()?;
                std::thread::sleep(std::time::Duration::from_millis(1));
            },
            |_, ()| Ok(json!({})),
        )
        .unwrap();
    let Started::Job(job) = started else { panic!("the job runs in the background") };
    app.jobs.opens.push(crate::jobs_ui::OpenTab { job, name: name.into(), path: None, error_source: None, slot: None, order: None });
    job
}

/// Opens the list of the overflow button inside `area`.
fn open_list(h: &mut H, area: Rect) {
    h.query_all_by_label("More tabs").find(|more| area.contains_rect(more.rect())).expect("the tab bar overflows").click();
    h.run_steps(5);
}

/// The open list's rows from top to bottom: each one's text and whether it is checked.
fn rows(h: &H) -> Vec<(String, bool)> {
    let mut rows: Vec<(f32, String, bool)> = [Role::MenuItemCheckBox, Role::MenuItem, Role::MenuItemRadio]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .filter_map(|row| {
            let node = row.accesskit_node();
            let label = node.label()?.to_string();
            label.contains("Doc").then(|| (row.rect().top(), label, node.toggled() == Some(Toggled::True)))
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label, checked)| (label, checked)).collect()
}

fn texts(rows: &[(String, bool)]) -> Vec<String> {
    rows.iter().map(|(text, _)| text.clone()).collect()
}

fn checked(rows: &[(String, bool)]) -> Vec<&str> {
    rows.iter().filter(|(_, on)| *on).map(|(text, _)| text.as_str()).collect()
}

/// Whether a tab on screen carries document `i`'s whole title.
fn shows_full_title(h: &H, i: usize) -> bool {
    let title = tab_title_at(h.state(), i, h.state().ui.views[i].zoom * 100.0);
    h.query_all_by_role(Role::Tab).any(|tab| tab.accesskit_node().label().is_some_and(|label| label.starts_with(&title)))
}

#[test]
fn the_list_names_documents_and_opening_files_alone_and_a_pick_shows_the_full_title() {
    let mut h = harness();
    // A layer's name joins the tab's title, not the list's row.
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    let job = start_opening(&mut h, "Doc-opening.psd");
    h.run_steps(4);
    assert!(tab_title_at(h.state(), 2, 100.0).contains("Layer"), "the title names the layer");
    assert!(shows_full_title(&h, 2), "the active tab keeps its whole title");

    let window = h.ctx.content_rect();
    open_list(&mut h, window);
    let listed = rows(&h);
    let mut expected = names(1..=15);
    expected.push("Doc-opening.psd".into());
    assert_eq!(texts(&listed), expected, "every document by its name, in tab order, then the file still opening");
    assert_eq!(checked(&listed), ["Doc03"], "the active document has the check mark");

    h.query_all_by_label("Doc14").next().expect("the row of Doc14").click();
    h.run_steps(4);
    assert_eq!(h.state().session.active_index(), Some(13), "the picked document is active");
    assert!(shows_full_title(&h, 13), "and its tab shows the whole title");
    let _ = crate::jobs_ui::cancel(h.state_mut(), job);
}

#[test]
fn a_panes_list_names_documents_alone() {
    let mut h = harness();
    // Doc15 first and Doc01 last: whichever pane is checked, its tab order differs from the name order.
    h.state_mut().run("document.move", json!({"document": 14, "to": 0})).unwrap();
    h.state_mut().run("document.move", json!({"document": 1, "to": 14})).unwrap();
    run(&mut h, "window.arrange.twoUpVertical");
    let area = h.state().last_canvas_rect;
    let panes = crate::canvas::document_area::arranged_panes(h.state(), area).expect("the documents are arranged");
    let groups = h.state().ui.document_windows.docked.clone();
    let (group, (_, pane)) = groups.iter().zip(panes).max_by_key(|(group, _)| group.documents.len()).expect("two panes");
    // A pane lists its documents in the session's tab order.
    let mut held: Vec<usize> = group.documents.iter().filter_map(|key| super::document_index(h.state(), key.doc)).collect();
    held.sort();
    let held: Vec<String> = held.into_iter().map(|i| h.state().session.documents()[i].doc.name.clone()).collect();
    let mut by_name = held.clone();
    by_name.sort();
    assert_ne!(held, by_name, "the pane's tab order is not its name order");

    open_list(&mut h, pane);
    assert_eq!(texts(&rows(&h)), held, "the pane's documents by name, in tab order");
}

/// How the list tells two views of one document apart is not specified: they keep their titles, which carry each
/// view's zoom. Once one of them is in its own window it is not in this bar, so the docked one needs nothing to tell it
/// apart.
#[test]
fn two_views_of_a_document_keep_their_titles_in_the_list_until_one_floats() {
    let mut h = harness();
    run(&mut h, "window.arrange.newWindowForDocument");
    let window = h.ctx.content_rect();
    open_list(&mut h, window);
    let listed = texts(&rows(&h));
    assert_eq!(listed.iter().filter(|text| text.starts_with("Doc03 @ ")).count(), 2, "both views by their titles: {listed:?}");
    assert_eq!(listed.iter().filter(|text| text.contains('@')).count(), 2, "the other documents by name: {listed:?}");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(rows(&h).is_empty(), "the list is closed");

    run(&mut h, "window.arrange.floatInWindow");
    let doc = h.state().session.documents()[2].doc.id;
    assert_eq!(super::views_of(h.state(), doc).len(), 2, "the document still has two views");
    assert_eq!(super::docked_views_of(h.state(), 2).len(), 1, "one of them is docked");
    open_list(&mut h, window);
    assert_eq!(texts(&rows(&h)), names(1..=15), "every document by its name");
}
