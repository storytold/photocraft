//! #17392: Preferences › Type lists the reference application's rows, in its order, inside Type Options, each with
//! a hover text of its own; PhotoCraft's font menu rows and its spelling row (#8204) come after them, and a
//! display-only note about the text engine closes the page.
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The page's check boxes, top to bottom, as the reference application labels and orders them.
const CHECKBOXES: [&str; 8] = [
    "Use Smart Quotes",
    "Enable Missing Glyph Protection",
    "Show Font Names in English",
    "Use ESC key to commit text",
    "Set default font size automatically",
    "Enable Type layer glyph alternates",
    "Fill new type layers with placeholder text",
    "Automatic detection of Bulleted and Numbered lists while typing",
];
/// PhotoCraft's own check box (#8204), in its own group after the font menu rows.
const SPELLING: &str = "Check Spelling as You Type";
/// The number field that ends Type Options.
const RECENT_FONTS: &str = "Number of Recent Fonts to Display";
const AWAY: egui::Pos2 = egui::pos2(5.0, 1195.0);

fn page() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1200.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en", "interface.showTooltips": true}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "type");
        app
    });
    h.run_steps(5);
    h
}

fn label(node: &egui_kittest::Node<'_>) -> String {
    node.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_string()
}

/// The labels of the check boxes shown on the page, top to bottom.
fn checkboxes(h: &H) -> Vec<String> {
    let mut boxes: Vec<(f32, String)> = h.query_all_by_role(Role::CheckBox).map(|node| (node.rect().top(), label(&node))).collect();
    boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
    boxes.into_iter().map(|(_, label)| label).collect()
}

fn recent_fonts(h: &H) -> egui_kittest::Node<'_> {
    h.query_all_by_role(Role::SpinButton).find(|node| label(node) == RECENT_FONTS).expect("the Number of Recent Fonts to Display field")
}

fn tips(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).filter(|label| !label.is_empty()).collect()
}

/// Moves the input clock on with the pointer still.
fn advance_clock(h: &mut H, seconds: f64) {
    let now = h.ctx.input(|input| input.time);
    h.input_mut().time = Some(now + seconds);
    h.step();
    h.input_mut().time = None;
}

/// Rests the pointer on the control at `center` past the tooltip delay; returns the tips shown.
fn hover(h: &mut H, center: egui::Pos2) -> Vec<String> {
    h.hover_at(AWAY);
    h.step();
    advance_clock(h, 0.25);
    h.hover_at(center);
    h.step();
    advance_clock(h, 0.75);
    h.step();
    tips(h)
}

#[test]
fn the_reference_rows_come_first_in_their_order_inside_type_options() {
    let h = page();
    let expected: Vec<&str> = CHECKBOXES.iter().copied().chain([SPELLING]).collect();
    assert_eq!(checkboxes(&h), expected, "the page's check boxes, with nothing PhotoCraft does not implement yet");
    let options = h.get_by_role_and_label(Role::Group, "Type Options");
    let inside: Vec<String> = options.query_all_by_role(Role::CheckBox).map(|node| label(&node)).collect();
    assert_eq!(inside.len(), CHECKBOXES.len(), "every check box is inside Type Options: {inside:?}");
    let last_box = options.get_by_role_and_label(Role::CheckBox, CHECKBOXES[CHECKBOXES.len() - 1]).rect();
    let recent = recent_fonts(&h).rect();
    assert!(options.rect().contains_rect(recent), "the recent fonts field is inside Type Options");
    assert!(recent.top() >= last_box.bottom(), "the recent fonts field ends Type Options");

    let font_menu = h.get_by_role_and_label(Role::Group, "Font Menu");
    assert!(font_menu.rect().top() >= options.rect().bottom(), "PhotoCraft's own rows come after the reference rows");
    font_menu.get_by_role_and_label(Role::ComboBox, "Font preview");
    let spelling = h.get_by_role_and_label(Role::Group, "Spelling");
    assert!(spelling.rect().top() >= font_menu.rect().bottom(), "the spelling row comes after the font menu rows");
    spelling.get_by_role_and_label(Role::CheckBox, SPELLING);
    let note = h.get_by_role_and_label(Role::Group, "Text Engine");
    assert!(note.rect().top() >= spelling.rect().bottom(), "the text engine note closes the page");
}

#[test]
fn every_type_option_shows_its_own_tooltip() {
    let mut h = page();
    assert!(tips(&h).is_empty(), "the resting page shows no tooltip: {:?}", tips(&h));
    let mut centers: Vec<(String, egui::Pos2)> =
        CHECKBOXES.iter().map(|name| (name.to_string(), h.get_by_role_and_label(Role::CheckBox, name).rect().center())).collect();
    centers.push((RECENT_FONTS.to_string(), recent_fonts(&h).rect().center()));
    let mut seen: Vec<String> = Vec::new();
    for (name, center) in centers {
        let shown = hover(&mut h, center);
        assert_eq!(shown.len(), 1, "{name} shows one tooltip: {shown:?}");
        assert!(!seen.contains(&shown[0]) && shown[0] != name, "{name} has a tooltip of its own, not {:?}", shown[0]);
        seen.push(shown[0].clone());
    }
}

#[test]
fn the_list_detection_tooltip_matches_the_reference_application() {
    let mut h = page();
    let center = h.get_by_role_and_label(Role::CheckBox, CHECKBOXES[CHECKBOXES.len() - 1]).rect().center();
    assert_eq!(
        hover(&mut h, center),
        ["Determines whether to automatically detect bulleted and numbered lists while typing"],
        "the list detection hover text is the reference application's (#25627)"
    );
}

#[test]
fn the_text_engine_note_is_display_only() {
    let h = page();
    let note = h.get_by_role_and_label(Role::Group, "Text Engine");
    note.get_by_role_and_label(Role::Image, "Text Engine");
    assert!(note.query_all_by_role(Role::Label).any(|node| label(&node).contains("text engine")), "the note describes PhotoCraft's text engine");
    for role in [Role::Button, Role::Link, Role::CheckBox, Role::TextInput, Role::SpinButton, Role::ComboBox] {
        assert!(note.query_all_by_role(role).next().is_none(), "the note holds no {role:?}");
    }
}

#[test]
fn searching_quotes_finds_use_smart_quotes() {
    let mut h = page();
    h.get_by_label("Search settings").click();
    h.run_steps(2);
    h.event(egui::Event::Text("quotes".into()));
    h.run_steps(5);
    assert_eq!(checkboxes(&h), ["Use Smart Quotes"]);
}
