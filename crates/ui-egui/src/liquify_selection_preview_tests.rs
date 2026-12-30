//! #30784: with a selection, Liquify's workspace shows only the selected pixels' bounding box: the picture, the
//! freeze mask, the mesh and the backdrop start at its corner, and strokes on the picture land where they would on
//! the document. Without a selection, and for a smart filter edited again, the whole canvas is shown.

use craft::behavior::PixelSize;
use craft::imaging::ui::liquify::{LiquifySettings, LiquifySource, LiquifyStroke, LiquifyTool, MeshSize};
use craft::ui::canvas::{PixelRect, RasterSource};
use egui::{Color32, ColorImage};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::liquify_ui::{describe, record_stroke, shown_source};

const KEY: &str = "filter.liquify";
const SIDE: i32 = 240;

/// A document of `SIDE` px with a checkered layer, so any warp shows.
fn app_with_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": SIDE, "height": SIDE, "depth": 8})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            let s = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let v = ((x / 6 + y / 6) % 2) as f32;
                    s.write_pixel(x, y, &[v, 0.3, 1.0 - v, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
    app
}

fn select(app: &mut PhotocraftApp, x: i32, y: i32, w: i32, h: i32) {
    app.session.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
}

fn open_ws(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::liquify_ui::open(app, &ctx).unwrap();
    crate::canvas::testing::frame(app);
}

/// A request to the open workspace, then a frame so the app applies what it produced.
fn ctl(app: &mut PhotocraftApp, v: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    let r = crate::control::dialogs::workspace_ui(app, &ctx, KEY, &v);
    crate::canvas::testing::frame(app);
    r
}

fn source(app: &PhotocraftApp) -> crate::liquify_ui::PcLiquifySource {
    shown_source(app).expect("the Liquify workspace is open")
}

/// `region` of `raster` at one texel per pixel.
fn read(raster: &dyn RasterSource, region: PixelRect) -> Vec<Color32> {
    let mut out = ColorImage::filled([region.width() as usize, region.height() as usize], Color32::TRANSPARENT);
    raster.read(region, 1, &mut out);
    out.pixels
}

fn layer_pixels(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, SIDE, SIDE))
}

/// A Forward Warp with the default brush through `points`, as the workspace records it.
fn warp(points: &[[f64; 2]]) -> LiquifyStroke {
    let brush = LiquifySettings::default().brush;
    LiquifyStroke::new(LiquifyTool::ForwardWarp, &brush, points.iter().map(|p| [p[0], p[1], 1.0]).collect())
}

/// The command's pixels for `stroke` (document coordinates) with the selection at `sel`: what OK applied before.
fn command_pixels(sel: [i32; 4], stroke: &LiquifyStroke) -> Vec<f32> {
    let mut app = app_with_layer();
    select(&mut app, sel[0], sel[1], sel[2], sel[3]);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let cell = photocraft_algo::liquify::auto_cell(Rect::new(0, 0, SIDE, SIDE));
    let s = photocraft_algo::liquify::LiquifyStroke {
        tool: photocraft_algo::liquify::LiquifyTool::ForwardWarp,
        size: stroke.size,
        density: stroke.density,
        pressure: stroke.pressure,
        rate: stroke.rate,
        points: stroke.points.iter().map(|p| p.to_vec()).collect(),
        amount: stroke.amount,
    };
    let s = serde_json::to_value(s).unwrap();
    app.run("filter.liquify", json!({"strokes": [s], "meshSize": cell, "layer": layer.0})).unwrap();
    layer_pixels(&app)
}

#[test]
fn with_a_selection_the_picture_is_the_selected_box() {
    let mut app = app_with_layer();
    select(&mut app, 40, 40, 160, 160);
    open_ws(&mut app);
    let shown = source(&app);
    assert_eq!(shown.picture().size(), PixelSize::new(160, 160), "the picture is the selection's box");
    let cropped = read(shown.picture(), PixelRect::new(0, 0, 160, 160));
    ctl(&mut app, json!({"cancel": true})).unwrap();

    // The same pixels as the whole canvas shows at 40, 40 without a selection.
    let mut whole = app_with_layer();
    open_ws(&mut whole);
    let shown = source(&whole);
    assert_eq!(shown.picture().size(), PixelSize::new(SIDE as u32, SIDE as u32), "no selection: the whole canvas");
    assert!(cropped == read(shown.picture(), PixelRect::new(40, 40, 200, 200)), "the box shows the document's pixels under it");
}

#[test]
fn the_box_is_the_selected_pixels_inside_the_canvas() {
    for (sel, expected) in [([200, 180, 100, 100], [40, 60]), ([-30, 10, 50, 20], [20, 20])] {
        let mut app = app_with_layer();
        select(&mut app, sel[0], sel[1], sel[2], sel[3]);
        open_ws(&mut app);
        assert_eq!(source(&app).picture().size(), PixelSize::new(expected[0], expected[1]), "selection {sel:?}");
    }
}

/// A stroke drawn on the cropped picture lands under the pointer: OK gives the pixels the command gives for the same
/// stroke in document coordinates, also with the selection away from the top left corner.
#[test]
fn a_stroke_on_the_picture_lands_under_the_pointer() {
    for sel in [[40, 40, 160, 160], [61, 37, 120, 150]] {
        let (ox, oy) = (f64::from(sel[0]), f64::from(sel[1]));
        let document = [[100.0, 110.0], [115.0, 112.0], [130.0, 110.0]];
        let mut app = app_with_layer();
        select(&mut app, sel[0], sel[1], sel[2], sel[3]);
        open_ws(&mut app);
        let before = layer_pixels(&app);
        let on_picture: Vec<[f64; 3]> = document.iter().map(|p| [p[0] - ox, p[1] - oy, 1.0]).collect();
        record_stroke(&mut app, &on_picture);
        crate::canvas::testing::frame(&mut app);
        ctl(&mut app, json!({"commit": true})).unwrap();
        let applied = layer_pixels(&app);
        assert_ne!(applied, before, "{sel:?}: the stroke warped the layer");
        assert!(applied == command_pixels(sel, &warp(&document)), "{sel:?}: the stroke landed where it was drawn");
        assert!(app.session.active().unwrap().doc.selection.is_some(), "{sel:?}: the selection is kept after OK");
    }
}

/// The picture's damage after a stroke is in the picture's coordinates, around where the stroke is on the picture.
#[test]
fn damage_is_reported_in_picture_coordinates() {
    let mut app = app_with_layer();
    select(&mut app, 100, 100, 120, 120);
    open_ws(&mut app);
    let picture = source(&app);
    let since = picture.picture().revision();
    // At document 120, 120: picture 20, 20.
    ctl(&mut app, json!({"stroke": warp(&[[120.0, 120.0], [124.0, 120.0]])})).unwrap();
    let damage = picture.picture().damage(since).expect("the change is in the ring");
    assert!(!damage.is_empty());
    assert!(damage.x0 <= 22 && damage.x1 > 22 && damage.y0 <= 20 && damage.y1 > 20, "the damage {damage:?} covers the stroke on the picture");
    assert!(damage.x0 < 60 && damage.y0 < 60, "the damage {damage:?} is not moved by the selection's corner");
}

/// Strokes sent through automation keep using document coordinates.
#[test]
fn automation_strokes_stay_in_document_coordinates() {
    let sel = [61, 37, 120, 150];
    let document = [[100.0, 110.0], [115.0, 112.0], [130.0, 110.0]];
    let mut app = app_with_layer();
    select(&mut app, sel[0], sel[1], sel[2], sel[3]);
    open_ws(&mut app);
    ctl(&mut app, json!({"stroke": warp(&document)})).unwrap();
    ctl(&mut app, json!({"commit": true})).unwrap();
    assert!(layer_pixels(&app) == command_pixels(sel, &warp(&document)), "the automation stroke landed at its document points");
}

/// The mesh covers the picture, in its coordinates.
#[test]
fn the_mesh_covers_the_cropped_picture() {
    let mut app = app_with_layer();
    select(&mut app, 50, 70, 100, 80);
    open_ws(&mut app);
    let mesh = source(&app).mesh(MeshSize::Medium).expect("a mesh");
    let (x0, x1) = mesh.points.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
    let (y0, y1) = mesh.points.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
    assert_eq!((x0, y0), (0.0, 0.0), "the mesh starts at the picture's corner");
    assert!((100.0..103.0).contains(&x1) && (80.0..83.0).contains(&y1), "the mesh ends at the picture's far edge: {x1}, {y1}");
}

/// The freeze mask texel of picture pixel (`x`, `y`).
fn mask_at(shown: &crate::liquify_ui::PcLiquifySource, x: i32, y: i32) -> u8 {
    let (mask, texel) = shown.freeze_mask().expect("a freeze mask");
    let t = texel as i32;
    let mut out = ColorImage::filled([1, 1], Color32::TRANSPARENT);
    mask.read(PixelRect::new(x / t, y / t, x / t + 1, y / t + 1), 1, &mut out);
    out.pixels[0].a()
}

/// The freeze mask lines up with the cropped picture: each picture pixel shows what the whole canvas shows under it,
/// with the selection's corner on and off the field's grid.
#[test]
fn the_freeze_mask_lines_up_with_the_cropped_picture() {
    let brush = LiquifySettings::default().brush;
    let freeze = LiquifyStroke::new(LiquifyTool::Freeze, &brush, vec![[100.0, 100.0, 1.0], [120.0, 104.0, 1.0]]);
    let mut whole = app_with_layer();
    open_ws(&mut whole);
    ctl(&mut whole, json!({"stroke": freeze})).unwrap();
    let full = source(&whole);
    for sel in [[40, 40, 140, 140], [41, 43, 140, 140]] {
        let mut app = app_with_layer();
        select(&mut app, sel[0], sel[1], sel[2], sel[3]);
        open_ws(&mut app);
        ctl(&mut app, json!({"stroke": freeze})).unwrap();
        let shown = source(&app);
        let mut frozen = 0;
        for y in 0..140 {
            for x in 0..140 {
                let a = mask_at(&shown, x, y);
                frozen += usize::from(a > 0);
                assert_eq!(a, mask_at(&full, x + sel[0], y + sel[1]), "{sel:?}: picture pixel {x}, {y}");
            }
        }
        assert!(frozen > 0, "{sel:?}: the freeze shows");
    }
}

/// The backdrop lines up with the cropped picture.
#[test]
fn the_backdrop_lines_up_with_the_cropped_picture() {
    let mut whole = app_with_layer();
    open_ws(&mut whole);
    ctl(&mut whole, json!({"showBackdrop": true})).unwrap();
    crate::canvas::testing::frame(&mut whole);
    let full = source(&whole);
    let full = read(full.backdrop().expect("a backdrop"), PixelRect::new(61, 37, 181, 187));
    let mut app = app_with_layer();
    select(&mut app, 61, 37, 120, 150);
    open_ws(&mut app);
    ctl(&mut app, json!({"showBackdrop": true})).unwrap();
    crate::canvas::testing::frame(&mut app);
    let shown = source(&app);
    let backdrop = shown.backdrop().expect("a backdrop");
    assert_eq!(backdrop.size(), PixelSize::new(120, 150), "the backdrop is the picture's size");
    assert!(read(backdrop, PixelRect::new(0, 0, 120, 150)) == full, "the backdrop shows the document under the picture");
}

/// A smart filter's warp edited again shows the whole canvas, whatever is selected.
#[test]
fn a_smart_filter_edited_again_shows_the_whole_canvas() {
    let mut app = app_with_layer();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let stroke = json!({"tool": "forwardWarp", "size": 40, "points": [[40.0, 40.0, 1.0], [48.0, 41.0, 1.0]]});
    app.run("filter.liquify", json!({"strokes": [stroke], "meshSize": 3.0})).unwrap();
    select(&mut app, 40, 40, 100, 100);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let ctx = app.ctx().clone();
    crate::liquify_ui::open_smart_filter(&mut app, &ctx, layer, 0).unwrap();
    crate::canvas::testing::frame(&mut app);
    assert_eq!(source(&app).picture().size(), PixelSize::new(SIDE as u32, SIDE as u32));
    assert_eq!(describe(&app).unwrap()["strokes"], json!(1));
}
