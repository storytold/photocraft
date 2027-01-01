//! #31924: the Shear dialog draws its curve on a grid of 4 x 4 cells, where points are added, moved and removed with
//! the mouse or the keyboard. The grid counts -64 to 63 across and 1 to 128 down.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_algo::{FilterParams, ShearCurve};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::filter_dialog::shear_curve_grid::{Curve, MAX_POINTS, engine_points, to_grid, to_native};

const COMMAND: &str = "filter.distort.shear";

type App = Harness<'static, Box<PhotocraftApp>>;

/// The app with a striped picture and its dialogs on screen.
fn app() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    for x in (0..64).step_by(8) {
        app.run("select.rect", json!({"x": x, "y": 0, "width": 3, "height": 48})).unwrap();
        app.run("edit.fill", json!({"color": "#204080"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut App) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), COMMAND).expect("the dialog opens");
    h.run_steps(4);
    id
}

fn fields(h: &App, id: DialogId) -> DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields().clone()
}

/// What OK would pass to the command.
fn params(h: &App, id: DialogId) -> Value {
    crate::filter_dialog::command_params(COMMAND, &fields(h, id))
}

/// Sets a value as `ui.dialog.set` does.
fn set(h: &mut App, id: DialogId, key: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let result = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).map(|_| ());
    h.run_steps(2);
    result
}

/// Sets the curve through grid positions.
fn set_grid(h: &mut App, id: DialogId, points: &[[f64; 2]]) {
    let native: Vec<[f64; 2]> = points.iter().map(|p| to_native(*p)).collect();
    set(h, id, "points", json!(native)).unwrap();
}

/// Runs the filter as a script does, and waits for its job.
fn run(h: &mut App, params: Value) {
    h.state_mut().run(COMMAND, params).unwrap();
    let ctx = h.ctx.clone();
    while h.state().session.has_jobs() {
        crate::jobs_ui::tick(h.state_mut(), &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn press(h: &mut App, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(6);
}

/// The grid on screen.
fn grid(h: &App) -> Rect {
    h.get_by_role_and_label(Role::Group, "Shear curve").rect()
}

/// The screen position of the grid position `p`.
fn at(h: &App, p: [f64; 2]) -> Pos2 {
    let rect = grid(h);
    let cell = rect.width() / 128.0;
    pos2(rect.left() + (p[0] as f32 + 64.5) * cell, rect.top() + (p[1] as f32 - 0.5) * cell)
}

/// The points in the accessibility tree: their names, positions and places in the list.
fn shown_points(h: &App) -> Vec<(String, String, Option<usize>, Option<usize>)> {
    let mut points: Vec<_> = h
        .query_all_by_role(Role::ListItem)
        .filter(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Curve point")))
        .map(|n| {
            let node = n.accesskit_node();
            (node.label().unwrap_or_default(), node.value().unwrap_or_default(), node.position_in_set(), node.size_of_set())
        })
        .collect();
    points.sort_by_key(|p| p.2);
    points
}

/// The grid positions of the points, as the accessibility tree gives them.
fn positions(h: &App) -> Vec<String> {
    shown_points(h).into_iter().map(|p| p.1).collect()
}

fn button(h: &mut App, pos: Pos2, button: PointerButton, pressed: bool) {
    h.event(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
}

fn click(h: &mut App, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    button(h, pos, PointerButton::Primary, true);
    h.run_steps(1);
    button(h, pos, PointerButton::Primary, false);
    h.run_steps(3);
}

fn drag(h: &mut App, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, PointerButton::Primary, true);
    h.run_steps(1);
    for k in 1..=4 {
        h.event(Event::PointerMoved(from + (to - from) * (k as f32 / 4.0)));
        h.run_steps(1);
    }
    button(h, to, PointerButton::Primary, false);
    h.run_steps(3);
}

#[test]
fn the_first_opening_shows_a_straight_line_with_two_points() {
    let mut h = app();
    let id = open(&mut h);
    let rect = grid(&h);
    assert!((rect.width() - rect.height()).abs() < 0.5, "square: {rect:?}");
    assert_eq!(shown_points(&h), [("Curve point 1".into(), "0, 1".into(), Some(1), Some(2)), ("Curve point 2".into(), "0, 128".into(), Some(2), Some(2))]);
    assert!(h.query_all_by_role(Role::SpinButton).all(|n| n.accesskit_node().label().is_none_or(|l| !l.starts_with("Amount"))), "no Amount row");
    assert_eq!(params(&h, id)["amount"], json!(0.0), "Amount stays a value");
    assert!(params(&h, id).get("points").is_none(), "nothing edited: the command bends by Amount");
}

#[test]
fn a_click_adds_a_point_without_a_drag_and_a_right_click_adds_none() {
    let mut h = app();
    let id = open(&mut h);
    let spot = at(&h, [20.0, 40.0]);
    button(&mut h, spot, PointerButton::Secondary, true);
    h.run_steps(1);
    button(&mut h, spot, PointerButton::Secondary, false);
    h.run_steps(3);
    assert_eq!(positions(&h), ["0, 1", "0, 128"], "a right-click adds nothing");
    click(&mut h, spot);
    assert_eq!(positions(&h), ["0, 1", "20, 40", "0, 128"]);
    let points: Vec<[f64; 2]> = serde_json::from_value(params(&h, id)["points"].clone()).unwrap();
    assert_eq!(points.len(), 3);
    assert!((points[1][0] - 39.0 / 127.0).abs() < 1e-9 && (points[1][1] - 20.0 / 64.0).abs() < 1e-9, "{points:?}");
}

#[test]
fn end_points_move_only_sideways_and_stop_at_the_sides() {
    let mut h = app();
    open(&mut h);
    let (top, bottom) = (at(&h, [0.0, 1.0]), at(&h, [0.0, 128.0]));
    drag(&mut h, top, top + egui::vec2(-300.0, 50.0));
    drag(&mut h, bottom, bottom + egui::vec2(300.0, -50.0));
    assert_eq!(positions(&h), ["-64, 1", "63, 128"]);
    let (top, bottom) = (at(&h, [-64.0, 1.0]), at(&h, [63.0, 128.0]));
    drag(&mut h, top, top + egui::vec2(10.0, 0.0));
    drag(&mut h, bottom, bottom + egui::vec2(-13.0, 0.0));
    assert_eq!(positions(&h), ["-54, 1", "50, 128"]);
}

#[test]
fn a_middle_point_moves_both_ways_and_stays_between_its_neighbours() {
    let mut h = app();
    let id = open(&mut h);
    set_grid(&mut h, id, &[[0.0, 1.0], [0.0, 40.0], [0.0, 66.0], [0.0, 128.0]]);
    assert_eq!(positions(&h), ["0, 1", "0, 40", "0, 66", "0, 128"]);
    let spot = (at(&h, [0.0, 66.0]), at(&h, [-10.0, 20.0]));
    drag(&mut h, spot.0, spot.1);
    assert_eq!(positions(&h), ["0, 1", "0, 40", "-10, 41", "0, 128"], "stopped under the point above");
    let spot = (at(&h, [-10.0, 41.0]), at(&h, [12.0, 127.0]));
    drag(&mut h, spot.0, spot.1);
    assert_eq!(positions(&h), ["0, 1", "0, 40", "12, 127", "0, 128"], "and down to the row over the end");
    let spot = (at(&h, [0.0, 40.0]), at(&h, [5.0, 60.0]));
    drag(&mut h, spot.0, spot.1);
    assert_eq!(positions(&h), ["0, 1", "5, 60", "12, 127", "0, 128"]);
}

#[test]
fn a_point_dragged_three_pixels_out_is_removed_and_two_inside_stays() {
    let mut h = app();
    let id = open(&mut h);
    set_grid(&mut h, id, &[[0.0, 1.0], [0.0, 40.0], [0.0, 80.0], [0.0, 128.0]]);
    let rect = grid(&h);
    let ppp = h.ctx.pixels_per_point();
    let from = at(&h, [0.0, 40.0]);
    drag(&mut h, from, pos2(rect.left() + 2.0 / ppp, from.y));
    assert_eq!(positions(&h), ["0, 1", "-63, 40", "0, 80", "0, 128"], "2 px inside the edge it stays");
    let from = at(&h, [-63.0, 40.0]);
    drag(&mut h, from, pos2(rect.left() - 3.0 / ppp, from.y));
    assert_eq!(positions(&h), ["0, 1", "0, 80", "0, 128"], "3 px past the edge it goes");
    let spot = (at(&h, [0.0, 1.0]), pos2(rect.left() - 20.0, rect.top() - 20.0));
    drag(&mut h, spot.0, spot.1);
    assert_eq!(positions(&h), ["-64, 1", "0, 80", "0, 128"], "an end point stays");
}

/// The preview runs with the curve, and so does OK: the same pixels as the command run with those points.
#[test]
fn the_preview_follows_and_ok_runs_the_filter_with_the_drawn_curve() {
    let mut h = app();
    let id = open(&mut h);
    let spot = at(&h, [30.0, 64.0]);
    click(&mut h, spot);
    let sent = params(&h, id);
    let ctx = h.ctx.clone();
    crate::canvas::ensure_filter_preview(h.state_mut(), 0, &ctx);
    let previewed = h.state().filter_preview.as_ref().map(|p| p.key.params["points"].clone());
    assert_eq!(previewed, Some(sent["points"].clone()), "the preview asks for the curve");
    press(&mut h, "OK");
    let ctx = h.ctx.clone();
    while h.state().session.has_jobs() {
        crate::jobs_ui::tick(h.state_mut(), &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let app = h.state_mut();
    let layer = |app: &PhotocraftApp| photocraft_compose::flatten(&app.session.active().unwrap().doc).px.clone();
    let by_dialog = layer(app);
    app.run("edit.undo", json!({})).unwrap();
    let before = layer(app);
    app.run(COMMAND, json!({"points": sent["points"], "undefinedAreas": "wrap"})).unwrap();
    assert_ne!(by_dialog, before, "the curve bent the stripes");
    assert_eq!(by_dialog, layer(app));
}

/// The line comes from what the command gets: the grid's points, or Amount's bend before the first edit.
#[test]
fn the_drawn_line_is_the_filters_curve() {
    for fields in [
        DialogFields::from_pairs([("amount", FieldValue::Number(37.0))]),
        DialogFields::from_pairs([("amount", FieldValue::Number(37.0)), ("points", FieldValue::Json(json!([[0.0, 0.1], [0.4, -0.5], [1.0, 0.2]])))]),
    ] {
        let drawn = ShearCurve::new(&engine_points(&fields));
        let sent = crate::filter_dialog::command_params(COMMAND, &fields);
        let Some(FilterParams::Shear { points, .. }) = photocraft_engine::filters::params_for(COMMAND, &sent) else { panic!("{sent}") };
        let run = ShearCurve::new(&points);
        assert_eq!(drawn, run, "{sent}");
        // Every handle lies on the line.
        for p in Curve::of(&fields).points() {
            let native = to_native(*p);
            assert!((run.at(native[0]) - native[1]).abs() < 1e-6, "{p:?} in {sent}");
        }
    }
}

#[test]
fn the_last_ok_curve_comes_back_and_cancel_keeps_it() {
    let mut h = app();
    open(&mut h);
    let spot = at(&h, [-20.0, 50.0]);
    click(&mut h, spot);
    press(&mut h, "OK");
    while h.state().session.has_jobs() {
        let ctx = h.ctx.clone();
        crate::jobs_ui::tick(h.state_mut(), &ctx);
    }
    open(&mut h);
    assert_eq!(positions(&h), ["0, 1", "-20, 50", "0, 128"], "the last OK's curve");
    let spot = at(&h, [10.0, 100.0]);
    click(&mut h, spot);
    press(&mut h, "Cancel");
    open(&mut h);
    assert_eq!(positions(&h), ["0, 1", "-20, 50", "0, 128"], "Cancel changes nothing");
}

#[test]
fn reset_goes_back_to_the_opening_curve() {
    let mut h = app();
    let id = open(&mut h);
    let spot = at(&h, [10.0, 100.0]);
    click(&mut h, spot);
    alt_reset(&mut h);
    assert_eq!(positions(&h), ["0, 1", "0, 128"], "the first opening's line");
    assert!(params(&h, id).get("points").is_none());
    set_grid(&mut h, id, &[[0.0, 1.0], [-9.0, 70.0], [0.0, 128.0]]);
    press(&mut h, "OK");
    let id = open(&mut h);
    let spot = at(&h, [10.0, 100.0]);
    click(&mut h, spot);
    alt_reset(&mut h);
    assert_eq!(positions(&h), ["0, 1", "-9, 70", "0, 128"], "the curve it opened with");
    assert_eq!(params(&h, id)["points"].as_array().map(Vec::len), Some(3));
}

/// Alt turns Cancel into Reset.
fn alt_reset(h: &mut App) {
    h.get_by_role_and_label(Role::Button, "Cancel").click_modifiers(Modifiers::ALT);
    h.run_steps(4);
}

#[test]
fn a_script_or_action_run_draws_what_ran() {
    let mut h = app();
    run(&mut h, json!({"points": [[0.0, 0.0], [0.5, 0.25], [1.0, 0.0]]}));
    open(&mut h);
    assert_eq!(positions(&h), ["0, 1", "16, 65", "0, 128"], "the scripted curve");
    press(&mut h, "Cancel");
    run(&mut h, json!({"amount": 50}));
    open(&mut h);
    assert_eq!(positions(&h), ["0, 1", "32, 65", "0, 128"], "Amount's bend: the curve of before is gone");
}

#[test]
fn a_smart_filter_opens_with_its_curve_also_from_amount() {
    let mut h = app();
    let recorded = json!({"points": [[0.0, -0.25], [1.0, 0.5]], "undefinedAreas": "repeat"});
    let id = crate::filter_dialog::open_smart_edit(h.state_mut(), COMMAND, recorded.as_object().unwrap(), Value::Null).unwrap();
    h.run_steps(4);
    assert_eq!(positions(&h), ["-16, 1", "32, 128"]);
    let spot = at(&h, [0.0, 64.0]);
    click(&mut h, spot);
    assert_eq!(params(&h, id)["points"].as_array().map(Vec::len), Some(3), "OK stores the edited curve");
    press(&mut h, "Cancel");
    let recorded = json!({"amount": -25, "undefinedAreas": "wrap"});
    crate::filter_dialog::open_smart_edit(h.state_mut(), COMMAND, recorded.as_object().unwrap(), Value::Null).unwrap();
    h.run_steps(4);
    assert_eq!(positions(&h), ["0, 1", "-16, 65", "0, 128"], "a filter stored with Amount");
}

#[test]
fn points_are_added_chosen_moved_and_removed_by_keyboard() {
    let mut h = app();
    let id = open(&mut h);
    h.get_by_role_and_label(Role::ListItem, "Curve point 1").focus();
    h.run_steps(2);
    h.key_press(Key::ArrowRight);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
    h.run_steps(2);
    assert_eq!(positions(&h), ["9, 1", "0, 128"], "an arrow moves a step, with Shift eight");
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(positions(&h), ["9, 1", "0, 128"], "an end point stays on its row");
    h.key_press(Key::Insert);
    h.run_steps(3);
    assert_eq!(positions(&h).len(), 3, "Insert adds a point: {:?}", positions(&h));
    assert!(h.get_by_role_and_label(Role::ListItem, "Curve point 2").accesskit_node().is_focused(), "the new point is chosen");
    let added = positions(&h)[1].clone();
    assert!(added.ends_with(", 64"), "halfway down: {added}");
    h.key_press(Key::ArrowUp);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowLeft);
    h.run_steps(2);
    let moved = positions(&h)[1].clone();
    assert!(moved.ends_with(", 63") && moved != added, "moved up and left: {moved}");
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::ListItem, "Curve point 3").accesskit_node().is_focused(), "Tab chooses the next point");
    h.key_press(Key::Delete);
    h.run_steps(2);
    assert_eq!(positions(&h).len(), 3, "an end point is not removed");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(2);
    h.key_press(Key::Delete);
    h.run_steps(3);
    assert_eq!(positions(&h), ["9, 1", "0, 128"], "Delete removes the point between");
    assert_eq!(params(&h, id)["points"].as_array().map(Vec::len), Some(2));
}

#[test]
fn each_point_has_a_name_and_position_in_the_accessibility_tree() {
    let mut h = app();
    let id = open(&mut h);
    set_grid(&mut h, id, &[[-3.0, 1.0], [7.0, 30.0], [-40.0, 90.0], [63.0, 128.0]]);
    assert_eq!(
        shown_points(&h),
        [
            ("Curve point 1".into(), "-3, 1".into(), Some(1), Some(4)),
            ("Curve point 2".into(), "7, 30".into(), Some(2), Some(4)),
            ("Curve point 3".into(), "-40, 90".into(), Some(3), Some(4)),
            ("Curve point 4".into(), "63, 128".into(), Some(4), Some(4)),
        ]
    );
    let rect = grid(&h);
    for (i, p) in [[-3.0, 1.0], [7.0, 30.0], [-40.0, 90.0], [63.0, 128.0]].into_iter().enumerate() {
        let node = h.get_by_role_and_label(Role::ListItem, &format!("Curve point {}", i + 1)).rect();
        assert!(rect.expand(8.0).contains(node.center()) && node.contains(at(&h, p)), "point {} at {node:?}", i + 1);
    }
}

#[test]
fn ui_dialog_set_sets_the_curve_and_refuses_what_is_no_curve() {
    let mut h = app();
    let id = open(&mut h);
    set(&mut h, id, "points", json!([[0.0, 0.5], [1.0, -0.5]])).unwrap();
    assert_eq!(positions(&h), ["32, 1", "-32, 128"]);
    for broken in [json!("curve"), json!([]), json!([[0.0, 0.0], [1.0]]), Value::Array(vec![json!([0.5, 0.5]); MAX_POINTS + 1])] {
        let shown = broken.to_string();
        assert!(set(&mut h, id, "points", broken).is_err(), "{}", &shown[..shown.len().min(40)]);
    }
    assert_eq!(positions(&h), ["32, 1", "-32, 128"], "a refused value changes nothing");
    // Amount, which has no row of its own, still takes a value; its bend replaces the curve.
    set(&mut h, id, "amount", json!(50)).unwrap();
    assert_eq!(positions(&h), ["0, 1", "32, 65", "0, 128"]);
    assert!(params(&h, id).get("points").is_none() && params(&h, id)["amount"] == json!(50.0), "{}", params(&h, id));
    assert!(set(&mut h, id, "amount", json!(150)).is_err(), "Amount keeps its range");
    set(&mut h, id, "points", json!([[0.0, 0.5], [1.0, -0.5]])).unwrap();
    set(&mut h, id, "points", Value::Null).unwrap();
    assert_eq!(positions(&h), ["0, 1", "32, 65", "0, 128"], "null goes back to Amount's bend");
}

/// Amount and points still do in a script what they did: the same bend gives the same pixels either way.
#[test]
fn scripts_keep_amount_and_points() {
    let mut h = app();
    let app = h.state_mut();
    let layer = |app: &PhotocraftApp| photocraft_compose::flatten(&app.session.active().unwrap().doc).px.clone();
    app.run(COMMAND, json!({"amount": 50})).unwrap();
    let by_amount = layer(app);
    app.run("edit.undo", json!({})).unwrap();
    app.run(COMMAND, json!({"points": [[0.0, 0.0], [0.5, 0.5], [1.0, 0.0]]})).unwrap();
    assert_eq!(by_amount, layer(app));
    app.run("edit.undo", json!({})).unwrap();
    app.run(COMMAND, json!({"points": [[0.0, 0.0], [0.5, 0.5], [1.0, 0.0]], "amount": -80})).unwrap();
    assert_eq!(by_amount, layer(app), "points win over Amount");
}

#[test]
fn broken_points_never_panic() {
    let curves: [Vec<[f32; 2]>; 6] = [
        vec![],
        vec![[f32::NAN, f32::INFINITY], [f32::NEG_INFINITY, f32::NAN]],
        vec![[0.5, 0.2]],
        vec![[0.9, 0.1], [0.1, -0.1], [0.5, 2.0], [0.5, -2.0], [0.500_000_1, 0.0]],
        (0..5000).map(|i| [i as f32 / 4999.0, (i % 7) as f32 / 7.0]).collect(),
        vec![[0.0, 1.0], [0.0, -1.0], [1.0, 1.0], [1.0, -1.0]],
    ];
    for points in curves {
        let mut curve = Curve::from_native(&points);
        let n = curve.points().len();
        assert!((2..=MAX_POINTS).contains(&n), "{n} points");
        assert_eq!((curve.points()[0][1], curve.points()[n - 1][1]), (1.0, 128.0), "the ends");
        assert!(!curve.remove(0) && !curve.remove(curve.points().len() - 1) && !curve.remove(usize::MAX));
        curve.move_to(usize::MAX, [1e9, -1e9]);
        curve.move_to(1, [f64::NAN, f64::INFINITY]);
        let _ = curve.add_beside(usize::MAX);
        let _ = curve.add([f64::NAN, f64::NAN]);
        let _ = curve.add([1e300, -1e300]);
        for p in curve.points() {
            assert!(p[0].is_finite() && p[1].is_finite(), "{p:?}");
        }
        assert!(curve.points().windows(2).all(|w| w[0][1] < w[1][1]), "sorted: {:?}", &curve.points()[..curve.points().len().min(6)]);
        assert!(curve.points().len() <= MAX_POINTS);
    }
    // Amount out of its range or missing.
    for amount in [f64::NAN, 1e9, -1e9] {
        let fields = DialogFields::from_pairs([("amount", FieldValue::Number(amount))]);
        assert!(Curve::of(&fields).points().iter().all(|p| p[0].is_finite()));
    }
    assert_eq!(to_grid(to_native([-64.0, 128.0])), [-64.0, 128.0]);
}

/// A point that lands on another's row when the curve is stored in whole units goes; the point an edit names is still
/// the one that moves.
#[test]
fn an_edit_moves_its_point_when_a_close_one_is_dropped() {
    let mut curve = Curve::from_native(&[[0.0, 0.0], [0.001, 0.25], [0.5, 0.1], [1.0, 0.0]]);
    assert_eq!(curve.points().len(), 4);
    assert_eq!(curve.move_to(2, [20.0, 70.0]), Some(1), "the third point is the second after the first row's one went");
    assert_eq!(curve.points(), [[0.0, 1.0], [20.0, 70.0], [0.0, 128.0]]);
    let mut curve = Curve::from_native(&[[0.0, 0.0], [0.001, 0.25], [1.0, 0.0]]);
    assert_eq!(curve.move_to(1, [20.0, 70.0]), None, "the dropped point moves nothing");
    assert_eq!(curve.points(), [[0.0, 1.0], [0.0, 128.0]]);
}

/// The grid's units are the ones recorded actions use (`steps_distort.rs`).
#[test]
fn the_grid_units_are_those_of_recorded_actions() {
    for p in [[-64.0, 1.0], [0.0, 64.0], [63.0, 128.0], [17.0, 99.0]] {
        assert_eq!(to_native(p), [(p[1] - 1.0) / 127.0, p[0] / 64.0]);
    }
}
