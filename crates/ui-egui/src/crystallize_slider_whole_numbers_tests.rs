//! #27711: the Crystallize dialog's cell size is a whole number, as in the reference application. Its slider used to
//! keep the fraction under the pointer, so the field read 48 while OK ran the filter with 47.55.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::filter_dialog::command_params;
use crate::new_layer_ui::testing::{fields, top};

type H = Harness<'static, Box<PhotocraftApp>>;

const CRYSTALLIZE: &str = "filter.pixelate.crystallize";

/// The whole app on a painted 64x48 document with the Crystallize dialog open. `prepare` runs before it opens.
fn dialog(prepare: impl FnOnce(&mut PhotocraftApp) + 'static) -> (H, DialogId) {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
        prepare(&mut app);
        app
    });
    h.run_steps(3);
    let id = open(&mut h);
    (h, id)
}

fn open(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, CRYSTALLIZE, json!({})).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    id
}

/// The dialog window's rectangle: the area that draws its OK button.
fn window(h: &H) -> Rect {
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    h.ctx.layer_id_at(ok.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).expect("the dialog's window")
}

/// The Cell Size field, the first number field of the dialog: its centre and the text it shows.
fn field(h: &H) -> (Pos2, String) {
    let window = window(h);
    let nodes = h.query_all_by_role(Role::SpinButton).filter(|n| window.contains(n.rect().center()));
    let node = nodes.min_by(|a, b| a.rect().center().y.total_cmp(&b.rect().center().y)).expect("the cell size field");
    (node.rect().center(), node.accesskit_node().value().unwrap_or_default())
}

/// The field's text without its unit.
fn shown(h: &H) -> String {
    field(h).1.trim_end_matches("px").trim().to_owned()
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// Types `text` over the field and leaves it with Tab.
fn type_size(h: &mut H, text: &str) {
    let at = field(h).0;
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    button(h, at, true);
    button(h, at, false);
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// Drags the slider from its left end to `share` of its track.
fn drag_slider(h: &mut H, share: f32) {
    let window = window(h);
    let sliders = h.query_all_by_role(Role::Slider).filter(|n| window.contains(n.rect().center()));
    let track = sliders.min_by(|a, b| a.rect().center().y.total_cmp(&b.rect().center().y)).expect("the cell size slider").rect();
    let at = |share: f32| Pos2::new(egui::lerp(track.left()..=track.right(), share), track.center().y);
    h.event(Event::PointerMoved(at(0.02)));
    h.run_steps(1);
    button(h, at(0.02), true);
    for part in [0.4, 1.0] {
        h.event(Event::PointerMoved(at(0.02 + (share - 0.02) * part)));
        h.run_steps(1);
    }
    button(h, at(share), false);
    h.run_steps(2);
}

/// The size the preview and OK run the filter with.
fn sent(h: &H, id: DialogId) -> f64 {
    command_params(CRYSTALLIZE, fields(h.state(), id)).get("cellSize").and_then(Value::as_f64).expect("the dialog sends a cell size")
}

#[test]
fn a_dragged_size_is_the_whole_number_the_field_shows() {
    let (mut h, id) = dialog(|_| {});
    for share in [0.05, 0.13, 0.37, 0.61, 0.9] {
        drag_slider(&mut h, share);
        let size = sent(&h, id);
        assert!(size > 3.0 && size < 300.0, "the drag moved the size: {size}");
        assert_eq!(size.fract(), 0.0, "dragged to {share}: OK would run with {size}");
        assert_eq!(shown(&h), size.to_string(), "dragged to {share}: the field shows what OK sends");
    }
}

#[test]
fn ok_and_the_next_opening_use_the_dragged_whole_size() {
    let (mut h, id) = dialog(|_| {});
    drag_slider(&mut h, 0.17);
    let size: f64 = shown(&h).parse().expect("a whole number");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    let ran = h.state().session.journal.iter().rfind(|(command, _)| command == CRYSTALLIZE).and_then(|(_, p)| p["cellSize"].as_f64());
    assert_eq!(ran, Some(size), "Last Filter repeats the size the field showed");
    let id = open(&mut h);
    assert_eq!((sent(&h, id), shown(&h)), (size, size.to_string()));
}

/// A size remembered with a fraction, from before the slider moved in whole numbers.
#[test]
fn a_remembered_fraction_runs_as_the_number_shown() {
    for (kept, whole) in [(47.55, 48.0), (250.5, 250.0), (7.2, 7.0)] {
        let (h, id) = dialog(move |app| {
            let key = SaveKey::named(crate::dialogs::params::memory_scope(CRYSTALLIZE));
            let values = DialogFields::from_pairs([("cellSize", FieldValue::Number(kept))]);
            set_saved_value::<Option<DialogFields>>(app.ctx(), &key, Some(values));
        });
        assert_eq!(shown(&h), whole.to_string(), "{kept} remembered");
        assert_eq!(sent(&h, id), whole, "{kept} remembered: OK runs with the number in the field");
    }
}

#[test]
fn typing_and_the_arrow_keys_set_whole_sizes_up_to_300() {
    let (mut h, id) = dialog(|_| {});
    type_size(&mut h, "12");
    assert_eq!(sent(&h, id), 12.0);
    let at = field(&h).0;
    button(&mut h, at, true);
    button(&mut h, at, false);
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(sent(&h, id), 13.0, "one press is one");
    type_size(&mut h, "300");
    assert_eq!(sent(&h, id), 300.0);
}
