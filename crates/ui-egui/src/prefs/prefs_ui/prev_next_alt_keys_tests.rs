//! #18246: Alt+N and Alt+P press Next and Prev in Preferences, also while the search field has focus, and type
//! nothing into it. The buttons report N and P as their access keys.

use craft::host::target::Os;
use craft::ui::dialog::StackDialog as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn preferences(section: &str) -> H {
    let section = section.to_owned();
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        super::open_preferences(&mut app, &section);
        app
    });
    // Alt with a letter is an access key on Windows and Linux; macOS types the character instead.
    craft::ui::testing::windows::set_os(&h.ctx, Os::Windows);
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

fn search_text(h: &H) -> String {
    h.get_by_label("Search settings").accesskit_node().value().unwrap_or_default().to_string()
}

/// Puts the keyboard in the search field, as it is when the window opens.
fn focus_search(h: &mut H) {
    h.get_by_label("Search settings").click();
    h.run_steps(3);
}

fn alt(h: &mut H, key: egui::Key) {
    h.key_press_modifiers(egui::Modifiers::ALT, key);
    h.run_steps(3);
}

/// The page a click on `button` shows, from `section`.
fn clicked(section: &str, button: &str) -> String {
    let mut h = preferences(section);
    h.get_by_label(button).click();
    h.run_steps(3);
    page(&h)
}

#[test]
fn alt_letters_step_like_the_buttons_while_the_search_field_has_focus() {
    for (key, button) in [(egui::Key::N, "Next"), (egui::Key::P, "Prev")] {
        let expected = clicked("general", button);
        assert_ne!(expected, "general", "{button} leaves General");
        let mut h = preferences("general");
        focus_search(&mut h);
        alt(&mut h, key);
        assert_eq!(page(&h), expected, "Alt+{key:?} shows the page {button} shows");
        assert_eq!(search_text(&h), "", "Alt+{key:?} types nothing into the search field");
    }
}

#[test]
fn alt_p_comes_back_and_then_wraps_like_prev() {
    let wrapped = clicked("general", "Prev");
    let mut h = preferences("general");
    focus_search(&mut h);
    alt(&mut h, egui::Key::N);
    assert_ne!(page(&h), "general", "Alt+N leaves General");
    alt(&mut h, egui::Key::P);
    assert_eq!(page(&h), "general", "Alt+P comes back to General");
    alt(&mut h, egui::Key::P);
    assert_eq!(page(&h), wrapped, "Alt+P on General wraps as Prev does");
    assert_eq!(search_text(&h), "", "the field stays empty");
    assert!(h.query_by_label("General").is_some(), "the page list still lists every page");
}

#[test]
fn next_and_prev_report_their_access_letters() {
    let h = preferences("general");
    assert_eq!(h.get_by_label("Next").accesskit_node().data().access_key(), Some("N"));
    assert_eq!(h.get_by_label("Prev").accesskit_node().data().access_key(), Some("P"));
}
