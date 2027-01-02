//! #30108: the Document page ends with a Quick Actions section: Image Size, Crop, Trim and Rotate, in two columns when
//! the panel is wide enough. Image Size, Trim and Rotate open the Image menu's dialogs; Crop selects the Crop tool.

use craft::behavior::{geometry::CropBox, kurbo::Rect};
use craft::ui::contract::CommandSet as _;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_kittest::{Harness, Node};
use photocraft_doc::Document;
use serde_json::json;

use super::properties;
use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const LABELS: [&str; 4] = ["Image Size", "Crop", "Trim", "Rotate"];

/// The buttons that open a dialog, with the Image menu command each one runs.
const DIALOGS: [(&str, &str); 3] = [("Image Size", "image.imageSize"), ("Trim", "image.trim"), ("Rotate", "image.rotation.arbitrary")];

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": "white"})).unwrap();
    app
}

/// The page alone, `width` wide.
fn show(app: Box<PhotocraftApp>, width: f32) -> H {
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(width, 800.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| properties(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn harness(width: f32) -> H {
    show(new_app(), width)
}

/// The whole app with Properties floated, so a click reaches the command dispatcher. `background_active`: the
/// Background is the active layer; otherwise no layer is.
fn app_harness(background_active: bool) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": "white"})).unwrap();
        if !background_active {
            app.run("select.deselectLayers", json!({})).unwrap();
        }
        let ctx = cc.egui_ctx.clone();
        crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": "properties", "x": 1100, "y": 100, "width": 420, "height": 800})).unwrap();
        app
    });
    h.run_steps(6);
    h
}

/// The Quick Actions button of that name: the lowest one, as the options bar and task bar have their own above.
fn button<'a>(h: &'a H, name: &'a str) -> Node<'a> {
    h.query_all_by_role_and_label(Role::Button, name).max_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap_or_else(|| panic!("no {name} button"))
}

fn rects(h: &H) -> [egui::Rect; 4] {
    LABELS.map(|name| button(h, name).rect())
}

fn dialog_titles(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Dialog).filter_map(|node| node.accesskit_node().label()).collect()
}

/// What a button could change.
fn document(h: &H) -> (std::sync::Arc<Document>, usize) {
    let st = h.state().session.active().unwrap();
    (st.doc.clone(), st.history.past_len())
}

#[test]
fn quick_actions_follow_guides_with_the_background_or_no_layer_active() {
    for background_active in [true, false] {
        let mut app = new_app();
        if !background_active {
            app.run("select.deselectLayers", json!({})).unwrap();
        }
        assert_eq!(app.session.active().unwrap().active_layer.is_some(), background_active);
        assert!(super::shows_document(&app.session.active().unwrap().doc, app.session.active().unwrap().active_layer));
        let h = show(app, 300.0);
        // A section's header is a button named as the section; "Guides" is also a toggle in its row, below the header.
        let header = |name: &str| h.query_all_by_role_and_label(Role::Button, name).map(|n| n.rect().top()).min_by(f32::total_cmp).expect("the header");
        let guides_row = button(&h, "Clear Guides").rect();
        assert!(header("Quick Actions") > header("Guides"), "the section follows Guides");
        assert!(header("Quick Actions") >= guides_row.bottom(), "and starts below the Guides row");
        for r in rects(&h) {
            assert!(r.top() > header("Quick Actions"), "the buttons are in the section");
        }
    }
    // The whole window shows it too, in both cases.
    for background_active in [true, false] {
        let h = app_harness(background_active);
        for name in LABELS {
            let r = button(&h, name).rect();
            assert!(r.left() >= 1100.0, "{name} is in Properties: {r:?}");
        }
    }
}

#[test]
fn the_buttons_are_image_size_crop_trim_rotate_in_two_columns() {
    let h = harness(420.0);
    let [image_size, crop, trim, rotate] = rects(&h);
    let same = |a: f32, b: f32| (a - b).abs() < 0.5;
    assert!(same(image_size.top(), crop.top()) && same(trim.top(), rotate.top()), "two rows: {:?}", rects(&h));
    assert!(trim.top() >= image_size.bottom(), "Trim and Rotate below Image Size and Crop");
    assert!(same(image_size.left(), trim.left()) && same(crop.left(), rotate.left()), "two columns: {:?}", rects(&h));
    assert!(crop.left() >= image_size.right(), "Crop right of Image Size");
    assert!(same(image_size.width(), crop.width()), "the columns share the width");
}

#[test]
fn a_narrow_panel_shows_one_column() {
    let h = harness(300.0);
    let rects = rects(&h);
    for pair in rects.windows(2) {
        assert!(pair[1].top() >= pair[0].bottom(), "stacked in order: {rects:?}");
        assert!((pair[1].left() - pair[0].left()).abs() < 0.5 && (pair[1].right() - pair[0].right()).abs() < 0.5, "one column: {rects:?}");
    }
}

#[test]
fn image_size_trim_and_rotate_open_the_image_menu_dialogs() {
    for (label, id) in DIALOGS {
        // What the menu item opens.
        let mut h = app_harness(true);
        assert!(dialog_titles(&h).is_empty(), "{:?}", dialog_titles(&h));
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
        h.run_steps(6);
        let from_menu = dialog_titles(&h);
        assert_eq!(from_menu.len(), 1, "{id} opens one dialog: {from_menu:?}");
        // The button opens the same, and Escape leaves the document as it was.
        let mut h = app_harness(true);
        let before = document(&h);
        button(&h, label).click();
        h.run_steps(6);
        assert_eq!(dialog_titles(&h), from_menu, "{label}");
        assert_eq!(document(&h), before, "{label}: opening the dialog changes nothing");
        h.key_press(Key::Escape);
        h.run_steps(6);
        assert!(dialog_titles(&h).is_empty(), "{label}: Escape closes it: {:?}", dialog_titles(&h));
        assert_eq!(document(&h), before, "{label}: Cancel changes nothing");
    }
}

#[test]
fn crop_selects_the_crop_tool_with_the_box_on_the_canvas() {
    let mut h = app_harness(true);
    assert_ne!(h.state().ui.tool, Tool::Crop);
    let before = document(&h);
    button(&h, "Crop").click();
    h.run_steps(8);
    assert_eq!(h.state().ui.tool, Tool::Crop, "the Crop tool is selected");
    let frame = crate::crop_ui::frame(h.state()).expect("the crop box shows");
    assert_eq!((frame.rect, frame.angle), (Rect::new(0.0, 0.0, 800.0, 600.0), 0.0), "the box covers the whole canvas");
    assert!(crate::crop_ui::is_default_frame(h.state()) && !crate::crop_ui::pending(h.state()), "no crop is pending");
    assert_eq!(document(&h), before, "the document is not changed: this is not Image › Crop");
    assert!(dialog_titles(&h).is_empty());
}

#[test]
fn each_button_is_greyed_when_its_command_is_unavailable() {
    // Available: all four are enabled, the tool command too (asked about under the id the menu rules know).
    let h = harness(300.0);
    for name in LABELS {
        assert!(!button(&h, name).accesskit_node().is_disabled(), "{name} is enabled");
    }
    assert!(crate::menus::is_enabled(h.state(), "tools.select.crop"));
    // A pending crop greys the Image menu's three; selecting the Crop tool stays possible.
    let mut app = new_app();
    app.ui.tool = Tool::Crop;
    crate::canvas::testing::frame(&mut app);
    assert!(app.canvas_tools.crop.tool.crop_to(CropBox::new(Rect::new(2.0, 2.0, 20.0, 16.0), 0.0)).is_some());
    assert!(crate::crop_ui::pending(&app));
    let h = show(app, 300.0);
    for (name, id) in DIALOGS {
        assert!(!crate::menus::is_enabled(h.state(), id), "{id} is unavailable while a crop is pending");
        assert!(button(&h, name).accesskit_node().is_disabled(), "{name} is greyed");
    }
    assert!(!button(&h, "Crop").accesskit_node().is_disabled(), "Crop stays enabled");
    // A greyed button does nothing.
    let mut h = app_harness(true);
    h.state_mut().ui.tool = Tool::Crop;
    h.run_steps(4);
    assert!(h.state_mut().canvas_tools.crop.tool.crop_to(CropBox::new(Rect::new(2.0, 2.0, 20.0, 16.0), 0.0)).is_some());
    h.run_steps(4);
    assert!(crate::crop_ui::pending(h.state()));
    assert!(button(&h, "Trim").accesskit_node().is_disabled());
    button(&h, "Trim").click();
    h.run_steps(6);
    assert!(dialog_titles(&h).is_empty(), "{:?}", dialog_titles(&h));
}

#[test]
fn each_button_runs_its_registered_command() {
    for (_, command, rule) in super::QUICK_ACTIONS {
        if let Some(tool) = crate::tool_shortcuts::tool(rule) {
            assert_eq!(tool, Tool::Crop);
            let fired = craft::keymap::CommandRef::new(command);
            assert_eq!(crate::panels::tool_commands::ToolCommand::from_ref(&fired).map(crate::panels::tool_commands::tool_of), Some(Tool::Crop), "{command}");
        } else {
            assert_eq!(command, rule);
            assert!(photocraft_engine::commands::find(command).is_some(), "{command} is not an engine command");
            assert!(crate::menus::is_live(command), "{command} is not a live menu command");
        }
    }
}

#[test]
fn each_tooltip_is_the_label() {
    let mut h = harness(300.0);
    for name in LABELS {
        h.hover_at(egui::pos2(5.0, 795.0));
        h.run_steps(20);
        let at = button(&h, name).rect().center();
        h.hover_at(at);
        h.run_steps(60);
        let tips: Vec<String> = h.query_all_by_role(Role::Tooltip).filter_map(|n| n.accesskit_node().label()).collect();
        assert!(tips.iter().any(|t| t == name), "{name}: {tips:?}");
    }
}

#[test]
fn the_buttons_work_by_keyboard_with_translated_names() {
    for key in [Key::Enter, Key::Space] {
        for (label, id) in DIALOGS {
            let mut h = app_harness(true);
            let ctx = h.ctx.clone();
            crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
            h.run_steps(6);
            let from_menu = dialog_titles(&h);
            let mut h = app_harness(true);
            button(&h, label).focus();
            h.run_steps(4);
            assert!(button(&h, label).is_focused(), "{label} takes the focus");
            h.key_press(key);
            h.run_steps(6);
            assert_eq!(dialog_titles(&h), from_menu, "{key:?} on {label}");
        }
        let mut h = app_harness(true);
        button(&h, "Crop").focus();
        h.run_steps(4);
        h.key_press(key);
        h.run_steps(8);
        assert_eq!(h.state().ui.tool, Tool::Crop, "{key:?} on Crop");
    }
    // Tab walks them in order.
    let mut h = harness(420.0);
    button(&h, "Image Size").focus();
    h.run_steps(4);
    for next in ["Crop", "Trim", "Rotate"] {
        h.key_press(Key::Tab);
        h.run_steps(4);
        assert!(button(&h, next).is_focused(), "Tab reaches {next}");
    }
    // The accessible names are the translated labels.
    use crate::i18n::{fixture_lang, with_language};
    let catalog = "\tQuick Actions\tSchnellaktionen\n\tImage Size\tBildgröße\n\tCrop\tFreistellen\n\tTrim\tZuschneiden\n\tRotate\tDrehen\n";
    with_language(fixture_lang("de", catalog), || {
        let h = harness(300.0);
        for name in ["Bildgröße", "Freistellen", "Zuschneiden", "Drehen"] {
            let found: Vec<String> = h.query_all_by_role(Role::Button).filter_map(|n| n.accesskit_node().label()).filter(|l| l.starts_with(name)).collect();
            assert_eq!(found.len(), 1, "one button's name starts with {name}: {found:?}");
        }
        assert!(h.query_all_by_role_and_label(Role::Button, "Schnellaktionen").next().is_some(), "the section's name is translated");
    });
}
