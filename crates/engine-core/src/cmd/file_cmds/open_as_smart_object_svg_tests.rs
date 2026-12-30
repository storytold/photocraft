//! File › Open as Smart Object… with a size for an SVG (#28429): width, height, resolution and mode
//! give the new document its size and the drawing is rendered from the SVG at that size.

use super::*;
use photocraft_color::ColorMode;
use photocraft_geom::Rect;

/// The issue's test file: a 100 × 60 page, a red rectangle at 0,0 to 50,60 and a blue circle at 75,30 with radius 20.
const DRAWING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60" viewBox="0 0 100 60"><rect width="50" height="60" fill="#f00"/><circle cx="75" cy="30" r="20" fill="#00f"/></svg>"##;

fn write(name: &str, bytes: &[u8]) -> String {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("photocraft-open-as-so-svg-{}-{id}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

/// Opens the test file with `params` added, returning the session and the reply.
fn open(params: Value) -> (Session, Result<Value>) {
    let path = write("drawing.svg", DRAWING.as_bytes());
    let mut p = json!({"path": path});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), params.as_object()) {
        p.extend(extra.clone());
    }
    let mut s = crate::session();
    let r = s.execute(CMD, p);
    (s, r)
}

fn doc(s: &Session) -> &Document {
    &s.active().expect("a document opened").doc
}

/// The bounds of what the document's one layer, an embedded smart object, draws.
fn layer_bounds(d: &Document) -> Rect {
    assert_eq!(d.layers.len(), 1, "one layer");
    let LayerContent::Smart(so) = &d.layers[0].content else { panic!("the layer is not a smart object") };
    assert!(matches!(so.source, SmartSource::Embedded { .. }), "an embedded smart object");
    so.cache.as_ref().expect("the smart object has pixels").content_bounds()
}

fn near(b: Rect, want: Rect, slack: i32) -> bool {
    [(b.x0, want.x0), (b.y0, want.y0), (b.x1, want.x1), (b.y1, want.y1)].iter().all(|(a, b)| (a - b).abs() <= slack)
}

/// 300 ppi gives 417 × 250 px (one SVG unit is 1/72 inch), RGB, with the drawing over the whole document: the layer
/// ends where the circle ends, as the reference application's does (0,0 to 397,250).
#[test]
fn an_svg_at_300_ppi_opens_at_417_by_250_pixels() {
    let (s, r) = open(json!({"resolution": 300}));
    let r = r.unwrap();
    let d = doc(&s);
    assert_eq!((d.size.width, d.size.height), (417, 250), "{r}");
    assert_eq!(d.resolution_dpi, 300.0);
    assert_eq!(d.mode, ColorMode::Rgb);
    let b = layer_bounds(d);
    assert!(near(b, Rect::new(0, 0, 397, 250), 1), "{b:?}");
    let picture = photocraft_compose::flatten(d);
    let red = picture.get(100, 125);
    let blue = picture.get(312, 125);
    assert!(red[0] > 0.99 && red[2] < 0.01 && red[3] > 0.99, "the rectangle: {red:?}");
    assert!(blue[2] > 0.99 && blue[0] < 0.01 && blue[3] > 0.99, "the circle: {blue:?}");
    assert!(picture.get(410, 10)[3] < 0.01, "clear outside the drawing");
}

/// 144 ppi gives 200 × 120 px, layer 0,0 to 190,120. The edge of the rectangle at x = 100 is sharp: the drawing is
/// rendered from the SVG at twice its size, not enlarged from 100 × 60 pixels.
#[test]
fn an_svg_at_144_ppi_opens_at_200_by_120_pixels_rendered_sharp() {
    let (s, r) = open(json!({"resolution": 144}));
    r.unwrap();
    let d = doc(&s);
    assert_eq!((d.size.width, d.size.height, d.resolution_dpi), (200, 120, 144.0));
    let b = layer_bounds(d);
    assert!(near(b, Rect::new(0, 0, 190, 120), 1), "{b:?}");
    let picture = photocraft_compose::flatten(d);
    let (inside, outside) = (picture.get(99, 60), picture.get(100, 60));
    assert!(inside[0] > 0.99 && inside[3] > 0.99, "the last column of the rectangle is solid red: {inside:?}");
    assert!(outside[3] < 0.01, "the next column is clear: {outside:?}");
}

/// The document has the mode asked for.
#[test]
fn an_svg_opens_in_the_mode_asked_for() {
    for (mode, want) in [("rgb", ColorMode::Rgb), ("grayscale", ColorMode::Grayscale), ("cmyk", ColorMode::Cmyk), ("lab", ColorMode::Lab)] {
        let (s, r) = open(json!({"resolution": 144, "mode": mode}));
        r.unwrap_or_else(|e| panic!("{mode}: {e}"));
        let d = doc(&s);
        assert_eq!((d.mode, d.size.width, d.size.height), (want, 200, 120), "{mode}");
        assert!(!layer_bounds(d).is_empty(), "{mode}: the smart object draws");
    }
}

/// A width or height alone keeps the drawing's proportions; both together are taken as they are.
#[test]
fn a_side_left_out_follows_the_drawings_proportions() {
    for (params, want) in [
        (json!({"width": 500}), (500, 300, 72.0)),
        (json!({"height": 30, "resolution": 300}), (50, 30, 300.0)),
        (json!({"width": 300, "height": 100}), (300, 100, 72.0)),
    ] {
        let (s, r) = open(params.clone());
        r.unwrap_or_else(|e| panic!("{params}: {e}"));
        let d = doc(&s);
        assert_eq!((d.size.width, d.size.height, d.resolution_dpi), want, "{params}");
        let b = layer_bounds(d);
        assert!(b.x1 > i32::try_from(want.0).unwrap() * 3 / 4, "{params}: the drawing is stretched over the document, {b:?}");
    }
}

/// Without the new parameters the SVG opens as before: its own size at 72 ppi.
#[test]
fn without_a_size_an_svg_opens_at_its_own_size() {
    for params in [json!({}), json!({"antiAlias": true}), json!({"width": null, "mode": null})] {
        let (s, r) = open(params.clone());
        r.unwrap_or_else(|e| panic!("{params}: {e}"));
        let d = doc(&s);
        assert_eq!((d.size.width, d.size.height, d.resolution_dpi, d.mode), (100, 60, 72.0, ColorMode::Rgb), "{params}");
    }
}

/// A size, resolution or mode that is not valid, or a size too large to render, is an error and opens no document.
#[test]
fn a_bad_size_is_an_error_and_opens_nothing() {
    for params in [
        json!({"width": 0}),
        json!({"height": 300_001}),
        json!({"width": 12.5}),
        json!({"width": "wide"}),
        json!({"resolution": 0}),
        json!({"resolution": -72}),
        json!({"resolution": 30_001}),
        json!({"resolution": "high"}),
        json!({"mode": "indexed"}),
        json!({"mode": 3}),
        json!({"antiAlias": "yes"}),
        json!({"antiAlias": false}),
        json!({"width": 300_000, "height": 300_000}),
        json!({"resolution": 30_000}),
    ] {
        let (s, r) = open(params.clone());
        assert!(r.is_err(), "{params}: {r:?}");
        assert!(s.documents().is_empty(), "{params}: no document");
    }
}

/// A file that is not an SVG opens as before, whatever size the parameters ask for.
#[test]
fn a_file_that_is_not_an_svg_ignores_the_size() {
    let img = photocraft_codecs::Image::from_u8(8, 6, photocraft_codecs::ChannelLayout::Rgb, vec![200; 8 * 6 * 3]).unwrap();
    let png = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let path = write("small.png", &png);
    let mut s = crate::session();
    s.execute(CMD, json!({"path": path, "resolution": 300, "width": 50, "mode": "cmyk"})).unwrap();
    let d = doc(&s);
    assert_eq!((d.size.width, d.size.height, d.resolution_dpi, d.mode), (8, 6, 72.0, ColorMode::Rgb));
}

/// The parameters are read before the file: a bad value is refused for a file that is not there too.
#[test]
fn the_size_is_checked_before_the_file_is_read() {
    assert_eq!(SvgSize::from_params(&json!({"path": "x.svg"})).unwrap(), None);
    let size = SvgSize::from_params(&json!({"resolution": 300})).unwrap().unwrap();
    assert_eq!(size.pixels((100.0, 60.0)).unwrap(), photocraft_geom::Size::new(417, 250));
    assert!(size.pixels((0.0, 60.0)).is_err() && size.pixels((f64::NAN, 60.0)).is_err());
    let mut s = crate::session();
    let e = s.execute(CMD, json!({"path": "/no/such/file.svg", "width": 0})).unwrap_err();
    assert!(e.to_string().contains("width"), "{e}");
}

/// Review of #35165: a file that is not an SVG also ignores size values the SVG path would refuse.
#[test]
fn a_file_that_is_not_an_svg_ignores_values_an_svg_would_refuse() {
    let img = photocraft_codecs::Image::from_u8(8, 6, photocraft_codecs::ChannelLayout::Rgb, vec![200; 8 * 6 * 3]).unwrap();
    let png = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let path = write("refused.png", &png);
    for extra in [json!({"antiAlias": false}), json!({"width": 0}), json!({"resolution": "high"}), json!({"mode": "indexed"})] {
        let mut p = json!({"path": path});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let mut s = crate::session();
        s.execute(CMD, p.clone()).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(doc(&s).size, photocraft_geom::Size::new(8, 6), "{p}");
    }
}

/// Review of #35165: a width and height whose product is over the renderer's 24 MP budget are refused as bad
/// parameters before the file is read.
#[test]
fn a_size_over_the_pixel_budget_is_refused_before_the_file_is_read() {
    let mut s = crate::session();
    let e = s.execute(CMD, json!({"path": "/no/such/file.svg", "width": 300_000, "height": 300_000})).unwrap_err();
    assert!(matches!(e, EngineError::BadParams { .. }), "{e:?}");
    assert!(s.execute(CMD, json!({"path": "/no/such/file.svg", "width": 6000, "height": 4000})).is_err_and(|e| !matches!(e, EngineError::BadParams { .. })));
    let size = SvgSize::from_params(&json!({"width": 6000})).unwrap().unwrap();
    assert!(size.pixels((100.0, 60.0)).is_ok(), "6000 x 3600 fits");
    assert!(size.pixels((100.0, 200.0)).is_err(), "6000 x 12000 is over the budget");
}

/// Review of #35165: a compressed SVG opened at a size is a vector smart object, drawn from the SVG at that size, as
/// the plain SVG is.
#[test]
fn an_svgz_at_a_size_is_drawn_as_the_svg_is() {
    let gz = {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, DRAWING.as_bytes()).unwrap();
        encoder.finish().unwrap()
    };
    let (plain, _) = open(json!({"resolution": 144}));
    let path = write("drawing.svgz", &gz);
    let mut s = crate::session();
    s.execute(CMD, json!({"path": path, "resolution": 144})).unwrap();
    let LayerContent::Smart(so) = &doc(&s).layers[0].content else { panic!("not a smart object") };
    assert!(so.svgz_as_vector, "the SVGZ is drawn as a vector");
    assert_eq!(layer_bounds(doc(&s)), layer_bounds(doc(&plain)));
}
