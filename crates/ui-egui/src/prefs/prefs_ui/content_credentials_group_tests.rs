//! #16838: Preferences › History & Content Credentials shows the Content Credentials (Beta): Document Settings group:
//! three radios and the Ask when opening row with their labels and tooltips, the row greyed (keeping its value) unless
//! None is selected, the Description box filled while the pointer is on the group, and OK storing what Cancel drops.
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::{Value, json};

use super::custom_rows::content_credentials::{ASK_CHECKBOX, ASK_LABEL, DESCRIPTION, DESCRIPTION_TITLE, RADIOS, TITLE};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const NONE: &str = RADIOS[0].1;
const SAVED: &str = RADIOS[1].1;
const ALL: &str = RADIOS[2].1;

fn window(document: &str, ask: bool) -> H {
    let document = document.to_string();
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        let values = json!({
            "interface.language": "en",
            "interface.showTooltips": true,
            "historyLog.contentCredentials.document": document,
            "historyLog.contentCredentials.askWhenOpening": ask,
        });
        app.run("prefs.set", json!({"values": values})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "historyLog");
        app
    });
    h.run_steps(5);
    h
}

fn stored(h: &H) -> Value {
    h.state().session.prefs().get("historyLog.contentCredentials").unwrap()
}

fn radio_checked(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::Group, TITLE).get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)
}

/// The Ask when opening checkbox: (checked, enabled).
fn ask(h: &H) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::Group, TITLE).get_by_role_and_label(Role::CheckBox, ASK_CHECKBOX);
    let node = node.accesskit_node();
    (node.toggled() == Some(Toggled::True), !node.is_disabled())
}

fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(Role::Group, TITLE).get_by_role_and_label(role, label).click();
    h.run_steps(4);
}

fn description_shown(h: &H) -> bool {
    h.get_by_role_and_label(Role::Group, DESCRIPTION_TITLE).query_by_label(DESCRIPTION).is_some()
}

fn hover(h: &mut H, pos: egui::Pos2) {
    h.hover_at(pos);
    h.run_steps(3);
}

#[test]
fn the_group_shows_the_three_radios_and_the_ask_row_with_their_tooltips() {
    let h = window("none", true);
    let group = h.get_by_role_and_label(Role::Group, TITLE);
    for (_, label, tooltip) in RADIOS {
        let radio = group.get_by_role_and_label(Role::RadioButton, label);
        assert_eq!(radio.accesskit_node().description().as_deref(), Some(tooltip), "{label}");
    }
    assert!(radio_checked(&h, NONE), "None is selected by default");
    assert!(!radio_checked(&h, SAVED) && !radio_checked(&h, ALL));
    let checkbox = group.get_by_role_and_label(Role::CheckBox, ASK_CHECKBOX);
    assert_eq!(checkbox.accesskit_node().description().as_deref(), Some(RADIOS[0].2));
    assert!(group.query_by_label(ASK_LABEL).is_some(), "the row's label");
    assert_eq!(ask(&h), (true, true), "checked and enabled under None");
}

#[test]
fn the_ask_row_is_greyed_unless_none_and_keeps_its_value() {
    for (document, label) in [("saved", SAVED), ("all", ALL)] {
        for checked in [true, false] {
            let mut h = window(document, checked);
            assert!(radio_checked(&h, label), "{document}");
            assert_eq!(ask(&h), (checked, false), "{document}: greyed, keeping {checked}");
            // A click on the greyed checkbox changes nothing.
            click(&mut h, Role::CheckBox, ASK_CHECKBOX);
            assert_eq!(ask(&h), (checked, false));
        }
    }
    // Picking another radio greys or frees the row in the window, before OK.
    let mut h = window("none", false);
    click(&mut h, Role::RadioButton, SAVED);
    assert_eq!(ask(&h), (false, false));
    click(&mut h, Role::RadioButton, NONE);
    assert_eq!(ask(&h), (false, true));
}

#[test]
fn hovering_a_control_of_the_group_fills_the_description_box() {
    let mut h = window("none", true);
    hover(&mut h, egui::pos2(2.0, 998.0));
    assert!(!description_shown(&h), "empty while the pointer is elsewhere");
    let group = h.get_by_role_and_label(Role::Group, TITLE);
    let targets = [
        group.get_by_role_and_label(Role::RadioButton, NONE).rect().center(),
        group.get_by_role_and_label(Role::RadioButton, ALL).rect().center(),
        group.get_by_role_and_label(Role::CheckBox, ASK_CHECKBOX).rect().center(),
    ];
    for pos in targets {
        hover(&mut h, pos);
        assert!(description_shown(&h), "at {pos:?}");
        hover(&mut h, egui::pos2(2.0, 998.0));
        assert!(!description_shown(&h));
    }
    // Also while the row is greyed.
    let mut h = window("saved", true);
    let pos = h.get_by_role_and_label(Role::Group, TITLE).get_by_role_and_label(Role::CheckBox, ASK_CHECKBOX).rect().center();
    hover(&mut h, pos);
    assert!(description_shown(&h), "on the greyed checkbox");
}

#[test]
fn ok_stores_the_group_and_cancel_leaves_it_unchanged() {
    let mut h = window("none", true);
    click(&mut h, Role::CheckBox, ASK_CHECKBOX);
    click(&mut h, Role::RadioButton, ALL);
    assert_eq!(stored(&h), json!({"document": "none", "askWhenOpening": true, "export": "none"}), "nothing is written before OK");
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert_eq!(stored(&h), json!({"document": "none", "askWhenOpening": true, "export": "none"}), "Cancel");

    let mut h = window("none", true);
    click(&mut h, Role::CheckBox, ASK_CHECKBOX);
    click(&mut h, Role::RadioButton, SAVED);
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert_eq!(stored(&h), json!({"document": "saved", "askWhenOpening": false, "export": "none"}), "OK");

    // Reopened, the page shows the stored values.
    crate::prefs_ui::open_preferences(h.state_mut(), "historyLog");
    h.run_steps(5);
    assert!(radio_checked(&h, SAVED));
    assert_eq!(ask(&h), (false, false));
}

/// Search finds the group by the labels its rows draw themselves, which the framework does not see: "Ask when
/// opening" or a radio's label lists the page with the group shown.
#[test]
fn preferences_search_finds_the_group_by_its_drawn_labels() {
    use craft::i18n::Folder;
    use craft::i18n::matcher::Matcher;
    use craft::ui::patterns::preferences::{PreferencesModel, SettingsDocument, StandardPage, list_pages, row_shown};

    use super::custom_rows::content_credentials::GROUP;

    let doc = SettingsDocument::new(super::fields::PrefPages::default())
        .expect("the default preferences")
        .pages(StandardPage::ALL.into_iter().map(super::dialogs::page_info).collect::<Vec<_>>())
        .rules(super::fields::rules(&egui::Context::default()));
    let pages = PreferencesModel::pages(&doc);
    use super::custom_rows::content_credentials::{EXPORT_NOTE, EXPORT_RADIOS, EXPORT_TITLE};
    for query in [ASK_CHECKBOX, ASK_LABEL, TITLE, NONE, SAVED, ALL, EXPORT_TITLE, EXPORT_NOTE, EXPORT_RADIOS[1].1] {
        let matcher = Matcher::new(&Folder::new("en"), query);
        let shown = list_pages(&pages, &matcher).into_iter().any(|listed| {
            let page = &pages[listed.index];
            page.id == "historyLog" && page.groups.iter().flat_map(|g| &g.rows).any(|r| r.key == GROUP && row_shown(&matcher, &listed, r))
        });
        assert!(shown, "searching {query:?} shows the Content Credentials group");
    }
}

/// The Description is PhotoCraft's own text: it names nothing PhotoCraft lacks (generative AI, a Content Credentials
/// panel under Window).
#[test]
fn the_description_names_nothing_photocraft_lacks() {
    for missing in ["generative AI", "Window >"] {
        assert!(!DESCRIPTION.contains(missing), "{missing:?} in {DESCRIPTION:?}");
    }
    assert!(DESCRIPTION.contains("PhotoCraft"));
}

/// The Description box is as tall on the Export As Options radios as on the Document Settings controls and as with
/// the pointer elsewhere, and each text it shows is drawn whole inside it: the box is sized for the longest text it can
/// show. A text's accessible rect is clipped to the box, so a cut text shows as one ending at the box's edge (or less
/// than a line tall) instead of above its bottom padding.
#[test]
fn the_description_box_holds_each_text_at_one_size() {
    use super::custom_rows::content_credentials::{EXPORT_DESCRIPTION, EXPORT_DESCRIPTION_NONE, EXPORT_RADIOS, EXPORT_TITLE};

    let mut h = window("none", true);
    let box_rect = |h: &H| h.get_by_role_and_label(Role::Group, DESCRIPTION_TITLE).rect();
    hover(&mut h, egui::pos2(2.0, 998.0));
    let empty = box_rect(&h);
    let document = h.get_by_role_and_label(Role::Group, TITLE).get_by_role_and_label(Role::RadioButton, NONE).rect().center();
    let export = h.get_by_role_and_label(Role::Group, EXPORT_TITLE);
    let targets = [
        (document, vec![DESCRIPTION]),
        (export.get_by_role_and_label(Role::RadioButton, EXPORT_RADIOS[0].1).rect().center(), vec![EXPORT_DESCRIPTION, EXPORT_DESCRIPTION_NONE]),
        (export.get_by_role_and_label(Role::RadioButton, EXPORT_RADIOS[1].1).rect().center(), vec![EXPORT_DESCRIPTION, EXPORT_DESCRIPTION_NONE]),
    ];
    for (pos, texts) in targets {
        hover(&mut h, pos);
        let shown = box_rect(&h);
        assert!((shown.height() - empty.height()).abs() < 0.5, "at {pos:?}: {shown:?}, {empty:?} with the pointer elsewhere");
        for text in texts {
            let rect = h.get_by_role_and_label(Role::Group, DESCRIPTION_TITLE).get_by_label(text).rect();
            let line = h.ctx.global_style().text_styles[&egui::TextStyle::Body].size;
            assert!(rect.min.y >= shown.min.y && rect.height() >= line, "at {pos:?}: {text:?} at {rect:?} in the box {shown:?}");
            assert!(rect.max.y < shown.max.y - 2.0, "at {pos:?}: {text:?} at {rect:?} is cut by the bottom of the box {shown:?}");
        }
    }
}

/// Keyboard users see the Description too: it fills while one of the group's controls has keyboard focus, with the
/// pointer elsewhere, and empties again when the focus leaves the group.
#[test]
fn focusing_a_control_of_the_group_fills_the_description_box() {
    for (role, label) in [(Role::RadioButton, NONE), (Role::RadioButton, ALL), (Role::CheckBox, ASK_CHECKBOX)] {
        let mut h = window("none", true);
        hover(&mut h, egui::pos2(2.0, 998.0));
        assert!(!description_shown(&h), "empty before {label} has focus");
        h.get_by_role_and_label(Role::Group, TITLE).get_by_role_and_label(role, label).focus();
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::Group, TITLE).get_by_role_and_label(role, label).is_focused(), "{label} has focus");
        assert!(description_shown(&h), "focus on {label}");
        h.get_by_label("Cancel").focus();
        h.run_steps(3);
        assert!(!description_shown(&h), "focus left the group from {label}");
    }
}

/// The Description says PhotoCraft can't attach Content Credentials to saved files yet, so the radios don't promise
/// what a save then warns it couldn't do.
#[test]
fn the_description_says_photocraft_cannot_attach_them_yet() {
    assert!(DESCRIPTION.contains("cannot attach them to saved files yet"), "{DESCRIPTION:?}");
}
