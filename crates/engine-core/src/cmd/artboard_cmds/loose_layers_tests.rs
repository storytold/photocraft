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
