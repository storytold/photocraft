//! #18995: Guides, Grid & Slices › Path and › Controls, and Path Options shared with the path tools' gear.
use craft::draw::ui::PathOptionsSettings;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{ControlColor, PathOptionsColor};
use serde_json::json;

use crate::PhotocraftApp;
use crate::prefs_ui::{apply_window, open_preferences};

type H = Harness<'static, Box<PhotocraftApp>>;

const PATH: &str = "Path Options";
const WIDTH: &str = "Width";
const CONTROL: &str = "Control Color";

fn window() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        open_preferences(&mut app, "guidesGridAndSlices");
        app
    });
    h.run_steps(5);
    h
}

fn combo<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("missing dropdown {label}"))
}

fn shown(h: &H, label: &str) -> String {
    combo(h, label).accesskit_node().value().unwrap_or_default()
}

/// Opens the list of a dropdown; the width combo's text takes a click, so its list opens with Alt+Down.
fn open_list(h: &mut H, label: &str) {
    combo(h, label).click();
    h.run_steps(2);
    if label == WIDTH {
        h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowDown);
    }
    h.run_steps(3);
}

/// The labels of the options the open list offers, top to bottom; separators are no options.
fn options(h: &mut H, label: &str) -> Vec<String> {
    open_list(h, label);
    let mut rows: Vec<(f32, String)> =
        h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().center().y, n.accesskit_node().label().unwrap_or_default())).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    rows.into_iter().map(|(_, label)| label).collect()
}

fn pick(h: &mut H, label: &str, entry: &str) {
    open_list(h, label);
    h.get_by_role_and_label(Role::ListBoxOption, entry).click();
    h.run_steps(4);
}

fn type_width(h: &mut H, text: &str) {
    combo(h, WIDTH).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn preview_name(h: &H) -> String {
    h.query_all_by_role(Role::Image)
        .filter_map(|n| n.accesskit_node().label().map(|l| l.to_string()))
        .find(|l| l.starts_with("Path preview"))
        .expect("a named path preview")
}

#[test]
fn path_and_controls_lists_offer_the_measured_entries_in_order() {
    let mut h = window();
    assert_eq!(options(&mut h, PATH), ["Default", "Light Blue", "Light Red", "Green", "Medium Blue", "Yellow", "Magenta", "Cyan", "Light Gray", "Black"]);
    assert_eq!(options(&mut h, WIDTH), ["Other", "1 px", "2 px", "3 px"]);
    assert_eq!(
        options(&mut h, CONTROL),
        ["Classic", "Default", "Green", "Chartreuse", "Yellow", "Orange", "Red", "Magenta", "Purple", "Indigo", "Fuchsia", "Seafoam", "White", "Black"]
    );
    for (label, tooltip) in
        [(PATH, "Set the non-printing, on-screen display for paths"), (WIDTH, "Line thickness to use for Path display"), (CONTROL, "Set control colors")]
    {
        assert_eq!(combo(&h, label).accesskit_node().description().as_deref(), Some(tooltip));
    }
    // Path comes before Controls, the width under its colour.
    assert!(combo(&h, PATH).rect().bottom() <= combo(&h, WIDTH).rect().top());
    assert!(combo(&h, WIDTH).rect().bottom() <= combo(&h, CONTROL).rect().top());
}

#[test]
fn defaults_show_default_and_one_pixel_and_keep_the_gears_theme_line() {
    let h = window();
    assert_eq!((shown(&h, PATH), shown(&h, WIDTH), shown(&h, CONTROL)), ("Default".into(), "1 px".into(), "Default".into()));
    let gear = h.state().ui.tool_options.path_options;
    assert_eq!((gear.color, gear.thickness), (None, None), "the default draws paths as before");
    assert!(preview_name(&h).contains("Default"));
}

#[test]
fn the_pages_colour_and_width_reach_the_gear_and_the_preview() {
    let mut h = window();
    assert_eq!(preview_name(&h), "Path preview: Default, 1 px");
    pick(&mut h, PATH, "Light Red");
    type_width(&mut h, "3");
    // The named colour and the width are in the preview's own label, not only in its image hash.
    assert_eq!(preview_name(&h), "Path preview: Light Red, 3 px", "the preview follows the draft");
    assert!(h.state().ui.tool_options.path_options.color.is_none(), "nothing reaches the gear before Apply");
    apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
    let gear = h.state().ui.tool_options.path_options;
    // The gear's colour and thickness pinned as measured values, not through the page's own constants.
    assert_eq!(gear.color, Some([0xff, 0x4a, 0x4a]));
    assert_eq!(gear.thickness, Some(3.0));
    assert_eq!(preview_name(&h), "Path preview: Light Red, 3 px", "the applied page still draws the preview");

    // Back to 1 px gives the gear its theme line again.
    pick(&mut h, WIDTH, "1 px");
    apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.path_options.thickness, None);
}

#[test]
fn a_typed_width_over_the_gears_range_is_clamped_to_it() {
    // Today's gear range (craft-libs `PathOptionsSettings::THICKNESS_RANGE` = 0.5..=8.0); the reference's own
    // width-field range and its Other entry are not measured, so the page clamps to what the gear already uses.
    let mut h = window();
    type_width(&mut h, "12");
    apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.path_options_width, 8.0, "the typed 12 stores as 8");
    assert_eq!(h.state().ui.tool_options.path_options.thickness, Some(8.0));
    assert_eq!(shown(&h, WIDTH), "8 px");
    // And the same from below.
    type_width(&mut h, "0");
    apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.path_options_width, 0.5, "the typed 0 stores as 0.5");
    // A sign is part of the number: "+2" is 2, and "-2" clamps to the bottom of the range instead of being ignored.
    type_width(&mut h, "+2");
    apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.path_options_width, 2.0, "the typed +2 stores as 2");
    type_width(&mut h, "-2");
    apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.path_options_width, 0.5, "the typed -2 stores as 0.5");
}

#[test]
fn the_gears_colour_and_thickness_show_on_the_page() {
    let mut h = window();
    {
        let gear = &mut h.state_mut().ui.tool_options.path_options;
        gear.color = PathOptionsColor::MediumBlue.rgb();
        gear.thickness = Some(2.0);
    }
    h.run_steps(4);
    assert_eq!((shown(&h, PATH), shown(&h, WIDTH)), ("Medium Blue".into(), "2 px".into()));
    let saved = &h.state().session.prefs().guides_grid_and_slices;
    assert_eq!((saved.path_options_color, saved.path_options_width), (PathOptionsColor::MediumBlue, 2.0));
    let gear = h.state().ui.tool_options.path_options;
    assert_eq!((gear.color, gear.thickness), (PathOptionsColor::MediumBlue.rgb(), Some(2.0)), "no write comes back");
}

#[test]
fn a_gear_colour_no_entry_has_survives_the_page_until_an_entry_is_picked() {
    let mut h = window();
    let own = Some([0x12, 0x34, 0x56]);
    h.state_mut().ui.tool_options.path_options.color = own;
    h.run_steps(6);
    assert_eq!(h.state().ui.tool_options.path_options.color, own);
    assert_eq!(shown(&h, PATH), "#123456");
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.path_options_color, PathOptionsColor::Custom);
    // Applying another setting of the page leaves the gear's colour alone.
    pick(&mut h, CONTROL, "Seafoam");
    apply_window(h.state_mut()).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.tool_options.path_options.color, own);
    pick(&mut h, PATH, "Default");
    apply_window(h.state_mut()).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.tool_options.path_options.color, None);
}

#[test]
fn the_stored_custom_colour_round_trips_through_prefs_set() {
    let mut h = window();
    // A gear colour no Path Options entry has: the sync stores it on the page as `custom`.
    h.state_mut().ui.tool_options.path_options.color = Some([0x12, 0x34, 0x56]);
    h.run_steps(6);
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.path_options_color, PathOptionsColor::Custom);
    // Feed the page's own saved value back through the command: what the app writes, prefs.set must take.
    let stored = h.state_mut().run("prefs.get", json!({"path": "guidesGridAndSlices.pathOptionsColor"})).unwrap();
    assert_eq!(stored, json!("custom"));
    h.state_mut().run("prefs.set", json!({"path": "guidesGridAndSlices.pathOptionsColor", "value": stored.clone()})).unwrap();
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.path_options_color, PathOptionsColor::Custom, "the value sticks");
    // The measured dropdown still offers no Custom entry.
    assert_eq!(options(&mut h, PATH), ["Default", "Light Blue", "Light Red", "Green", "Medium Blue", "Yellow", "Magenta", "Cyan", "Light Gray", "Black"]);
}

#[test]
fn a_prefs_colour_change_does_not_replace_a_gear_colour_the_page_cannot_name() {
    let mut h = window();
    let own = Some([0x12, 0x34, 0x56]);
    // The gear moves to a colour no Path Options entry names while prefs.set names Cyan on the page.
    h.state_mut().ui.tool_options.path_options.color = own;
    h.state_mut().run("prefs.set", json!({"values": {"guidesGridAndSlices.pathOptionsColor": "cyan"}})).unwrap();
    h.run_steps(6);
    assert_eq!(h.state().ui.tool_options.path_options.color, own, "the gear keeps the colour no entry names");
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.path_options_color, PathOptionsColor::Custom, "the page names what the gear holds");
    // Later frames leave both alone: the link does not fight the gear every frame.
    h.run_steps(6);
    let gear = h.state().ui.tool_options.path_options;
    assert_eq!((gear.color, h.state().session.prefs().guides_grid_and_slices.path_options_color), (own, PathOptionsColor::Custom));
}

#[test]
fn a_page_width_change_keeps_a_gear_colour_change_of_the_same_frame() {
    let mut h = window();
    // The gear turns Green while prefs.set changes only the page's width, before one sync sees either.
    h.state_mut().ui.tool_options.path_options.color = PathOptionsColor::Green.rgb();
    h.state_mut().run("prefs.set", json!({"values": {"guidesGridAndSlices.pathOptionsWidth": 3}})).unwrap();
    h.run_steps(6);
    let gear = h.state().ui.tool_options.path_options;
    assert_eq!((gear.color, gear.thickness), (PathOptionsColor::Green.rgb(), Some(3.0)), "both edits survive");
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.path_options_color, PathOptionsColor::Green);
}

#[test]
fn custom_without_a_gear_colour_shows_what_the_gear_draws() {
    let mut h = window();
    h.state_mut().run("prefs.set", json!({"values": {"guidesGridAndSlices.pathOptionsColor": "custom"}})).unwrap();
    h.run_steps(6);
    assert_eq!(h.state().ui.tool_options.path_options.color, None);
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.path_options_color, PathOptionsColor::Default, "no custom colour to name");
    assert_eq!(shown(&h, PATH), "Default");
}

#[test]
fn prefs_set_takes_the_three_keys_and_refuses_what_the_page_cannot_hold() {
    let mut session = photocraft_engine::Session::new();
    let values = json!({"values": {
        "guidesGridAndSlices.pathOptionsColor": "cyan",
        "guidesGridAndSlices.pathOptionsWidth": 2.5,
        "guidesGridAndSlices.controlColor": "indigo",
    }});
    session.execute("prefs.set", values).unwrap();
    let saved = session.prefs().guides_grid_and_slices.clone();
    assert_eq!((saved.path_options_color, saved.control_color), (PathOptionsColor::Cyan, ControlColor::Indigo));
    assert!(saved.path_options_width > 2.0);
    // The width takes the gear's Thickness range.
    let (lo, hi) = PathOptionsSettings::THICKNESS_RANGE.into_inner();
    assert_eq!(photocraft_engine::prefs::range("guidesGridAndSlices.pathOptionsWidth"), Some((f64::from(lo), f64::from(hi))));
    for (key, value) in [
        ("pathOptionsColor", json!("purple")),
        ("pathOptionsWidth", json!(f64::from(hi) + 1.0)),
        ("pathOptionsWidth", json!(f64::from(lo) / 2.0)),
        ("controlColor", json!("teal")),
    ] {
        assert!(session.execute("prefs.set", json!({"path": format!("guidesGridAndSlices.{key}"), "value": value})).is_err(), "{key} = {value}");
    }
    assert_eq!(session.prefs().guides_grid_and_slices, saved, "a refused value changes nothing");
}

#[test]
fn prefs_set_reaches_the_gear_and_persists() {
    use photocraft_engine::prefs::SavedPrefsExt as _;
    let mut h = window();
    // The frame link, not a hand call: the same every-frame path the app runs (#18995).
    h.state_mut().run("prefs.set", json!({"values": {"guidesGridAndSlices.pathOptionsColor": "green", "guidesGridAndSlices.pathOptionsWidth": 4}})).unwrap();
    h.run_steps(4);
    let gear = h.state().ui.tool_options.path_options;
    assert_eq!(gear.color, Some([0x4a, 0xff, 0x4a]));
    assert_eq!(gear.thickness, Some(4.0));
    assert_eq!((shown(&h, PATH), shown(&h, WIDTH)), ("Green".into(), "4 px".into()), "the page shows the set values");
    let saved = h.state().session.prefs_to_json();
    let mut restored = photocraft_engine::Session::new();
    restored.load_prefs_json(&saved).unwrap();
    assert_eq!(restored.prefs().guides_grid_and_slices, h.state().session.prefs().guides_grid_and_slices);
}

#[test]
fn a_reset_of_the_page_resets_the_path_tools_gear_too() {
    // Page › gear is one setting (#18995), so resetting the section also puts Default and 1 px back on
    // the path tools' gear. Intended, and pinned here so a later change cannot move it silently.
    let mut h = window();
    pick(&mut h, PATH, "Light Red");
    pick(&mut h, WIDTH, "2 px");
    apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
    let set = h.state().ui.tool_options.path_options;
    assert_eq!((set.color, set.thickness), (Some([0xff, 0x4a, 0x4a]), Some(2.0)), "the page set the gear first");
    h.state_mut().run("prefs.reset", json!({"path": "guidesGridAndSlices"})).unwrap();
    h.run_steps(4);
    let gear = h.state().ui.tool_options.path_options;
    assert_eq!((gear.color, gear.thickness), (None, None), "the reset page pushes Default and 1 px onto the gear");
    assert_eq!((shown(&h, PATH), shown(&h, WIDTH)), ("Default".into(), "1 px".into()));
}
