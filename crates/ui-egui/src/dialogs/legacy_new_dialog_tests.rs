//! #25926: with Preferences › General › Use Legacy "New Document" Interface on, File › New opens the classic New
//! dialog; off, the New Document dialog.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{ColorMode, DocumentOptions};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_doc::Document;
use photocraft_engine::prefs::Unit;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const PREF: &str = "general.useLegacyNewDocumentInterface";
const ARTBOARD_TYPES: [&str; 4] = ["web", "mobile", "iconography", "artboard"];

fn app(legacy: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
    if legacy {
        app.run("prefs.set", json!({"path": PREF, "value": true})).unwrap();
    }
    app
}

/// The app's dialogs with the preference on, without the rest of the window.
fn harness() -> AppHarness {
    let app = app(true);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1440.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

/// The open dialogs' ids and fields, the top one last.
fn dialogs(h: &AppHarness) -> Vec<(DialogId, Value)> {
    h.state().framework.dialogs.open_dialogs().into_iter().map(|d| (d.id, d.fields.unwrap_or_default())).collect()
}

/// Whether the one open dialog is the classic one: only it has a Document Type.
fn classic(h: &AppHarness) -> bool {
    let open = dialogs(h);
    assert_eq!(open.len(), 1, "one dialog is open: {open:?}");
    open[0].1.get("documentType").is_some()
}

/// Runs File › New with the preference on and returns the classic dialog.
fn open(h: &mut AppHarness) -> DialogId {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.new", json!({})).unwrap();
    h.run_steps(4);
    assert!(classic(h), "File › New opens the classic dialog");
    dialogs(h)[0].0
}

fn fields(h: &AppHarness, id: DialogId) -> Value {
    dialogs(h).into_iter().find(|(open, _)| *open == id).expect("the New dialog is open").1
}

fn set(h: &mut AppHarness, id: DialogId, field: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value.clone()).unwrap_or_else(|e| panic!("{field} = {value}: {e}"));
    h.run_steps(2);
}

/// Types `text` over the number field `name` and leaves it with Tab.
fn type_number(h: &mut AppHarness, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(2);
    tap(h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text(text.into()));
    h.run_steps(2);
    tap(h, Key::Tab, Modifiers::NONE);
    h.run_steps(4);
}

fn press(h: &mut AppHarness, button: &str) {
    h.get_by_role_and_label(Role::Button, button).click();
    h.run_steps(6);
}

fn active(h: &AppHarness) -> &Document {
    &h.state().session.active().expect("a document is open").doc
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or_else(|| panic!("a number: {value}"))
}

#[test]
fn the_preference_picks_the_dialog_file_new_opens() {
    let mut h = app_harness(app(false));
    assert_eq!(h.state_mut().run("prefs.get", json!({"path": PREF})).unwrap(), json!(false), "off by default");
    tap(&mut h, Key::N, Modifiers::COMMAND);
    h.run_steps(6);
    assert!(!classic(&h), "off: Ctrl+N opens the New Document dialog");
    tap(&mut h, Key::Escape, Modifiers::NONE);
    h.run_steps(4);

    h.state_mut().run("prefs.set", json!({"path": PREF, "value": true})).unwrap();
    tap(&mut h, Key::N, Modifiers::COMMAND);
    h.run_steps(6);
    assert!(classic(&h), "on: Ctrl+N opens the classic dialog");
    tap(&mut h, Key::Escape, Modifiers::NONE);
    h.run_steps(4);
    assert!(dialogs(&h).is_empty(), "Escape closes it");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.new", json!({})).unwrap();
    h.run_steps(6);
    assert!(classic(&h), "on: the menu item opens the classic dialog");
    press(&mut h, "Cancel");
    assert!(dialogs(&h).is_empty(), "Cancel closes it");
    assert!(h.state().session.documents().is_empty(), "Escape and Cancel create nothing");

    crate::menus::invoke(h.state_mut(), &ctx, "file.new", json!({"width": 12, "height": 8})).unwrap();
    h.run_steps(4);
    assert!(dialogs(&h).is_empty(), "file.new with params opens no dialog");
    assert_eq!((active(&h).size.width, active(&h).size.height), (12, 8));
}

#[test]
fn ok_creates_the_document_the_rows_describe() {
    let mut h = harness();
    let id = open(&mut h);
    // The opening focus is in Name with its text selected, so typing replaces it.
    h.event(Event::Text("Leaflet".into()));
    h.run_steps(2);
    set(&mut h, id, "documentType", json!("usPaper"));
    set(&mut h, id, "preset", json!("legal"));
    set(&mut h, id, "colorMode", json!("Cmyk"));
    set(&mut h, id, "depth", json!("Sixteen"));
    set(&mut h, id, "background", json!("Transparent"));
    press(&mut h, "OK");
    assert!(dialogs(&h).is_empty(), "OK closes the dialog");

    let made = active(&h);
    let got = (made.name.clone(), made.size, made.resolution_dpi, made.mode, made.depth, made.layers.len(), made.layers[0].name.clone());
    // Legal is 8.5 x 14 in.
    assert_eq!((got.0.as_str(), got.1.width, got.1.height, got.2), ("Leaflet", 2550, 4200, 300.0));
    let params = json!({"name": "Leaflet", "width": 2550, "height": 4200, "resolution": 300, "mode": "cmyk", "depth": 16, "background": "transparent"});
    h.state_mut().run("file.new", params).unwrap();
    let direct = active(&h);
    let want = (direct.name.clone(), direct.size, direct.resolution_dpi, direct.mode, direct.depth, direct.layers.len(), direct.layers[0].name.clone());
    assert_eq!(got, want, "the same document as file.new makes from those values");
}

#[test]
fn the_name_counts_up_past_the_open_documents() {
    let mut h = harness();
    let id = open(&mut h);
    assert_eq!(fields(&h, id)["name"], "Untitled-1");
    press(&mut h, "OK");
    let id = open(&mut h);
    assert_eq!(fields(&h, id)["name"], "Untitled-2");
    press(&mut h, "OK");
    assert_eq!(active(&h).name, "Untitled-2");
}

#[test]
fn each_type_applies_its_first_size_and_says_whether_it_makes_an_artboard() {
    let mut h = harness();
    let id = open(&mut h);
    for (kind, first) in [
        ("usPaper", "letter"),
        ("internationalPaper", "a4"),
        ("photo", "landscape-3x2"),
        ("web", "web-most-common"),
        ("mobile", "iphone-16"),
        ("film", "hdtv-1080p"),
        ("iconography", "icon-152"),
        ("art", "grid-1000"),
        ("artboard", "iphone-16"),
    ] {
        set(&mut h, id, "documentType", json!(kind));
        assert_eq!(fields(&h, id)["preset"], json!(first), "{kind}");
        let artboard = ARTBOARD_TYPES.contains(&kind);
        assert_eq!(fields(&h, id)["artboard"], json!(artboard), "{kind}");
        assert_eq!(h.query_by_role_and_label(Role::ComboBox, "Artboard Size").is_some(), artboard, "{kind}: the size row's label");
        assert_eq!(h.query_by_role_and_label(Role::ComboBox, "Size").is_some(), !artboard, "{kind}: the size row's label");
        assert_eq!(h.query_by_role_and_label(Role::ComboBox, "Pixel Aspect Ratio").is_some(), !artboard, "{kind}: the aspect row");
    }
    for kind in ["default", "custom"] {
        set(&mut h, id, "documentType", json!(kind));
        assert_eq!(fields(&h, id)["preset"], Value::Null, "{kind} has no Size list");
        assert!(h.get_by_role_and_label(Role::ComboBox, "Size").accesskit_node().is_disabled(), "{kind}: Size is greyed");
    }
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "documentType", json!("clipboard")).is_err(), "no image on the clipboard");
}

#[test]
fn the_default_size_is_metric_and_an_edit_makes_it_custom() {
    let mut h = harness();
    let id = open(&mut h);
    let shown = fields(&h, id);
    assert_eq!((&shown["documentType"], &shown["size"]["width"], &shown["size"]["height"]), (&json!("default"), &json!(1890), &json!(1417)));
    let width = h.get_by_role_and_label(Role::SpinButton, "Width").accesskit_node().value();
    assert_eq!(width.as_deref(), Some("16"), "the width reads in centimetres");

    // Each side has its own unit: the height in pixels keeps its pixels when the resolution changes.
    set(&mut h, id, "heightUnit", json!("pixels"));
    assert_eq!(fields(&h, id)["documentType"], "default", "a unit is only how a value shows");
    set(&mut h, id, "resolutionUnit", json!("pixelsPerInch"));
    type_number(&mut h, "Resolution", "150");
    let shown = fields(&h, id);
    assert_eq!((number(&shown["size"]["width"]), number(&shown["size"]["height"])), (945.0, 1417.0));
    assert_eq!(shown["documentType"], "custom");
}

/// The classic dialog shows the same English metric names as Print and Info (#31078).
#[test]
fn the_classic_dialog_names_the_metric_units_as_print_and_info_do() {
    let mut h = harness();
    let id = open(&mut h);
    set(&mut h, id, "heightUnit", json!("centimetres"));
    set(&mut h, id, "resolutionUnit", json!("pixelsPerCentimetre"));
    for (label, expected) in [("Width Unit", "Centimeters"), ("Height Unit", "Centimeters"), ("Resolution Unit", "Pixels/Centimeter")] {
        let shown = h.get_by_role_and_label(Role::ComboBox, label).accesskit_node().value();
        assert_eq!(shown.as_deref(), Some(expected), "{label}");
    }
    set(&mut h, id, "heightUnit", json!("millimetres"));
    let shown = h.get_by_role_and_label(Role::ComboBox, "Height Unit").accesskit_node().value();
    assert_eq!(shown.as_deref(), Some("Millimeters"));
}

#[test]
fn a_length_keeps_its_size_through_a_lower_resolution() {
    let mut h = harness();
    let id = open(&mut h);
    set(&mut h, id, "documentType", json!("usPaper"));
    set(&mut h, id, "unit", json!("centimetres"));
    set(&mut h, id, "heightUnit", json!("centimetres"));
    type_number(&mut h, "Width", "7");
    type_number(&mut h, "Height", "7");
    let typed = fields(&h, id)["size"].clone();
    type_number(&mut h, "Resolution", "72");
    assert_ne!(fields(&h, id)["size"], typed, "the pixels follow the resolution");
    type_number(&mut h, "Resolution", "300");
    assert_eq!(fields(&h, id)["size"], typed);
}

#[test]
fn a_length_survives_a_resolution_that_clamps_its_pixels() {
    let mut h = harness();
    let id = open(&mut h);
    set(&mut h, id, "documentType", json!("usPaper"));
    set(&mut h, id, "unit", json!("centimetres"));
    type_number(&mut h, "Width", "1");
    // Key by key: at 1 ppi the centimetre is held at one pixel, an inch.
    h.get_by_role_and_label(Role::SpinButton, "Resolution").click();
    h.run_steps(2);
    tap(&mut h, Key::A, Modifiers::COMMAND);
    for key in ["1", "5", "0"] {
        h.event(Event::Text(key.into()));
        h.run_steps(2);
    }
    tap(&mut h, Key::Tab, Modifiers::NONE);
    h.run_steps(4);
    let shown = fields(&h, id);
    assert_eq!((number(&shown["pixelsPerInch"]), number(&shown["size"]["width"])), (150.0, 59.0), "1 cm at 150 ppi");

    // 200 inches at 3000 ppi are held at the most pixels a side can have.
    set(&mut h, id, "unit", json!("inches"));
    type_number(&mut h, "Width", "200");
    type_number(&mut h, "Resolution", "3000");
    type_number(&mut h, "Resolution", "150");
    assert_eq!(number(&fields(&h, id)["size"]["width"]), 200.0 * 150.0);
}

#[test]
fn a_side_in_pixels_takes_its_length_from_the_new_resolution() {
    let mut h = harness();
    let id = open(&mut h);
    set(&mut h, id, "documentType", json!("film"));
    set(&mut h, id, "size", json!({"width": 100, "height": 100}));
    set(&mut h, id, "pixelsPerInch", json!(300));
    // An arrow key sets the resolution once; typing sets it again on commit, which would hide a stale length.
    h.get_by_role_and_label(Role::SpinButton, "Resolution").click();
    h.run_steps(2);
    tap(&mut h, Key::ArrowDown, Modifiers::NONE);
    h.run_steps(2);
    let shown = fields(&h, id);
    assert_eq!((number(&shown["pixelsPerInch"]), &shown["size"]), (299.0, &json!({"width": 100, "height": 100})));
    // The width is 100/299 in now, not the 100/300 in of the resolution before: 200.67 pixels, not 200.
    set(&mut h, id, "unit", json!("inches"));
    type_number(&mut h, "Resolution", "600");
    assert_eq!(fields(&h, id)["size"], json!({"width": 201, "height": 100}));
}

#[test]
fn the_type_follows_an_artboard_flag_set_by_automation() {
    let mut h = harness();
    let id = open(&mut h);
    set(&mut h, id, "documentType", json!("web"));
    set(&mut h, id, "artboard", json!(false));
    assert_eq!(fields(&h, id)["documentType"], "custom");
    set(&mut h, id, "artboard", json!(true));
    assert_eq!(fields(&h, id)["documentType"], "artboard");
}

#[test]
fn an_artboard_type_refuses_another_pixel_aspect() {
    let mut h = harness();
    let id = open(&mut h);
    set(&mut h, id, "documentType", json!("web"));
    let before = fields(&h, id);
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "pixelAspect", json!("d1DvPal")).is_err());
    h.run_steps(2);
    assert_eq!(fields(&h, id), before, "the refused value changes nothing");
}

#[test]
fn a_value_the_rows_cannot_show_is_refused() {
    let mut h = harness();
    let id = open(&mut h);
    let before = fields(&h, id);
    let ctx = h.ctx.clone();
    for (field, value) in [("pixelsPerInch", json!(0.5)), ("pixelAspect", json!("no-such-aspect"))] {
        assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value).is_err(), "{field}");
        h.run_steps(2);
        assert_eq!(fields(&h, id), before, "{field}");
    }
    set(&mut h, id, "pixelAspect", json!("d1DvPal"));
    assert_eq!(fields(&h, id)["pixelAspect"], "d1DvPal");

    // A Bitmap document takes neither 8 bit nor a transparent background. The default metric size has a paper, and
    // one its pixels do not round from would be dropped.
    set(&mut h, id, "colorMode", json!("Bitmap"));
    let before = fields(&h, id);
    for (field, value) in [("depth", json!("Eight")), ("background", json!("Transparent")), ("paper", json!([1.0, 1.0]))] {
        assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value).is_err(), "{field}");
        h.run_steps(2);
        assert_eq!(fields(&h, id), before, "{field}");
    }
    // A batch in key order names the background before the mode that takes it.
    let batch = [("background".to_owned(), json!("Transparent")), ("colorMode".to_owned(), json!("Rgb"))];
    h.state_mut().framework.dialogs.set_json_fields(&ctx, id, &batch).unwrap();
    h.run_steps(2);
    assert_eq!(fields(&h, id)["background"], "Transparent");
}

#[test]
fn a_remembered_pixel_aspect_that_is_gone_gives_way_to_square_pixels() {
    let mut h = harness();
    let mut last = serde_json::to_value(DocumentOptions::default()).unwrap();
    last["pixelAspect"] = json!("no-such-aspect");
    let last: DocumentOptions = serde_json::from_value(last).unwrap();
    craft::ui::runtime::memory::set_saved_value(&h.ctx, &super::new_doc_ui::LAST_CREATED, Some(last));
    let id = open(&mut h);
    assert_eq!(fields(&h, id)["pixelAspect"], "square");
}

#[test]
fn a_remembered_profile_that_is_gone_gives_way_to_the_working_one() {
    let mut h = harness();
    let mut last = serde_json::to_value(DocumentOptions::default()).unwrap();
    last["profile"] = json!("no-such-profile.icc");
    let last: DocumentOptions = serde_json::from_value(last).unwrap();
    craft::ui::runtime::memory::set_saved_value(&h.ctx, &super::new_doc_ui::LAST_CREATED, Some(last));
    open(&mut h);
    press(&mut h, "OK");
    assert_eq!(h.state().session.documents().len(), 1, "OK creates the document");
}

/// A profile the Color Profile row lists for RGB.
fn rgb_profile(h: &AppHarness) -> String {
    let listed = super::new_doc_ui::profiles(h.state()).into_iter().find(|listed| listed.mode == ColorMode::Rgb);
    listed.and_then(|listed| listed.others.first().cloned()).expect("a built-in RGB profile")
}

#[test]
fn a_refused_batch_of_fields_changes_nothing() {
    let mut h = harness();
    let rgb = rgb_profile(&h);
    let id = open(&mut h);
    // An edited artboard has no picked size. Setting its fields again one by one would pick the type's first size.
    set(&mut h, id, "documentType", json!("artboard"));
    set(&mut h, id, "background", json!("Black"));
    let before = fields(&h, id);
    assert_eq!((&before["documentType"], &before["preset"]), (&json!("artboard"), &Value::Null));
    // The second field is refused: an RGB profile does not suit the mode the first one set.
    let batch = [("colorMode".to_owned(), json!("Cmyk")), ("profile".to_owned(), json!(rgb))];
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_fields(&ctx, id, &batch).is_err());
    h.run_steps(2);
    assert_eq!(fields(&h, id), before);
}

#[test]
fn the_default_size_has_pixels_at_the_lowest_print_resolution() {
    let mut h = harness();
    h.state_mut().session.edit_prefs(|prefs| {
        prefs.units_and_rulers.rulers = Unit::Centimeters;
        prefs.units_and_rulers.print_resolution = 0.025;
    });
    let id = open(&mut h);
    let size = fields(&h, id)["size"].clone();
    assert!(number(&size["width"]) > 0.0 && number(&size["height"]) > 0.0, "{size}");
}

#[test]
fn a_color_mode_set_by_automation_drops_the_old_modes_profile() {
    let mut h = harness();
    let rgb = rgb_profile(&h);
    let id = open(&mut h);
    set(&mut h, id, "profile", json!(rgb));
    assert_eq!(fields(&h, id)["profile"], json!(rgb));
    set(&mut h, id, "colorMode", json!("Cmyk"));
    assert_eq!(fields(&h, id)["profile"], Value::Null, "the row reads Working");
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "profile", json!(rgb)).is_err(), "an RGB profile for CMYK");

    set(&mut h, id, "profile", json!(super::new_doc_ui::UNMANAGED));
    set(&mut h, id, "colorMode", json!("Rgb"));
    assert_eq!(fields(&h, id)["profile"], json!(super::new_doc_ui::UNMANAGED), "Don't Color Manage suits every mode");
}

#[test]
fn the_default_size_takes_the_print_resolution() {
    for rulers in [Unit::Centimeters, Unit::Inches] {
        let mut h = harness();
        let print = |h: &mut AppHarness, ppi: f32| {
            h.state_mut().session.edit_prefs(|prefs| {
                prefs.units_and_rulers.rulers = rulers;
                prefs.units_and_rulers.print_resolution = ppi.into();
            });
            let id = open(h);
            let shown = fields(h, id);
            tap(h, Key::Escape, Modifiers::NONE);
            h.run_steps(4);
            (number(&shown["pixelsPerInch"]), number(&shown["size"]["width"]))
        };
        let (whole, half) = (print(&mut h, 300.0), print(&mut h, 150.0));
        assert_eq!((whole.0, half.0), (300.0, 150.0), "{rulers:?}");
        assert_eq!(half.1, (whole.1 / 2.0).round(), "{rulers:?}: the same length");
    }
}

#[test]
fn a_number_past_the_range_alerts_and_takes_the_closest() {
    let mut h = harness();
    let id = open(&mut h);
    set(&mut h, id, "documentType", json!("film"));
    type_number(&mut h, "Width", "400000");
    let (_, alert) = dialogs(&h).pop().unwrap();
    assert_eq!(alert["message"], "An integer between 1 and 300000 is required. Closest value inserted.");
    assert_eq!(fields(&h, id)["size"]["width"], 300_000);
    assert!(h.state().session.documents().is_empty());
}

#[test]
fn a_clipboard_image_is_offered_at_its_size() {
    let mut h = harness();
    h.state_mut().run("file.new", json!({"name": "Source", "width": 200, "height": 100})).unwrap();
    h.state_mut().run("select.rect", json!({"x": 0, "y": 0, "width": 123, "height": 45})).unwrap();
    h.state_mut().run("edit.copy", json!({})).unwrap();
    let id = open(&mut h);
    let shown = fields(&h, id);
    assert_eq!((&shown["documentType"], &shown["size"]["width"], &shown["size"]["height"]), (&json!("clipboard"), &json!(123), &json!(45)));
}

#[test]
fn the_image_size_follows_the_values() {
    let mut h = harness();
    let id = open(&mut h);
    for (mode, depth, size) in [("Rgb", "Eight", "175.8K"), ("Grayscale", "Eight", "58.6K"), ("Bitmap", "One", "7.4K")] {
        set(&mut h, id, "size", json!({"width": 300, "height": 200}));
        set(&mut h, id, "colorMode", json!(mode));
        assert_eq!(fields(&h, id)["depth"], depth);
        assert!(h.query_by_label(size).is_some(), "{mode} reads {size}");
    }
}

#[test]
fn the_controls_line_up_at_one_edge() {
    let mut h = harness();
    open(&mut h);
    let left = |name: &str| h.get_by_role_and_label(Role::ComboBox, name).rect().left();
    let edge = left("Document Type");
    // Color Profile and Pixel Aspect Ratio are under Advanced and share the column too.
    for name in ["Size", "Color Mode", "Background Contents", "Color Profile", "Pixel Aspect Ratio"] {
        assert!((left(name) - edge).abs() < 1.0, "{name} starts at {}, Document Type at {edge}", left(name));
    }
}

#[test]
fn tab_reaches_every_row_and_button_in_order() {
    // The whole app, whose shortcuts and controls could take the keys from the dialog.
    let mut h = app_harness(app(true));
    let id = open(&mut h);
    for preset in ["Save Preset...", "Delete Preset..."] {
        assert!(h.get_by_role_and_label(Role::Button, preset).accesskit_node().is_disabled(), "{preset} is not available here");
    }
    let mut reached: Vec<String> = Vec::new();
    for _ in 0..40 {
        let focused = h.root().children_recursive().find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label()).unwrap_or_default();
        if reached.contains(&focused) {
            break;
        }
        reached.push(focused);
        tap(&mut h, Key::Tab, Modifiers::NONE);
        h.run_steps(2);
    }
    let rows = [
        "Name",
        "Document Type",
        "Width",
        "Width Unit",
        "Height",
        "Height Unit",
        "Resolution",
        "Resolution Unit",
        "Color Mode",
        "Depth",
        "Background Contents",
        "Custom background color",
        "Color Profile",
        "Pixel Aspect Ratio",
        "OK",
        "Cancel",
    ];
    let known: Vec<&str> = reached.iter().map(String::as_str).filter(|name| rows.contains(name)).collect();
    assert_eq!(known, rows, "all stops: {reached:?}");

    set(&mut h, id, "unit", json!("pixels"));
    type_number(&mut h, "Width", "640");
    assert_eq!(number(&fields(&h, id)["size"]["width"]), 640.0, "the typed number replaces the old one");
}
