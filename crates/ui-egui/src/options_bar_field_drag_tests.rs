//! #16814: over an options-bar number field the pointer is the text cursor and a drag on the field selects text; it
//! never changes the value. Only a drag on the field's label or icon scrubs.

use craft::draw::ui::crop::{CropLength, CropRatio};
use craft::ui::runtime::env::UnitKind;
use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of a new document with `tool`, after `prepare` set its options.
fn bar(tool: Tool, prepare: impl FnOnce(&mut PhotocraftApp)) -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    prepare(&mut app);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The values the bar's number fields show, left to right.
fn values(h: &Bar) -> Vec<Option<f64>> {
    let mut spins: Vec<_> = h.query_all_by_role(Role::SpinButton).collect();
    spins.sort_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x));
    spins.iter().map(|n| n.accesskit_node().numeric_value()).collect()
}

/// The centre of the field named `label`, with or without its caption's colon.
fn centre(h: &Bar, label: &str) -> Pos2 {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
        .rect()
        .center()
}

/// A primary-button drag from `from` by `by`, in a few moves.
fn drag(h: &mut Bar, from: Pos2, by: Vec2) {
    h.hover_at(from);
    h.run_steps(1);
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(button(from, true));
    h.run_steps(1);
    for step in 1..=4 {
        h.hover_at(from + by * (step as f32 / 4.0));
        h.run_steps(1);
    }
    h.event(button(from + by, false));
    h.run_steps(3);
}

/// Drags across the field at `at`; every field keeps its value.
fn assert_body_drag_keeps(h: &mut Bar, at: Pos2, what: &str) {
    let before = values(h);
    drag(h, at, vec2(40.0, 0.0));
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(values(h), before, "{what}: a drag on the field changes nothing");
}

#[test]
fn a_drag_on_an_options_bar_field_selects_and_keeps_the_value() {
    let cases: [(Tool, &[&str]); 4] = [
        (Tool::Brush, &["Opacity", "Flow", "Smoothing"]),
        (Tool::RectMarquee, &["Feather"]),
        (Tool::Rectangle, &["Stroke width", "Radius"]),
        (Tool::Type, &["Set font size"]),
    ];
    for (tool, labels) in cases {
        let mut h = bar(tool, |app| {
            app.ui.tool_options.stroke_width = 6.0;
            app.ui.tool_options.corner_radius = 10.0;
            app.ui.tool_options.set_feather(Tool::RectMarquee, 5.0);
        });
        for label in labels {
            let at = centre(&h, label);
            assert_body_drag_keeps(&mut h, at, &format!("{tool:?} {label}"));
        }
    }

    // Crop W, H and Resolution.
    let mut h = bar(Tool::Crop, |app| {
        let crop = &mut app.ui.tool_options.crop;
        crop.ratio = CropRatio::Size;
        crop.size.width = Some(CropLength::new(4.0, UnitKind::Inches));
        crop.size.height = Some(CropLength::new(3.0, UnitKind::Inches));
        crop.size.resolution = "72".into();
    });
    let mut spins: Vec<Pos2> = h.query_all_by_role(Role::SpinButton).map(|n| n.rect().center()).collect();
    spins.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(spins.len() >= 3, "W, H and Resolution: {spins:?}");
    for at in spins {
        assert_body_drag_keeps(&mut h, at, "Crop");
    }
}

#[test]
fn a_drag_on_the_feather_label_still_scrubs() {
    let mut h = bar(Tool::RectMarquee, |app| app.ui.tool_options.set_feather(Tool::RectMarquee, 5.0));
    let label = h
        .query_all(egui_kittest::kittest::by().include_labels())
        .find(|n| n.accesskit_node().role() == Role::Label && n.accesskit_node().label().is_some_and(|l| l.starts_with("Feather")))
        .map(|n| n.rect().center());
    let label = label.expect("the Feather label");
    drag(&mut h, label, vec2(20.0, 0.0));
    assert!(h.state().ui.tool_options.feather(Tool::RectMarquee) > 5.0, "a drag on the label scrubs: {}", h.state().ui.tool_options.feather(Tool::RectMarquee));
}
