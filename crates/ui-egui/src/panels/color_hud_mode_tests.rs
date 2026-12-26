//! Preferences › General › HUD Color Picker (#25923): the dropdown's seven entries, how the choice is stored, and the
//! strip or wheel the canvas gesture then opens.

use craft::theme::{ColorModel as _, HsbModel, Srgba};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{HudColorPicker, Preferences};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::active_view;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const ENTRIES: [&str; 7] =
    ["Hue Strip (Small)", "Hue Strip (Medium)", "Hue Strip (Large)", "Hue Wheel (Small)", "Hue Wheel", "Hue Wheel (Medium)", "Hue Wheel (Large)"];
const HUD_CHORD: Modifiers = Modifiers { alt: true, shift: true, ..Modifiers::NONE };
/// Hue 210, saturation 50, brightness 80.
const START: Srgba = Srgba::rgb(0.4, 0.6, 0.8);

/// A document at 100 % in a window large enough for every shape, with the HUD's setting stored as `shape`.
fn canvas(shape: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 3000, "height": 2400})).unwrap();
    app.run("prefs.set", json!({"path": "general.hudColorPicker", "value": shape})).unwrap();
    app.run("tools.setColors", json!({"foreground": [START.r, START.g, START.b, 1.0]})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    let mut h = app_harness(app);
    h.set_size(vec2(1900.0, 1400.0));
    h.state_mut().run("view.actualPixels", json!({})).unwrap();
    h.run_steps(24);
    h
}

fn move_to(h: &mut H, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
}

/// Opens the HUD in the middle of the canvas; returns where.
fn open(h: &mut H) -> Pos2 {
    let at = active_view(h.state()).unwrap().rect.center().round();
    open_at(h, at);
    at
}

fn open_at(h: &mut H, at: Pos2) {
    move_to(h, at);
    h.event(Event::ModifiersChanged(HUD_CHORD));
    h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed: true, modifiers: HUD_CHORD });
    h.run_steps(2);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    assert!(crate::color_hud::is_open(&h.state().ui), "the HUD opens");
}

fn release(h: &mut H, at: Pos2) {
    h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(!crate::color_hud::is_open(&h.state().ui), "the release closes the HUD");
}

/// Where the foreground's saturation and brightness lie in `square`.
fn start_spot(square: Rect) -> Pos2 {
    pos2(square.left() + 0.5 * square.width(), square.top() + 0.2 * square.height())
}

/// The HUD's square, which holds the pointer, and its hue control.
fn parts(h: &H) -> (Rect, Rect) {
    let hud = h
        .query_all_by_label("Color")
        .filter(|node| node.accesskit_node().role() == Role::Group && node.children().count() >= 2)
        .find(|node| node.rect().expand(2.0).contains(anchor(h)))
        .expect("the HUD is shown");
    let hue = hud.query_all_by_label("Hue").find(|node| node.accesskit_node().role() == Role::Slider).expect("the hue control").rect();
    let square = hud.children().map(|node| node.rect()).find(|rect| rect.expand(2.0).contains(anchor(h)) && *rect != hue).expect("the square");
    (square, hue)
}

fn anchor(h: &H) -> Pos2 {
    let [x, y] = h.state().ui.color_hud.expect("the HUD is open").anchor;
    pos2(x, y)
}

fn hsb(h: &H) -> [f32; 3] {
    let [r, g, b, _] = h.state().session.tools.foreground;
    let values = HsbModel.from_srgb(Srgba::rgb(r, g, b)).values;
    [values[0], values[1], values[2]]
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 2.0
}

#[test]
fn every_entry_draws_its_shape_and_each_larger_one_a_larger_hud() {
    let mut last: Option<(bool, Rect)> = None;
    let mut h = canvas(HudColorPicker::default().name());
    for shape in HudColorPicker::NAMES {
        h.state_mut().run("prefs.set", json!({"path": "general.hudColorPicker", "value": shape})).unwrap();
        let at = open(&mut h);
        let (square, hue) = parts(&h);
        let spot = start_spot(square);
        assert!(spot.distance(at) <= 3.0, "{shape}: the foreground's spot {spot:?} is under the pointer {at:?}");
        let wheel = shape.starts_with("hueWheel");
        if wheel {
            assert!(hue.contains_rect(square) && hue.center().distance(square.center()) <= 1.5, "{shape}: {hue:?} round {square:?}");
        } else {
            assert!(hue.left() > square.right() && (hue.height() - square.height()).abs() <= 1.0, "{shape}: {hue:?} beside {square:?}");
        }
        if let Some((was_wheel, smaller)) = last
            && was_wheel == wheel
        {
            assert!(square.width() > smaller.width() + 10.0, "{shape}: {square:?} is larger than {smaller:?}");
        }
        last = Some((wheel, square));
        release(&mut h, at);
    }
}

/// The canvas's edges and the bars round it cut the HUD off instead of moving it away from the pointer.
#[test]
fn a_press_near_a_corner_of_the_canvas_keeps_the_foreground_under_the_pointer() {
    let mut h = canvas("hueWheelLarge");
    let view = active_view(h.state()).unwrap().rect;
    for shape in ["hueWheelLarge", "hueStripLarge"] {
        h.state_mut().run("prefs.set", json!({"path": "general.hudColorPicker", "value": shape})).unwrap();
        for at in [view.min + vec2(60.0, 60.0), view.max - vec2(60.0, 60.0)].map(Pos2::round) {
            h.state_mut().run("tools.setColors", json!({"foreground": [START.r, START.g, START.b, 1.0]})).unwrap();
            open_at(&mut h, at);
            // The accessible rects end where the HUD is cut off, so the picks tell where the square stands.
            move_to(&mut h, at + vec2(4.0, 0.0));
            let [hue, saturation, brightness] = hsb(&h);
            assert!(close(hue, 210.0) && close(saturation, 50.0) && close(brightness, 80.0), "{shape} at {at:?}: {hue}/{saturation}/{brightness}");
            assert!(h.state().session.tools.foreground[..3] != [START.r, START.g, START.b], "{shape} at {at:?}: the move picks");
            release(&mut h, at);
        }
    }
}

#[test]
fn a_wheel_picks_the_clockwise_angle_and_space_freezes_it() {
    let mut h = canvas("hueWheelSmall");
    open(&mut h);
    let (square, ring) = parts(&h);
    let band = ring.width() / 2.0 - 20.0;
    move_to(&mut h, square.center());
    move_to(&mut h, ring.center() + vec2(band, 0.0));
    let [hue, saturation, brightness] = hsb(&h);
    assert!(close(hue, 90.0), "3 o'clock: {hue}");
    assert!(close(saturation, 100.0) && close(brightness, 50.0), "the jump clips at the square's edge: {saturation}/{brightness}");

    // The hole changes nothing once the pointer has been on the ring.
    let picked = h.state().session.tools.foreground;
    move_to(&mut h, ring.center() + vec2(square.width() / 2.0 + 15.0, 0.0));
    assert_eq!(h.state().session.tools.foreground, picked, "the hole");

    let space = |h: &mut H, pressed: bool| {
        h.event(Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed, repeat: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
    };
    space(&mut h, true);
    move_to(&mut h, ring.center() + vec2(0.0, band));
    assert_eq!(h.state().session.tools.foreground, picked, "Space freezes the wheel");
    space(&mut h, false);
    let [hue, ..] = hsb(&h);
    assert!(close(hue, 180.0), "its release picks at 6 o'clock: {hue}");
}

/// Black holds no hue, so the HUD has to be given the one that was picked.
#[test]
fn a_hue_picked_for_black_stays_while_space_is_down_and_when_the_hud_opens_again() {
    let mut h = canvas("hueWheelSmall");
    h.state_mut().run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    let shown = |h: &H| {
        let hud = h.query_all_by_label("Hue").filter(|node| node.accesskit_node().role() == Role::Slider);
        let ring = hud.max_by(|a, b| a.rect().width().total_cmp(&b.rect().width())).expect("the ring");
        ring.accesskit_node().numeric_value().expect("a hue") as f32
    };
    let at = open(&mut h);
    // Black lies in the square's bottom left corner: straight down and off the square keeps it.
    let (square, ring) = parts(&h);
    move_to(&mut h, ring.center() + vec2(0.0, ring.width() / 2.0 - 20.0));
    assert!(square.bottom() < ring.bottom() && hsb(&h)[2] < 1.0, "still black: {:?}", hsb(&h));
    assert!(close(shown(&h), 180.0), "6 o'clock: {}", shown(&h));
    h.event(Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(close(shown(&h), 180.0), "while Space is down: {}", shown(&h));
    h.event(Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    release(&mut h, at);
    open(&mut h);
    assert!(close(shown(&h), 180.0), "opened again: {}", shown(&h));
}

#[test]
fn the_setting_is_validated_and_defaults_for_files_without_it() {
    let mut s = photocraft_engine::Session::new();
    s.execute("prefs.set", json!({"path": "general.hudColorPicker", "value": "hueWheel"})).unwrap();
    assert!(s.execute("prefs.set", json!({"path": "general.hudColorPicker", "value": "hueCube"})).is_err());
    assert_eq!(s.execute("prefs.get", json!({"path": "general.hudColorPicker"})).unwrap(), json!("hueWheel"), "the old value stays");

    let old: Preferences = serde_json::from_value(json!({"general": {"beepWhenDone": true}})).unwrap();
    assert!(old.general.beep_when_done);
    assert_eq!(old.general.hud_color_picker, HudColorPicker::StripSmall);
}

fn preferences() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 1200.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        crate::prefs_ui::open_preferences(&mut app, "general");
        app
    });
    h.run_steps(5);
    h
}

#[test]
fn the_dropdown_lists_the_seven_shapes_and_only_ok_stores_the_choice() {
    for (button, stored) in [("Cancel", HudColorPicker::StripSmall), ("OK", HudColorPicker::WheelLarge)] {
        let mut h = preferences();
        let dropdown = h.get_by_role_and_label(Role::ComboBox, "HUD Color Picker");
        let interpolation = h.get_by_role_and_label(Role::ComboBox, "Image Interpolation").rect();
        assert!(dropdown.rect().bottom() <= interpolation.top(), "above Image Interpolation");
        dropdown.click();
        h.run_steps(5);
        let mut tops = Vec::new();
        for entry in ENTRIES {
            let row = h.query_all_by_label(entry).rfind(|node| node.accesskit_node().role() != Role::ComboBox);
            tops.push(row.unwrap_or_else(|| panic!("the list has {entry}")).rect().top());
        }
        assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "in the reference order: {tops:?}");
        h.query_all_by_label("Hue Wheel (Large)").last().unwrap().click();
        h.run_steps(5);
        h.get_by_label(button).click();
        h.run_steps(5);
        assert_eq!(h.state().session.prefs().general.hud_color_picker, stored, "{button}");
    }
}
