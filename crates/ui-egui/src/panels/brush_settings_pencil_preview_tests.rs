//! #28356: with the Pencil, Brush Settings draws the tips of its grid and the stroke preview with hard edges, as the
//! Pencil paints them. The Brush keeps the smooth pictures.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{ColorImage, TextureId};

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::theme::AppTheme;

/// The pictures a frame of the panel shows, with their width on the screen in pixels: the grid's tips and the strip.
struct Shown {
    tips: Vec<(Arc<ColorImage>, f32)>,
    strip: Arc<ColorImage>,
}

fn smooth(image: &ColorImage) -> bool {
    image.pixels.iter().any(|p| !matches!(p.a(), 0 | 255))
}

fn painted(image: &ColorImage) -> bool {
    image.pixels.iter().any(|p| p.a() == 255)
}

#[test]
fn the_pencil_shows_hard_edged_tips_and_stroke() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.brush_section = 0;
    let brush = &mut app.session.tools.brush;
    (brush.size, brush.hardness, brush.wet_edges) = (30.0, 0.0, true);
    let ctx = app.ctx().clone();
    PhotocraftApp::setup_context(&ctx, AppTheme::pro_medium());
    ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    let mut images: HashMap<TextureId, Arc<ColorImage>> = HashMap::new();
    let mut time = 0.0;
    let mut show = |tool: Tool| {
        app.ui.tool = tool;
        let mut shapes = Vec::new();
        for _ in 0..2 {
            time += 0.1;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 820.0));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(time), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| (crate::panels::registry::entry("brushSettings").expect("the Brush Settings panel").body)(&mut app, ui));
            for (id, deltas) in &out.textures_delta.set {
                for delta in deltas.iter().filter(|d| d.pos.is_none()) {
                    let egui::ImageData::Color(image) = &delta.image;
                    images.insert(*id, image.clone());
                }
            }
            out.textures_delta.clear();
            // The grid gives its pictures only in the frame that builds it.
            shapes.extend(out.shapes);
        }
        let ppp = ctx.pixels_per_point();
        let (mut tips, mut strip) = (Vec::new(), None);
        for shape in &shapes {
            // A picture with square corners is a textured mesh.
            let egui::Shape::Mesh(mesh) = &shape.shape else { continue };
            let Some(image) = images.get(&mesh.texture_id) else { continue };
            let [w, h] = image.size;
            if w > 4 * h {
                strip = Some(image.clone());
            } else if w == h && w < 128 {
                tips.push((image.clone(), mesh.calc_bounds().width() * ppp));
            }
        }
        assert!(!tips.is_empty(), "{tool:?}: the grid shows its tips");
        Shown { tips, strip: strip.expect("the stroke preview") }
    };

    let brush = show(Tool::Brush);
    assert!(brush.tips.iter().any(|(tip, _)| smooth(tip)) && smooth(&brush.strip), "the Brush's pictures are smooth");

    let pencil = show(Tool::Pencil);
    for (tip, width) in &pencil.tips {
        assert!(!smooth(tip) && painted(tip), "a hard-edged tip");
        assert!((width - tip.size[0] as f32).abs() < 0.01, "drawn at its own size, so nothing softens it: {width} for {:?}", tip.size);
    }
    assert!(!smooth(&pencil.strip) && painted(&pencil.strip), "a hard-edged stroke");

    let back = show(Tool::Brush);
    assert!(back.tips.iter().any(|(tip, _)| smooth(tip)) && back.strip == brush.strip, "the Brush shows its smooth pictures again");
}
