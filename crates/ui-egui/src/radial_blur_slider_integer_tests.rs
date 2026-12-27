//! #30142: Radial Blur's Amount is a whole number from the slider too. The slider used to keep the fraction under the
//! pointer, so the field read 28 while OK blurred with 28.443.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::filter_dialog::command_params;
use crate::filter_dialog::rows::RADIAL_BLUR;
use crate::new_layer_ui::testing::{fields, top};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app on a white document with a black corner and the Radial Blur dialog open, with `remembered` as the Amount it
/// was last left at.
fn dialog(remembered: Option<f64>) -> (H, DialogId) {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 12, "height": 9})).unwrap();
        app.run("edit.fill", json!({"contents": "black"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        if let Some(amount) = remembered {
            let key = SaveKey::named(crate::dialogs::params::memory_scope(RADIAL_BLUR));
            let values = DialogFields::from_pairs([("amount", FieldValue::Number(amount))]);
            set_saved_value::<Option<DialogFields>>(app.ctx(), &key, Some(values));
        }
        app
    });
    h.run_steps(3);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, RADIAL_BLUR, json!({})).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    (h, id)
}

/// The topmost control of `role` in the dialog's window: Amount is the first row.
fn control(h: &H, role: Role) -> (Rect, String) {
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let window = h.ctx.layer_id_at(ok.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).expect("the dialog's window");
    let nodes = h.query_all_by_role(role).filter(|n| window.contains(n.rect().center()));
    let node = nodes.min_by(|a, b| a.rect().center().y.total_cmp(&b.rect().center().y)).expect("the Amount row");
    (node.rect(), node.accesskit_node().value().unwrap_or_default())
}

/// The number in the Amount field, which reads "10 %".
fn shown(h: &H) -> f64 {
    control(h, Role::SpinButton).1.trim_end_matches(" %").parse().expect("a number")
}

/// The Amount the preview and OK run the filter with.
fn sent(h: &H, id: DialogId) -> f64 {
    command_params(RADIAL_BLUR, fields(h.state(), id))["amount"].as_f64().expect("the dialog sends an amount")
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// Presses the Amount slider at the first of `shares` of its track, drags it over the others and lets go.
fn slide(h: &mut H, shares: &[f32]) {
    let track = control(h, Role::Slider).0;
    let at = |share: f32| Pos2::new(egui::lerp(track.left()..=track.right(), share), track.center().y);
    h.event(Event::PointerMoved(at(shares[0])));
    h.run_steps(1);
    button(h, at(shares[0]), true);
    for share in &shares[1..] {
        h.event(Event::PointerMoved(at(*share)));
        h.run_steps(1);
    }
    button(h, at(shares[shares.len() - 1]), false);
    h.run_steps(2);
}

fn focus_field(h: &mut H) {
    let at = control(h, Role::SpinButton).0.center();
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    button(h, at, true);
    button(h, at, false);
    h.run_steps(2);
}

/// Types `text` over the Amount and leaves the field with Tab.
fn type_amount(h: &mut H, text: &str) {
    focus_field(h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

fn pixels(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

#[test]
fn a_clicked_or_dragged_amount_is_the_whole_number_the_field_shows() {
    let (mut h, id) = dialog(None);
    for shares in [&[0.2_f32][..], &[0.283], &[0.02, 0.377], &[0.9, 0.7, 0.615]] {
        slide(&mut h, shares);
        let amount = sent(&h, id);
        assert!(amount > 1.0 && amount < 100.0 && amount != 10.0, "{shares:?} moved the slider: {amount}");
        assert_eq!(amount.fract(), 0.0, "{shares:?}: OK would run with {amount}");
        assert_eq!(fields(h.state(), id).number("amount"), Some(amount), "{shares:?}: the slider stores that number itself");
        assert_eq!(shown(&h), amount, "{shares:?}: the field shows what OK sends");
    }
}

#[test]
fn ok_blurs_like_the_command_with_the_number_shown() {
    let (mut h, id) = dialog(None);
    slide(&mut h, &[0.283]);
    let amount = shown(&h);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    let blurred = pixels(h.state());
    let app = h.state_mut();
    app.run("edit.undo", json!({})).unwrap();
    let before = pixels(app);
    app.run(RADIAL_BLUR, json!({"amount": amount})).unwrap();
    assert!(blurred != before, "OK blurred the layer");
    assert!(blurred == pixels(app), "OK ran with the {amount} the field showed");
}

/// An Amount remembered with a fraction, from before the slider moved in whole numbers. Halves show as the number above.
#[test]
fn a_remembered_fraction_runs_as_the_number_shown() {
    for (remembered, whole) in [(28.443, 28.0), (28.6, 29.0), (44.5, 45.0), (45.5, 46.0)] {
        let (h, id) = dialog(Some(remembered));
        assert_eq!((shown(&h), sent(&h, id)), (whole, whole), "{remembered} remembered");
    }
}

/// A smart filter's Amount reaches the field as recorded, not rounded first as a remembered one is.
#[test]
fn a_smart_filters_fraction_runs_as_the_number_shown() {
    let (mut h, id) = dialog(None);
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    let recorded = json!({"amount": 44.5});
    let id = crate::filter_dialog::open_smart_edit(h.state_mut(), RADIAL_BLUR, recorded.as_object().unwrap(), serde_json::Value::Null).unwrap();
    h.run_steps(4);
    assert_eq!(sent(&h, id), shown(&h), "OK sends what the field shows");
}

#[test]
fn typing_and_the_arrow_keys_keep_whole_amounts_from_1_to_100() {
    let (mut h, id) = dialog(None);
    for (typed, whole) in [("4.4", 4.0), ("4.5", 5.0), ("1", 1.0), ("100", 100.0), ("12", 12.0)] {
        type_amount(&mut h, typed);
        assert_eq!((shown(&h), sent(&h, id)), (whole, whole), "{typed} typed");
    }
    focus_field(&mut h);
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(sent(&h, id), 13.0);
}
