//! Artboards to Files and Artboards to PDF › Include Overlapping Areas (#22400): a layer outside
//! every artboard (an adjustment layer over all boards, a picture laid across them) that sits above
//! an exported board in the Layers panel shows in the board's file as it does on the canvas, cut to
//! the board; Artboard Content Only still leaves it out, and so do loose layers below the board,
//! hidden ones, ones that miss the board and ones clipped to a base the file leaves out.

use super::*;
use photocraft_geom::Rect;

const RED: [u8; 3] = [220, 30, 30];
const GREEN: [u8; 3] = [30, 160, 30];

/// 800 x 400, transparent, bottom to top `Red Board` 0,0-200,150 (pixel layer `Red` at
/// 20,20-120,100) and `Green Board` 300,0-500,150 (pixel layer `Green` at 320,20-420,100), both
/// white and apart from each other.
fn session() -> (Session, [u64; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 400, "depth": 8, "background": "transparent"})).unwrap();
    let board =
        |s: &mut Session, name: &str, rect: [i64; 4]| s.execute("layer.new.artboard", json!({"rect": rect, "name": name})).unwrap()["layer"].as_u64().unwrap();
    let red = board(&mut s, "Red Board", [0, 0, 200, 150]);
    let green = board(&mut s, "Green Board", [300, 0, 200, 150]);
    paint(&mut s, red, "Red", Rect::new(20, 20, 120, 100), RED);
    paint(&mut s, green, "Green", Rect::new(320, 20, 420, 100), GREEN);
    (s, [red, green])
}

/// A pixel layer `name` of `color` over `rect`, on top of board `board`'s layers.
fn paint(s: &mut Session, board: u64, name: &str, rect: Rect, color: [u8; 3]) {
    s.edit(name, |doc, _| {
        let l = pixels(doc, name, rect, color);
        doc.layer_mut(LayerId(board)).unwrap().children_mut().unwrap().push(l);
        Ok(())
    })
    .unwrap();
}

/// A pixel layer `name` of `color` over `rect` in `doc`'s pixel format.
fn pixels(doc: &Document, name: &str, rect: Rect, color: [u8; 3]) -> Layer {
    let fmt = doc.pixel_format();
    let mut l = Layer::raster(name, fmt);
    let [r, g, b] = color.map(|c| f32::from(c) / 255.0);
    l.surface_mut().unwrap().fill_rect(rect, &photocraft_raster::from_rgba(&fmt, [r, g, b, 1.0]));
    l
}

/// Puts loose layer `l` (in no artboard) at the top of the Layers panel.
fn add_on_top(s: &mut Session, l: Layer) {
    s.edit("Loose", |doc, _| {
        doc.layers.push(l);
        Ok(())
    })
    .unwrap();
}

fn invert() -> Layer {
    Layer::new("Invert", LayerContent::Adjustment(photocraft_doc::Adjustment::Invert))
}

struct Out(std::path::PathBuf);

impl Out {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("photocraft-loose-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Out(dir)
    }
    fn dir(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
    fn pdf(&self) -> String {
        self.0.join("boards.pdf").to_string_lossy().into_owned()
    }
}

impl Drop for Out {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Exports board `board` through Artboards to Files with `extra` params and reads the one file back.
fn export(s: &mut Session, out: &Out, board: u64, extra: Value) -> Document {
    let mut p = json!({"dir": out.dir(), "prefix": "", "artboards": [board]});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    let format = p.get("format").and_then(Value::as_str).unwrap_or("png").to_string();
    let r = s.execute("file.export.artboardsToFiles", p).unwrap();
    let files = r["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{r}");
    let path = files[0].as_str().unwrap();
    photocraft_io::import(&format!("x.{format}"), &std::fs::read(path).unwrap()).unwrap().document
}

/// The composite pixel of `d` at (x, y) as 8-bit RGBA.
fn px(d: &Document, x: i32, y: i32) -> [u8; 4] {
    let flat = photocraft_compose::flatten(d);
    let w = d.size.width as usize;
    flat.px[y as usize * w + x as usize].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// A document's composite, flattened once for reading many pixels.
struct Flat(Vec<[f32; 4]>, usize);

impl Flat {
    fn of(d: &Document) -> Self {
        Flat(photocraft_compose::flatten(d).into_px(), d.size.width as usize)
    }
    /// The pixel at (x, y) as 8-bit RGBA, as [`px`] reads it.
    fn px(&self, x: i32, y: i32) -> [u8; 4] {
        self.0[y as usize * self.1 + x as usize].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

/// The source document's composite pixel at (x, y).
fn source_px(s: &Session, x: i32, y: i32) -> [u8; 4] {
    px(&s.active().unwrap().doc, x, y)
}

fn rgb(p: [u8; 4]) -> [u8; 3] {
    [p[0], p[1], p[2]]
}

fn names(layers: &[Layer]) -> Vec<&str> {
    layers.iter().map(|l| l.name.as_str()).collect()
}

/// The issue's document: an adjustment layer above both boards, outside them, changes both on
/// the canvas, and each board's file (PNG and layered PSD) shows it the same way.
#[test]
fn an_adjustment_over_all_boards_shows_in_each_boards_file() {
    let (mut s, [red, green]) = session();
    add_on_top(&mut s, invert());
    // Board pixels in source coordinates: inside the coloured layer and on the white background.
    let red_points = [(50, 50), (10, 140), (150, 120)];
    let green_points = [(350, 50), (310, 140), (450, 120)];
    assert_ne!(rgb(source_px(&s, 50, 50)), RED, "the canvas inverts Red");
    assert_ne!(rgb(source_px(&s, 350, 50)), GREEN, "the canvas inverts Green");
    let out = Out::new("adjustment");
    for format in ["png", "psd"] {
        let f = export(&mut s, &out, red, json!({"format": format}));
        assert_eq!((f.size.width, f.size.height), (200, 150), "{format}");
        for (x, y) in red_points {
            assert_eq!(px(&f, x, y), source_px(&s, x, y), "{format}: Red Board at ({x},{y})");
        }
        let f = export(&mut s, &out, green, json!({"format": format}));
        for (x, y) in green_points {
            assert_eq!(px(&f, x - 300, y), source_px(&s, x, y), "{format}: Green Board at ({x},{y})");
        }
    }
    let psd = export(&mut s, &out, red, json!({"format": "psd"}));
    assert_eq!(names(&psd.layers), ["Red Board", "Invert"], "the adjustment stays a layer above the board");
    assert!(matches!(psd.layers[1].content, LayerContent::Adjustment(_)));
}

/// Artboard Content Only is the board on its own: the outside adjustment stays out of its file.
#[test]
fn artboard_content_only_leaves_the_outside_adjustment_out() {
    let (mut s, [red, _]) = session();
    add_on_top(&mut s, invert());
    let out = Out::new("content-only");
    let f = export(&mut s, &out, red, json!({"content": "artboard"}));
    assert_eq!(rgb(px(&f, 50, 50)), RED);
    assert_eq!(rgb(px(&f, 10, 140)), [255, 255, 255]);
    let psd = export(&mut s, &out, red, json!({"content": "artboard", "format": "psd"}));
    assert_eq!(names(&psd.layers), ["Red Board"]);
}

/// A loose picture laid across both boards shows on each, cut to that board.
#[test]
fn a_loose_picture_across_two_boards_is_cut_to_each_board() {
    let (mut s, [red, green]) = session();
    let across = pixels(&s.active().unwrap().doc, "Across", Rect::new(150, 60, 350, 80), [30, 30, 220]);
    add_on_top(&mut s, across);
    let out = Out::new("across");
    for format in ["png", "psd"] {
        let f = export(&mut s, &out, red, json!({"format": format}));
        for (x, y) in [(160, 70), (140, 70), (190, 90)] {
            assert_eq!(px(&f, x, y), source_px(&s, x, y), "{format}: Red Board at ({x},{y})");
        }
        let f = export(&mut s, &out, green, json!({"format": format}));
        for (x, y) in [(340, 70), (360, 70), (310, 90)] {
            assert_eq!(px(&f, x - 300, y), source_px(&s, x, y), "{format}: Green Board at ({x},{y})");
        }
    }
    let psd = export(&mut s, &out, red, json!({"format": "psd"}));
    assert_eq!(names(&psd.layers), ["Red Board", "Across"]);
    let cut = photocraft_compose::bounds::content_bounds(psd.layers[1].surface().unwrap());
    assert!(Rect::new(0, 0, 200, 150).contains_rect(&cut), "cut to the board: {cut:?}");
    let psd = export(&mut s, &out, green, json!({"format": "psd"}));
    let cut = photocraft_compose::bounds::content_bounds(psd.layers[1].surface().unwrap());
    assert!(Rect::new(0, 0, 200, 150).contains_rect(&cut), "cut to the board: {cut:?}");
}

/// What the canvas does not composite over the board stays out of its file: a loose layer below
/// it, a hidden adjustment above it, a picture beside it, and a fill clipped to that picture (in
/// the file it would clip to nothing, or to the board, and cover it).
#[test]
fn loose_layers_that_do_not_change_the_board_stay_out() {
    let (mut s, [red, _]) = session();
    s.edit("Below", |doc, _| {
        let below = pixels(doc, "Below", Rect::new(0, 0, 800, 400), [30, 30, 220]);
        doc.layers.insert(0, below);
        Ok(())
    })
    .unwrap();
    let mut hidden = invert();
    hidden.visible = false;
    add_on_top(&mut s, hidden);
    let beside = pixels(&s.active().unwrap().doc, "Beside", Rect::new(600, 200, 650, 250), [30, 30, 220]);
    add_on_top(&mut s, beside);
    let mut clipped = Layer::new("Clipped", LayerContent::Fill(photocraft_doc::Fill::Solid(Color::rgb(0.0, 1.0, 0.0))));
    clipped.clipped = true;
    add_on_top(&mut s, clipped);
    assert_eq!(rgb(source_px(&s, 50, 50)), RED, "nothing changes Red Board on the canvas");
    let out = Out::new("left-out");
    for format in ["png", "psd"] {
        let f = export(&mut s, &out, red, json!({"format": format}));
        for (x, y) in [(50, 50), (10, 140)] {
            assert_eq!(px(&f, x, y), source_px(&s, x, y), "{format} at ({x},{y})");
        }
    }
    let psd = export(&mut s, &out, red, json!({"format": "psd"}));
    assert_eq!(names(&psd.layers), ["Red Board"]);
}

/// Include Artboard Name's border is the Canvas Extension colour, also when an outside adjustment
/// over the board, which reaches past it, comes into the file.
#[test]
fn the_name_border_keeps_its_colour_under_an_outside_adjustment() {
    let (mut s, [red, _]) = session();
    add_on_top(&mut s, invert());
    let out = Out::new("name");
    let f = export(&mut s, &out, red, json!({"includeName": true}));
    // A border of (200 + 150) / 20 = 18 px on each side.
    assert_eq!((f.size.width, f.size.height), (236, 186));
    assert_eq!(px(&f, 18 + 50, 18 + 50), source_px(&s, 50, 50), "the board, inverted as on the canvas");
    for (x, y) in [(0, 0), (235, 185), (5, 100), (230, 100)] {
        assert_eq!(rgb(px(&f, x, y)), [255, 255, 255], "the default white border at ({x},{y})");
    }
}

/// The JPEG image of every page in a PDF written by [`raster_pdf`], decoded.
fn pdf_pages(pdf: &[u8]) -> Vec<Document> {
    let key = b"/DCTDecode /Length ";
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = pdf[at..].windows(key.len()).position(|w| w == key) {
        let start = at + i + key.len();
        let digits = pdf[start..].iter().take_while(|b| b.is_ascii_digit()).count();
        let len: usize = std::str::from_utf8(&pdf[start..start + digits]).unwrap().parse().unwrap();
        let data = start + digits + b" >>\nstream\n".len();
        out.push(photocraft_io::import("page.jpg", &pdf[data..data + len]).unwrap().document);
        at = data + len;
    }
    out
}

/// Within JPEG tolerance.
fn near(got: [u8; 3], want: [u8; 3]) -> bool {
    got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 8)
}

/// Artboards to PDF follows the same choice: the page shows the outside adjustment with Include
/// Overlapping Areas and leaves it out with Artboard Content Only.
#[test]
fn an_artboards_to_pdf_page_shows_the_outside_adjustment_too() {
    let (mut s, [red, _]) = session();
    add_on_top(&mut s, invert());
    let inverted = rgb(source_px(&s, 50, 50));
    let out = Out::new("pdf");
    for (content, want) in [("overlapping", inverted), ("artboard", RED)] {
        let p = json!({"path": out.pdf(), "artboards": [red], "quality": 12, "content": content});
        let r = s.execute("file.export.artboardsToPdf", p).unwrap();
        assert_eq!(r["pages"], 1, "{r}");
        let pages = pdf_pages(&std::fs::read(out.pdf()).unwrap());
        assert_eq!(pages.len(), 1, "{content}");
        let got = rgb(px(&pages[0], 50, 50));
        assert!(near(got, want), "{content}: got {got:?}, want {want:?}");
    }
}

/// Each channel within 2 levels: a fill's cached rendering against the compositor's.
fn close(got: [u8; 4], want: [u8; 4]) -> bool {
    got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 2)
}

/// A black-to-white linear gradient fill layer, left to right, laid out on the canvas.
fn gradient_fill() -> Layer {
    let stops = vec![(0.0, Color::rgb(0.0, 0.0, 0.0)), (1.0, Color::rgb(1.0, 1.0, 1.0))];
    let f = photocraft_doc::Fill::gradient(stops, 0.0, 1.0, photocraft_doc::GradientStyle::Linear, false);
    Layer::new("Gradient", LayerContent::Fill(f))
}

/// A gradient fill layer over all boards runs across the whole canvas, and each board's file
/// shows its own stretch of it, not the whole gradient again on the board.
#[test]
fn a_loose_gradient_keeps_its_canvas_layout_in_each_boards_file() {
    let (mut s, [red, green]) = session();
    add_on_top(&mut s, gradient_fill());
    assert_ne!(source_px(&s, 10, 140), source_px(&s, 490, 140), "the gradient runs across the canvas");
    let out = Out::new("gradient");
    for format in ["png", "psd"] {
        let f = export(&mut s, &out, red, json!({"format": format}));
        for (x, y) in [(10, 140), (100, 50), (190, 140)] {
            let (got, want) = (px(&f, x, y), source_px(&s, x, y));
            assert!(close(got, want), "{format}: Red Board at ({x},{y}): got {got:?}, want {want:?}");
        }
        let f = export(&mut s, &out, green, json!({"format": format}));
        for (x, y) in [(310, 140), (350, 50), (490, 140)] {
            let (got, want) = (px(&f, x - 300, y), source_px(&s, x, y));
            assert!(close(got, want), "{format}: Green Board at ({x},{y}): got {got:?}, want {want:?}");
        }
    }
}

/// A fill layer from a PSD keeps the pixels the file stored, in document coordinates; in a
/// board's file they move with the board, so the file shows the board's part of them.
#[test]
fn a_loose_fills_stored_pixels_move_with_the_board() {
    let (mut s, [_, green]) = session();
    let mut fill = gradient_fill();
    let fmt = s.active().unwrap().doc.pixel_format();
    let mut stored = Surface::new(fmt);
    stored.fill_rect(Rect::new(0, 0, 400, 400), &photocraft_raster::from_rgba(&fmt, [0.1, 0.1, 0.9, 1.0]));
    stored.fill_rect(Rect::new(400, 0, 800, 400), &photocraft_raster::from_rgba(&fmt, [0.9, 0.9, 0.1, 1.0]));
    let LayerContent::Fill(f) = &fill.content else { panic!("not a fill") };
    fill.fill_cache = Some(photocraft_doc::FillCache { fill: f.clone(), surface: stored });
    add_on_top(&mut s, fill);
    assert_ne!(source_px(&s, 350, 50), source_px(&s, 450, 50), "the stored pixels change at x = 400");
    let out = Out::new("stored");
    let f = export(&mut s, &out, green, json!({}));
    for (x, y) in [(350, 50), (450, 50), (310, 140), (490, 140)] {
        let (got, want) = (px(&f, x - 300, y), source_px(&s, x, y));
        assert!(close(got, want), "Green Board at ({x},{y}): got {got:?}, want {want:?}");
    }
}

/// A mask whose link is off stays where it is when the layer moves, but in a board's file the
/// whole canvas moves: the mask still covers the same part of the board.
#[test]
fn an_unlinked_mask_on_a_loose_layer_covers_the_same_part_of_the_board() {
    let (mut s, [_, green]) = session();
    let mut inv = invert();
    let mut mask = photocraft_doc::LayerMask::hide_all();
    mask.surface.fill_rect(Rect::new(320, 0, 420, 400), &[1.0]);
    mask.linked = false;
    inv.mask = Some(mask);
    add_on_top(&mut s, inv);
    assert_ne!(rgb(source_px(&s, 350, 50)), GREEN, "the canvas inverts Green inside the mask");
    assert_eq!(rgb(source_px(&s, 450, 50)), [255, 255, 255], "and nothing outside it");
    let out = Out::new("unlinked");
    let f = export(&mut s, &out, green, json!({}));
    for (x, y) in [(350, 50), (450, 50), (310, 140), (330, 140)] {
        assert_eq!(px(&f, x - 300, y), source_px(&s, x, y), "Green Board at ({x},{y})");
    }
}

/// Include Artboard Name with a transparent Canvas Extension colour: the border stays
/// transparent under an outside fill layer, which covers the whole canvas.
#[test]
fn a_transparent_name_border_stays_clear_of_an_outside_fill() {
    let (mut s, [red, _]) = session();
    add_on_top(&mut s, Layer::new("Blue", LayerContent::Fill(photocraft_doc::Fill::Solid(Color::rgb(0.1, 0.1, 0.9)))));
    let out = Out::new("clear-border");
    let f = export(&mut s, &out, red, json!({"includeName": true, "extension": [1.0, 1.0, 1.0, 0.0]}));
    // A border of (200 + 150) / 20 = 18 px on each side.
    assert_eq!((f.size.width, f.size.height), (236, 186));
    assert_eq!(px(&f, 18 + 50, 18 + 50), source_px(&s, 50, 50), "the board, under the fill as on the canvas");
    for (x, y) in [(0, 0), (235, 185), (5, 100), (230, 100), (100, 180)] {
        assert_eq!(px(&f, x, y)[3], 0, "the transparent border at ({x},{y})");
    }
}

/// Moves layer `id` out of wherever it is to the top of the Layers panel, in no artboard.
fn lift_to_top(s: &mut Session, id: u64) {
    s.edit("Lift", |doc, _| {
        let l = doc.remove(LayerId(id)).unwrap();
        doc.layers.push(l);
        Ok(())
    })
    .unwrap();
}

/// A loose pattern fill keeps the layout the canvas gives it in a board's file, though only the
/// board's part of it is rendered for the file.
#[test]
fn a_loose_pattern_keeps_its_canvas_layout_in_a_boards_file() {
    let (mut s, [_, green]) = session();
    let id = s.execute("layer.newFillLayer.pattern", json!({"pattern": "Checkerboard"})).unwrap()["layer"].as_u64().unwrap();
    lift_to_top(&mut s, id);
    let out = Out::new("pattern");
    let f = export(&mut s, &out, green, json!({}));
    let (file, source) = (Flat::of(&f), Flat::of(&s.active().unwrap().doc));
    let mut seen = HashSet::new();
    for y in (0..150).step_by(7) {
        for x in (300..500).step_by(7) {
            let (got, want) = (file.px(x - 300, y), source.px(x, y));
            assert!(close(got, want), "Green Board at ({x},{y}): got {got:?}, want {want:?}");
            seen.insert(want);
        }
    }
    assert!(seen.len() > 1, "the pattern varies across the board: {seen:?}");
}

/// A loose gradient with an Inner Shadow: on the canvas the fill runs on past the board, so the
/// shadow does not show along the board's edge, and the board's file shows none there either.
#[test]
fn a_loose_gradients_inner_shadow_stays_off_the_boards_edge() {
    let (mut s, [_, green]) = session();
    let fill = gradient_fill();
    let id = fill.id;
    add_on_top(&mut s, fill);
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s.execute("layer.layerStyle.innerShadow", json!({"blend": "normal", "distance": 0, "size": 12, "opacity": 100})).unwrap();
    let out = Out::new("inner-shadow");
    let f = export(&mut s, &out, green, json!({}));
    for (x, y) in [(301, 75), (305, 75), (498, 75), (400, 148), (400, 75)] {
        let (got, want) = (px(&f, x - 300, y), source_px(&s, x, y));
        assert!(close(got, want), "Green Board at ({x},{y}): got {got:?}, want {want:?}");
    }
}

/// Include Artboard Name moves the board's layers into the larger file: a loose shape that
/// reaches the board's edge keeps all of its pixels on the board, not only those inside the file's
/// old size. So does one that reaches past the board.
#[test]
fn the_name_border_keeps_a_loose_shape_at_the_boards_edge_whole() {
    for width in [30, 60] {
        let (mut s, [red, _]) = session();
        let id = s.execute("shape.create", json!({"kind": "rect", "rect": [170, 60, width, 30], "fill": "#2040e0"})).unwrap()["layer"].as_u64().unwrap();
        lift_to_top(&mut s, id);
        let blue = rgb(source_px(&s, 195, 75));
        assert_ne!(blue, [255, 255, 255], "the shape shows on the board");
        let out = Out::new("name-shape");
        let f = export(&mut s, &out, red, json!({"includeName": true}));
        // A border of (200 + 150) / 20 = 18 px on each side.
        for x in [172, 185, 199] {
            assert_eq!(rgb(px(&f, 18 + x, 18 + 75)), blue, "width {width}: the shape at ({x}, 75) on the board");
        }
        assert_eq!(rgb(px(&f, 18 + 200, 18 + 75)), [255, 255, 255], "width {width}: the border past the board");
    }
}

/// A shape across the whole canvas with a gradient laid out on the canvas: its pixels touch the
/// canvas's edge, which makes moving it render it again. In the board's file it keeps the
/// board's stretch of the gradient, not the gradient laid out again from the file's edge.
#[test]
fn a_loose_gradient_shape_across_the_canvas_keeps_its_layout_in_a_boards_file() {
    let (mut s, [_, green]) = session();
    let LayerContent::Fill(mut fill) = gradient_fill().content else { panic!("not a fill") };
    if let photocraft_doc::Fill::Gradient { align, .. } = &mut fill {
        // Laid out on the canvas, not on the shape.
        *align = false;
    }
    s.edit("Shape", |doc, _| {
        let path = photocraft_vector::shapes::rect(0.0, 0.0, 800.0, 400.0);
        let mut sh = photocraft_doc::ShapeLayer { path, fill: Some(fill), ..Default::default() };
        crate::vector_cmds::refresh_shape(doc, &mut sh);
        doc.layers.push(Layer::new("Shape", LayerContent::Shape(sh)));
        Ok(())
    })
    .unwrap();
    assert_ne!(source_px(&s, 310, 50), source_px(&s, 10, 50), "the gradient runs across the canvas");
    let out = Out::new("shape-gradient");
    let f = export(&mut s, &out, green, json!({}));
    for (x, y) in [(310, 50), (400, 75), (490, 140)] {
        let (got, want) = (px(&f, x - 300, y), source_px(&s, x, y));
        assert!(close(got, want), "Green Board at ({x},{y}): got {got:?}, want {want:?}");
    }
}

/// A CMYK document tagged with a profile other than the built-in one: a loose pattern and a loose
/// gradient show in the board's file in the colours the canvas shows, both read through the
/// document's profile.
#[test]
fn a_loose_fill_in_a_tagged_cmyk_document_keeps_its_colours() {
    use craft_cms::synth::{CmykParams, cmyk_profile};
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200, "mode": "cmyk", "depth": 8, "background": "transparent"})).unwrap();
    let profile =
        cmyk_profile(&CmykParams { description: "Loose Test CMYK".into(), tvi: [0.3, 0.3, 0.3, 0.35], grid_a2b: 5, grid_b2a: 9, ..Default::default() })
            .unwrap();
    s.edit("Profile", |doc, _| {
        doc.icc_profile = Some(profile.to_bytes());
        Ok(())
    })
    .unwrap();
    let board = s.execute("layer.new.artboard", json!({"rect": [200, 0, 200, 150], "name": "Board"})).unwrap()["layer"].as_u64().unwrap();
    let id = s.execute("layer.newFillLayer.pattern", json!({"pattern": "Checkerboard"})).unwrap()["layer"].as_u64().unwrap();
    lift_to_top(&mut s, id);
    // Half opaque, so the pattern shows over the gradient below it.
    s.edit("Opacity", |doc, _| {
        doc.layer_mut(LayerId(id)).unwrap().opacity = 0.5;
        let stops = vec![(0.0, Color::rgb(0.9, 0.2, 0.1)), (1.0, Color::rgb(0.1, 0.6, 0.9))];
        let f = photocraft_doc::Fill::gradient(stops, 0.0, 1.0, photocraft_doc::GradientStyle::Linear, false);
        doc.layers.insert(doc.layers.len() - 1, Layer::new("Gradient", LayerContent::Fill(f)));
        Ok(())
    })
    .unwrap();
    let doc = s.active().unwrap().doc.clone();
    let files = chosen_documents(&doc, &json!({"artboards": [board]}), true).unwrap();
    let (file, source) = (Flat::of(&files[0]), Flat::of(&doc));
    for (x, y) in [(205, 5), (250, 60), (300, 100), (395, 140)] {
        let (got, want) = (file.px(x - 200, y), source.px(x, y));
        assert!(close(got, want), "Board at ({x},{y}): got {got:?}, want {want:?}");
    }
}

#[test]
fn a_loose_gradient_in_a_cmyk_document_keeps_its_native_samples_as_its_cache() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200, "mode": "cmyk", "depth": 8, "background": "transparent"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let stops = vec![(0.0, Color::rgb(0.9, 0.2, 0.1)), (1.0, Color::rgb(0.1, 0.6, 0.9))];
    let f = photocraft_doc::Fill::gradient(stops, 0.0, 1.0, photocraft_doc::GradientStyle::Linear, false);
    let mut l = Layer::new("Gradient", LayerContent::Fill(f.clone()));
    let board = Rect::new(200, 0, 400, 150);
    keep_fill_layout(&doc, &mut l, board, 0).unwrap();
    let cache = l.fill_cache.as_ref().map(|c| &c.surface).unwrap_or_else(|| panic!("no cache"));
    assert_eq!(cache.format(), doc.pixel_format());
    // What the compositor and a PSD save render for the document's own fill.
    let frame = photocraft_compose::fill_frame(&l, doc.bounds());
    let want = photocraft_compose::gradient_fill::render_cmyk_fill(&f, board, frame, doc.depth).unwrap_or_else(|| panic!("ramp"));
    for (x, y) in [(200, 0), (260, 40), (330, 90), (399, 149)] {
        assert_eq!(cache.pixel(x, y), want.pixel(x, y), "cache at ({x},{y})");
    }
    // Outside the board the cache holds nothing.
    assert_eq!(cache.pixel(100, 50)[4], 0.0);
}

/// Moves layer `id` by (dx, dy) as the Move tool does.
fn move_layer(s: &mut Session, id: u64, dx: i32, dy: i32) {
    s.edit("Move", |doc, _| {
        let mut l = doc.layer(LayerId(id)).unwrap().clone();
        crate::commands::translate_layer(doc, &mut l, dx, dy);
        crate::vector_cmds::translate_vectors(doc, &mut l, f64::from(dx), f64::from(dy));
        *doc.layer_mut(LayerId(id)).unwrap() = l;
        Ok(())
    })
    .unwrap();
}

/// Puts `l` on top of board `board`'s own layers.
fn add_to_board(s: &mut Session, board: u64, l: Layer) {
    s.edit("Add", |doc, _| {
        doc.layer_mut(LayerId(board)).unwrap().children_mut().unwrap().push(l);
        Ok(())
    })
    .unwrap();
}

/// A board's own shape keeps showing in its file when the board lies past the canvas: the shape's
/// pixels were cut at the canvas (none at all), so the file renders it again.
#[test]
fn a_shape_on_a_board_past_the_canvas_shows_in_its_file() {
    let (mut s, [_, green]) = session();
    s.edit("Shape", |doc, _| {
        let path = photocraft_vector::shapes::rect(360.0, 60.0, 30.0, 30.0);
        let mut sh = photocraft_doc::ShapeLayer { path, fill: Some(photocraft_doc::Fill::Solid(Color::rgb(0.1, 0.2, 0.9))), ..Default::default() };
        crate::vector_cmds::refresh_shape(doc, &mut sh);
        doc.layer_mut(LayerId(green)).unwrap().children_mut().unwrap().push(Layer::new("Shape", LayerContent::Shape(sh)));
        Ok(())
    })
    .unwrap();
    let on_canvas = rgb(source_px(&s, 375, 75));
    assert_ne!(on_canvas, GREEN, "the shape covers the green layer on the canvas");
    move_layer(&mut s, green, 2000, 0);
    let out = Out::new("past-canvas");
    for format in ["png", "psd"] {
        let f = export(&mut s, &out, green, json!({"format": format}));
        assert_eq!(rgb(px(&f, 75, 75)), on_canvas, "{format}: the shape at (75, 75)");
        assert_eq!(rgb(px(&f, 30, 30)), GREEN, "{format}: the green layer beside it");
    }
}

/// A board's own layer with an unlinked mask, and its own fill layer with stored pixels, both in
/// document coordinates: in the board's file they move with the board.
#[test]
fn a_boards_own_unlinked_mask_and_stored_fill_pixels_move_with_it() {
    let (mut s, [_, green]) = session();
    s.edit("Mask", |doc, _| {
        let layer = doc.layer_mut(LayerId(green)).unwrap().children_mut().unwrap().iter_mut().find(|l| l.name == "Green").unwrap();
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(320, 0, 370, 400), &[1.0]);
        mask.linked = false;
        layer.mask = Some(mask);
        Ok(())
    })
    .unwrap();
    assert_eq!(rgb(source_px(&s, 340, 50)), GREEN, "the mask shows Green here");
    assert_ne!(rgb(source_px(&s, 400, 50)), GREEN, "and hides it there");
    let out = Out::new("own-mask");
    let f = export(&mut s, &out, green, json!({}));
    for (x, y) in [(340, 50), (400, 50), (310, 140)] {
        assert_eq!(px(&f, x - 300, y), source_px(&s, x, y), "Green Board at ({x},{y})");
    }
    let mut fill = gradient_fill();
    let fmt = s.active().unwrap().doc.pixel_format();
    let mut stored = Surface::new(fmt);
    stored.fill_rect(Rect::new(0, 0, 400, 400), &photocraft_raster::from_rgba(&fmt, [0.1, 0.1, 0.9, 1.0]));
    stored.fill_rect(Rect::new(400, 0, 800, 400), &photocraft_raster::from_rgba(&fmt, [0.9, 0.9, 0.1, 1.0]));
    let LayerContent::Fill(g) = &fill.content else { panic!("not a fill") };
    fill.fill_cache = Some(photocraft_doc::FillCache { fill: g.clone(), surface: stored });
    add_to_board(&mut s, green, fill);
    assert_ne!(source_px(&s, 350, 50), source_px(&s, 450, 50), "the stored pixels change at x = 400");
    for format in ["png", "psd"] {
        let f = export(&mut s, &out, green, json!({"format": format}));
        for (x, y) in [(350, 50), (450, 50), (310, 140), (490, 140)] {
            let (got, want) = (px(&f, x - 300, y), source_px(&s, x, y));
            assert!(close(got, want), "{format}: Green Board at ({x},{y}): got {got:?}, want {want:?}");
        }
    }
}

/// A board above an exported board that overlaps it keeps its own layer's unlinked mask over the
/// same part of the board in the exported board's file.
#[test]
fn an_overlapping_boards_unlinked_mask_covers_the_same_part_of_the_file() {
    let (mut s, [_, green]) = session();
    let over = s.execute("layer.new.artboard", json!({"rect": [250, 20, 150, 150], "name": "Over Board"})).unwrap()["layer"].as_u64().unwrap();
    let mut blue = pixels(&s.active().unwrap().doc, "Blue", Rect::new(260, 30, 390, 140), [30, 30, 220]);
    let mut mask = photocraft_doc::LayerMask::hide_all();
    mask.surface.fill_rect(Rect::new(260, 0, 340, 400), &[1.0]);
    mask.linked = false;
    blue.mask = Some(mask);
    add_to_board(&mut s, over, blue);
    assert_eq!(rgb(source_px(&s, 320, 60)), [30, 30, 220], "Blue shows inside the mask");
    assert_ne!(rgb(source_px(&s, 380, 60)), [30, 30, 220], "and not past it");
    let out = Out::new("overlap-mask");
    for format in ["png", "psd"] {
        let f = export(&mut s, &out, green, json!({"format": format}));
        for (x, y) in [(320, 60), (380, 60), (310, 140)] {
            assert_eq!(px(&f, x - 300, y), source_px(&s, x, y), "{format}: Green Board at ({x},{y})");
        }
    }
}

/// A loose gradient over a board wholly past the canvas has nothing of the canvas's gradient to
/// show there; the file does not lay it out again over the board.
#[test]
fn a_loose_gradient_does_not_stretch_over_a_board_past_the_canvas() {
    let (mut s, [_, green]) = session();
    move_layer(&mut s, green, 2000, 0);
    add_on_top(&mut s, gradient_fill());
    let out = Out::new("gradient-past");
    let f = export(&mut s, &out, green, json!({}));
    for (x, y) in [(10, 140), (190, 140), (100, 10)] {
        assert_eq!(rgb(px(&f, x, y)), [255, 255, 255], "the board's white at ({x},{y})");
    }
}

/// A loose layer clipped to the exported board (the top one) but lying outside it changes nothing there, so it
/// does not come into the file as an empty layer.
#[test]
fn a_clipped_loose_layer_outside_the_board_stays_out() {
    let (mut s, [_, green]) = session();
    let mut beside = pixels(&s.active().unwrap().doc, "Beside", Rect::new(600, 200, 650, 250), [30, 30, 220]);
    beside.clipped = true;
    add_on_top(&mut s, beside);
    let out = Out::new("clipped-outside");
    let psd = export(&mut s, &out, green, json!({"format": "psd"}));
    assert_eq!(names(&psd.layers), ["Green Board"]);
}
