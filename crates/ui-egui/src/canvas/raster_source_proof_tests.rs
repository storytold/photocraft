//! The CPU composite respects Proof Colors and Gamut Warning through the GPU canvas's `ShaderLook`, and a proof or
//! warning change redraws it: red at 50 % over the light checker cell shows the warning colour mixed in at 100 %,
//! not the red over the cell. A 32-bit preview alone does not take the composite off its plain path.

use craft::ui::canvas::{PixelRect, RasterSource};
use egui::ColorImage;
use serde_json::json;

use super::{BakedChecker, CompositePrep};
use crate::PhotocraftApp;

fn app_with_red() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 8, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 8})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000", "opacity": 50})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app
}

fn read_first(source: &impl RasterSource, region: PixelRect) -> egui::Color32 {
    let mut out = ColorImage::filled([region.width() as usize, region.height() as usize], egui::Color32::TRANSPARENT);
    source.read(region, 1, &mut out);
    out.pixels[0]
}

fn near(got: egui::Color32, want: [u8; 3]) -> bool {
    got.to_srgba_unmultiplied().iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1)
}

fn over_checker<'a>(app: &'a mut PhotocraftApp, ctx: &egui::Context) -> super::PhotoComposite<'a> {
    let view = craft::behavior::CanvasView::new(egui::Rect::ZERO, Default::default(), 1.0);
    let checker = BakedChecker::of(&view, 1.0, 8.0, [[255; 3], [204; 3]]);
    CompositePrep::over_checker(app, ctx, 0, None, None, checker, false).unwrap().source(app)
}

/// The checker's first pixel, and the revision and damage since `since` for the same checker and geometry.
fn snap(app: &mut PhotocraftApp, ctx: &egui::Context, since: Option<craft::ui::primitives::Revision>) -> (craft::ui::primitives::Revision, Option<PixelRect>, egui::Color32) {
    let source = over_checker(app, ctx);
    let revision = source.revision();
    let damage = since.and_then(|since| source.damage(since));
    (revision, damage, read_first(&source, PixelRect::new(0, 0, 16, 8)))
}

#[test]
fn gamut_warning_on_the_cpu_composite_follows_proof_and_redraws() {
    let mut app = app_with_red();
    let ctx = app.ctx().clone();
    let whole = PixelRect::new(0, 0, 16, 8);

    // Unproofed alpha control, without the checker.
    let plain = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app);
    assert_eq!(read_first(&plain, whole).to_srgba_unmultiplied(), [255, 0, 0, 128], "unproofed pixel and alpha");

    let (plain_revision, _, plain_pixel) = snap(&mut app, &ctx, None);
    assert!(near(plain_pixel, [255, 187, 187]), "unproofed red over the light cell");

    app.run("view.proofSetup", json!({"profile": "working-cmyk"})).unwrap();
    app.run("prefs.set", json!({"path": "transparencyAndGamut", "value": {"gamutWarningColor": "#999999", "gamutWarningOpacity": 100}})).unwrap();

    // Proof Colors alone, separately from the warning.
    app.run("view.proofColors", json!({"on": true})).unwrap();
    let (proof_revision, proof_damage, proof_pixel) = snap(&mut app, &ctx, Some(plain_revision));
    assert_ne!(proof_revision, plain_revision, "proof alone changes the revision");
    assert_eq!(proof_damage, None, "proof alone redraws the whole picture");

    app.run("view.gamutWarning", json!({"on": true})).unwrap();
    let (warned_revision, warned_damage, warned_pixel) = snap(&mut app, &ctx, Some(proof_revision));
    assert_ne!(warned_revision, proof_revision, "the warning changes the revision");
    assert_eq!(warned_damage, None, "the warning redraws the whole picture");
    assert!(near(warned_pixel, [212, 212, 212]), "flagged red at 50 % over the light cell shows the warning");

    app.run("view.gamutWarning", json!({"on": false})).unwrap();
    let (back_revision, back_damage, back_pixel) = snap(&mut app, &ctx, Some(warned_revision));
    assert_ne!(back_revision, warned_revision, "switching the warning off changes the revision");
    assert_eq!(back_damage, None, "switching the warning off redraws the whole picture");
    assert_eq!(back_pixel, proof_pixel, "warning off returns to the proof-only pixel");

    app.run("view.proofColors", json!({"on": false})).unwrap();
    let (off_revision, off_damage, off_pixel) = snap(&mut app, &ctx, Some(proof_revision));
    assert_ne!(off_revision, proof_revision, "switching proof off changes the revision");
    assert_eq!(off_damage, None, "switching proof off redraws the whole picture");
    assert_eq!(off_pixel, plain_pixel, "proof off returns to the unproofed pixel");
}

#[test]
fn a_32_bit_preview_without_proof_keeps_the_plain_path() {
    let mut app = app_with_red();
    let ctx = app.ctx().clone();
    app.run("image.mode.bits32", json!({})).unwrap();
    app.run("view.thirtyTwoBitPreviewOptions", json!({"exposure": -2.0})).unwrap();
    let plain = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app);
    assert_eq!(read_first(&plain, PixelRect::new(0, 0, 16, 8)).to_srgba_unmultiplied(), [255, 0, 0, 128], "32-bit preview alone keeps the pixel and alpha");
    let (_, _, pixel) = snap(&mut app, &ctx, None);
    assert!(near(pixel, [255, 187, 187]), "32-bit preview alone keeps the red over the light cell");
}
