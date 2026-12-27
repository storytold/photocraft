//! Free Transform opened again on a distorted smart object: the options bar shows the size and angle of the stored
//! box against the object's contents, and X and Y at the middle of its four corners (#25396). The numbers were
//! measured in the reference application on 100 x 100 contents at 200,50.

use craft::behavior::kurbo::Point;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;
type Quad = [[f64; 2]; 4];

/// The options bar's X, Y, W, H and angle fields.
const FIELDS: [&str; 5] = ["X position", "Y position", "Width", "Height", "Angle"];

fn harness() -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 500, "height": 300})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [200, 50, 100, 100], "fill": "#ff0000"})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app
    });
    // The Properties panel has fields of the same names.
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(4);
    h
}

fn open(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.placed.is_some()), "the box opens on the object's own bounds");
}

/// Puts the box's corners on `quad`, applies it and opens Free Transform again.
fn commit_and_reopen(h: &mut AppHarness, quad: Quad) {
    open(h);
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|state| state.quad = quad.map(|[x, y]| Point::new(x, y)));
    super::commit::apply_box(h.state_mut());
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "the box is applied");
    open(h);
    let stored = h.state().ui.transform.as_ref().unwrap().quad_array();
    assert!(stored.iter().flatten().zip(quad.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6), "the box opens on {stored:?}, not {quad:?}");
}

/// The number the bar's field `label` shows, as it is written there: the decimal mark is the system's.
fn text(h: &AppHarness, label: &str) -> String {
    h.get_by_label(label).value().unwrap_or_default().chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-')).collect()
}

/// The numbers the bar's fields show.
pub(super) fn shown(h: &AppHarness) -> [f64; 5] {
    FIELDS.map(|label| {
        let text = text(h, label);
        text.replace(',', ".").parse().unwrap_or_else(|_| panic!("{label} shows {text:?}"))
    })
}

fn assert_shows(h: &AppHarness, want: [f64; 5]) {
    let got = shown(h);
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.011), "X, Y, W, H, angle read {got:?}, not {want:?}");
}

#[test]
fn a_distorted_smart_object_reopens_with_its_size_angle_and_middle() {
    let measured: [(Quad, [f64; 5]); 3] = [
        // Distort, the bottom-right corner dragged to 330,170.
        ([[200.0, 50.0], [300.0, 50.0], [330.0, 170.0], [200.0, 150.0]], [257.5, 105.0, 131.53, 114.04, 8.75]),
        // Skew mode, the top-right corner dragged to 330,50.
        ([[200.0, 50.0], [330.0, 50.0], [300.0, 150.0], [200.0, 150.0]], [257.5, 100.0, 130.0, 100.0, 0.0]),
        // Perspective, the top-left corner dragged to 180,50.
        ([[180.0, 50.0], [320.0, 50.0], [300.0, 150.0], [200.0, 150.0]], [250.0, 100.0, 140.0, 100.0, 0.0]),
    ];
    for (quad, want) in measured {
        let mut h = harness();
        commit_and_reopen(&mut h, quad);
        assert_shows(&h, want);
    }
}

#[test]
fn a_scaled_or_turned_smart_object_reopens_with_the_same_reading_as_before() {
    let mut h = harness();
    open(&mut h);
    assert_shows(&h, [250.0, 100.0, 100.0, 100.0, 0.0]);
    super::commit::cancel(h.state_mut());
    commit_and_reopen(&mut h, [[200.0, 50.0], [350.0, 50.0], [350.0, 130.0], [200.0, 130.0]]);
    assert_shows(&h, [275.0, 90.0, 150.0, 80.0, 0.0]);

    // A quarter turn about the middle.
    let mut h = harness();
    commit_and_reopen(&mut h, [[300.0, 50.0], [300.0, 150.0], [200.0, 150.0], [200.0, 50.0]]);
    assert_shows(&h, [250.0, 100.0, 100.0, 100.0, 90.0]);
}

#[test]
fn typing_the_shown_values_changes_nothing() {
    // No two sides are parallel or equally long.
    let quad = [[190.0, 45.0], [310.0, 62.0], [330.0, 170.0], [205.0, 140.0]];
    let mut h = harness();
    commit_and_reopen(&mut h, quad);
    let before = *h.state().ui.transform.as_ref().unwrap().session.state();
    for label in FIELDS {
        let value = text(&h, label);
        // Another value moves the box, so what is typed does reach the field.
        let off = type_and_measure(&mut h, label, "42");
        assert!(off > 1.0, "42 typed into {label} moved the corners by {off} only");
        h.state_mut().ui.transform.as_mut().unwrap().edit_box(|state| *state = before);
        h.run_steps(3);
        assert_eq!(text(&h, label), value, "{label} shows the box that was put back");

        // The fields show hundredths, so a typed value may round the box by as much.
        let off = type_and_measure(&mut h, label, &value);
        assert!(off < 0.03, "{value} typed into {label} moved a corner by {off}");
    }
}

/// Types `value` into the bar's field `label`; how far the box's corners moved at most, along X or Y.
pub(super) fn type_and_measure(h: &mut AppHarness, label: &str, value: &str) -> f64 {
    let before = h.state().ui.transform.as_ref().unwrap().quad_array();
    h.get_by_label(label).click();
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text(value.to_owned()));
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    let after = h.state().ui.transform.as_ref().expect("the box stays open").quad_array();
    after.iter().flatten().zip(before.iter().flatten()).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max)
}

#[test]
fn a_flip_of_a_reopened_distorted_smart_object_leaves_its_outline() {
    let quad = [[180.0, 50.0], [320.0, 50.0], [300.0, 150.0], [200.0, 150.0]];
    let mut h = harness();
    commit_and_reopen(&mut h, quad);
    let ctx = h.ctx.clone();
    for (id, swapped) in [("edit.transform.flipVertical", [3, 2, 1, 0]), ("edit.transform.flipHorizontal", [2, 3, 0, 1])] {
        crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
        h.run_steps(3);
        let now = h.state().ui.transform.as_ref().expect("the box stays open").quad_array();
        let want = swapped.map(|k: usize| quad[k]);
        assert!(now.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6), "{id}: {now:?}, not {want:?}");
    }
    let [x, y, ..] = shown(&h);
    assert!((x - 250.0).abs() < 0.011 && (y - 100.0).abs() < 0.011, "X and Y read {x} / {y}");
}
