//! Preferences affect real key events and canvas interactions, with input time driven by the harness.

use super::*;

const ENABLED: &str = "tools.springLoadedToolShortcuts";
const TIMING: &str = "tools.springLoadedTimingMs";

fn set(h: &mut Harness<'static, Box<PhotocraftApp>>, path: &str, value: serde_json::Value) {
    h.state_mut().run("prefs.set", json!({"path": path, "value": value})).unwrap();
}

fn hold_eraser(h: &mut Harness<'static, Box<PhotocraftApp>>, duration: f64) {
    down(h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "the tool switches on key-down");
    wait(h, duration);
    up(h, Key::E);
}

#[test]
fn default_timing_distinguishes_a_short_tap_from_a_quarter_second_hold() {
    let mut h = harness(Tool::Brush);
    hold_eraser(&mut h, 0.10);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "a short tap stays on the new tool");
    h.state_mut().ui.tool = Tool::Brush;
    hold_eraser(&mut h, 0.215);
    assert_eq!(h.state().ui.tool, Tool::Brush, "a quarter-second hold restores the old tool at the default timing");
}

#[test]
fn a_custom_timing_delays_spring_back_but_canvas_use_still_restores() {
    let mut h = harness(Tool::Brush);
    set(&mut h, TIMING, json!(1500));
    hold_eraser(&mut h, 1.0);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    h.state_mut().ui.tool = Tool::Brush;
    hold_eraser(&mut h, 2.0);
    assert_eq!(h.state().ui.tool, Tool::Brush);

    down(&mut h, Key::E);
    click(&mut h, 200.0, 150.0, Modifiers::NONE);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Brush, "using the canvas makes even a short hold temporary");
}

#[test]
fn switching_off_spring_loaded_shortcuts_keeps_the_new_tool() {
    let mut h = harness(Tool::Brush);
    set(&mut h, ENABLED, json!(false));
    down(&mut h, Key::E);
    click(&mut h, 200.0, 150.0, Modifiers::NONE);
    wait(&mut h, 0.4);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "there is no spring-back even after canvas use");
    assert!(h.state().ui.spring.is_none());
}
