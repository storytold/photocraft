//! Preferences page steps clear the active search and include pages the search hid.

use craft::ui::dialog::StackDialog as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn preferences() -> H {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        super::open_preferences(&mut app, "tools");
        app
    });
    h.run_steps(4);
    h
}

fn page(h: &H) -> String {
    h.state()
        .framework
        .dialogs
        .get::<super::dialogs::PrefsDialog>()
        .expect("Preferences is open")
        .json_fields()
        .and_then(|fields| fields["page"].as_str().map(str::to_owned))
        .unwrap()
}

/// Whether the page list lists the page titled `title` (the page body may carry the same name).
fn listed(h: &H, title: &str) -> bool {
    h.query_all_by_label(title).any(|node| node.accesskit_node().role() == egui::accesskit::Role::ListItem)
}

/// The page id and title a press of `button` shows from Tools with nothing typed: the neighbour in the full list.
fn neighbour(button: &str) -> (String, &'static str) {
    let mut h = preferences();
    h.get_by_label(button).click_accesskit();
    h.run_steps(3);
    let id = page(&h);
    let title = photocraft_engine::prefs::SECTIONS.iter().find(|(at, _)| *at == id).map(|(_, title)| *title).expect("a known page");
    (id, title)
}

#[test]
fn prev_and_next_clear_search_and_reach_the_unfiltered_neighbor() {
    for button in ["Next", "Prev"] {
        let (expected, title) = neighbour(button);
        assert_ne!(expected, "tools", "{button} leaves Tools");
        let mut h = preferences();
        h.get_by_label("Search settings").click();
        h.event(egui::Event::Text("grid".into()));
        h.run_steps(3);
        assert_eq!(h.get_by_label("Search settings").accesskit_node().value().as_deref(), Some("grid"));
        assert_eq!(page(&h), "tools");
        assert!(listed(&h, "Tools") && !listed(&h, title), "the search lists Tools and hides {title}");
        // The press goes to the button itself: in this window size the open suggestion list lies over the Prev and Next
        // column, and a pointer click there picks a suggestion instead.
        h.get_by_label(button).click_accesskit();
        h.run_steps(3);
        assert_eq!(page(&h), expected, "{button} moves one page from Tools through the full list");
        assert!(h.get_by_label("Search settings").accesskit_node().value().as_deref().is_none_or(str::is_empty), "{button} clears the field");
        assert!(listed(&h, "General") && listed(&h, title), "the full page list is restored");
    }
}
