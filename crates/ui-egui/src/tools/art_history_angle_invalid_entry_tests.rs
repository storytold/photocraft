//! #18224: the Art History Brush's Angle accepts a draft and reports invalid commits in RGB/8.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::{Value, json};

use crate::control::{ControlRequest, Reply, handle};
use crate::{PhotocraftApp, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

const INVALID: &str = "Invalid numeric entry. An integer between -180 ° and 180 ° is required. Restored last valid value.";
const RANGE: &str = "An integer between -180 ° and 180 ° is required. Closest value inserted.";

fn bar(angle: f32) -> H {
    bar_in_mode(angle, "rgb")
}

fn bar_in_mode(angle: f32, mode: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80, "mode": mode, "depth": 8})).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let _ = craft::ui::shell::AppShell::embedded(craft::ui::runtime::env::WindowKey::new("options"))
                .options_bar(true, |app| Some(crate::panels::region_versions::options_bar(app)), |ui, _, app| crate::panels::options_bar(app, ui))
                .options_bar_layout(|app| Some(crate::panels::region_versions::options_bar_layout(app)))
                .show(ui, app);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.state_mut().ui.tool = Tool::ArtHistoryBrush;
    h.run_steps(4);
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": angle}})).unwrap();
    h.run_steps(2);
    h
}

fn angle(h: &H) -> Node<'_> {
    h.query_all_by_role(Role::SpinButton)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == "Angle"))
        .expect("the Art History Brush Angle field")
}

fn draft(h: &mut H, text: &str) {
    angle(h).click();
    h.run_steps(1);
    replace_draft(h, text);
    h.run_steps(2);
}

fn replace_draft(h: &mut H, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    if text.is_empty() {
        h.key_press(Key::Backspace);
    } else {
        let decimal = craft::i18n::Region::system().decimal.filter(|mark| *mark == ',').unwrap_or('.');
        h.event(egui::Event::Text(text.replace('.', &decimal.to_string())));
    }
}

fn edit_key(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn call(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.state().ctx().clone();
    let (request, _reply) = ControlRequest::new(method, params);
    match handle(h.state_mut(), &ctx, &request) {
        Reply::Done(value) => value,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

fn assert_alert(h: &mut H, expected: &str) -> Value {
    let inspection = call(h, "ui.inspect", json!({}));
    let dialogs = inspection["result"]["dialogs"].as_array().expect("the inspected dialogs");
    assert_eq!(dialogs.len(), 1, "{inspection}");
    assert_eq!(dialogs[0]["fields"]["message"], expected);
    dialogs[0]["id"].clone()
}

fn assert_no_alert(h: &H) {
    assert!(h.state().framework.dialogs.open_dialogs().is_empty());
}

#[test]
fn grayscale_angle_keeps_the_generic_whole_number_field() {
    let mut h = bar_in_mode(45.0, "grayscale");
    assert_eq!(h.state().session.active().unwrap().doc.mode, photocraft_doc::ColorMode::Grayscale);

    draft(&mut h, "12.5");
    edit_key(&mut h, Key::Enter);
    assert_no_alert(&h);
    assert_eq!(h.state().session.tools.brush.angle, 13.0);

    draft(&mut h, "abc");
    edit_key(&mut h, Key::Enter);
    assert_no_alert(&h);
    assert_eq!(h.state().session.tools.brush.angle, 13.0);
}

#[test]
fn text_and_in_range_fractions_alert_once_and_keep_the_live_angle() {
    let mut h = bar(12.0);
    for (text, kept) in [("abc", 12.0), ("45.5", 45.0)] {
        draft(&mut h, text);
        assert_eq!(h.state().session.tools.brush.angle, kept, "{text}: while editing");
        assert_no_alert(&h);
        edit_key(&mut h, Key::Enter);
        assert_alert(&mut h, INVALID);
        edit_key(&mut h, Key::Enter);
        assert_no_alert(&h);
        assert_eq!(h.state().session.tools.brush.angle, kept, "{text}: after confirming");
    }
}

#[test]
fn blank_and_out_of_bounds_commits_keep_the_range_alert() {
    let mut h = bar(12.0);
    for (text, kept) in [("", 12.0), ("400", 180.0)] {
        draft(&mut h, text);
        edit_key(&mut h, Key::Enter);
        let id = assert_alert(&mut h, RANGE);
        assert_eq!(call(&mut h, "ui.dialog.confirm", json!({"dialog": id}))["ok"], true);
        h.run_steps(3);
        assert_no_alert(&h);
        assert_eq!(h.state().session.tools.brush.angle, kept, "{text}");
    }
}

#[test]
fn rejected_tab_keeps_the_last_live_angle_with_or_without_an_intermediate_frame() {
    let mut h = bar(45.0);
    for same_frame in [false, true] {
        h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 45.0}})).unwrap();
        h.run_steps(2);
        draft(&mut h, "12");
        assert_eq!(h.state().session.tools.brush.angle, 12.0);
        replace_draft(&mut h, "abc");
        if !same_frame {
            h.run_steps(2);
            assert_no_alert(&h);
        }
        // In the same-frame case, the replacement and Tab are queued before the harness runs a frame.
        edit_key(&mut h, Key::Tab);
        assert_alert(&mut h, INVALID);
        assert_eq!(h.state().session.tools.brush.angle, 12.0, "same_frame={same_frame}");
        edit_key(&mut h, Key::Enter);
        assert_no_alert(&h);
        assert_eq!(angle(&h).accesskit_node().numeric_value(), Some(12.0), "same_frame={same_frame}");
    }
}

#[test]
fn tab_click_and_escape_have_the_same_commit_or_cancel_behavior() {
    let mut h = bar(45.0);
    draft(&mut h, ".");
    edit_key(&mut h, Key::Tab);
    assert_alert(&mut h, INVALID);
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert_no_alert(&h);

    draft(&mut h, "12.5");
    h.get_by_role_and_label(Role::Button, "Always use pressure for size").click();
    h.run_steps(4);
    assert_alert(&mut h, INVALID);
    edit_key(&mut h, Key::Enter);
    assert_eq!(h.state().session.tools.brush.angle, 12.0);

    draft(&mut h, "31.5");
    assert_eq!(h.state().session.tools.brush.angle, 31.0);
    edit_key(&mut h, Key::Escape);
    assert_no_alert(&h);
    assert_eq!(h.state().session.tools.brush.angle, 12.0);

    draft(&mut h, "80");
    assert_eq!(h.state().session.tools.brush.angle, 80.0);
    replace_draft(&mut h, "abc");
    h.run_steps(2);
    assert_eq!(h.state().session.tools.brush.angle, 80.0);
    edit_key(&mut h, Key::Escape);
    assert_no_alert(&h);
    assert_eq!(h.state().session.tools.brush.angle, 12.0);

    draft(&mut h, "36");
    edit_key(&mut h, Key::Enter);
    assert_no_alert(&h);
    assert_eq!(h.state().session.tools.brush.angle, 36.0);
}
