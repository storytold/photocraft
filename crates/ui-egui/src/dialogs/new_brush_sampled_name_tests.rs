//! #28227: the New Brush dialog suggests a sampled tip's own name and a number, without the size;
//! only a round tip's name carries the size.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::state::Tool;
use crate::{PhotocraftApp, dialogs::brush_preset_dialog};

/// The app's dialogs with the Brush tool, without the rest of the window.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.tool = Tool::Brush;
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1400.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

/// Set the brush, open the dialog and read the name it suggests.
fn suggestion(h: &mut Harness<'static, Box<PhotocraftApp>>, brush: serde_json::Value) -> String {
    h.state_mut().run("tools.setBrush", brush).unwrap();
    brush_preset_dialog::open(h.state_mut(), None);
    h.run_steps(6);
    h.get_by_role_and_label(Role::TextInput, "Name").accesskit_node().value().expect("a name is suggested").to_string()
}

fn close(h: &mut Harness<'static, Box<PhotocraftApp>>, button: &str) {
    h.get_by_role_and_label(Role::Button, button).click();
    h.run_steps(4);
}

#[test]
fn a_sampled_tip_suggests_the_same_name_at_every_size() {
    let mut h = harness();
    for size in [1, 40, 5000] {
        assert_eq!(suggestion(&mut h, json!({"preset": "Chalk", "size": size})), "Chalk 1", "at {size} px");
        close(&mut h, "Cancel");
    }
}

#[test]
fn a_round_tip_keeps_the_size_in_its_name() {
    let mut h = harness();
    let round = |hardness: f64, roundness: f64| json!({"reset": true, "size": 40, "brush": {"hardness": hardness, "roundness": roundness}});
    for (brush, name) in [
        (round(1.0, 1.0), "Hard Round 40 1"),
        (round(0.0, 1.0), "Soft Round 40 1"),
        (round(1.0, 0.5), "Hard Elliptical 40 1"),
        (round(0.0, 0.5), "Soft Elliptical 40 1"),
    ] {
        assert_eq!(suggestion(&mut h, brush), name);
        close(&mut h, "Cancel");
    }
}

#[test]
fn a_tip_name_that_ends_in_numbers_counts_on_after_each_save() {
    let mut h = harness();
    h.state_mut().run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    // The last one ends like a size and a number: a tip's own name is never cut.
    for tip in ["Chalk 2", "Charcoal 40 1"] {
        for n in 1..=3 {
            let name = suggestion(&mut h, json!({"brush": {"tipName": tip, "size": 40}}));
            assert_eq!(name, format!("{tip} {n}"));
            close(&mut h, "OK");
            assert_eq!(h.state().session.tools.current_preset.as_deref(), Some(name.as_str()), "OK saved the suggestion");
        }
    }
}

#[test]
fn a_tip_without_a_name_keeps_it_after_the_preset_it_came_with_is_deleted() {
    let tip = photocraft_paint::GrayTile::from_fn(8, 8, |x, _| if x < 4 { 1.0 } else { 0.0 });
    // The second name ends like the brush's size, which only the old scheme appended.
    for original in ["Dune Grass", "Charcoal 40"] {
        let mut h = harness();
        std::sync::Arc::make_mut(&mut *h.state_mut().session.tools.presets).push(photocraft_paint::BrushPreset {
            name: original.into(),
            brush: photocraft_paint::BrushSettings { tip: photocraft_paint::TipShape::Sampled(tip.clone()).into(), size: 40.0, ..Default::default() },
            builtin: false,
            group: String::new(),
            folder: Vec::new(),
            captures: Default::default(),
        });
        assert_eq!(suggestion(&mut h, json!({"preset": original})), format!("{original} 1"));
        close(&mut h, "OK");
        h.state_mut().run("brush.presets.delete", json!({"name": original})).unwrap();
        assert_eq!(suggestion(&mut h, json!({"preset": format!("{original} 1")})), format!("{original} 2"));
    }
}

#[test]
fn an_update_right_after_the_save_keeps_the_tip_name() {
    let tip = photocraft_paint::GrayTile::from_fn(8, 8, |x, _| if x < 4 { 1.0 } else { 0.0 });
    let mut h = harness();
    std::sync::Arc::make_mut(&mut *h.state_mut().session.tools.presets).push(photocraft_paint::BrushPreset {
        name: "Dune Grass".into(),
        brush: photocraft_paint::BrushSettings { tip: photocraft_paint::TipShape::Sampled(tip).into(), size: 40.0, ..Default::default() },
        builtin: false,
        group: String::new(),
        folder: Vec::new(),
        captures: Default::default(),
    });
    assert_eq!(suggestion(&mut h, json!({"preset": "Dune Grass"})), "Dune Grass 1");
    close(&mut h, "OK");
    // The Brush Settings panel's Update sends the whole brush it shows.
    let shown = serde_json::to_value(&*h.state().session.tools.brush).unwrap();
    h.state_mut().run("brush.presets.update", json!({"brush": shown})).unwrap();
    h.state_mut().run("brush.presets.delete", json!({"name": "Dune Grass"})).unwrap();
    assert_eq!(suggestion(&mut h, json!({"preset": "Dune Grass 1"})), "Dune Grass 2");
}
