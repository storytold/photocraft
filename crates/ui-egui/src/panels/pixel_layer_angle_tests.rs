//! #31695: the angle field in Properties › Transform turns a pixel layer by the angle typed or picked, clockwise around its
//! centre, and reads 0 again.

use craft::ui::dialog::{HostedAlert, StackDialog};
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// An 800 x 600 document with a white Background and a pixel layer filled from 100,100 to 300,250.
fn harness() -> H {
    harness_of_height(900.0)
}

fn harness_of_height(height: f32) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, height)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
        app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.ui.tool = Tool::Move;
        app
    });
    h.run_steps(5);
    h
}

/// The panel's angle field: below the options bar.
fn field(h: &H) -> Option<egui_kittest::Node<'_>> {
    h.query_all_by_role_and_label(Role::SpinButton, "Angle").find(|node| node.rect().min.y > 100.0)
}

fn value(h: &H) -> Option<f64> {
    field(h)?.accesskit_node().numeric_value()
}

/// Types `text` into the angle field and leaves it with `key`.
fn enter(h: &mut H, text: &str, key: Key) {
    field(h).expect("the angle field").focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(key);
    h.run_steps(5);
}

/// The bounds of the layer's pixels, [x0, y0, x1, y1].
fn bounds(h: &H) -> [i32; 4] {
    let st = h.state().session.active().unwrap();
    let r = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    [r.x0, r.y0, r.x1, r.y1]
}

/// How many steps can be undone, and the name of the last one.
fn undo(h: &H) -> (usize, Option<String>) {
    let history = &h.state().session.active().unwrap().history;
    (history.past_len(), history.undo_label().map(str::to_owned))
}

fn alert(h: &H) -> Option<String> {
    h.state().framework.dialogs.get::<HostedAlert>().map(|alert| alert.json_fields().unwrap()["message"].to_string())
}

const START: [i32; 4] = [100, 100, 300, 250];
/// The same box standing on its short side, about the same centre.
const UPRIGHT: [i32; 4] = [125, 75, 275, 275];

#[test]
fn a_typed_angle_turns_the_layer_once_and_the_field_reads_0_again() {
    let mut h = harness();
    let before = undo(&h).0;
    enter(&mut h, "90", Key::Tab);
    assert_eq!((bounds(&h), value(&h)), (UPRIGHT, Some(0.0)), "{}", h.state().ui.status);
    // The same angle turns it again; Enter does as Tab does.
    enter(&mut h, "90", Key::Enter);
    assert_eq!((bounds(&h), value(&h)), (START, Some(0.0)));
    let turned = (before + 2, Some("Rotate".to_owned()));
    assert_eq!(undo(&h), turned);
    enter(&mut h, "0", Key::Tab);
    assert_eq!(undo(&h), turned, "0 adds no step");
}

/// A layer linked to it turns along, about the centre of the layer shown.
#[test]
fn a_linked_layer_does_not_move_the_centre() {
    let mut h = harness();
    let app = h.state_mut();
    let shown = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 400, "y": 100, "width": 50, "height": 50})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.select", json!({"layer": shown.0, "mode": "add"})).unwrap();
    app.run("layer.linkLayers", json!({})).unwrap();
    app.run("layer.select", json!({"layer": shown.0})).unwrap();
    h.run_steps(3);
    enter(&mut h, "90", Key::Tab);
    assert_eq!(bounds(&h), UPRIGHT);
}

/// A positive angle is clockwise: the mark in the top left corner goes to the top right.
#[test]
fn a_positive_angle_turns_clockwise() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    h.run_steps(3);
    enter(&mut h, "90", Key::Tab);
    let st = h.state().session.active().unwrap();
    let pixel = |x, y| st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y);
    let blue = |p: &[f32]| p[2] > 0.9 && p[0] < 0.1;
    assert!(blue(&pixel(265, 85)) && !blue(&pixel(135, 85)));
}

#[test]
fn an_entry_that_is_no_number_or_out_of_range_shows_the_range_and_turns_nothing() {
    for text in ["abc", "200", "-180.5"] {
        for key in [Key::Tab, Key::Enter] {
            let mut h = harness();
            let before = undo(&h);
            enter(&mut h, text, key);
            let message = alert(&h).unwrap_or_else(|| panic!("no alert for {text} and {key:?}"));
            assert!(message.contains("180") && message.contains("Restored last valid value"), "{message}");
            assert_eq!((bounds(&h), undo(&h)), (START, before), "{text} {key:?}");
        }
    }
}

#[test]
fn the_list_offers_the_angles_and_a_pick_turns_the_layer() {
    // In a window this high the list shows every angle without scrolling.
    let mut h = harness_of_height(2400.0);
    field(&h).unwrap().focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    h.run_steps(5);
    let angles = [-180, -150, -120, -90, -60, -45, -30, 0, 30, 45, 60, 90, 120, 150, 180];
    let tops: Vec<f32> = angles.iter().map(|a| h.get_by_label(&format!("{a}°")).rect().min.y).collect();
    assert!(tops.is_sorted(), "{tops:?}");
    let before = undo(&h).0;
    h.get_by_label("90°").click();
    h.run_steps(5);
    assert_eq!((bounds(&h), value(&h), undo(&h).0), (UPRIGHT, Some(0.0), before + 1));
}

/// Not measured: the Background and several selected layers keep W, H, X and Y alone.
#[test]
fn the_background_and_several_layers_have_no_angle() {
    let mut h = harness();
    assert!(field(&h).is_some());
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("select.allLayers", json!({})).unwrap();
    h.run_steps(5);
    assert!(field(&h).is_none(), "two layers");
    let background = h.state().session.active().unwrap().doc.background().unwrap().id;
    h.state_mut().run("layer.select", json!({"layer": background.0})).unwrap();
    h.run_steps(5);
    assert!(field(&h).is_none(), "the Background");
}

/// A quarter or half turn moves the pixels and blurs none, also of a layer that is an odd number of pixels wide.
#[test]
fn quarter_turns_are_exact_and_come_back() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 300, "y": 100, "width": 1, "height": 75})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    h.run_steps(3);
    let pixels = |h: &H| {
        let st = h.state().session.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().to_interleaved(st.doc.bounds())
    };
    let colours = |px: &[u8]| px.as_chunks::<4>().0.iter().filter(|px| px[3] > 0).copied().collect::<std::collections::BTreeSet<_>>();
    let start = pixels(&h);
    assert_eq!(colours(&start).len(), 2);
    for (there, back) in [("90", "-90"), ("-90", "90"), ("180", "-180")] {
        enter(&mut h, there, Key::Tab);
        let turned = pixels(&h);
        assert!(turned != start && colours(&turned) == colours(&start), "{there}: every pixel keeps its colour");
        enter(&mut h, back, Key::Tab);
        assert!(pixels(&h) == start, "{there} and {back}");
    }
}

/// Four right turns of a layer with one odd side bring it back to its place, and none moves its centre more than half a pixel away.
#[test]
fn repeated_quarter_turns_do_not_creep() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 300, "y": 100, "width": 1, "height": 75})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    h.run_steps(3);
    let start = bounds(&h);
    // Twice the centre, so that half a pixel is a whole number: it may move by one, and must not drift further.
    let doubled = |b: [i32; 4]| [b[0] + b[2], b[1] + b[3]];
    let centre = doubled(start);
    for angle in ["90", "-90"] {
        for _ in 0..4 {
            enter(&mut h, angle, Key::Tab);
            let now = doubled(bounds(&h));
            assert!((now[0] - centre[0]).abs() <= 1 && (now[1] - centre[1]).abs() <= 1, "{angle}: {now:?} against {centre:?}");
        }
        assert_eq!(bounds(&h), start, "four turns by {angle}");
    }
}

/// A drag on the field turns the layer once, when it ends.
#[test]
fn a_drag_on_the_field_turns_the_layer_once() {
    // In a window this high the panel shows the field without scrolling.
    let mut h = harness_of_height(2400.0);
    let before = undo(&h).0;
    let at = field(&h).expect("the angle field").rect().center();
    let button = |pressed: bool, pos: egui::Pos2| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    h.event(button(true, at));
    h.run_steps(1);
    for step in 1..=20 {
        h.event(egui::Event::PointerMoved(at + vec2(step as f32, 0.0)));
        h.run_steps(1);
        assert_eq!(undo(&h).0, before, "nothing turns during the drag");
    }
    assert!(value(&h).is_some_and(|angle| angle > 0.0), "the field shows the angle reached: {:?}", value(&h));
    h.event(button(false, at + vec2(20.0, 0.0)));
    h.run_steps(5);
    assert_eq!((undo(&h), value(&h)), ((before + 1, Some("Rotate".to_owned())), Some(0.0)));
    assert_ne!(bounds(&h), START);
}

/// A quarter turn is an absolute matrix about this layer's centre: Transform Again repeats it in a document of the
/// canvas size it ran on, as after the menu's rotations, and not in one of another size, where the centre is another point.
#[test]
fn transform_again_after_a_quarter_turn_keeps_to_the_documents_of_its_size() {
    const AGAIN: &str = "edit.transform.again";
    for angle in ["90", "-90", "180"] {
        let mut h = harness();
        assert!(!h.state().session.is_enabled(AGAIN), "nothing to repeat yet");
        enter(&mut h, angle, Key::Tab);
        assert!(h.state().session.is_enabled(AGAIN), "{angle}: in the document it ran in");
        let app = h.state_mut();
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        assert!(app.session.is_enabled(AGAIN), "{angle}: a document of the same size");
        app.run("file.new", json!({"width": 500, "height": 500})).unwrap();
        assert!(!app.session.is_enabled(AGAIN), "{angle}: a document of another size");
    }
}
