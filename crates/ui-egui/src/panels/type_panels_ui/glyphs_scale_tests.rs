//! Scale down glyphs and Scale up glyphs in the Glyphs panel as PhotoCraft shows it (#30332).

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::app::framework::BuildApp;
use crate::panels::type_panels_ui::TypePanelsUi;

const DOWN: &str = "Scale down glyphs";
const UP: &str = "Scale up glyphs";

fn panel(saved: TypePanelsUi) -> Harness<'static, Box<PhotocraftApp>> {
    // Finish the font scan before the harness looks for the grid and its scale buttons.
    let _ = photocraft_text::shared();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.type_panels = saved;
    let mut h = Harness::builder()
        .with_size(egui::vec2(420.0, 600.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::region_versions::show_panel(app, ui, "glyphs"), app);
    h.run_steps(4);
    h
}

fn press(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

fn scale(h: &Harness<'static, Box<PhotocraftApp>>) -> f32 {
    h.state().ui.type_panels.glyph_settings.glyph_scale
}

fn enabled(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> bool {
    !h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn the_glyph_scale_leaves_the_cells_and_is_there_again_when_the_panel_reopens() {
    // In Unicode order, "a" is visible in a later row and moves if the cells or columns change.
    let cell = |h: &Harness<'static, Box<PhotocraftApp>>| h.get_by_label("a, U+0061").rect();
    let mut h = panel(TypePanelsUi { glyph_sort: GlyphSort::Unicode, ..TypePanelsUi::default() });
    let (usual, place) = (scale(&h), cell(&h));
    press(&mut h, UP);
    assert!(scale(&h) > usual);
    assert_eq!(cell(&h), place);
    press(&mut h, DOWN);
    press(&mut h, DOWN);
    let smaller = scale(&h);
    assert!(smaller < usual);
    assert_eq!(cell(&h), place);

    let saved = serde_json::to_string(&h.state().ui.type_panels).unwrap();
    let reopened = panel(serde_json::from_str(&saved).unwrap());
    assert_eq!(scale(&reopened), smaller);
    assert_eq!(cell(&reopened), place);
}

#[test]
fn scale_down_glyphs_is_greyed_at_the_minimum_zoom_only() {
    let mut saved = TypePanelsUi::default();
    let usual = panel(saved.clone());
    assert!(enabled(&usual, DOWN) && enabled(&usual, UP));
    saved.glyph_settings.zoom = *craft::font_manager::glyphs::ZOOM.range().start() as f32;
    let smallest = panel(saved.clone());
    assert!(!enabled(&smallest, DOWN) && enabled(&smallest, UP));
    saved.glyph_settings.zoom = *craft::font_manager::glyphs::ZOOM.range().end() as f32;
    let largest = panel(saved);
    assert!(enabled(&largest, DOWN) && enabled(&largest, UP));
}
