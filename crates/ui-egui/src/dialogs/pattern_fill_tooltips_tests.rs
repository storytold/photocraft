//! #25820: the Pattern Fill dialog's Angle and Scale fields carry the reference application's tooltips, "Rotate the
//! pattern" and "Set the pattern scaling", shown on hover and given as each field's accessible description.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::cmds;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const CASES: [(&str, &str); 2] = [("Angle", "Rotate the pattern"), ("Scale", "Set the pattern scaling")];

/// A document with Layer › New Fill Layer › Pattern… open over it.
fn dialog() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, cmds::CREATE, json!({})).unwrap();
    let new_layer = crate::new_layer_ui::testing::top(&app);
    crate::dialogs::confirm(&mut app, &ctx, new_layer).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

/// The descriptions of the controls the field caption `label` names (not the caption itself), with or without a colon.
fn descriptions(h: &H, label: &str) -> Vec<Option<String>> {
    controls(h, label).map(|n| n.accesskit_node().description()).collect()
}

/// The controls the field caption `label` names; a field's group may carry the caption too.
fn controls<'a>(h: &'a H, label: &'a str) -> impl Iterator<Item = egui_kittest::Node<'a>> + 'a {
    h.query_all_by(move |n| n.role() != Role::Label && n.label().is_some_and(|l| l.trim_end_matches(':') == label))
}

/// Whether some text on screen shows `tip`.
fn shows(h: &H, tip: &str) -> bool {
    h.query_all_by_label_contains(tip).next().is_some()
}

#[test]
fn angle_and_scale_describe_themselves_with_the_reference_tooltips() {
    let h = dialog();
    for (label, tip) in CASES {
        let found = descriptions(&h, label);
        assert!(!found.is_empty(), "the dialog shows the {label} control");
        assert!(found.iter().any(|d| d.as_deref() == Some(tip)), "{label}: the accessible description is {tip:?}, got {found:?}");
    }
}

#[test]
fn hovering_angle_and_scale_shows_the_reference_tooltips() {
    for (label, tip) in CASES {
        let mut h = dialog();
        assert!(!shows(&h, tip), "{label}: no {tip:?} before the hover");
        // The control itself: the smallest node the caption names.
        let at = controls(&h, label)
            .map(|n| n.rect())
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .unwrap_or_else(|| panic!("the dialog shows the {label} control"))
            .center();
        h.hover_at(at);
        // Let the tooltip delay pass on the harness clock.
        h.run_steps(60);
        assert!(shows(&h, tip), "{label}: hovering shows {tip:?}");
    }
}
