//! #34481: a zoom button of the Glyphs panel pressed without the pointer over the panel resizes the grid at once.

use super::*;
use crate::app::framework::BuildApp;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type PanelHarness = Harness<'static, Box<PhotocraftApp>>;

/// The Glyphs panel as it is docked: its body replays while nothing reaches it.
fn docked_panel() -> PanelHarness {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h: PanelHarness = Harness::builder()
        .with_size(egui::vec2(400.0, 500.0))
        .with_max_steps(64)
        .build_app(|ui, app: &mut PhotocraftApp| crate::panels::region_versions::show_panel(app, ui, "glyphs"), app);
    // The font scan ends on its own thread.
    for _ in 0..200 {
        h.run_steps(2);
        if h.query_by_role(Role::ProgressIndicator).is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    h
}

fn cell_width(h: &PanelHarness) -> f32 {
    h.query_all_by_role(Role::ListItem).next().expect("the grid shows glyph cells").rect().width()
}

/// Runs frames until one asks for no further frame: the window then waits for input.
fn rest(h: &mut PanelHarness) {
    for _ in 0..20 {
        h.step();
        if !h.ctx.has_requested_repaint() {
            return;
        }
    }
    panic!("the panel never came to rest");
}

#[test]
fn a_zoom_button_resizes_the_grid_without_the_pointer_over_the_panel() {
    let mut h = docked_panel();
    rest(&mut h);
    let before = cell_width(&h);
    // The accessible action moves no pointer, so nothing but the press reaches the panel.
    h.get_by_label("Smaller Thumbnails").click_accesskit();
    rest(&mut h);
    assert!(cell_width(&h) < before, "the cells are narrower once the frames after the press have run");
}
