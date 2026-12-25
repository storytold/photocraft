//! #28242: the New Brush dialog draws a tip that fits its thumbnail at its real size and scales a larger one down.

use egui::{Rect, Shape, TextureId};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_paint::{GrayTile, TipShape};
use serde_json::json;

use crate::state::Tool;
use crate::{PhotocraftApp, dialogs::brush_preset_dialog};

type App = Harness<'static, Box<PhotocraftApp>>;

fn collect(shape: &Shape, size: &str, labels: &mut Vec<Rect>, pictures: &mut Vec<Rect>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, size, labels, pictures)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|s| collect(&s.shape, size, labels, pictures)),
        Shape::Text(text) if text.galley.text() == size => labels.push(text.visual_bounding_rect()),
        Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => pictures.push(mesh.calc_bounds()),
        Shape::Rect(rect) if rect.fill_texture_id() != TextureId::default() => pictures.push(rect.rect),
        _ => {}
    }
}

/// How wide the dialog draws the tip of a brush of `size`: the picture centred above the size's number.
fn thumbnail_width(h: &mut App, size: u32) -> f32 {
    h.state_mut().run("tools.setBrush", json!({"size": size})).unwrap();
    brush_preset_dialog::open(h.state_mut(), None);
    h.run_steps(6);
    let (mut labels, mut pictures) = (Vec::new(), Vec::new());
    for clipped in &h.output().shapes {
        collect(&clipped.shape, &size.to_string(), &mut labels, &mut pictures);
    }
    let above =
        |label: &Rect, tip: &Rect| (label.center().x - tip.center().x).abs() <= 1.0 && tip.bottom() <= label.top() + 1.0 && label.top() - tip.bottom() < 96.0;
    let found: Vec<Rect> = pictures.into_iter().filter(|tip| labels.iter().any(|label| above(label, tip))).collect();
    let [tip] = found[..] else { panic!("{size} px: one tip above its number, got {found:?}") };
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel").click();
    h.run_steps(4);
    tip.width()
}

#[test]
fn a_tip_that_fits_is_drawn_at_its_size_and_a_larger_one_is_scaled_down() {
    let mut h: App = Harness::builder().with_size(egui::vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default())
    });
    h.run_steps(6);
    h.state_mut().ui.tool = Tool::Brush;
    // The picture may have a clear pixel on each side of the tip.
    for size in [1, 13, 40] {
        let width = thumbnail_width(&mut h, size);
        assert!((size as f32..=size as f32 + 2.0).contains(&width), "{size} px is drawn {width} wide");
    }
    let (large, huge) = (thumbnail_width(&mut h, 500), thumbnail_width(&mut h, 5000));
    assert!(large > 40.0 && large < 96.0, "500 px fills the thumbnail: {large}");
    assert_eq!(large, huge, "every larger tip fits the same way");
}

/// A thin sampled tip shows in the pictures of a 1, a 2 and a 40 px brush, flattened by its roundness as well.
#[test]
fn a_thin_sampled_tip_is_not_blank_at_the_smallest_sizes() {
    for (width, height) in [(100, 1), (1, 100), (100, 20)] {
        let tile = GrayTile::from_fn(width, height, |_, _| 1.0);
        let tip = TipShape::Sampled(tile);
        for (side, roundness) in [(3, 1.0), (4, 1.0), (4, 0.5), (42, 0.1)] {
            let picture = crate::brush_preview::small_tip_image(&tip, (1.0, 0.0, roundness), side, egui::Color32::WHITE);
            assert!(picture.pixels.iter().any(|p| p.a() > 0), "{width}x{height} in {side} texels at roundness {roundness}");
        }
    }
}
