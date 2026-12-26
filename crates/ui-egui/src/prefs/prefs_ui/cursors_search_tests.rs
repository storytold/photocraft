//! #19430: the Preferences search finds the custom Cursors page by its settings, not only by its title, and the page
//! still draws its own rows rather than generated ones.
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        crate::prefs_ui::open_preferences(&mut app, "general");
        app
    });
    h.run_steps(5);
    h
}

/// Types `query` into the Preferences search field.
fn search(h: &mut H, query: &str) {
    h.get_by_label("Search settings").click();
    h.run_steps(2);
    h.get_by_label("Search settings").type_text(query);
    h.run_steps(5);
}

/// The nodes labelled `label`, ignoring case.
fn count(h: &H, role: Role, label: &str) -> usize {
    let label = label.to_lowercase();
    h.query_all(By::new().role(role).predicate(move |node| node.label().is_some_and(|text| text.to_lowercase() == label))).count()
}

#[test]
fn searching_for_a_cursors_setting_lists_the_cursors_page() {
    for query in ["crosshair", "brush preview", "painting", "leash"] {
        let mut h = harness();
        search(&mut h, query);
        assert!(h.query_all_by_label("Cursors").next().is_some(), "searching {query:?} lists Cursors");
        // Other pages can match too, so pick Cursors in the page list (left of the page). The page it shows is the
        // app's own Cursors page, not rows the framework generated from the settings.
        h.query_all_by_label("Cursors").min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().click();
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Group, "Painting Cursors").is_some(), "searching {query:?} shows the custom page");
        assert_eq!(count(&h, Role::CheckBox, "Show Crosshair in Brush Tip"), 1, "searching {query:?} draws one crosshair checkbox");
    }
}

#[test]
fn the_title_still_finds_the_page_and_an_unrelated_search_does_not() {
    let mut h = harness();
    search(&mut h, "cursors");
    assert!(h.query_all_by_label("Cursors").next().is_some(), "the page title finds Cursors");
    let mut h = harness();
    search(&mut h, "zzqx");
    assert!(h.query_all_by_label("Cursors").next().is_none());
}
