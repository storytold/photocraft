//! #25944: the tab rows of the four brightness themes are drawn in the reference application's shades, and the surfaces
//! that already matched it (menu bar, panel bodies, status bar) keep the menu bar's shade.

use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

const BRIGHTNESSES: [(Palette, u8); 4] = [(Palette::Pro, 0x26), (Palette::ProMedium, 0x42), (Palette::ProLightGray, 0xa3), (Palette::ProLight, 0xdb)];

/// The app on `kind` with a document open.
fn shown(kind: Palette) -> Harness<'static, Box<crate::PhotocraftApp>> {
    let theme = AppTheme::from(kind);
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        crate::PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        let mut app = crate::PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.save_theme(&theme).expect("pick the brightness theme");
        app.run("file.new", serde_json::json!({"width": 64, "height": 64})).expect("a document");
        app
    });
    h.run_steps(5);
    h
}

/// The top-most opaque fill at `pos`.
fn fill_at(shapes: &[egui::epaint::ClippedShape], pos: egui::Pos2) -> Option<Color32> {
    fn fill(shape: &egui::Shape, pos: egui::Pos2) -> Option<Color32> {
        match shape {
            egui::Shape::Rect(rect) if rect.fill.a() == 255 && rect.rect.contains(pos) => Some(rect.fill),
            egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|shape| fill(shape, pos)),
            egui::Shape::PaintChunk(shapes) => fill_at(shapes, pos),
            _ => None,
        }
    }
    shapes.iter().rev().filter(|shape| shape.clip_rect.contains(pos)).find_map(|shape| fill(&shape.shape, pos))
}

#[test]
fn tab_rows_are_the_reference_shades_and_the_other_surfaces_keep_the_menu_bars() {
    for (kind, grey) in BRIGHTNESSES {
        let h = shown(kind);
        let tab = |name: &str| {
            let named = |node: &egui_kittest::kittest::AccessKitNode<'_>| node.role() == egui::accesskit::Role::Tab && node.label().as_deref() == Some(name);
            h.get_all_by(named).next().unwrap_or_else(|| panic!("{kind:?}: the {name} tab")).rect()
        };
        let layers = tab("Layers");
        let last = tab("Paths");
        let canvas = h.state().last_canvas_rect;
        let shapes = &h.output().shapes;
        let at = |x: f32, y: f32| fill_at(shapes, egui::pos2(x, y));
        let row = Some(Color32::from_gray(grey));
        let chrome = Some(Tokens::for_palette(kind).chrome);
        assert_eq!(at(last.right() + 4.0, last.center().y), row, "{kind:?}: the panel tab row");
        assert_eq!(at(canvas.right() - 40.0, canvas.top() - 8.0), row, "{kind:?}: the document tab row");
        assert_eq!(at(layers.left() + 2.0, layers.bottom() + 3.0), chrome, "{kind:?}: the panel body");
        assert_eq!(at(canvas.center().x, 797.0), chrome, "{kind:?}: the status bar");
        assert_eq!(at(640.0, 3.0), chrome, "{kind:?}: the menu bar");
    }
}

/// The palette's own tokens and the suite theme the framework draws with give the tab row one shade, and every text ink
/// and the focus line read on it.
#[test]
fn tab_row_inks_read_in_every_pro_brightness() {
    use craft::theme::{Rgba, contrast_ratio};
    for (kind, _) in BRIGHTNESSES {
        let h = shown(kind);
        let palette = Tokens::for_palette(kind);
        assert_eq!(palette.tab_strip, palette.dock, "{kind:?}: the tab rows lie on the dock's surface");
        craft::ui::style::StyleCx::with_root(&h.ctx, |style| {
            let c = &style.tokens.color;
            assert_eq!(style.color(c.surface.background).egui(), palette.tab_strip, "{kind:?}: the drawn row and the palette's");
            for (name, ink, least) in
                [("text", c.text.normal, 4.5), ("muted text", c.text.muted, 4.5), ("faint text", c.text.faint, 4.5), ("focus", c.line.focus, 3.0)]
            {
                let ratio = contrast_ratio(ink, Rgba::from(palette.tab_strip));
                assert!(ratio >= least, "{kind:?}: {name} on the tab row is {ratio:.2}:1");
            }
        });
    }
}
