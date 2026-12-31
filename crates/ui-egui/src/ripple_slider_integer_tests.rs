use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, ParamKind};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, accesskit::Role};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

use crate::dialogs::filter_dialog::{command_params, params};

#[test]
fn ripple_keeps_its_linear_track_and_applies_the_displayed_amount() {
    let command = "filter.distort.ripple";
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let rows = params(&mut app, command, photocraft_engine::commands::find(command).unwrap().params);
    let row = rows.iter().find(|p| p.key == "amount").unwrap();
    let ParamKind::Range { min, max, scale, .. } = &row.kind else { panic!("missing slider") };
    assert!(scale.value_at(&(*min..=*max), 0.5).abs() < 1e-6);

    let fields = DialogFields::from_pairs([("amount", FieldValue::Number(-173.64))]);
    assert_eq!(command_params(command, &fields)["amount"], json!(-174.0));
}

#[test]
fn ripple_shows_a_whole_saved_amount_and_rounds_typed_halves_away_from_zero() {
    check_amount("filter.distort.ripple");
}

pub(crate) fn check_amount(command: &str) {
    check_whole_slider(command, "amount", "Amount", &[("-12.5", -13.0), ("12.5", 13.0), ("12.4", 12.0), ("25", 25.0)]);
}

/// Opens the dialog on a remembered fraction, drags the slider through several positions and presses an arrow key on
/// it, then types each of `typed` and presses Tab: the field, OK's parameter and the preview hold the whole number.
pub(crate) fn check_whole_slider(command: &str, key: &str, label: &str, typed: &[(&str, f64)]) {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 800.0))
        .build_ui_state(|ui, app: &mut Box<crate::PhotocraftApp>| crate::dialogs::run(app, ui), app);
    crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let memory = SaveKey::named(crate::dialogs::params::memory_scope(command));
    let saved = DialogFields::from_pairs([(key, FieldValue::Number(43.77))]);
    set_saved_value(&h.ctx, &memory, Some(saved));
    let id = crate::filter_dialog::open(h.state_mut(), command).unwrap();
    h.run_steps(4);

    // The number the field shows, the one it stores and the one OK sends.
    let read = |h: &Harness<'_, Box<crate::PhotocraftApp>>| {
        let shown = h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().value().unwrap();
        let shown: f64 = shown.trim_end_matches('%').trim_end_matches("px").trim().replace('−', "-").parse().unwrap();
        let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
        (shown, dialog.fields().number(key).unwrap(), command_params(command, dialog.fields())[key].as_f64().unwrap())
    };
    assert_eq!(read(&h), (44.0, 44.0, 44.0), "{command}: remembered");

    // A drag: press on the slider, then move the pointer through several positions, one frame each. The value follows
    // every move and is whole each time; after the release it stays where the last move put it.
    let track = h.get_by_role_and_label(Role::Slider, label).rect();
    let at = |share: f32| Pos2::new(egui::lerp(track.left()..=track.right(), share), track.center().y);
    h.event(Event::PointerMoved(at(0.2)));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: at(0.2), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    let mut before = read(&h).1;
    for (i, share) in [0.283, 0.337, 0.411, 0.5, 0.617, 0.731].into_iter().enumerate() {
        h.event(Event::PointerMoved(at(share)));
        h.run_steps(2);
        let (shown, stored, sent) = read(&h);
        // The press already moved the thumb to the left of the first position; every later move goes further right.
        let followed = if i == 0 { stored != before } else { stored > before };
        assert!(followed, "{command}: the drag followed the pointer to {share}: {before} -> {stored}");
        assert_eq!(stored.fract(), 0.0, "{command}: the slider stops on whole numbers, not {stored}");
        assert_eq!((shown, sent), (stored, stored), "{command}: at {share}");
        before = stored;
    }
    h.event(Event::PointerButton { pos: at(0.731), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(read(&h), (before, before, before), "{command}: after the release");

    let before = read(&h).1;
    h.get_by_role_and_label(Role::Slider, label).focus();
    h.run_steps(1);
    h.key_press(Key::ArrowRight);
    h.run_steps(4);
    let (shown, stored, sent) = read(&h);
    assert!(stored > before, "{command}: the arrow key moved the slider");
    assert_eq!(stored.fract(), 0.0, "{command}: the arrow key lands on a whole number, not {stored}");
    assert_eq!((shown, sent), (stored, stored), "{command}: after the arrow key");

    let previewed = |h: &mut Harness<'_, Box<crate::PhotocraftApp>>| {
        let ctx = h.ctx.clone();
        crate::canvas::ensure_filter_preview(h.state_mut(), 0, &ctx).expect("a preview");
        h.state().filter_preview.as_ref().unwrap().key.params[key].as_f64()
    };
    for &(text, expected) in typed {
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(1);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(text.into()));
        h.run_steps(4);
        h.key_press(Key::Tab);
        h.run_steps(4);
        assert_eq!(read(&h), (expected, expected, expected), "{command}: {text} committed");
        assert_eq!(previewed(&mut h), Some(expected), "{command}: the preview after {text}");
    }
}
