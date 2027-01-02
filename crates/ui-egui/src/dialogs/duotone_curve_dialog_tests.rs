//! #29011: a live ink's curve thumbnail in Duotone Options opens the Duotone Curve dialog: a graph and 13 percent
//! fields for the ink amount at 0, 5, 10, 20 … 90, 95 and 100 % gray. Fields and graph edit the same points; OK hands
//! the curve to that ink's row, Cancel changes nothing, and the document changes only with Duotone Options' OK.

use craft::ui::dialog::{DialogId, StackDialog as _, dialog_id};
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::ColorMode;
use photocraft_doc::{Document, DuotoneInk};
use serde_json::{Value, json};

use super::{Curve, DuotoneCurveDialog, GRAYS};
use crate::PhotocraftApp;

const CMD: &str = "image.mode.duotone";

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 16, "height": 16, "mode": "gray"})).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = crate::filter_dialog::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    (h, id)
}

fn options(h: &H, id: DialogId) -> DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Duotone Options is open").fields().clone()
}

fn curve_id() -> DialogId {
    dialog_id("photocraft.duotoneCurve")
}

fn curve_open(h: &H) -> bool {
    h.state().framework.dialogs.is_open::<DuotoneCurveDialog>()
}

fn curve(h: &H) -> Curve {
    h.state().framework.dialogs.get::<DuotoneCurveDialog>().expect("Duotone Curve is open").curve().clone()
}

fn field(h: &H, gray: &str) -> Value {
    h.state().framework.dialogs.get::<DuotoneCurveDialog>().and_then(|d| d.json_fields()).map(|f| f[gray].clone()).unwrap_or(Value::Null)
}

fn set(h: &mut H, gray: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, curve_id(), gray, value).unwrap();
    h.run_steps(3);
}

fn titles(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Dialog).filter_map(|node| node.accesskit_node().label()).collect()
}

fn open_curve(h: &mut H, i: usize) {
    h.get_by_label(&format!("Ink {i} Curve")).click();
    h.run_steps(4);
}

fn confirm_curve(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, curve_id()).unwrap();
    h.run_steps(4);
}

/// The graph's square, in screen points: the dialog's graph node is the square and the gray bar under it.
fn graph_rect(h: &H) -> egui::Rect {
    let whole = h.get_by_label_contains("Duotone curve graph").rect();
    egui::Rect::from_min_size(whole.min, egui::vec2(whole.width(), whole.width()))
}

fn at(rect: egui::Rect, gray: f32, ink: f32) -> egui::Pos2 {
    egui::pos2(rect.left() + gray / 100.0 * rect.width(), rect.bottom() - ink / 100.0 * rect.height())
}

fn press(h: &mut H, pos: egui::Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
}

fn drag(h: &mut H, from: egui::Pos2, to: egui::Pos2) {
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    press(h, from, true);
    for k in 1..=6 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (k as f32 / 6.0)));
        h.run_steps(1);
    }
    press(h, to, false);
    h.run_steps(3);
}

#[test]
fn a_live_thumbnail_opens_the_curve_of_its_ink_and_a_new_ink_is_straight() {
    let (mut h, id) = harness();
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "ink2Curve", json!([[0, 0], [50, 30], [100, 100]])).unwrap();
    h.run_steps(3);
    open_curve(&mut h, 2);
    assert!(titles(&h).iter().any(|t| t == "Duotone Curve"), "{:?}", titles(&h));
    assert_eq!(field(&h, "50"), json!(30.0), "ink 2's own curve");
    crate::dialogs::cancel(h.state_mut(), &ctx, curve_id()).unwrap();
    h.run_steps(3);

    open_curve(&mut h, 1);
    for gray in GRAYS {
        let expected = match gray {
            0.0 => json!(0.0),
            100.0 => json!(100.0),
            _ => Value::Null,
        };
        assert_eq!(field(&h, &format!("{gray}")), expected, "{gray}: 0 -> 0 and 100 -> 100, the rest empty");
    }
    // The 0 field is selected on opening.
    assert!(h.get_by_label("0: Ink at 0% gray").is_focused());
    // Load… and Save… are left out until the curve files are specified.
    assert!(h.query_by_label("Load…").is_none() && h.query_by_label("Save…").is_none());
    crate::dialogs::cancel(h.state_mut(), &ctx, curve_id()).unwrap();
    h.run_steps(3);

    // A row past the type opens nothing.
    open_curve(&mut h, 3);
    assert!(!curve_open(&h));
}

#[test]
fn fields_and_graph_edit_the_same_points() {
    let (mut h, _) = harness();
    open_curve(&mut h, 1);
    set(&mut h, "50", json!(70.0));
    assert_eq!(curve(&h).at(50.0), Some(70.0), "a field moves the curve");
    let rect = graph_rect(&h);

    // A click at 75 % gray sets the 70 field, at the height clicked, and selects it.
    let click = at(rect, 75.0, 40.0);
    h.event(egui::Event::PointerMoved(click));
    press(&mut h, click, true);
    press(&mut h, click, false);
    h.run_steps(3);
    let set_70 = field(&h, "70").as_f64().expect("the 70 field");
    assert!((set_70 - 40.0).abs() <= 0.6, "{set_70}");
    assert_eq!(field(&h, "80"), Value::Null);
    assert!(h.get_by_label("70: Ink at 70% gray").is_focused(), "the clicked column's field is selected");

    // A drag that also goes sideways changes only the point's height.
    drag(&mut h, at(rect, 70.0, set_70 as f32), at(rect, 82.0, 86.6));
    let moved = field(&h, "70").as_f64().expect("still at 70");
    assert!((moved - 86.6).abs() <= 0.6, "{moved}");
    assert_eq!(field(&h, "80"), Value::Null, "it stays in its column");

    // Dragged out of the graph, a point between the ends goes; the ends stay.
    drag(&mut h, at(rect, 70.0, moved as f32), egui::pos2(rect.right() + 60.0, rect.top() - 60.0));
    assert_eq!(field(&h, "70"), Value::Null);
    drag(&mut h, at(rect, 100.0, 100.0), egui::pos2(rect.right() + 60.0, rect.top() - 60.0));
    assert!(field(&h, "100").is_number(), "the end at 100 stays");
}

#[test]
fn clearing_a_field_removes_its_point_and_clearing_0_puts_back_0() {
    let (mut h, _) = harness();
    open_curve(&mut h, 1);
    set(&mut h, "30", json!(20.0));
    set(&mut h, "0", json!(15.0));
    set(&mut h, "30", Value::Null);
    assert_eq!(curve(&h).at(30.0), None);
    set(&mut h, "0", Value::Null);
    assert_eq!(field(&h, "0"), json!(0.0));

    // Typed and cleared in the field itself.
    h.get_by_label("40: Ink at 40% gray").click();
    h.run_steps(2);
    h.event(egui::Event::Text("55".into()));
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(field(&h, "40"), json!(55.0));
    h.get_by_label("40: Ink at 40% gray").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.key_press(egui::Key::Backspace);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(field(&h, "40"), Value::Null);
}

/// Enter in a field past the range shows the range alert over the open dialog, instead of closing it with the limit.
#[test]
fn enter_on_a_value_past_the_range_keeps_the_dialog_open_with_the_alert() {
    let (mut h, _) = harness();
    open_curve(&mut h, 1);
    h.get_by_label("60: Ink at 60% gray").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("130".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(curve_open(&h), "the dialog stays open");
    assert_eq!(field(&h, "60"), json!(100.0), "the nearest limit");
    assert!(h.state().framework.dialogs.get::<craft::ui::dialog::HostedAlert>().is_some(), "the range alert shows");
}

/// A point let go outside the graph in the frame that carries the release goes, as when the move had a frame of its own.
#[test]
fn a_point_let_go_outside_in_the_release_frame_goes() {
    let (mut h, _) = harness();
    open_curve(&mut h, 1);
    set(&mut h, "50", json!(70.0));
    let rect = graph_rect(&h);
    let from = at(rect, 50.0, 70.0);
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    press(&mut h, from, true);
    h.event(egui::Event::PointerMoved(from + egui::vec2(3.0, 0.0)));
    h.run_steps(1);
    // Move and release in one frame.
    let away = rect.center_top() - egui::vec2(0.0, rect.height());
    h.event(egui::Event::PointerMoved(away));
    h.event(egui::Event::PointerButton { pos: away, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    assert_eq!(field(&h, "50"), Value::Null, "the point left the graph");
}

/// A point let go inside the graph in the frame that carries the release takes the height of the release.
#[test]
fn a_point_let_go_inside_in_the_release_frame_takes_the_height_of_the_release() {
    let (mut h, _) = harness();
    open_curve(&mut h, 1);
    set(&mut h, "50", json!(70.0));
    let rect = graph_rect(&h);
    let from = at(rect, 50.0, 70.0);
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    press(&mut h, from, true);
    h.event(egui::Event::PointerMoved(from + egui::vec2(3.0, 0.0)));
    h.run_steps(1);
    // Move and release in one frame, at another height.
    let to = at(rect, 50.0, 20.0);
    h.event(egui::Event::PointerMoved(to));
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    let released = field(&h, "50").as_f64().expect("the point stays");
    assert!((released - 20.0).abs() <= 1.0, "{released}");
}

#[test]
fn fields_take_0_to_100_with_one_decimal_and_alert_past_the_range() {
    let (mut h, _) = harness();
    open_curve(&mut h, 1);
    let type_in = |h: &mut H, gray: &str, text: &str| {
        h.get_by_label(&format!("{gray}: Ink at {gray}% gray")).click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(text.into()));
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
    };
    type_in(&mut h, "20", "12.34");
    assert_eq!(field(&h, "20"), json!(12.3));
    assert!(h.state().framework.dialogs.get::<craft::ui::dialog::HostedAlert>().is_none());
    type_in(&mut h, "60", "130");
    assert_eq!(field(&h, "60"), json!(100.0), "the nearest limit");
    let alert = h.state().framework.dialogs.get::<craft::ui::dialog::HostedAlert>().and_then(|a| a.json_fields()).expect("the range alert").to_string();
    assert!(alert.contains("100"), "{alert}");
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.get::<craft::ui::dialog::HostedAlert>().map(|a| a.id()).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
    set(&mut h, "10", json!(-5));
    assert_eq!(field(&h, "10"), json!(0.0));
    assert!(h.state().framework.dialogs.get::<craft::ui::dialog::HostedAlert>().is_some(), "automation gets the alert too");
}

/// A field reads and writes numbers in the user's format: a comma decimal mark under de-DE.
#[test]
fn fields_read_the_users_number_format() {
    use craft::host::{AppInfo, Host};
    use craft::i18n::{Digits, I18n, Region};
    use craft::ui::testing::Fixture;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16, "mode": "gray"})).unwrap();
    let id = crate::filter_dialog::open(&mut app, CMD).unwrap();
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let (i18n, _) = I18n::new(&[], &["en"]);
    i18n.set_region(&Region::from_tag("de-DE"), Digits::Latin);
    let host = Host::builder(AppInfo { id: "photocraft-duotone-curve-test", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
    let mut f = Fixture::new(move |ui| {
        crate::i18n::with_language(crate::i18n::Lang::EN, || crate::dialogs::run(&mut shown.borrow_mut(), ui));
    });
    f.host(Arc::new(host)).room(egui::vec2(1400.0, 900.0)).settle();
    super::open(&mut app.borrow_mut(), id, 1, vec![[0.0, 0.0], [50.0, 12.5], [100.0, 100.0]]);
    f.settle();
    let target = f.by_label("50: Ink at 50% gray").expect("the 50 field");
    assert_eq!(f.tree().value_of(target.node), Some("12,5"), "shown with the comma");
    f.click(&target).key(egui::Key::A, egui::Modifiers::COMMAND).type_text("45,3").key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    let points = app.borrow().framework.dialogs.get::<DuotoneCurveDialog>().unwrap().curve().clone();
    assert_eq!(points.at(50.0), Some(45.3));
}

#[test]
fn the_drawn_curve_is_the_one_the_ink_prints_with() {
    let mut c = Curve { points: vec![[0.0, 0.0], [100.0, 100.0]] };
    c.set_field(6, Some(80.0));
    let mut ink = DuotoneInk::new("x", [1.0; 3]);
    ink.curve = c.points.iter().map(|[x, y]| photocraft_doc::adjust::CurvePoint { input: *x as f32 / 100.0, output: *y as f32 / 100.0 }).collect();
    for k in 0..=20 {
        let g = k as f32 / 20.0;
        assert_eq!(c.ink().density(g), ink.density(g), "{g}");
    }
    // The line the graph draws is that density, sampled.
    for [gray, drawn] in super::plotted(&c) {
        assert_eq!(drawn, f64::from(ink.density((gray / 100.0) as f32)) * 100.0, "{gray}");
    }
    // One point is no curve for the command, so none is drawn either: the straight one is.
    let lone = Curve { points: vec![[0.0, 20.0]] };
    assert_eq!(lone.ink().density(0.5), 0.5);
    assert_eq!(super::nearest_column(75.0), 8, "75 % gray is nearest the 70 column");
    assert_eq!(super::nearest_column(97.0), 11);
}

#[test]
fn ok_sets_that_inks_curve_cancel_changes_nothing_and_only_duotone_options_ok_changes_the_document() {
    let (mut h, id) = harness();
    let before = options(&h, id);
    let gradient = super::super::duotone_dialog::gradient(&before, 9);
    open_curve(&mut h, 1);
    set(&mut h, "50", json!(80.0));
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, curve_id()).unwrap();
    h.run_steps(3);
    assert_eq!(options(&h, id).get("ink1Curve"), before.get("ink1Curve"), "Cancel changes nothing");

    open_curve(&mut h, 1);
    set(&mut h, "50", json!(80.0));
    confirm_curve(&mut h);
    let after = options(&h, id);
    assert_eq!(super::super::duotone_dialog::row(&after, 1).curve, vec![[0.0, 0.0], [50.0, 80.0], [100.0, 100.0]]);
    assert_eq!(super::super::duotone_dialog::row(&after, 2), super::super::duotone_dialog::row(&before, 2), "the other ink stays");
    assert_ne!(super::super::duotone_dialog::gradient(&after, 9), gradient, "the gradient bar follows");
    assert_eq!(h.state().session.active().unwrap().doc.mode, ColorMode::Grayscale, "the document waits for Duotone Options' OK");

    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let ink = h.state().session.active().unwrap().doc.duotone.clone().unwrap().inks.remove(0);
    assert_eq!(ink.curve.len(), 3);
    assert_eq!(ink.density(0.5), 0.8);
}

/// The points of a document's ink in percent, to one decimal (PSD keeps tenths of a percent).
fn percent_points(doc: &Document) -> Vec<Vec<[f64; 2]>> {
    let round = |v: f32| (f64::from(v) * 1000.0).round() / 10.0;
    doc.duotone.as_ref().unwrap().inks.iter().map(|ink| ink.curve.iter().map(|p| [round(p.input), round(p.output)]).collect()).collect()
}

#[test]
fn a_curve_set_here_gives_the_document_the_same_points_give_through_inks_and_survives_a_psd() {
    let (mut h, id) = harness();
    open_curve(&mut h, 2);
    for (gray, ink) in [("20", 12.3), ("70", 45.3), ("95", 99.9)] {
        set(&mut h, gray, json!(ink));
    }
    confirm_curve(&mut h);
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let dialog_doc = h.state().session.active().unwrap().doc.clone();

    let mut direct = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    direct.run("file.new", json!({"width": 16, "height": 16, "mode": "gray"})).unwrap();
    let points = json!([[0, 0], [20, 12.3], [70, 45.3], [95, 99.9], [100, 100]]);
    direct
        .run(CMD, json!({"type": "duotone", "inks": [{"name": "Black", "color": "#000000"}, {"name": "Warm Brown", "color": "#9e612e", "curve": points}]}))
        .unwrap();
    let direct_doc = direct.session.active().unwrap().doc.clone();
    assert_eq!(dialog_doc.duotone.as_ref().unwrap().inks[1].curve, direct_doc.duotone.as_ref().unwrap().inks[1].curve);

    let bytes = photocraft_io::export(&dialog_doc, "psd", &Default::default()).unwrap().bytes;
    let reopened = photocraft_io::import("curve.psd", &bytes).unwrap().document;
    assert_eq!(percent_points(&reopened), percent_points(&dialog_doc));
}

#[test]
fn every_point_is_set_by_keyboard_and_named_by_its_gray() {
    let (mut h, _) = harness();
    open_curve(&mut h, 1);
    for gray in GRAYS {
        assert!(h.query_by_label(&format!("{gray}: Ink at {gray}% gray")).is_some(), "{gray}");
    }
    let graph = h.get_by_label_contains("Duotone curve graph");
    assert!(graph.accesskit_node().description().unwrap_or_default().contains("100% gray: 100% ink"), "the points are the description");
    assert_eq!(graph.accesskit_node().label().as_deref(), Some("Duotone curve graph"), "and the name is short");
    // From the 0 field, Tab walks the fields; typing sets the point.
    for _ in 0..3 {
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
    }
    assert!(h.get_by_label("20: Ink at 20% gray").is_focused());
    h.event(egui::Event::Text("33.3".into()));
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert!(curve_open(&h));
    assert_eq!(field(&h, "20"), json!(33.3));
}

#[test]
fn a_stored_point_opens_in_its_field_and_editing_it_replaces_it() {
    let (mut h, id) = harness();
    // 0.7 as stored (f32) is 69.99999… as f64: it is the 70 point, not one beside it.
    let mut ink = DuotoneInk::new("Brown", [0.6, 0.4, 0.2]);
    ink.curve = vec![
        photocraft_doc::adjust::CurvePoint { input: 0.0, output: 0.0 },
        photocraft_doc::adjust::CurvePoint { input: 0.7, output: 0.4 },
        photocraft_doc::adjust::CurvePoint { input: 1.0, output: 1.0 },
    ];
    let row = super::super::duotone_dialog::InkRow::of(&ink);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "ink2Curve", json!(row.curve)).unwrap();
    h.run_steps(3);
    open_curve(&mut h, 2);
    assert_eq!(field(&h, "70"), json!(40.0));
    set(&mut h, "70", json!(55.0));
    assert_eq!(curve(&h).points, vec![[0.0, 0.0], [70.0, 55.0], [100.0, 100.0]], "the point is replaced, not doubled");
}

#[test]
fn a_point_between_columns_opens_in_the_nearest_column() {
    let d = DuotoneCurveDialog::new(curve_id(), 1, vec![[0.0, 0.0], [23.0, 60.0], [100.0, 100.0]]);
    assert_eq!(d.curve().at(20.0), Some(60.0), "23 % is nearest the 20 column, which has a field");
    assert_eq!(d.curve().at(23.0), None);
}

#[test]
fn a_click_on_the_gray_bar_adds_no_point() {
    let (mut h, _) = harness();
    open_curve(&mut h, 1);
    let rect = graph_rect(&h);
    let before = curve(&h);
    let under = egui::pos2(rect.center().x, rect.bottom() + 8.0);
    h.event(egui::Event::PointerMoved(under));
    h.run_steps(1);
    press(&mut h, under, true);
    press(&mut h, under, false);
    assert_eq!(curve(&h), before);
}

/// OK without an edit hands back the row's own points, also those between columns and two in one column.
#[test]
fn ok_without_an_edit_keeps_points_between_columns() {
    let (mut h, id) = harness();
    let ctx = h.ctx.clone();
    let curve = json!([[0.0, 0.0], [17.0, 40.0], [23.0, 60.0], [100.0, 100.0]]);
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "ink1Curve", curve.clone()).unwrap();
    h.run_steps(3);
    open_curve(&mut h, 1);
    // The row changes under the open dialog, so what it holds after OK is what OK wrote.
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "ink1Curve", json!([[0.0, 0.0], [100.0, 0.0]])).unwrap();
    confirm_curve(&mut h);
    assert_eq!(serde_json::to_value(options(&h, id).get("ink1Curve")).unwrap(), curve, "the points are as the row had them");
}

/// A Duotone Curve dialog for a row the type drops closes with it, instead of an OK that sets nothing.
#[test]
fn the_curve_dialog_closes_when_the_type_drops_its_row() {
    let (mut h, id) = harness();
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "type", json!("tritone")).unwrap();
    h.run_steps(3);
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "ink3Color", json!("#336699")).unwrap();
    open_curve(&mut h, 2);
    assert!(curve_open(&h));
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "type", json!("duotone")).unwrap();
    h.run_steps(3);
    assert!(curve_open(&h), "ink 2 is still a row of the type");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "type", json!("monotone")).unwrap();
    h.run_steps(3);
    assert!(!curve_open(&h), "the row is gone");
}
