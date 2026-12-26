//! #27806: short of room, inactive document tabs shorten their titles and keep their close button, the active tab keeps
//! its whole title, and the overflow button shows only once the shortened tabs do not fit; the same in the window's
//! tab bar and in the bar of an arranged pane, while a floating window's tab row keeps whole titles (real app).

use egui::accesskit::Role;
use egui::epaint::Shape;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app at `width` points with `docs` documents named Doc01, Doc02, ..., the one at `active` active.
fn harness(width: f32, docs: usize, active: usize) -> H {
    let mut h = Harness::builder().with_size(vec2(width, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for n in 1..=docs {
            app.run("file.new", json!({"width": 64, "height": 48, "name": format!("Doc{n:02}")})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h.state_mut().session.set_active(active);
    h.run_steps(4);
    h
}

/// The document tabs on screen: each one's document name and rect, from left to right.
fn doc_tabs(h: &H) -> Vec<(String, Rect)> {
    let mut tabs: Vec<(String, Rect)> = h
        .query_all_by_role(Role::Tab)
        .filter_map(|tab| {
            let label = tab.accesskit_node().label()?.to_string();
            let name = label.split(" @").next()?.to_owned();
            name.starts_with("Doc").then(|| (name, tab.rect()))
        })
        .collect();
    tabs.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    tabs
}

/// The overflow buttons of the document tab bars on screen.
fn overflow_buttons(h: &H) -> usize {
    h.query_all_by_label("More tabs").count()
}

/// Whether the title painted in `tab` was cut with an ellipsis.
fn is_cut(h: &H, tab: Rect) -> bool {
    fn find(shape: &Shape, tab: Rect) -> Option<bool> {
        match shape {
            // The strip cuts a title itself, so the painted run is the cut text with its ellipsis.
            Shape::Text(text) if text.galley.text().starts_with("Doc") && tab.contains(text.visual_bounding_rect().center()) => {
                Some(text.galley.text().ends_with('…'))
            }
            Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, tab)),
            Shape::PaintChunk(shapes) => shapes.iter().find_map(|clipped| find(&clipped.shape, tab)),
            _ => None,
        }
    }
    h.output().shapes.iter().find_map(|clipped| find(&clipped.shape, tab)).unwrap_or_else(|| panic!("a title is painted in {tab:?}"))
}

/// The names of the tabs whose title is cut.
fn cut_tabs(h: &H) -> Vec<String> {
    doc_tabs(h).into_iter().filter(|(_, tab)| is_cut(h, *tab)).map(|(name, _)| name).collect()
}

/// Every tab is in the bar, and those of every document but `active` are cut.
fn assert_only_the_active_is_whole(h: &H, docs: usize, active: usize) {
    let tabs = doc_tabs(h);
    assert_eq!(tabs.len(), docs, "every document has a tab in the bar: {tabs:?}");
    assert_eq!(overflow_buttons(h), 0, "no overflow button while the shortened tabs fit");
    let others: Vec<String> = (1..=docs).filter(|&n| n != active + 1).map(|n| format!("Doc{n:02}")).collect();
    assert_eq!(cut_tabs(h), others, "every title but the active one is cut");
}

#[test]
fn inactive_tabs_shorten_and_the_active_one_keeps_its_title() {
    let mut h = harness(1400.0, 9, 2);
    assert_only_the_active_is_whole(&h, 9, 2);
    h.state_mut().session.set_active(7);
    h.run_steps(4);
    assert_only_the_active_is_whole(&h, 9, 7);
}

#[test]
fn tabs_that_fit_keep_whole_titles() {
    let h = harness(1400.0, 3, 0);
    assert_eq!(doc_tabs(&h).len(), 3);
    assert!(cut_tabs(&h).is_empty(), "with room for every title none is cut");
    assert_eq!(overflow_buttons(&h), 0);
}

#[test]
fn the_overflow_button_shows_once_the_shortened_tabs_do_not_fit() {
    let h = harness(1400.0, 40, 0);
    let tabs = doc_tabs(&h);
    assert!(tabs.len() < 40, "some tabs are hidden: {}", tabs.len());
    assert_eq!(overflow_buttons(&h), 1);
    assert!(!is_cut(&h, tabs[0].1), "the active title stays whole");
    assert_eq!(cut_tabs(&h).len(), tabs.len() - 1, "the tabs shorten before any is hidden");
}

#[test]
fn a_shortened_tab_keeps_its_close_button() {
    let mut h = harness(1400.0, 9, 2);
    let (name, tab) = doc_tabs(&h).remove(6);
    assert!(is_cut(&h, tab), "{name} is shortened");
    // The close button sits at the tab's end: the right one on Windows and Linux, the left one on macOS.
    let inset = tab.height() / 2.0;
    let x = if cfg!(target_os = "macos") { tab.left() + inset } else { tab.right() - inset };
    let at = egui::pos2(x, tab.center().y);
    h.hover_at(at);
    h.run_steps(2);
    h.drag_at(at);
    h.run_steps(1);
    h.drop_at(at);
    h.run_steps(4);
    let app = h.state();
    let open: Vec<&str> = app.session.documents().iter().map(|st| st.doc.name.as_str()).collect();
    assert_eq!(open.len(), 8, "the click closed one document: {open:?}");
    assert!(!open.contains(&name.as_str()), "the one of the shortened tab: {open:?}");
}

/// The shortening is for the window's tab bar and the panes' bars: a floating window's tab row keeps whole titles.
#[test]
fn a_floating_windows_tabs_keep_whole_titles() {
    let mut h = harness(1400.0, 1, 0);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
    // New documents join the floating window the active one is in.
    for n in 2..=10 {
        h.state_mut().run("file.new", json!({"width": 64, "height": 48, "name": format!("Doc{n:02}")})).unwrap();
    }
    h.run_steps(2);
    assert_eq!(h.state().ui.document_windows.floating.len(), 1, "one window holds every document");
    // Wide enough for several whole titles, so shortened ones would let more tabs into the row.
    h.state_mut().ui.document_windows.floating[0].1 = Rect::from_min_size(egui::pos2(100.0, 100.0), vec2(700.0, 400.0));
    h.run_steps(6);
    let tabs = doc_tabs(&h);
    assert!(tabs.len() > 1 && tabs.len() < 10, "the window's row shows several tabs, not all: {tabs:?}");
    assert!(cut_tabs(&h).is_empty(), "none is shortened");
}

#[test]
fn a_pane_of_an_arranged_layout_shortens_its_tabs_the_same_way() {
    let mut h = harness(1400.0, 5, 0);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
    h.run_steps(4);
    let app = h.state();
    let groups = &app.ui.document_windows.docked;
    assert_eq!(groups.len(), 2, "two panes");
    let crowded = groups.iter().max_by_key(|group| group.documents.len()).expect("a pane");
    let shown = crowded.shown.or_else(|| crowded.documents.first().copied()).expect("the pane shows a document");
    let shown = super::document_index(app, shown.doc).expect("an open document");
    let names: Vec<&str> =
        crowded.documents.iter().filter_map(|key| super::document_index(app, key.doc)).map(|i| app.session.documents()[i].doc.name.as_str()).collect();
    let tabs: Vec<(String, Rect)> = doc_tabs(&h).into_iter().filter(|(name, _)| names.contains(&name.as_str())).collect();
    let front = app.session.documents()[shown].doc.name.clone();
    // Too many for whole titles, few enough for the shortened ones: none may go to the overflow list.
    assert!(names.len() > 2, "the pane holds several documents: {names:?}");
    assert_eq!(tabs.len(), names.len(), "every document of the pane has a tab in its bar: {tabs:?}");
    assert_eq!(overflow_buttons(&h), 0, "no overflow button while the shortened tabs fit");
    for (name, tab) in &tabs {
        assert_eq!(is_cut(&h, *tab), *name != front, "only {front}, which the pane shows, keeps its whole title: {name}");
    }
}
