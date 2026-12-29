//! #30277: a recorded Flame step with values the old, wider ranges allowed opens its dialog on the closest value each
//! narrowed row holds, which is what the step runs with its dialog off; a negative Angle keeps its direction.

use super::*;

use craft::automation::actions::ActionStep;

const FLAME: &str = "filter.render.flame";

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 96, "height": 96})).unwrap();
    app
}

/// One `logic` pass of the app: the dialog host's answers reach the code that finishes their dialogs.
fn settle(app: &mut PhotocraftApp, ctx: &egui::Context) {
    use eframe::App as _;
    let mut frame = eframe::Frame::_new_kittest();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    let input = egui::RawInput { screen_rect: Some(screen), focused: true, ..Default::default() };
    let _ = ctx.run_logic(&input, |ctx| app.logic(ctx, &mut frame));
}

/// The active layer's pixels.
fn pixels(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 96, 96))
}

/// Plays the one-step action `step` with its dialog on, checks that the dialog shows `shown` for the narrowed rows,
/// presses OK on it untouched, and returns the drawn pixels.
fn play_with_dialog(step: Value, shown: [(&str, f64); 5]) -> Vec<f32> {
    let mut app = new_app();
    let mut action = Action::new("Flame", vec![ActionStep::new(FLAME, step)]);
    action.dialogs.insert(0);
    app.session.actions_mut().list.push(action).unwrap();
    let paused = play(&mut app, &json!({"action": "Flame"})).unwrap();
    let value = paused["paused"]["dialog"].as_u64().expect("the step waits at its dialog");
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value() == value).unwrap();
    crate::dialogs::testing::show(&mut app);
    let fields = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).unwrap();
    for (key, want) in shown {
        assert_eq!(fields.get(key).and_then(Value::as_f64), Some(want), "{key} in the dialog: {fields}");
    }
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    settle(&mut app, &ctx);
    assert!(app.paused_playbacks.paused.is_empty(), "the playback finished");
    pixels(&app)
}

#[test]
fn a_recorded_flame_step_with_old_values_opens_its_dialog_on_the_closest_values() {
    let old = json!({"flameType": "multipleFlamesOneDirection", "length": 10, "width": 2, "angle": -90, "interval": 1000, "flameLines": 50});
    let closest = json!({"flameType": "multipleFlamesOneDirection", "length": 20, "width": 5, "angle": 270, "interval": 200, "flameLines": 30});
    let shown = [("length", 20.0), ("width", 5.0), ("angle", 270.0), ("interval", 200.0), ("flameLines", 30.0)];
    let drawn = play_with_dialog(old, shown);
    assert!(drawn == play_with_dialog(closest, shown), "OK on the untouched dialog draws what the closest values draw");
    // Above the ranges too, and an Angle past a full turn points the way its remainder does.
    let high = json!({"flameType": "multipleFlamesOneDirection", "length": 5000, "width": 3000, "angle": 450, "interval": 5, "flameLines": 1});
    play_with_dialog(high, [("length", 1000.0), ("width", 1000.0), ("angle", 90.0), ("interval", 10.0), ("flameLines", 2.0)]);
}
