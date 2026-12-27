//! The Preferences draft affects the painted canvas before it is saved (#25998).

use craft::ui::primitives::{Checker, CheckerArea};
use craft::ui::style::{DataColor, StyleCx};
use egui::accesskit::Role;
use egui::{Color32, CornerRadius, Pos2, Rect, Shape, TextureId, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{CheckerColors, CheckerSize};

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;
const PAGE: &str = "transparencyAndGamut";
const LIGHT: [[u8; 3]; 2] = [[255; 3], [204; 3]];
const DARK: [[u8; 3]; 2] = [[51; 3], [102; 3]];
const CUSTOM: [[u8; 3]; 2] = [[0x12, 0x34, 0x56], [0xab, 0xcd, 0xef]];

fn window() -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
        app
    });
    h.run_steps(5);
    h.state_mut().run("view.actualPixels", json!({})).unwrap();
    h.run_steps(4);
    open_preferences(h.state_mut(), PAGE);
    h.run_steps(4);
    h
}

fn draft(app: &mut PhotocraftApp) -> &mut SettingsDraft {
    app.framework.dialogs.get_mut::<PrefsDialog>().unwrap().doc.as_mut().unwrap().draft_mut()
}

/// A texture of the requested colors should repeat over the document, rather than only in a swatch.
fn cell_side(h: &H, colors: [[u8; 3]; 2]) -> Option<f32> {
    let color = |[r, g, b]: [u8; 3]| DataColor::new(Color32::from_rgb(r, g, b));
    let checker = Checker::new().colors(color(colors[0]), color(colors[1]));
    let area = CheckerArea::Rect(Rect::from_min_size(Pos2::ZERO, vec2(16.0, 16.0)), CornerRadius::ZERO);
    let Shape::Rect(sample) = StyleCx::with_root(&h.ctx, |cx| checker.shape(&h.ctx, cx.tokens, area, Pos2::ZERO)) else {
        panic!("expected a textured checker sample");
    };
    let texture = sample.brush.unwrap().fill_texture_id;

    fn side(shape: &Shape, texture: TextureId) -> Option<f32> {
        match shape {
            Shape::Vec(shapes) => shapes.iter().find_map(|s| side(s, texture)),
            Shape::PaintChunk(shapes) => shapes.iter().find_map(|s| side(&s.shape, texture)),
            Shape::Mesh(mesh) if mesh.texture_id == texture => {
                let [left, right, ..] = mesh.vertices.as_slice() else { return None };
                let width = (right.pos.x - left.pos.x).abs();
                let repeats = (right.uv.x - left.uv.x).abs();
                (width > 100.0 && repeats > 0.0).then(|| width / (2.0 * repeats))
            }
            _ => None,
        }
    }
    h.output().shapes.iter().find_map(|s| side(&s.shape, texture)).map(|points| points * h.ctx.pixels_per_point())
}

fn assert_grid(h: &H, colors: [[u8; 3]; 2], pixels: f32) {
    let actual = cell_side(h, colors).expect("expected this checker texture on the canvas");
    assert!((actual - pixels).abs() < 0.05, "expected {pixels} screen pixels per cell; got {actual}");
}

#[test]
fn grid_size_and_preset_preview_until_cancel_while_gamut_stays_saved() {
    let mut h = window();
    assert_grid(&h, LIGHT, 8.0);
    let saved = h.state().session.prefs().transparency_and_gamut.clone();
    let gamut = crate::prefs_ui::canvas_style(h.state());
    let key = overlay_preview_key(h.state());
    draft(h.state_mut()).set("transparencyAndGamut.gamutWarningColor", &"#123456");
    draft(h.state_mut()).set("transparencyAndGamut.gamutWarningOpacity", &25);
    assert_eq!(overlay_preview_key(h.state()), key, "gamut alone does not affect the live preview");

    draft(h.state_mut()).set("transparencyAndGamut.gridSize", &CheckerSize::Large);
    h.run_steps(3);
    h.query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':').eq_ignore_ascii_case("Grid Colors")))
        .unwrap()
        .click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, "Dark").click();
    h.run_steps(4);
    assert_grid(&h, DARK, 16.0);
    assert!(cell_side(&h, LIGHT).is_none());
    assert_eq!(h.state().session.prefs().transparency_and_gamut, saved);
    assert_eq!(crate::prefs_ui::canvas_style(h.state()), gamut);

    crate::dialogs::testing::cancel(h.state_mut(), dialog_id("photocraft.preferences")).unwrap();
    h.run_steps(3);
    assert_grid(&h, LIGHT, 8.0);
    assert!(cell_side(&h, DARK).is_none());
    assert_eq!(h.state().session.prefs().transparency_and_gamut, saved);
}

#[test]
fn custom_grid_previews_and_apply_and_ok_keep_the_new_values() {
    let mut h = window();
    let saved = h.state().session.prefs().transparency_and_gamut.clone();
    let d = draft(h.state_mut());
    d.set("transparencyAndGamut.gridColors", &CheckerColors::Custom);
    d.set("transparencyAndGamut.customLight", &"#123456");
    d.set("transparencyAndGamut.customDark", &"#abcdef");
    d.set("transparencyAndGamut.gridSize", &CheckerSize::Small);
    d.set("transparencyAndGamut.gamutWarningColor", &"#123456");
    d.set("transparencyAndGamut.gamutWarningOpacity", &25);
    h.run_steps(4);
    assert_grid(&h, CUSTOM, 4.0);
    assert_eq!(h.state().session.prefs().transparency_and_gamut, saved);

    apply_window(h.state_mut()).unwrap();
    h.run_steps(4);
    let applied = h.state().session.prefs().transparency_and_gamut.clone();
    assert_eq!(applied.colors(), CUSTOM);
    assert_eq!(applied.grid_size, CheckerSize::Small);
    assert_eq!(crate::prefs_ui::canvas_style(h.state()).gamut_opacity, 0.25);
    assert_ne!(applied.gamut_color(), saved.gamut_color());
    assert_grid(&h, CUSTOM, 4.0);

    draft(h.state_mut()).set("transparencyAndGamut.gridSize", &CheckerSize::None);
    h.run_steps(3);
    assert!(cell_side(&h, CUSTOM).is_none(), "None previews the disabled grid");
    crate::dialogs::testing::cancel(h.state_mut(), dialog_id("photocraft.preferences")).unwrap();
    h.run_steps(3);
    assert_grid(&h, CUSTOM, 4.0);
    assert_eq!(h.state().session.prefs().transparency_and_gamut, applied);

    open_preferences(h.state_mut(), PAGE);
    draft(h.state_mut()).set("transparencyAndGamut.gridSize", &CheckerSize::Large);
    draft(h.state_mut()).set("transparencyAndGamut.gridColors", &CheckerColors::Dark);
    h.run_steps(3);
    assert_grid(&h, DARK, 16.0);
    crate::dialogs::testing::confirm(h.state_mut(), dialog_id("photocraft.preferences")).unwrap();
    h.run_steps(3);
    assert_grid(&h, DARK, 16.0);
    assert_eq!(h.state().session.prefs().transparency_and_gamut.grid_colors, CheckerColors::Dark);
    assert_eq!(h.state().session.prefs().transparency_and_gamut.grid_size, CheckerSize::Large);
}
