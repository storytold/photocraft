//! #27890: Filter > Other > Custom opens with the matrix of the last OK, together with its Scale and Offset.

use egui_kittest::Harness;
use photocraft_engine::Session;

use super::*;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn launch() -> AppHarness {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn sent(h: &AppHarness, id: DialogId) -> Value {
    command_params(CUSTOM_FILTER, h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields())
}

fn open_custom(h: &mut AppHarness) -> (DialogId, Value) {
    let id = super::open(h.state_mut(), CUSTOM_FILTER).unwrap();
    h.run_steps(4);
    let values = sent(h, id);
    (id, values)
}

fn edit(h: &mut AppHarness, id: DialogId) {
    let ctx = h.ctx.clone();
    for (key, value) in [(CUSTOM_KERNEL, matrix()), ("scale", json!(7)), ("offset", json!(3))] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    }
    h.run_steps(3);
}

fn cancel(h: &mut AppHarness, id: DialogId) {
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
}

fn matrix() -> Value {
    let mut cells = [0; 25];
    cells[0] = 999;
    cells[12] = 1;
    json!(cells)
}

#[test]
fn ok_keeps_the_matrix_for_the_next_opening_and_cancel_does_not() {
    let mut h = launch();
    let (id, fresh) = open_custom(&mut h);
    edit(&mut h, id);
    cancel(&mut h, id);
    let (id, after_cancel) = open_custom(&mut h);
    assert_eq!(after_cancel[CUSTOM_KERNEL], fresh[CUSTOM_KERNEL]);

    edit(&mut h, id);
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    h.state_mut().run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let (_, next) = open_custom(&mut h);
    assert_eq!(next[CUSTOM_KERNEL], matrix());
    assert_eq!((next["scale"].as_f64(), next["offset"].as_f64()), (Some(7.0), Some(3.0)));
}

#[test]
fn a_saved_matrix_of_the_wrong_size_is_ignored_and_a_smart_filter_keeps_its_own() {
    use craft::ui::runtime::memory::set_saved_value;
    let mut h = launch();
    let (id, fresh) = open_custom(&mut h);
    cancel(&mut h, id);

    let ctx = h.ctx.clone();
    let key = SaveKey::named(crate::dialogs::params::memory_scope(CUSTOM_FILTER));
    let mut saved = DialogFields::new();
    saved.set(CUSTOM_KERNEL, FieldValue::Grid(vec![5; 9]));
    set_saved_value::<Option<DialogFields>>(&ctx, &key, Some(saved.clone()));
    let (id, values) = open_custom(&mut h);
    assert_eq!(values[CUSTOM_KERNEL], fresh[CUSTOM_KERNEL]);
    cancel(&mut h, id);

    saved.set(CUSTOM_KERNEL, FieldValue::Grid(vec![5; 25]));
    set_saved_value::<Option<DialogFields>>(&ctx, &key, Some(saved));
    let mut recorded = Map::new();
    recorded.insert(CUSTOM_KERNEL.into(), matrix());
    let id = open_smart_edit(h.state_mut(), CUSTOM_FILTER, &recorded, Value::Null).unwrap();
    h.run_steps(4);
    assert_eq!(sent(&h, id)[CUSTOM_KERNEL], matrix());
}

#[test]
fn a_recorded_step_opens_on_the_defaults_for_what_it_leaves_out() {
    let mut h = launch();
    let (id, fresh) = open_custom(&mut h);
    edit(&mut h, id);
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);

    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), CUSTOM_FILTER, &json!({})).unwrap();
    h.run_steps(4);
    let opened = sent(&h, id);
    for key in [CUSTOM_KERNEL, "scale", "offset"] {
        assert_eq!(opened[key], fresh[key], "{key}");
    }
    cancel(&mut h, id);

    let step = json!({"kernel": vec![2.0; 25]});
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), CUSTOM_FILTER, &step).unwrap();
    h.run_steps(4);
    assert_eq!(sent(&h, id)[CUSTOM_KERNEL], json!(vec![2; 25]));
    cancel(&mut h, id);

    // A fraction, and a whole number too large for a cell.
    for unfit in [0.5, 1e20] {
        let step = json!({"kernel": vec![unfit; 25]});
        let id = crate::panels::actions::open_recorded_editor(h.state_mut(), CUSTOM_FILTER, &step).unwrap();
        h.run_steps(4);
        assert_eq!(sent(&h, id)[CUSTOM_KERNEL], fresh[CUSTOM_KERNEL], "{unfit}");
        cancel(&mut h, id);
    }
}
