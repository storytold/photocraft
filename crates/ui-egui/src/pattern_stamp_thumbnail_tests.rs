//! #23957: the Pattern Stamp's Pattern dropdown shows each pattern's thumbnail — on the closed
//! face (the picked pattern) and in the list's rows — so patterns can be picked by sight.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

fn bar() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 12, "height": 8})).unwrap();
    app.session.tools.foreground = [1.0, 0.0, 1.0, 1.0];
    app.run("edit.fill", json!({"contents": "foreground"})).unwrap();
    let made = app.run("edit.definePattern", json!({"name": "Magenta", "rect": [0, 0, 12, 8]})).unwrap()["pattern"].clone();
    app.run("pattern.presets.select", json!({"pattern": made})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::PatternStamp;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1800.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

#[test]
fn the_pattern_dropdown_face_shows_the_picked_patterns_thumbnail() {
    let mut h = bar();
    let face = h.query_all_by_label("Pattern").find(|n| n.accesskit_node().role() != Role::Label).expect("the Pattern dropdown on the stamp bar");
    let rect = face.rect();
    let img = h.render().expect("the harness renders");
    let reddish = |x: f32, y: f32| {
        let c = img.get_pixel(x.max(0.0) as u32, y.max(0.0) as u32).0;
        c[0] > 150 && c[1] < 110 && c[2] > 150
    };
    let y = rect.center().y;
    let found = (4..28).any(|dx| reddish(rect.min.x + dx as f32, y));
    assert!(found, "the picked pattern's magenta thumbnail is on the dropdown face: {rect:?}");
}

/// The options bar replays its last run while its version holds: a pattern tile that failed to read and reads
/// again must move the version so the bar draws the face again (#23957 review).
#[test]
fn the_options_bar_version_follows_a_scratch_read_error_transition() {
    let h = bar();
    let before = crate::panels::region_versions::options_bar(h.state());
    assert_eq!(crate::panels::region_versions::options_bar(h.state()), before, "nothing changed: the same version");
    crate::scratch_reads::tests::simulate_read_error_transition();
    assert_ne!(crate::panels::region_versions::options_bar(h.state()), before, "the bar redraws its pattern faces");
}
