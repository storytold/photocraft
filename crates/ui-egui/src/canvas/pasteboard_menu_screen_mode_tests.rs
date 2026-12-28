//! #16879: a colour picked from the pasteboard menu belongs to the current screen mode only (or to the Artboards slot
//! in a document with artboards), and the menu ticks the colour that slot draws.

use craft::ui::shell::ScreenMode;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::prefs::{CanvasColor, PasteboardSlot, SavedPrefsExt};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::canvas_tool_menu::tests::{harness, right_click};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const SLOTS: [PasteboardSlot; 4] = [PasteboardSlot::Standard, PasteboardSlot::FullScreenWithMenus, PasteboardSlot::FullScreen, PasteboardSlot::Artboards];

fn app(mode: ScreenMode) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.ui.tool = Tool::RectMarquee;
    app.ui.view.screen_mode = mode;
    app
}

/// A 64 × 64 document with one artboard inside it, so the pasteboard around the document stays clear of the board.
fn artboard_app(mode: ScreenMode, tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.artboard", json!({"rect": [8, 8, 32, 32]})).unwrap();
    assert!(app.session.active().unwrap().doc.has_artboards(), "the document has an artboard");
    app.ui.tool = tool;
    app.ui.view.screen_mode = mode;
    app
}

/// Every slot's colour and custom colour, in [`SLOTS`]' order.
fn slots(h: &H) -> Vec<(CanvasColor, String)> {
    let interface = &h.state().session.prefs().interface;
    SLOTS.iter().map(|slot| interface.pasteboard(*slot)).map(|(c, custom)| (c, custom.to_string())).collect()
}

fn slot(h: &H, slot: PasteboardSlot) -> (CanvasColor, String) {
    slots(h)[SLOTS.iter().position(|s| *s == slot).unwrap()].clone()
}

/// The active document's history length and dirty flag.
fn edits(h: &H) -> (usize, bool) {
    let st = h.state().session.active().unwrap();
    (st.history.past_len(), st.is_dirty())
}

/// Right-clicks the pasteboard and returns the open menu's entries.
fn open_pasteboard_menu(h: &mut H) -> Vec<serde_json::Value> {
    let pasteboard = h.state().last_canvas_rect.min + vec2(5.0, 5.0);
    right_click(h, pasteboard, Modifiers::NONE);
    let inspected = crate::control::inspect(h.state(), &h.ctx);
    assert_eq!(inspected["canvasToolMenu"]["pasteboard"], json!(true), "the pasteboard menu opens");
    inspected["canvasToolMenu"]["entries"].as_array().expect("pasteboard menu entries").clone()
}

/// The labels the open pasteboard menu ticks.
fn ticked(h: &mut H) -> Vec<String> {
    let entries = open_pasteboard_menu(h);
    h.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    entries.iter().filter(|e| e["checked"] == json!(true)).filter_map(|e| e["label"].as_str().map(str::to_string)).collect()
}

/// Opens the pasteboard menu and clicks `label`.
fn pick(h: &mut H, label: &str) {
    open_pasteboard_menu(h);
    h.get_by_label(label).click();
    h.run_steps(2);
}

/// Picks `label` and checks that only `target` changed, to `want`, with no document edit, and that the menu then
/// ticks `label`.
fn pick_changes_only(h: &mut H, label: &str, target: PasteboardSlot, want: CanvasColor) {
    let (before, edited) = (slots(h), edits(h));
    pick(h, label);
    let after = slots(h);
    for (i, s) in SLOTS.iter().enumerate() {
        if *s == target {
            assert_eq!(after[i].0, want, "{label} goes to the {s:?} slot");
            assert_eq!(after[i].1, before[i].1, "{label} keeps the {s:?} slot's custom colour");
        } else {
            assert_eq!(after[i], before[i], "{label} leaves the {s:?} slot alone (picked for {target:?})");
        }
    }
    assert_eq!(edits(h), edited, "a pasteboard colour is no document edit");
    assert_eq!(ticked(h), [label], "the menu ticks the {target:?} slot's colour");
}

#[test]
fn a_pick_in_full_screen_with_menus_leaves_the_standard_pasteboard_alone() {
    let mut h = harness(app(ScreenMode::Standard));
    let standard = crate::sampling::pasteboard_rgb(h.state());

    h.state_mut().ui.view.screen_mode = ScreenMode::FullScreenWithMenuBar;
    h.run_steps(2);
    open_pasteboard_menu(&mut h);
    h.get_by_label("Light Gray").click();
    h.run_steps(2);
    let picked = crate::sampling::pasteboard_rgb(h.state());
    assert_ne!(picked, standard, "the pick shows in Full Screen with Menus");

    h.state_mut().ui.view.screen_mode = ScreenMode::Standard;
    h.run_steps(2);
    assert_eq!(crate::sampling::pasteboard_rgb(h.state()), standard, "Standard keeps its own colour");
}

#[test]
fn full_screen_ticks_the_colour_it_draws() {
    let mut h = harness(app(ScreenMode::FullScreen));
    h.run_steps(2);
    let entries = open_pasteboard_menu(&mut h);
    let checked: Vec<&str> = entries.iter().filter(|e| e["checked"] == json!(true)).filter_map(|e| e["label"].as_str()).collect();
    assert_eq!(crate::sampling::pasteboard_rgb(h.state()), [0.0; 3], "fresh Full Screen draws a black pasteboard");
    assert_eq!(checked, ["Black"], "the menu ticks the colour Full Screen draws");
}

#[test]
fn a_pick_in_each_screen_mode_changes_only_that_modes_slot() {
    for (mode, target) in [
        (ScreenMode::Standard, PasteboardSlot::Standard),
        (ScreenMode::FullScreenWithMenuBar, PasteboardSlot::FullScreenWithMenus),
        (ScreenMode::FullScreen, PasteboardSlot::FullScreen),
    ] {
        let mut h = harness(app(mode));
        pick_changes_only(&mut h, "Light Gray", target, CanvasColor::LightGray);
    }
}

#[test]
fn a_document_with_an_artboard_writes_the_artboards_slot_whatever_the_tool() {
    for mode in [ScreenMode::Standard, ScreenMode::FullScreen] {
        let mut h = harness(artboard_app(mode, Tool::Move));
        pick_changes_only(&mut h, "Light Gray", PasteboardSlot::Artboards, CanvasColor::LightGray);
    }
    // The Artboard tool in a document without artboards still writes the screen mode's slot.
    let mut h = harness(app(ScreenMode::Standard));
    h.state_mut().ui.tool = Tool::Artboard;
    h.run_steps(2);
    pick_changes_only(&mut h, "Dark Gray", PasteboardSlot::Standard, CanvasColor::DarkGray);
}

#[test]
fn custom_applies_the_slots_own_custom_colour() {
    let mut h = harness(app(ScreenMode::FullScreenWithMenuBar));
    let values = json!({"interface.fullScreenWithMenusCanvasCustomColor": "#526474", "interface.canvasCustomColor": "#a07030"});
    h.state_mut().run("prefs.set", json!({"values": values})).unwrap();
    h.run_steps(2);
    pick_changes_only(&mut h, "Custom", PasteboardSlot::FullScreenWithMenus, CanvasColor::Custom);
    let rgb = [0x52, 0x64, 0x74].map(|v: u8| f32::from(v) / 255.0);
    assert_eq!(crate::sampling::pasteboard_rgb(h.state()), rgb, "Custom draws the Full Screen with Menus custom colour");
}

#[test]
fn select_custom_color_starts_at_the_slots_custom_colour_and_writes_only_that_slot() {
    let mut h = harness(app(ScreenMode::FullScreen));
    let values = json!({"interface.fullScreenCanvasCustomColor": "#526474", "interface.canvasCustomColor": "#a07030"});
    h.state_mut().run("prefs.set", json!({"values": values})).unwrap();
    h.run_steps(2);
    let (before, edited) = (slots(&h), edits(&h));

    pick(&mut h, "Select Custom Color…");
    let picker = crate::color_picker_ui::top(h.state()).expect("Select Custom Color… opens the Color Picker");
    let shown = crate::color_picker_ui::testing::current(h.state(), picker).expect("the picker shows a colour").color.to_hex();
    assert_eq!(shown, "#526474", "the picker starts at the Full Screen slot's custom colour");
    crate::color_picker_ui::testing::set_color(h.state_mut(), picker, "#123456");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, picker).unwrap();
    h.run_steps(2);

    assert_eq!(slot(&h, PasteboardSlot::FullScreen), (CanvasColor::Custom, "#123456".to_string()), "OK writes the Full Screen slot");
    let after = slots(&h);
    for (i, s) in SLOTS.iter().enumerate().filter(|(_, s)| **s != PasteboardSlot::FullScreen) {
        assert_eq!(after[i], before[i], "OK leaves the {s:?} slot alone");
    }
    assert_eq!(edits(&h), edited, "a pasteboard colour is no document edit");
    assert_eq!(ticked(&mut h), ["Custom"]);
}

#[test]
fn old_settings_keep_their_pair_as_the_standard_slot_and_the_new_slots_are_validated() {
    let mut session = photocraft_engine::Session::new();
    let saved = json!({"interface": {"canvasColor": "lightGray", "canvasCustomColor": "#526474"}});
    session.load_prefs_json(&saved.to_string()).unwrap();
    let fresh = photocraft_engine::prefs::Interface::default();
    let interface = &session.prefs().interface;
    assert_eq!(interface.pasteboard(PasteboardSlot::Standard), (CanvasColor::LightGray, "#526474"), "the old pair is the Standard slot");
    for s in [PasteboardSlot::FullScreenWithMenus, PasteboardSlot::FullScreen, PasteboardSlot::Artboards] {
        assert_eq!(interface.pasteboard(s), fresh.pasteboard(s), "the {s:?} slot starts at its default");
    }

    assert!(session.execute("prefs.set", json!({"values": {"interface.fullScreenCanvasColor": "pink"}})).is_err(), "an unknown colour name is refused");
    assert!(session.execute("prefs.set", json!({"values": {"interface.artboardsCanvasCustomColor": "nope"}})).is_err(), "a custom colour must be #rrggbb");
    assert!(session.execute("prefs.set", json!({"values": {"interface.artboardsCanvasCustomColor": "#102030"}})).is_ok());
}

/// Space+F steps the colour of the slot the pasteboard menu writes, not the Standard one (a sibling path of the menu).
#[test]
fn space_f_steps_only_the_current_slots_colour() {
    let mut h = harness(app(ScreenMode::FullScreen));
    let before = slots(&h);
    crate::canvas_tool_menu::cycle_canvas_color(h.state_mut(), false).unwrap();
    let after = slots(&h);
    for (i, s) in SLOTS.iter().enumerate() {
        if *s == PasteboardSlot::FullScreen {
            assert_ne!(after[i].0, before[i].0, "Space+F changes the Full Screen slot");
        } else {
            assert_eq!(after[i], before[i], "Space+F leaves the {s:?} slot alone");
        }
    }
}
