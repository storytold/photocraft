//! #18995: Guides, Grid & Slices › Path and › Controls, and Path Options shared with the path tools' gear.
use craft::draw::ui::PathOptionsSettings;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{ControlColor, PathOptionsColor};
use serde_json::json;

use crate::PhotocraftApp;
use crate::prefs_ui::{apply_window, open_preferences};
use crate::state::ToolOptions;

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
fn the_pages_colour_and_width_reach_the_gear_and_the_preview() {
    let mut h = window();
    assert_eq!(preview_name(&h), "Path preview: Default, 1 px");
    let gear = h.state().ui.tool_options.path_options;
    assert_eq!((gear.color, gear.thickness), (None, None), "the default draws paths as before");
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
}

/// A sign is part of the number: "+2" is 2, and "-2" clamps to the bottom of the range instead of being ignored.
#[test]
fn a_typed_width_reads_its_sign_decimals_and_unit() {
    for (typed, width) in [("0", Some(0.0)), ("+2", Some(2.0)), ("-2", Some(-2.0)), ("2,5 px", Some(2.5)), ("px", None)] {
        assert_eq!(super::typed_width(typed), width, "{typed}");
    }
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

/// The app and one pass of the link between the page and the gear, which `prefs_set_and_reset_reach_the_gear_and_a_set_value_persists`
/// shows to run every frame.
fn linked(gear: Option<[u8; 3]>, values: serde_json::Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.tool_options.path_options.color = gear;
    app.run("prefs.set", json!({"values": values})).unwrap();
    ToolOptions::sync_path_options(&mut app);
    app
}

#[test]
fn a_prefs_colour_change_does_not_replace_a_gear_colour_the_page_cannot_name() {
    // The gear moves to a colour no Path Options entry names while prefs.set names Cyan on the page.
    let own = Some([0x12, 0x34, 0x56]);
    let mut app = linked(own, json!({"guidesGridAndSlices.pathOptionsColor": "cyan"}));
    // Later passes leave both alone: the link does not fight the gear every frame.
    for _ in 0..2 {
        let page = app.session.prefs().guides_grid_and_slices.path_options_color;
        assert_eq!((app.ui.tool_options.path_options.color, page), (own, PathOptionsColor::Custom), "the page names what the gear holds");
        ToolOptions::sync_path_options(&mut app);
    }
}

#[test]
fn a_page_width_change_keeps_a_gear_colour_change_of_the_same_frame() {
    // The gear turns Green while prefs.set changes only the page's width, before one sync sees either.
    let app = linked(PathOptionsColor::Green.rgb(), json!({"guidesGridAndSlices.pathOptionsWidth": 3}));
    let gear = app.ui.tool_options.path_options;
    assert_eq!((gear.color, gear.thickness), (PathOptionsColor::Green.rgb(), Some(3.0)), "both edits survive");
    assert_eq!(app.session.prefs().guides_grid_and_slices.path_options_color, PathOptionsColor::Green);
}

#[test]
fn custom_without_a_gear_colour_names_what_the_gear_draws() {
    let app = linked(None, json!({"guidesGridAndSlices.pathOptionsColor": "custom"}));
    assert_eq!(app.ui.tool_options.path_options.color, None);
    assert_eq!(app.session.prefs().guides_grid_and_slices.path_options_color, PathOptionsColor::Default, "no custom colour to name");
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
    // `custom`, which the page stores for a gear colour no entry has, is taken back as prefs.get gives it.
    session.execute("prefs.set", json!({"path": "guidesGridAndSlices.pathOptionsColor", "value": "custom"})).unwrap();
    assert_eq!(session.prefs().guides_grid_and_slices.path_options_color, PathOptionsColor::Custom);
    assert_eq!(session.execute("prefs.get", json!({"path": "guidesGridAndSlices.pathOptionsColor"})).unwrap(), json!("custom"));
}

#[test]
fn prefs_set_and_reset_reach_the_gear_and_a_set_value_persists() {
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

    // Page and gear are one setting (#18995), so resetting the section also puts Default and 1 px back on
    // the path tools' gear. Intended, and pinned here so a later change cannot move it silently.
    h.state_mut().run("prefs.reset", json!({"path": "guidesGridAndSlices"})).unwrap();
    h.run_steps(4);
    let gear = h.state().ui.tool_options.path_options;
    assert_eq!((gear.color, gear.thickness), (None, None), "the reset page pushes Default and 1 px onto the gear");
    assert_eq!((shown(&h, PATH), shown(&h, WIDTH)), ("Default".into(), "1 px".into()));
}
