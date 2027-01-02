//! #12565: Spot Healing presents a single Type choice with help, without adding document history.
use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::app::framework::BuildApp as _;
use crate::{PhotocraftApp, state::Tool};

fn bar() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::SpotHealing;
    let mut h = Harness::builder().with_size(vec2(1600.0, 300.0)).with_step_dt(1.0 / 60.0).build_app(
        |ui, app| {
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

const OPTIONS: [(&str, &str); 3] = [
    ("Content-Aware", "Repair using nearby image content"),
    ("Create Texture", "Build a texture for the repair"),
    ("Proximity Match", "Match pixels near the repair"),
];

#[test]
fn type_and_sampling_help_are_available_from_the_options_bar() {
    let mut h = bar();
    for (role, label, expected) in [
        (Role::Label, "Type", "Choose how to heal the brushed area"),
        (Role::RadioButton, OPTIONS[0].0, OPTIONS[0].1),
        (Role::RadioButton, OPTIONS[1].0, OPTIONS[1].1),
        (Role::RadioButton, OPTIONS[2].0, OPTIONS[2].1),
        (Role::CheckBox, "Sample All Layers", "Sample across visible layers"),
    ] {
        let control = h.get_by_role_and_label(role, label);
        if role != Role::Label {
            assert_eq!(control.accesskit_node().description().as_deref(), Some(expected), "{label} accessible help");
        }
        let pos = control.rect().center();
        h.hover_at(pos);
        h.run_steps(45);
        assert!(
            h.query_all_by_role(Role::Tooltip).any(|node| node.accesskit_node().label().as_deref() == Some(expected)),
            "{label} should show its help on hover",
        );
    }
}

#[test]
fn spot_healing_type_and_sampling_change_without_document_history() {
    let mut h = bar();
    let history = h.state().session.active().unwrap().history.past_len();
    let selected = |h: &Harness<'static, Box<PhotocraftApp>>| {
        OPTIONS.map(|(label, _)| h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True))
    };
    assert_eq!(selected(&h), [true, false, false]);
    assert!(!h.state().ui.tool_options.sample_all.spot_healing);
    for (i, kind) in [(1, "createTexture"), (2, "proximityMatch"), (0, "contentAware")] {
        h.get_by_role_and_label(Role::RadioButton, OPTIONS[i].0).click();
        h.run_steps(3);
        assert_eq!(selected(&h), std::array::from_fn(|j| i == j));
        assert_eq!(h.state().ui.tool_options.spot_type, kind);
    }
    h.get_by_role_and_label(Role::CheckBox, "Sample All Layers").click();
    h.run_steps(3);
    assert!(h.state().ui.tool_options.sample_all.spot_healing);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
}
