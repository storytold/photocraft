//! #26230: the Brush Preset picker opened from the options bar lays its content out at its default size (#25074), so
//! nothing runs past its right edge.

use crate::app::framework::BuildApp as _;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::Panel::top(egui::IdSalt::new("options")).show(ui, |ui| crate::panels::options_bar::options_bar(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(12);
    h
}

/// The node's on-screen rect; AccessKit clips it to the popover.
fn rect_of(node: &egui_kittest::Node<'_>) -> egui::Rect {
    let b = node.accesskit_node().bounding_box().expect("a shown node has bounds");
    egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32))
}

#[test]
fn the_chip_picker_fits_its_rows_inside_its_padding_at_the_default_size() {
    let mut h = harness();
    h.get_all_by_role(Role::ComboBox).next().unwrap().click();
    h.run_steps(12);
    let pop = rect_of(&h.get_all_by_role(Role::Dialog).next().expect("the picker popover"));
    let sliders: Vec<_> = h.get_all_by_role(Role::Slider).map(|n| (n.accesskit_node().label(), rect_of(&n))).collect();
    let left = sliders.iter().map(|(_, r)| r.min.x).fold(f32::INFINITY, f32::min) - pop.min.x;
    for name in ["Size", "Hardness"] {
        let (_, slider) = sliders.iter().find(|(label, _)| label.as_deref() == Some(name)).expect("the slider shows");
        let right = pop.max.x - slider.max.x;
        assert!(left > 0.0 && right >= left - 0.5, "{name} ends inside the padding as the tip starts inside it: {slider:?} in {pop:?}");
    }
    let gear = h.get_all_by_role(Role::Button).find(|n| n.accesskit_node().label().as_deref() == Some("Brush Preset Options"));
    let gear = rect_of(&gear.expect("the search row's gear shows"));
    assert!(pop.contains_rect(gear) && gear.width() > 1.0, "the gear is inside the popover: {gear:?} in {pop:?}");
}
