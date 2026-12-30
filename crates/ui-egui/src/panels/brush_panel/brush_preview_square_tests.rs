//! #35326: the Brushes panel's grid draws each tip at its own square shape. A grid cell is wider than tall, and the
//! square tip picture stretched to fill it showed a round tip as a flat ellipse.

use craft::ui::patterns::presets::PresetView;
use egui::{Rect, Shape, TextureId, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn kit(name: &str, size: f32) -> paint::BrushPreset {
    let mut brush = BrushSettings::default();
    brush.size = size;
    paint::BrushPreset { name: name.into(), brush, builtin: false, group: "Inks".into(), folder: Vec::new(), captures: Default::default() }
}

/// The Brushes panel `width` points wide in `view`, over the user's open group Inks with a small and a large round tip.
fn panel(view: PresetView, width: f32) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    *app.session.tools.presets = std::sync::Arc::new(vec![kit("Small", 10.0), kit("Large", 60.0)]);
    app.ui.brushes_panel.view = view;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(width, 600.0)).with_step_dt(1.0 / 60.0).build_app(
        move |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            (crate::panels::registry::entry("brushes").expect("the Brushes panel").body)(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(6);
    h
}

/// The rects of every painted shape that shows a picture (a texture other than the font atlas).
fn pictures(shape: &Shape, out: &mut Vec<Rect>) {
    match shape {
        Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => out.push(mesh.calc_bounds()),
        Shape::Rect(rect) if rect.fill_texture_id() != TextureId::default() => out.push(rect.rect),
        Shape::Vec(shapes) => shapes.iter().for_each(|s| pictures(s, out)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| pictures(&clipped.shape, out)),
        _ => {}
    }
}

/// The rect of the tile whose accessible name starts with `name`.
fn tile(h: &H, name: &str) -> Rect {
    let found = h.query_all(egui_kittest::kittest::by()).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(&format!("{name}, "))));
    found.map(|n| n.rect()).unwrap_or_else(|| panic!("the tile of {name}"))
}

/// The pictures painted inside the tile of `name`.
fn tip_pictures(h: &H, name: &str) -> Vec<Rect> {
    let cell = tile(h, name).expand(0.5);
    let mut all = Vec::new();
    for clipped in &h.output().shapes {
        pictures(&clipped.shape, &mut all);
    }
    all.into_iter().filter(|r| cell.contains_rect(*r)).collect()
}

fn assert_square(h: &H, name: &str) {
    let shown = tip_pictures(h, name);
    assert!(!shown.is_empty(), "the tile of {name} paints its tip");
    for r in shown {
        assert!((r.width() - r.height()).abs() <= 0.5, "{name}'s tip is drawn {} x {}, not square", r.width(), r.height());
    }
}

#[test]
fn grid_tiles_draw_round_tips_square() {
    for width in [260.0, 400.0] {
        let h = panel(PresetView::Grid, width);
        let cell = tile(&h, "Large");
        assert!(cell.width() > 0.0 && cell.height() > 0.0, "the Large tile is laid out");
        assert_square(&h, "Small");
        assert_square(&h, "Large");
    }
}

/// A list row shows the stroke band, four times as wide as tall, which keeps its own shape: only the tip is squared.
#[test]
fn list_rows_keep_the_stroke_band_wide() {
    let h = panel(PresetView::List, 300.0);
    for name in ["Small", "Large"] {
        let shown = tip_pictures(&h, name);
        let (bands, others): (Vec<Rect>, Vec<Rect>) = shown.into_iter().partition(|r| r.width() >= 3.0 * r.height());
        assert_eq!(bands.len(), 1, "{name}'s row paints one stroke band");
        let band = bands[0];
        assert!((band.width() - 4.0 * band.height()).abs() <= 1.0, "{name}'s stroke band is {} x {}, not 4:1", band.width(), band.height());
        for r in others {
            assert!((r.width() - r.height()).abs() <= 0.5, "{name}'s other picture is drawn {} x {}, not square", r.width(), r.height());
        }
    }
}

#[test]
fn a_grid_tip_keeps_the_middle_of_its_cell() {
    let h = panel(PresetView::Grid, 400.0);
    let shown = tip_pictures(&h, "Large");
    let cell = tile(&h, "Large");
    for r in shown {
        assert!((r.center().x - cell.center().x).abs() <= 1.0, "the tip {r:?} is centred across its tile {cell:?}");
    }
}
