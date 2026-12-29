use super::*;
use egui::Color32;
use serde_json::json;

fn app_with(width: u32, height: u32, background: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": width, "height": height, "background": background})).unwrap();
    app
}

fn read(source: &impl RasterSource, region: PixelRect, factor: u32) -> ColorImage {
    let texels = |n: i32| (n as u32).div_ceil(factor) as usize;
    let size = [texels(region.width()), texels(region.height())];
    let mut out = ColorImage::filled(size, Color32::TRANSPARENT);
    source.read(region, factor, &mut out);
    out
}

/// What the second of two passes reports since the first.
#[derive(Debug)]
enum Want {
    Nothing,
    /// A region holding this rectangle, inside the document.
    Covers(PixelRect),
    /// The source cannot tell: the display reads everything.
    Everything,
    /// The display reads this rectangle again: a region holding it, or everything.
    Redraws(PixelRect),
}

type Step = fn(&mut PhotocraftApp);

/// One pass of a source: its revision and size, its damage since the revision asked about, and since a revision it
/// never handed out.
struct Pass {
    revision: Revision,
    size: PixelSize,
    damage: Option<PixelRect>,
    unknown: Option<PixelRect>,
}

fn pass(source: &impl RasterSource, since: Revision) -> Pass {
    Pass { revision: source.revision(), size: source.size(), damage: source.damage(since), unknown: source.damage(Revision::new(7)) }
}

/// Runs each case on a fresh document from `setup`: a pass, the event, a second pass, and the second pass's damage
/// since the first.
fn check_damage(setup: fn() -> Box<PhotocraftApp>, run: fn(&mut PhotocraftApp, &egui::Context, Revision) -> Pass, cases: &[(&str, Step, Want)]) {
    for (event, step, want) in cases {
        let mut app = setup();
        let ctx = app.ctx().clone();
        let first = run(&mut app, &ctx, Revision::new(7)).revision;
        step(&mut app);
        let Pass { size, damage, unknown, .. } = run(&mut app, &ctx, first);
        let bounds = PixelRect::of_size(size);
        match want {
            Want::Nothing => assert!(damage.is_some_and(|d| d.is_empty()), "{event}: {damage:?}"),
            Want::Covers(r) => {
                let d = damage.unwrap_or_else(|| panic!("{event}: the source could not tell"));
                assert_eq!(d.intersect(r), *r, "{event}: {d:?} misses {r:?}");
                assert_eq!(d.intersect(&bounds), d, "{event}: {d:?} leaves the document");
            }
            Want::Everything => assert_eq!(damage, None, "{event}"),
            Want::Redraws(r) => {
                if let Some(d) = damage {
                    assert_eq!(d.intersect(r), *r, "{event}: {d:?} misses {r:?}");
                }
            }
        }
        assert_eq!(unknown, None, "{event}: a revision the source never handed out");
    }
}

#[test]
fn composite_damage_since_the_shown_revision_follows_each_event() {
    let setup = || {
        let mut app = app_with(16, 8, "#336699");
        app.run("select.rect", json!({"x": 2, "y": 1, "width": 3, "height": 2})).unwrap();
        app
    };
    let cases: [(&str, Step, Want); 5] = [
        ("nothing changed", |_| {}, Want::Nothing),
        (
            "two pixel-neutral layer selections",
            |app| {
                let id = app.session.active().unwrap().active_layer.unwrap();
                app.session.select_layer(id).unwrap();
                app.session.select_layer(id).unwrap();
            },
            Want::Nothing,
        ),
        (
            "a fill inside the selection",
            |app| {
                app.run("edit.fill", json!({"color": "#cc2200"})).unwrap();
            },
            Want::Covers(PixelRect::new(2, 1, 5, 3)),
        ),
        (
            "a fill followed by pixel-neutral selections",
            |app| {
                app.run("edit.fill", json!({"color": "#cc2200"})).unwrap();
                let id = app.session.active().unwrap().active_layer.unwrap();
                app.session.select_layer(id).unwrap();
                app.session.select_layer(id).unwrap();
            },
            Want::Covers(PixelRect::new(2, 1, 5, 3)),
        ),
        (
            "the canvas grows",
            |app| {
                app.run("image.canvasSize", json!({"width": 24, "height": 12})).unwrap();
            },
            Want::Everything,
        ),
    ];
    check_damage(setup, |app, ctx, since| pass(&CompositePrep::new(app, ctx, 0, None, None).unwrap().source(app), since), &cases);
}

#[test]
fn neutral_revisions_preserve_a_prior_bounded_pixel_change() {
    let mut app = app_with(16, 8, "#336699");
    app.run("select.rect", json!({"x": 2, "y": 1, "width": 3, "height": 2})).unwrap();
    let ctx = app.ctx().clone();
    let before = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app).revision();
    app.run("edit.fill", json!({"color": "#cc2200"})).unwrap();
    let expected = app.session.active().unwrap().last_damage.unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session.select_layer(id).unwrap();
    app.session.select_layer(id).unwrap();
    let damage = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app).damage(before).unwrap();
    let expected = PixelRect::new(expected.x0, expected.y0, expected.x1, expected.y1);
    assert_eq!(damage.intersect(&expected), damage);
    assert_eq!(damage.intersect(&PixelRect::new(2, 1, 5, 3)), PixelRect::new(2, 1, 5, 3));
}

#[test]
fn history_damage_includes_effect_reach_only_once() {
    let mut app = app_with(1024, 1024, "transparent");
    app.session
        .edit("add effect", |doc, _| {
            doc.layers.last_mut().unwrap().effects.items.push(photocraft_doc::Effect::default_drop_shadow());
            Ok(())
        })
        .unwrap();
    assert!(photocraft_compose::effects::margin(app.session.active().unwrap().doc.layers.last().unwrap()) > 0);
    app.run("select.rect", json!({"x": 300, "y": 300, "width": 3, "height": 2})).unwrap();
    let ctx = app.ctx().clone();
    let before = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app).revision();
    let doc_revision = app.session.active().unwrap().revision;
    app.run("edit.fill", json!({"color": "#cc2200"})).unwrap();
    let damage = app.session.active().unwrap().damage_since(doc_revision).unwrap();
    assert!(!damage.is_empty());
    assert!(damage.x0 > 0 && damage.y0 > 0 && damage.x1 < 1024 && damage.y1 < 1024);
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session.select_layer(id).unwrap();
    app.session.select_layer(id).unwrap();
    let actual = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app).damage(before).unwrap();
    assert_eq!(actual, PixelRect::new(damage.x0, damage.y0, damage.x1, damage.y1));
}

#[test]
fn display_converts_no_more_than_the_recorded_damage() {
    use craft::behavior::{CanvasView, kurbo::Point};
    use craft::ui::canvas::{Canvas, RasterDisplay};
    use craft::ui::contract::{Show as _, ShowContainer as _};
    use craft::ui::testing::Fixture;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    struct Counted<'a> {
        source: PhotoComposite<'a>,
        pixels: &'a Cell<usize>,
    }
    impl RasterSource for Counted<'_> {
        fn size(&self) -> PixelSize {
            self.source.size()
        }
        fn revision(&self) -> Revision {
            self.source.revision()
        }
        fn damage(&self, since: Revision) -> Option<PixelRect> {
            self.source.damage(since)
        }
        fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
            self.pixels.set(self.pixels.get() + out.pixels.len());
            self.source.read(region, factor, out);
        }
    }

    let app = Rc::new(RefCell::new(app_with(16, 8, "#336699")));
    app.borrow_mut().run("select.rect", json!({"x": 2, "y": 1, "width": 3, "height": 2})).unwrap();
    let pixels = Rc::new(Cell::new(0));
    let (shown_app, shown_pixels) = (Rc::clone(&app), Rc::clone(&pixels));
    let view = CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(160.0, 80.0)), Point::new(8.0, 4.0), 1.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut app = shown_app.borrow_mut();
        let prep = CompositePrep::new(&mut app, ui.ctx(), 0, None, None).unwrap();
        let source = Counted { source: prep.source(&app), pixels: &shown_pixels };
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            RasterDisplay::new("Picture", &source).show_at(ui, body.rect);
        });
    });
    fixture.room(egui::vec2(160.0, 80.0));
    fixture.settle();
    pixels.set(0);
    let id = app.borrow().session.active().unwrap().active_layer.unwrap();
    app.borrow_mut().session.select_layer(id).unwrap();
    app.borrow_mut().session.select_layer(id).unwrap();
    fixture.frame(Vec::new());
    assert_eq!(pixels.get(), 0, "neutral revisions need no conversion");
    app.borrow_mut().run("edit.fill", json!({"color": "#cc2200"})).unwrap();
    let damage = app.borrow().session.active().unwrap().last_damage.unwrap();
    app.borrow_mut().session.select_layer(id).unwrap();
    app.borrow_mut().session.select_layer(id).unwrap();
    pixels.set(0);
    fixture.frame(Vec::new());
    let area = (damage.width() as usize) * (damage.height() as usize);
    assert!(pixels.get() > 0 && pixels.get() <= area, "converted {} pixels for {damage:?}", pixels.get());
}

#[test]
fn overlay_damage_since_the_shown_revision_follows_each_event() {
    // A layer mask shown over the composite.
    let setup = || {
        let mut app = app_with(16, 8, "#336699");
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.run("view.layerMask", json!({"mode": "overlay"})).unwrap();
        app
    };
    let cases: [(&str, Step, Want); 2] = [
        ("nothing changed", |_| {}, Want::Nothing),
        (
            "the mask shows in grey instead",
            |app| {
                app.run("view.layerMask", json!({"mode": "gray"})).unwrap();
            },
            Want::Everything,
        ),
    ];
    check_damage(setup, |app, ctx, since| pass(&OverlayPrep::new(app, ctx, 0, None, None).unwrap().source(app), since), &cases);
}

/// A spot channel's edits and the picture under it redraw the overlay that prints it.
#[test]
fn overlay_damage_after_a_spot_edit_covers_the_ink() {
    // A cyan spot inked everywhere, over white.
    let setup = || {
        let mut app = app_with(16, 8, "white");
        app.run("select.all", json!({})).unwrap();
        app.run("channel.newSpot", json!({"color": "#00ffff", "solidity": 0})).unwrap();
        app
    };
    let all = PixelRect::new(0, 0, 16, 8);
    let cases: [(&str, Step, Want); 3] = [
        (
            "the spot's colour",
            |app| {
                app.run("channel.options", json!({"channel": 0, "color": "#ff00ff"})).unwrap();
            },
            Want::Redraws(all),
        ),
        (
            "the spot's solidity",
            |app| {
                app.run("channel.options", json!({"channel": 0, "solidity": 100})).unwrap();
            },
            Want::Redraws(all),
        ),
        (
            "a fill under the spot",
            |app| {
                app.run("edit.fill", json!({"color": "#808080", "target": "pixels"})).unwrap();
            },
            Want::Redraws(all),
        ),
    ];
    check_damage(setup, |app, ctx, since| pass(&OverlayPrep::new(app, ctx, 0, None, None).unwrap().source(app), since), &cases);
}

/// #15980: painting with a spot channel shown redraws the overlay around the dab, not over the whole canvas.
#[test]
fn a_dab_under_a_shown_spot_redraws_only_its_part_of_the_overlay() {
    let mut app = app_with(1024, 1024, "white");
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 40, "height": 40})).unwrap();
    app.run("channel.newSpot", json!({"color": "#00ffff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 12, "hardness": 1.0, "smoothing": {"amount": 0.0}}})).unwrap();
    app.ui.tool = crate::state::Tool::Brush;
    let ctx = app.ctx().clone();
    let mut since = OverlayPrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app).revision();
    let (down, up) = (crate::canvas::ToolEvent::Down { x: 40.0, y: 40.0, pressure: 1.0 }, crate::canvas::ToolEvent::Up { x: 40.0, y: 40.0 });
    for (step, event) in [("the live dab", down), ("its commit", up)] {
        crate::canvas::tool_event(&mut app, event, egui::Modifiers::NONE);
        let source = OverlayPrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app);
        assert_ne!(source.revision(), since, "{step} changes the picture");
        let damage = source.damage(since).unwrap_or_else(|| panic!("{step}: everything is redrawn"));
        assert!(damage.width() < 1024 && damage.height() < 1024, "{step}: {damage:?}");
        if step == "the live dab" {
            let dab = PixelRect::new(36, 36, 44, 44);
            assert_eq!(damage.intersect(&dab), dab, "{step}: {damage:?}");
        }
        since = source.revision();
    }
}

#[test]
fn read_reduces_from_the_region_origin() {
    // Columns 1 and 2 red, 0 and 3 blue: the texel of columns 1..3 at factor 2 is red, where cells counted from the
    // document's origin would mix red and blue.
    let mut app = app_with(4, 2, "#0000ff");
    app.run("select.rect", json!({"x": 1, "y": 0, "width": 2, "height": 2})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let ctx = app.ctx().clone();
    let source = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app);
    let (red, blue) = (Color32::from_rgb(255, 0, 0), Color32::from_rgb(0, 0, 255));
    assert_eq!(read(&source, PixelRect::new(1, 0, 3, 2), 2).pixels, vec![red]);
    assert_eq!(read(&source, PixelRect::new(0, 0, 4, 1), 1).pixels, vec![blue, red, red, blue]);
    // A region past the document's end reads what lies inside and leaves the rest.
    assert_eq!(read(&source, PixelRect::new(2, 0, 6, 1), 1).pixels, vec![red, blue, Color32::TRANSPARENT, Color32::TRANSPARENT]);
}

/// #9831: with View › Pixel Art Preview on, a reduced texture (a document past the texture side) holds one of the
/// document's pixels per texel, so black and white stripes stay black and white instead of averaging to grey.
#[test]
fn pixel_art_preview_reads_one_document_pixel_per_texel() {
    let mut app = app_with(8, 2, "#ffffff");
    for x in [0, 2, 4, 6] {
        app.run("select.rect", json!({"x": x, "y": 0, "width": 1, "height": 2})).unwrap();
        app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    let ctx = app.ctx().clone();
    let pure = |c: &Color32| c.r() == c.g() && c.g() == c.b() && (c.r() == 0 || c.r() == 255);
    let averaged = read(&CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app), PixelRect::new(0, 0, 8, 2), 2).pixels;
    assert!(averaged.iter().all(|c| !pure(c)), "the default view averages the stripes: {averaged:?}");
    crate::menus::invoke(&mut app, &ctx, "view.pixelArtPreview", json!({"on": true})).unwrap();
    let source = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app);
    // Cells from the region's origin: column 0 of each cell is black, from column 1 it is white.
    assert_eq!(read(&source, PixelRect::new(0, 0, 8, 2), 2).pixels, vec![Color32::BLACK; 4]);
    assert_eq!(read(&source, PixelRect::new(1, 0, 7, 2), 2).pixels, vec![Color32::WHITE; 3]);
}

/// #9831: switching View › Pixel Art Preview changes what a reduced read returns, so the composite source takes another
/// revision and cannot tell the damage since the one before: a display re-reads every texel it holds (a detail kept for
/// the next pan included) instead of keeping ones read the other way. Switching back does the same.
#[test]
fn pixel_art_preview_gives_the_composite_another_revision() {
    let mut app = app_with(8, 2, "#ffffff");
    let ctx = app.ctx().clone();
    let revision = |app: &mut PhotocraftApp| CompositePrep::new(app, &ctx, 0, None, None).unwrap().source(app).revision();
    let averaged = revision(&mut app);
    assert_eq!(revision(&mut app), averaged, "an unchanged view keeps its revision");
    crate::menus::invoke(&mut app, &ctx, "view.pixelArtPreview", json!({"on": true})).unwrap();
    let prep = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap();
    let source = prep.source(&app);
    assert_ne!(source.revision(), averaged, "sampled texels are not the averaged ones");
    assert_eq!(source.damage(averaged), None, "every texel read averaged is read again");
    let sampled = source.revision();
    crate::menus::invoke(&mut app, &ctx, "view.pixelArtPreview", json!({"on": false})).unwrap();
    let prep = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap();
    let source = prep.source(&app);
    assert_ne!(source.revision(), sampled, "switching back leaves the sampled texels too");
    assert_eq!(source.damage(sampled), None, "every texel read sampled is read again");
}

#[test]
fn a_channel_view_draws_its_own_picture() {
    let mut app = app_with(8, 4, "#ffffff");
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    let ctx = app.ctx().clone();
    assert!(OverlayPrep::new(&mut app, &ctx, 0, None, None).is_none(), "the plain composite has no overlay");
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    let px = read(&OverlayPrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app), PixelRect::new(0, 0, 8, 1), 1).pixels;
    assert_eq!(Color32::WHITE.blend(px[0]), Color32::WHITE, "selected: nothing over the composite");
    assert_eq!(px[6], Color32::from_rgba_premultiplied(128, 0, 0, 128), "masked: the rubylith");
    let composite = read(&CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app), PixelRect::new(0, 0, 8, 1), 1).pixels;
    assert_eq!(composite[6], Color32::WHITE, "the composite stays the document's");
}

#[test]
fn the_duotone_channel_overlay_reads_the_uninked_preview() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 16, "height": 16, "mode": "gray"})).unwrap();
    app.run("edit.fill", json!({"color": "#404040"})).unwrap();
    app.run("channel.new", json!({"name": "Saved Alpha", "fill": "black"})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.run("channel.setVisible", json!({"channel": "Saved Alpha", "visible": true})).unwrap();
    let id = crate::filter_dialog::open(&mut app, "image.mode.duotone").unwrap();
    crate::dialogs::testing::show(&mut app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "type", json!("quadtone")).unwrap();

    let overlay = OverlayPrep::new(&mut app, &ctx, 0, None, None).expect("the saved alpha overlay");
    let raw = app.filter_preview.as_ref().unwrap().result.as_ref().unwrap();
    assert!(std::sync::Arc::ptr_eq(&overlay.picture.doc, raw), "the overlay keeps the original preview samples");
    let composite = CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap();
    assert_eq!(composite.picture.doc.layers.len(), overlay.picture.doc.layers.len() + 1);
}

/// The CPU canvas (no usable GPU; a flipped or pixel-aspect-corrected view, or a GPU fallback, on a GPU machine) shows
/// a filter dialog's live preview. It showed the document unfiltered.
#[test]
fn the_composite_shows_a_filter_dialogs_preview() {
    for (size, zoom) in [([64u32, 48u32], 1.0f32), ([2400, 2200], 0.25)] {
        let mut app = app_with(size[0], size[1], "white");
        app.background_jobs = false;
        app.run("edit.fill", json!({"color": "#3399cc"})).unwrap();
        app.ui.views.get_mut(0).expect("the view").zoom = zoom;
        let ctx = app.ctx().clone();
        let first = PixelRect::new(0, 0, 1, 1);
        let plain = read(&CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app), first, 1).pixels;
        crate::filter_dialog::open(&mut app, "filter.stylize.solarize").unwrap();
        // The Preview box is on from the dialog's first drawn pass.
        for _ in 0..2 {
            crate::smart_filter_dialog::tests::pass(&mut app);
        }
        let shown = read(&CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app), first, 1).pixels;
        let preview = app.filter_preview.as_ref().and_then(|p| p.result.clone()).expect("the dialog's preview");
        let (display, _) = crate::canvas::canvas_display(&app, &preview, None);
        let expected = crate::canvas::display_image(display.as_deref(), &photocraft_compose::flatten(&preview));
        assert_eq!(shown.first(), expected.pixels.first(), "{size:?}: the canvas shows the preview");
        assert_ne!(shown, plain, "{size:?}: not the unfiltered document");
    }
}

/// A preview that changes the canvas's dimensions (Image › Image Rotation › Arbitrary 90° on a 64×32 document) lies
/// over its own area, centred on the document's, as the GPU canvas centres it; the channel view over it follows.
#[test]
fn a_size_changing_preview_lies_centred_on_the_document() {
    let size = |w, h| photocraft_geom::Size::new(w, h);
    assert_eq!(super::super::textures::preview_bounds(size(64, 32), size(64, 32), 1), DRect::new(0, 0, 64, 32));
    assert_eq!(super::super::textures::preview_bounds(size(2401, 2200), size(1201, 1100), 2), DRect::new(0, 0, 2401, 2200), "a proxy");
    assert_eq!(super::super::textures::preview_bounds(size(64, 32), size(32, 64), 1), DRect::new(16, -16, 48, 48), "rotated");
    assert_eq!(super::super::textures::preview_bounds(size(64, 32), size(80, 40), 1), DRect::new(-8, -4, 72, 36), "canvas grown");
    assert_eq!(super::super::textures::preview_bounds(size(4000, 2000), size(1000, 2000), 2), DRect::new(1000, -1000, 3000, 3000), "a rotated proxy");

    let mut app = app_with(64, 32, "white");
    app.background_jobs = false;
    app.run("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
    // Rotate Canvas has no Preview of its own (#14462); the canvas still places a size-changing one.
    let id = crate::filter_dialog::open_previewing(&mut app, "image.rotation.arbitrary").unwrap();
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "angle", json!(90.0)).unwrap();
    // The Preview box is on from the dialog's first drawn pass.
    for _ in 0..2 {
        crate::smart_filter_dialog::tests::pass(&mut app);
    }
    let bounds = |app: &mut PhotocraftApp| CompositePrep::new(app, &ctx, 0, None, None).unwrap().source(app).bounds();
    let rotated = DRect::new(16, -16, 48, 48);
    assert_eq!(bounds(&mut app), rotated, "centred on the document");
    // Preview off, then Cancel: the document again, unchanged.
    let revision = app.session.active().unwrap().revision;
    use egui_kittest::kittest::Queryable;
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_context(ctx.clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(2);
    h.get_by_label("Preview").click();
    h.run_steps(2);
    let app = h.state_mut();
    assert_eq!(bounds(app), DRect::new(0, 0, 64, 32), "Preview off");
    app.framework.dialogs.cancel_by_id(&ctx, id);
    assert_eq!(bounds(app), DRect::new(0, 0, 64, 32), "after Cancel");
    assert_eq!(app.session.active().unwrap().revision, revision, "the document untouched");
}

/// #2078: a channel or mask view over the canvas shows the live stroke, not the committed channel over it. A Brush
/// stroke ended by Escape is kept (#17608), so the view then shows the committed channel. One row per view target.
#[test]
fn channel_views_show_live_strokes_and_keep_a_brush_stroke_on_escape() {
    channel_views_live_stroke_then_escape(crate::state::Tool::Brush, true);
}

/// #2078: a stroke dropped without committing shows the channel as it was. Mixer Brush still drops on Escape.
#[test]
fn channel_views_drop_a_discarded_mixer_stroke() {
    channel_views_live_stroke_then_escape(crate::state::Tool::MixerBrush, false);
}

fn channel_views_live_stroke_then_escape(tool: crate::state::Tool, kept: bool) {
    type Target = fn(&mut PhotocraftApp);
    let targets: [(&str, Target); 5] = [
        ("quick mask", |app| {
            app.run("select.rect", json!({"x": 0, "y": 0, "width": 120, "height": 60})).unwrap();
            app.run("select.editInQuickMaskMode", json!({})).unwrap();
        }),
        ("alpha", |app| {
            app.run("channel.new", json!({"fill": "white"})).unwrap();
        }),
        ("red", |app| {
            app.run("channel.target", json!({"channel": "red"})).unwrap();
        }),
        ("layer mask, gray", |app| {
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
            app.run("view.layerMask", json!({"mode": "gray"})).unwrap();
        }),
        ("layer mask, overlay", |app| {
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
            app.run("view.layerMask", json!({"mode": "overlay"})).unwrap();
        }),
    ];
    let stroke = PixelRect::new(0, 24, 60, 36);
    let rect = DRect::new(0, 24, 60, 36);
    for (target, setup) in targets {
        let mut app = app_with(120, 60, "white");
        setup(&mut app);
        app.run("tools.setColors", json!({"foreground": [0.0, 0.0, 0.0, 1.0]})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 12, "hardness": 1.0, "smoothing": {"amount": 0.0}}})).unwrap();
        app.ui.tool = tool;
        let ctx = app.ctx().clone();
        let original = app.session.documents()[0].doc.clone();
        let view = |app: &PhotocraftApp, doc: &Document| {
            let st = &app.session.documents()[0];
            crate::channel_view::render(doc, &st.channel_view, rect, 1, crate::channel_view::Look::default(), st.active_layer).unwrap()
        };
        let shown = |app: &mut PhotocraftApp| read(&OverlayPrep::new(app, &ctx, 0, None, None).unwrap().source(app), stroke, 1).pixels;
        let m = egui::Modifiers::NONE;
        crate::canvas::tool_event(&mut app, crate::canvas::ToolEvent::Down { x: 10.0, y: 30.0, pressure: 1.0 }, m);
        crate::canvas::tool_event(&mut app, crate::canvas::ToolEvent::Move { x: 50.0, y: 30.0, pressure: 1.0 }, m);
        let live = crate::canvas::display_doc(&mut app, 0).0;
        let painted = shown(&mut app);
        assert_eq!(painted, view(&app, &live), "{target}: the live stroke");
        assert_ne!(painted, view(&app, &original), "{target}: the target was painted");
        assert!(std::sync::Arc::ptr_eq(&original, &app.session.documents()[0].doc), "{target}: nothing committed");
        crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
        if kept {
            let committed = app.session.documents()[0].doc.clone();
            assert!(!std::sync::Arc::ptr_eq(&original, &committed), "{target}: Escape committed the stroke");
            assert_eq!(shown(&mut app), view(&app, &committed), "{target}: a kept stroke shows the committed channel");
            assert_ne!(shown(&mut app), view(&app, &original), "{target}: the kept stroke is painted");
        } else {
            assert_eq!(shown(&mut app), view(&app, &original), "{target}: a dropped stroke shows the channel as it was");
        }
    }
}

/// A Move drag of a layer as large as an 8 MP document, a Threshold layer on top or none: is the part in view drawn
/// reduced, with the layer where it was dragged, and the document itself again after the release?
#[test]
fn a_costly_drag_shows_the_view_reduced_until_the_release() {
    use crate::canvas::testing;
    let m = egui::Modifiers::NONE;
    for (threshold, zoom) in [(false, None), (false, Some(1.0)), (true, None)] {
        let case = format!("threshold {threshold}, zoom {zoom:?}");
        let mut app = app_with(4000, 2000, "white");
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 1800, "y": 0, "width": 2200, "height": 2000})).unwrap();
        app.run("edit.fill", json!({"color": [1.0, 0.0, 0.0, 1.0]})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        if threshold {
            let layer = app.session.active().unwrap().active_layer.unwrap();
            app.run("layer.newAdjustmentLayer.threshold", json!({})).unwrap();
            app.run("layer.select", json!({"layer": layer.0})).unwrap();
        }
        app.ui.tool = crate::state::Tool::Move;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        testing::open_fitted(&mut app);
        testing::shown(&mut app);
        if let Some(zoom) = zoom {
            app.ui.views[0].zoom = zoom;
            testing::shown(&mut app);
        }
        let ctx = app.ctx().clone();
        // The composite's size, and whether it is white at two document points in view, 100 pixels apart.
        let look = |app: &mut PhotocraftApp| {
            let shown = testing::view(app).map(|view| (app.ui.views[0].zoom, crate::canvas::textures::visible_doc_rect(&view)));
            let source = CompositePrep::in_view(app, &ctx, 0, None, None, shown).unwrap().source(app);
            let (size, b) = (source.size(), source.bounds());
            let at = |x: i32| {
                let x = i64::from(x - b.x0) * i64::from(size.width) / i64::from(b.width());
                let y = i64::from(1000 - b.y0) * i64::from(size.height) / i64::from(b.height());
                read(&source, PixelRect::new(x as i32, y as i32, x as i32 + 1, y as i32 + 1), 1).pixels[0] == Color32::WHITE
            };
            (size, [at(1950), at(2050)])
        };
        let document = PixelSize::new(4000, 2000);
        assert_eq!(look(&mut app), (document, [false, false]), "{case}: before the drag");
        testing::press(&mut app, [2000.0, 1000.0], m);
        assert_eq!(look(&mut app).0, document, "{case}: a press changes nothing");
        // The layer's left edge goes from 1800 to 2000.
        testing::move_to(&mut app, [2100.0, 1000.0], m);
        testing::move_to(&mut app, [2200.0, 1000.0], m);
        let (size, white) = look(&mut app);
        assert_eq!(white, [true, false], "{case}: the layer is where it was dragged");
        if threshold {
            assert_eq!(size, document, "{case}: Threshold needs the document's own pixels");
        } else {
            assert!(size.width < 1500 && size.height < 1500, "{case}: about the size of the window, not {size:?}");
            let mut revision = |zoom| {
                let shown = Some((zoom, DRect::new(0, 0, 4000, 2000)));
                CompositePrep::in_view(&mut app, &ctx, 0, None, None, shown).unwrap().source(&app).revision()
            };
            assert_ne!(revision(0.5), revision(0.25), "{case}: the same area at another size");
            let part_size = |app: &mut PhotocraftApp| {
                let shown = Some((0.5, DRect::new(0, 0, 4000, 2000)));
                CompositePrep::in_view(app, &ctx, 0, None, None, shown).unwrap().source(app).size()
            };
            assert_eq!(part_size(&mut app), PixelSize::new(2000, 1000), "{case}: square pixels at 50 %");
            // A pixel twice as wide is one device pixel wide at 50 %: nothing to average away.
            app.ui.view.pixel_aspect = "anamorphic2To1".into();
            app.ui.view.pixel_aspect_correction = true;
            assert!(app.ui.view.display_aspect() >= 2.0, "{case}: the ratio is on");
            assert_eq!(part_size(&mut app), PixelSize::new(4000, 2000), "{case}: wide pixels at 50 %");
            app.ui.view.pixel_aspect_correction = false;
        }
        testing::release(&mut app, [2200.0, 1000.0], m);
        assert_eq!(look(&mut app), (document, [true, false]), "{case}: after the release");
    }
}

mod gpu_tests {
    use super::*;

    /// The proxy preview is the GPU canvas's: without a GPU a large document's adjustment previews through the CPU proxy,
    /// and the layer path shows nothing (`adjust_preview::cheap`).
    #[test]
    fn during_a_proxy_adjustment_the_overlay_reads_the_preview_and_the_composite_the_document() {
        let _gpu = photocraft_testkit::gpu_lock();
        let rs = match std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())) {
            Ok(rs) => rs,
            Err(error) if std::env::var_os("PHOTOCRAFT_REQUIRE_GPU_TESTS").is_some() => std::panic::resume_unwind(error),
            Err(_) => return,
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.set_wgpu(rs);
        app.run("file.new", json!({"width": 2400, "height": 2200, "background": "#808080"})).unwrap();
        let st = app.session.active().unwrap();
        assert!(crate::proxy::preview_factor(&st.doc, crate::proxy::reduced_previews(&app)) > 1, "large enough for a proxy preview");
        // Only the red channel shows: an opaque view over the composite.
        let view = &mut app.session.active_mut().unwrap().channel_view;
        view.set_color_visible(1, false);
        view.set_color_visible(2, false);
        let ctx = app.ctx().clone();
        let at = PixelRect::new(0, 0, 1, 1);
        let overlay_before = read(&OverlayPrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app), at, 1).pixels;
        let composite_before = read(&CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app), at, 1).pixels;
        let id = crate::adjust_dialog::open(&mut app, "image.adjustments.levels").unwrap();

        assert!(crate::adjust_dialog::apply_params(&mut app, id, &json!({"inBlack": 100})), "the dialog takes the black point");
        assert!(crate::adjust_preview::display_doc(&mut app, 0).is_some(), "the adjustment previews");
        let overlay = read(&OverlayPrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app), at, 1).pixels;
        let composite = read(&CompositePrep::new(&mut app, &ctx, 0, None, None).unwrap().source(&app), at, 1).pixels;
        assert_ne!(overlay, overlay_before, "the overlay shows the live preview");
        assert_eq!(composite, composite_before, "the composite shows the document");
    }
}

/// Other baked cells (another zoom) mix into the composite the source kept instead of compositing again, and what they
/// mix into follows the edits, whether or not a read saw them.
#[test]
fn other_cells_mix_into_the_kept_composite_and_follow_edits() {
    let mut app = app_with(16, 8, "transparent");
    let ctx = app.ctx().clone();
    let whole = PixelRect::new(0, 0, 16, 8);
    let cells = |zoom: f64| {
        let view = craft::behavior::CanvasView::new(egui::Rect::ZERO, Default::default(), zoom);
        BakedChecker::of(&view, 1.0, 8.0, [[255; 3], [204; 3]])
    };
    let prep = |app: &mut PhotocraftApp, zoom: f64, keep: bool| CompositePrep::over_checker(app, &ctx, 0, None, None, cells(zoom), keep).unwrap();
    let kept = |app: &mut PhotocraftApp, zoom: f64| read(&prep(app, zoom, true).source(app), whole, 1).pixels;
    let fresh = |app: &mut PhotocraftApp, zoom: f64| read(&prep(app, zoom, false).source(app), whole, 1).pixels;
    let fill = |app: &mut PhotocraftApp, x: i32, color: &str| {
        app.run("select.rect", json!({"x": x, "y": 1, "width": 3, "height": 3})).unwrap();
        app.run("edit.fill", json!({"color": color, "opacity": 50})).unwrap();
    };

    kept(&mut app, 1.0);
    let other = prep(&mut app, 2.0, true);
    let source = other.source(&app);
    let area = photocraft_geom::Rect::new(0, 0, 16, 8);
    assert!(source.unmixed.unwrap().lock().unwrap().copy(area, 1).is_some(), "the other cells need no new composite");

    fill(&mut app, 2, "#ff0000");
    assert_eq!(kept(&mut app, 2.0), fresh(&mut app, 2.0), "an edit no read followed");

    let before = prep(&mut app, 2.0, true).source(&app).revision();
    fill(&mut app, 9, "#0000ff");
    let next = prep(&mut app, 2.0, true);
    let source = next.source(&app);
    let damage = source.damage(before).expect("the edit's damage is known");
    read(&source, damage, 1);
    assert_eq!(kept(&mut app, 4.0), fresh(&mut app, 4.0), "an edit read as damage");
}
