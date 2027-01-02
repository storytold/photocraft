//! #32357: Unsharp Mask's Amount and Threshold are whole numbers, whichever way they are set,
//! while Radius keeps its fraction.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::filter_dialog::command_params;
use crate::new_layer_ui::testing::{fields, top};

type H = Harness<'static, Box<PhotocraftApp>>;

const UNSHARP_MASK: &str = "filter.sharpen.unsharpMask";

const NEW_UNSHARP_MASK_LAYER: &str = "layer.newFilterLayer.sharpen.unsharpMask";

fn dialog_for(command: &str, prepare: impl FnOnce(&mut PhotocraftApp) + 'static) -> (H, DialogId) {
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
    let id = open_command(&mut h, command);
    (h, id)
}

fn dialog(prepare: impl FnOnce(&mut PhotocraftApp) + 'static) -> (H, DialogId) {
    dialog_for(UNSHARP_MASK, prepare)
}

fn open_command(h: &mut H, command: &str) -> DialogId {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    id
}

fn open(h: &mut H) -> DialogId {
    open_command(h, UNSHARP_MASK)
}

fn window(h: &H) -> Rect {
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    h.ctx.layer_id_at(ok.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).expect("the dialog's window")
}

fn shown(h: &H, label: &str, suffix: &str) -> String {
    let window = window(h);
    let node = h
        .query_all_by_role(Role::SpinButton)
        .filter(|n| window.contains(n.rect().center()))
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("missing SpinButton {label}"));
    node.accesskit_node().value().unwrap_or_default().trim().trim_end_matches(suffix).trim().to_owned()
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn drag_slider(h: &mut H, index_from_top: usize, share: f32) {
    let window = window(h);
    let mut sliders: Vec<_> = h.query_all_by_role(Role::Slider).filter(|n| window.contains(n.rect().center())).map(|n| n.rect()).collect();
    sliders.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    let track = sliders[index_from_top];
    let at = |s: f32| Pos2::new(egui::lerp(track.left()..=track.right(), s), track.center().y);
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

fn sent_for(h: &H, id: DialogId, command: &str, key: &str) -> f64 {
    command_params(command, fields(h.state(), id)).get(key).and_then(Value::as_f64).unwrap_or_else(|| panic!("missing {key}"))
}

fn sent(h: &H, id: DialogId, key: &str) -> f64 {
    sent_for(h, id, UNSHARP_MASK, key)
}

#[test]
fn dragged_amount_and_threshold_hold_whole_numbers_and_reopen_matching() {
    let (mut h, id) = dialog(|_| {});
    drag_slider(&mut h, 0, 0.37);
    drag_slider(&mut h, 2, 0.41);
    let amount = sent(&h, id, "amount");
    let threshold = sent(&h, id, "threshold");
    assert!(amount > 1.0 && amount < 500.0, "amount moved: {amount}");
    assert!(threshold > 0.0 && threshold < 255.0, "threshold moved: {threshold}");
    assert_eq!(amount.fract(), 0.0, "dragged amount must be whole, got {amount}");
    assert_eq!(threshold.fract(), 0.0, "dragged threshold must be whole, got {threshold}");
    assert_eq!(shown(&h, "Amount", "%"), amount.to_string());
    assert_eq!(shown(&h, "Threshold", "levels"), threshold.to_string());

    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    let ran = h.state().session.journal.iter().rfind(|(cmd, _)| cmd == UNSHARP_MASK).map(|(_, p)| p.clone()).expect("applied unsharpMask");
    assert_eq!(ran["amount"].as_f64(), Some(amount));
    assert_eq!(ran["threshold"].as_f64(), Some(threshold));

    let id = open(&mut h);
    assert_eq!(sent(&h, id, "amount"), amount);
    assert_eq!(sent(&h, id, "threshold"), threshold);
    assert_eq!(shown(&h, "Amount", "%"), amount.to_string());
    assert_eq!(shown(&h, "Threshold", "levels"), threshold.to_string());
}

#[test]
fn remembered_fractions_apply_as_the_shown_whole_numbers() {
    for command in [UNSHARP_MASK, NEW_UNSHARP_MASK_LAYER] {
        let (h, id) = dialog_for(command, move |app| {
            let key = SaveKey::named(crate::dialogs::params::memory_scope(command));
            let values = DialogFields::from_pairs([("amount", FieldValue::Number(32.5)), ("threshold", FieldValue::Number(15.938))]);
            set_saved_value::<Option<DialogFields>>(app.ctx(), &key, Some(values));
        });
        assert_eq!(shown(&h, "Amount", "%"), "32");
        assert_eq!(shown(&h, "Threshold", "levels"), "16");
        assert_eq!(sent_for(&h, id, command, "amount"), 32.0);
        assert_eq!(sent_for(&h, id, command, "threshold"), 16.0);
    }
}

/// A step played with its dialog runs the number the step runs without it: halves go to the even neighbour.
#[test]
fn a_recorded_half_opens_as_the_even_number_the_step_runs() {
    for command in [UNSHARP_MASK, NEW_UNSHARP_MASK_LAYER] {
        let (mut h, first) = dialog_for(command, |_| {});
        let ctx = h.ctx.clone();
        crate::dialogs::cancel(h.state_mut(), &ctx, first).unwrap();
        h.run_steps(3);
        for (amount, threshold, whole_amount, whole_threshold) in [(32.5, 15.5, 32.0, 16.0), (33.5, 0.5, 34.0, 0.0), (1.5, 254.5, 2.0, 254.0)] {
            let step = json!({"amount": amount, "radius": 1.5, "threshold": threshold});
            let id = crate::panels::actions::open_recorded_editor(h.state_mut(), command, &step).unwrap();
            h.run_steps(4);
            assert_eq!(sent_for(&h, id, command, "amount"), whole_amount, "{command} amount {amount}");
            assert_eq!(sent_for(&h, id, command, "threshold"), whole_threshold, "{command} threshold {threshold}");
            assert_eq!(sent_for(&h, id, command, "radius"), 1.5);
            let ctx = h.ctx.clone();
            crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
            h.run_steps(3);
        }
    }
}

#[test]
fn scripted_unsharp_mask_rounds_amount_and_threshold_while_keeping_fractional_radius() {
    let run_edge = |color: &str, amount: f64, radius: f64, threshold: f64| -> Vec<f32> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 32})).unwrap();
        app.run("edit.fill", json!({"color": color})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.run(UNSHARP_MASK, json!({"amount": amount, "radius": radius, "threshold": threshold})).unwrap();
        let st = app.session.active().unwrap();
        st.doc.layers[0].surface().unwrap().read_region(st.doc.bounds())
    };

    assert_eq!(run_edge("#404040", 37.4, 2.0, 0.0), run_edge("#404040", 37.0, 2.0, 0.0));
    assert_eq!(run_edge("#404040", 37.4999999, 2.0, 0.0), run_edge("#404040", 37.0, 2.0, 0.0));
    assert_eq!(run_edge("#404040", 37.6, 2.0, 0.0), run_edge("#404040", 38.0, 2.0, 0.0));
    // #f6f6f6 vs white differs by ~3.6 levels across the blur edge, so threshold 3.0 sharpens while 4.0 leaves it unchanged.
    assert_eq!(run_edge("#f6f6f6", 200.0, 2.0, 3.4), run_edge("#f6f6f6", 200.0, 2.0, 3.0));
    assert_eq!(run_edge("#f6f6f6", 200.0, 2.0, 3.49999999), run_edge("#f6f6f6", 200.0, 2.0, 3.0));
    assert_ne!(run_edge("#f6f6f6", 200.0, 2.0, 3.4), run_edge("#f6f6f6", 200.0, 2.0, 4.0));

    let r1 = run_edge("#404040", 150.0, 1.95, 0.0);
    let r2 = run_edge("#404040", 150.0, 2.0, 0.0);
    let r3 = run_edge("#404040", 150.0, 2.04, 0.0);
    assert_ne!(r1, r2);
    assert_ne!(r2, r3);
}
