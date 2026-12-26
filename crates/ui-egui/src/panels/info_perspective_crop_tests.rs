//! The Info panel with the Perspective Crop tool (#27203): what a drag does, the angle of the quad's top edge and the
//! size the commit gives.

use craft::behavior::kurbo::Point;
use craft::draw::ui::crop::CropLength;
use craft::ui::runtime::env::UnitKind;
use craft::ui::runtime::frame::take_output;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use super::*;
use crate::canvas::testing;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const DEFINE: &str = "Drag a box, or click its four corners, to set the area to crop.";
const SPACEBAR: &str = "The spacebar switches to the navigation tools.";
/// The start of the hint inside the quad, on a handle and outside it.
const MOVE: &str = "Drag to move the crop area.";
const SKEW: &str = "Drag to skew the crop area.";
const ROTATE: &str = "Drag to rotate the crop area.";

/// The quad of most cases, 120 x 80 px, and places on it.
const BOX: [[f64; 2]; 4] = [[60.0, 40.0], [180.0, 40.0], [180.0, 120.0], [60.0, 120.0]];
const INSIDE: [f64; 2] = [100.0, 70.0];
const CORNER: [f64; 2] = BOX[2];
const EDGE: [f64; 2] = [120.0, 120.0];
const OUTSIDE: [f64; 2] = [215.0, 140.0];

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    app.ui.panels.context_task_bar = false;
    app.ui.extras.snap = false;
    crate::tool_memory::select(&mut app, Tool::PerspectiveCrop);
    // Brushes is the group below, so the splitter under Info can grow it.
    for panel in ["brushes", "navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    let mut h = app_harness(app);
    super::info_tool_hint_tests::grow_info_group(&mut h);
    h
}

fn set_quad(h: &mut H, quad: [[f64; 2]; 4]) {
    h.state_mut().canvas_tools.perspective.tool.set(Some(quad.map(|[x, y]| Point::new(x, y))));
    h.run_steps(4);
}

fn pointer(h: &mut H, at: [f64; 2], pressed: Option<bool>) {
    let pos = testing::to_screen(h.state(), at);
    h.event(Event::PointerMoved(pos));
    if let Some(pressed) = pressed {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
}

/// The texts of the labels on screen.
fn texts(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Label).filter_map(|node| node.accesskit_node().value().or_else(|| node.accesskit_node().label())).collect()
}

fn shows(h: &H, start: &str) -> bool {
    texts(h).iter().any(|text| text.starts_with(start))
}

/// The panel shows the hint that starts with `hint` and no other of the tool's (`None`: none of them).
fn assert_hint(h: &H, hint: Option<&str>, case: &str) {
    for other in [DEFINE, MOVE, SKEW, ROTATE] {
        assert_eq!(shows(h, other), Some(other) == hint, "{case}: {other}");
    }
}

/// The panel's W and H, and its angle.
fn values(h: &mut H) -> (Option<[String; 2]>, Option<String>) {
    let readings = readings(h.state_mut(), &[]);
    let angle = match readings.measure {
        Some(InfoMeasure::Angle { angle, .. }) => Some(angle.as_str().to_owned()),
        None => None,
        other => panic!("{other:?}"),
    };
    (readings.extent.map(|size| size.map(|side| side.as_str().to_owned())), angle)
}

fn size(h: &mut H) -> [String; 2] {
    values(h).0.expect("W and H show")
}

#[test]
fn the_hint_says_what_a_drag_from_the_pointers_place_does() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    assert_hint(&h, Some(DEFINE), "no quad");
    assert!(!shows(&h, SPACEBAR));
    set_quad(&mut h, BOX);
    for (at, hint) in [(INSIDE, MOVE), (CORNER, SKEW), (EDGE, SKEW), (OUTSIDE, ROTATE)] {
        take_output(&h.ctx);
        let pos = testing::to_screen(h.state(), at);
        h.event(Event::PointerMoved(pos));
        let mut heard = Vec::new();
        for _ in 0..4 {
            h.run_steps(1);
            heard.extend(take_output(&h.ctx).announcements.iter().map(ToString::to_string));
        }
        assert_hint(&h, Some(hint), &format!("pointer at {at:?}"));
        assert!(shows(&h, SPACEBAR), "pointer at {at:?}");
        // The corner and the edge share their hint, which is said once.
        assert_eq!(heard.iter().filter(|text| text.starts_with(hint)).count(), usize::from(at != EDGE), "pointer at {at:?}: {heard:?}");
    }
    // A drag keeps its hint wherever it goes.
    pointer(&mut h, CORNER, Some(true));
    pointer(&mut h, OUTSIDE, None);
    assert_hint(&h, Some(SKEW), "a corner dragged");
    pointer(&mut h, OUTSIDE, Some(false));
}

#[test]
fn a_box_drag_keeps_the_first_hint_and_clicked_corners_show_none() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    pointer(&mut h, BOX[0], Some(true));
    pointer(&mut h, INSIDE, None);
    pointer(&mut h, BOX[2], None);
    assert!(crate::perspective_crop_ui::quad(h.state()).is_some(), "the drag draws a quad");
    assert_hint(&h, Some(DEFINE), "drawing");
    pointer(&mut h, BOX[2], Some(false));
    assert_hint(&h, Some(SKEW), "drawn, the pointer on its corner");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert_hint(&h, Some(DEFINE), "cancelled");
    pointer(&mut h, INSIDE, Some(true));
    pointer(&mut h, INSIDE, Some(false));
    assert_eq!(h.state().canvas_tools.perspective.tool.placing(), 1);
    assert_hint(&h, None, "one clicked corner");
}

#[test]
fn w_and_h_are_the_commits_size_and_a_the_top_edges_angle() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // A box, one turned clockwise, a skewed quad, and a box turned half way round.
    let turned = [[60.0, 20.0], [160.0, 50.0], [136.0, 130.0], [36.0, 100.0]];
    let skewed = [[50.0, 30.0], [190.0, 40.0], [200.0, 130.0], [40.0, 120.0]];
    let half = [BOX[2], BOX[3], BOX[0], BOX[1]];
    for (quad, angle) in [(BOX, "0.0°"), (turned, "16.7°"), (skewed, "4.1°"), (half, "180.0°")] {
        let mut h = harness();
        set_quad(&mut h, quad);
        let (shown, turn) = values(&mut h);
        assert_eq!(turn.as_deref(), Some(angle), "{quad:?}");
        assert!(texts(&h).iter().any(|text| text == angle), "{quad:?}: the panel paints the angle");
        h.key_press(Key::Enter);
        h.run_steps(6);
        assert!(crate::perspective_crop_ui::quad(h.state()).is_none(), "{quad:?}: Enter crops");
        let committed = h.state().session.active().unwrap().doc.size;
        assert_eq!(shown, Some([committed.width.to_string(), committed.height.to_string()]), "{quad:?}");
        assert_eq!(values(&mut h), (None, None), "{quad:?}: nothing after the commit");
        assert_hint(&h, Some(DEFINE), "after the commit");
    }
}

#[test]
fn the_w_and_h_fields_win_and_escape_ends_the_readout() {
    let mut h = harness();
    set_quad(&mut h, BOX);
    let free = size(&mut h);
    let fields = &mut h.state_mut().ui.tool_options.perspective_crop;
    fields.width = Some(CropLength::new(40.0, UnitKind::Pixels));
    fields.height = Some(CropLength::new(30.0, UnitKind::Pixels));
    h.run_steps(4);
    assert_eq!(size(&mut h), ["40", "30"]);
    assert_ne!(size(&mut h), free);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert_eq!(values(&mut h), (None, None));
}

#[test]
fn w_and_h_wait_for_the_release_of_a_dragged_corner() {
    let mut h = harness();
    set_quad(&mut h, BOX);
    let before = size(&mut h);
    let to = [200.0, 140.0];
    pointer(&mut h, CORNER, Some(true));
    pointer(&mut h, [190.0, 130.0], None);
    pointer(&mut h, to, None);
    assert_ne!(crate::perspective_crop_ui::quad(h.state()), Some(BOX), "the corner follows");
    assert_eq!(size(&mut h), before, "while dragging");
    pointer(&mut h, to, Some(false));
    assert_ne!(size(&mut h), before, "released");
}

#[test]
fn a_quad_the_crop_refuses_shows_no_size_and_not_the_selections() {
    let mut h = harness();
    let crossed = [BOX[0], BOX[2], BOX[1], BOX[3]];
    set_quad(&mut h, crossed);
    h.state_mut().run("select.all", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(values(&mut h).0, None);
}

#[test]
fn a_size_over_the_commits_memory_limit_shows_none() {
    let mut h = harness();
    set_quad(&mut h, BOX);
    let fields = &mut h.state_mut().ui.tool_options.perspective_crop;
    fields.width = Some(CropLength::new(60_000.0, UnitKind::Pixels));
    fields.height = Some(CropLength::new(60_000.0, UnitKind::Pixels));
    h.run_steps(2);
    assert_eq!(values(&mut h).0, None);
    crate::perspective_crop_ui::apply(h.state_mut());
    assert_eq!(h.state().session.active().unwrap().doc.size.width, 240, "the commit refuses it too");
}

#[test]
fn a_document_the_crop_refuses_shows_no_size() {
    let mut h = harness();
    h.state_mut().run("type.create", json!({"text": "Hello", "x": 50.0, "y": 80.0, "size": 24.0})).unwrap();
    crate::tool_memory::select(h.state_mut(), Tool::PerspectiveCrop);
    set_quad(&mut h, BOX);
    let values = crate::perspective_crop_ui::info_values(h.state()).expect("the quad is pending");
    assert_eq!(values.size, None);
}

/// A played action's next step puts its quad in place of the last one without a frame between them.
#[test]
fn a_played_steps_quad_takes_neither_the_hint_nor_the_size_of_the_last_one() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let small = [[20.0, 20.0], [60.0, 20.0], [60.0, 50.0], [20.0, 50.0]];
    let stored = json!({"corners": small});
    // The pointer left the canvas from a corner.
    let mut h = harness();
    set_quad(&mut h, BOX);
    pointer(&mut h, CORNER, None);
    h.event(Event::PointerGone);
    h.run_steps(4);
    assert_hint(&h, Some(SKEW), "off the canvas");
    crate::perspective_crop_ui::open_playback(h.state_mut(), 1, &stored);
    assert_eq!(crate::perspective_crop_ui::info_hint(h.state()), None);
    let expected = size(&mut h);
    // A corner is held.
    let mut h = harness();
    set_quad(&mut h, BOX);
    pointer(&mut h, CORNER, Some(true));
    pointer(&mut h, [190.0, 130.0], None);
    assert_ne!(size(&mut h), expected);
    crate::perspective_crop_ui::open_playback(h.state_mut(), 1, &stored);
    assert_eq!(size(&mut h), expected);
}
