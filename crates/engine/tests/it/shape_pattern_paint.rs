//! #15471: a shape layer whose fill or stroke paint is a pattern from the document draws that
//! pattern in its pixel cache (and so on the canvas), instead of nothing.
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{LayerContent, LayerId, Pattern, Rect, Surface};
use photocraft_engine::Session;
use serde_json::{Value, json};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A transparent document at `depth` holding a 2 x 1 pattern "Stripes": a red column, then a blue one.
fn session(depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "depth": depth, "background": "transparent"})).unwrap();
    let mut tile = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    tile.fill_rect(Rect::new(0, 0, 1, 1), &RED[..3]);
    tile.fill_rect(Rect::new(1, 0, 2, 1), &BLUE[..3]);
    s.edit("add pattern", |doc, _| {
        doc.patterns.push(Pattern::new("Stripes", tile, 2, 1));
        Ok(())
    })
    .unwrap();
    s
}

fn create(s: &mut Session, params: Value) -> LayerId {
    LayerId(s.execute("shape.create", params).unwrap()["layer"].as_u64().unwrap())
}

/// The shape layer's cached pixel at `(x, y)`, as straight RGBA.
fn cached(s: &Session, id: LayerId, x: i32, y: i32) -> [f32; 4] {
    let doc = &s.active().unwrap().doc;
    let LayerContent::Shape(sh) = &doc.layer(id).unwrap().content else { panic!("not a shape layer") };
    let mut px = vec![[0.0f32; 4]; 1];
    sh.cache.as_ref().expect("shape cache").read_rgba_into(Rect::new(x, y, x + 1, y + 1), &mut px);
    px[0]
}

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.02)
}

#[test]
fn pattern_filled_shape_draws_the_pattern_from_its_frame() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        let id = create(&mut s, json!({"kind": "rect", "rect": [10, 5, 8, 6], "fill": {"pattern": "Stripes"}}));
        // Linked with the layer: the pattern's first column starts at the shape's left edge.
        assert!(near(cached(&s, id, 10, 8), RED), "{depth}-bit: {:?}", cached(&s, id, 10, 8));
        assert!(near(cached(&s, id, 11, 8), BLUE), "{depth}-bit: {:?}", cached(&s, id, 11, 8));
        assert!(cached(&s, id, 25, 8)[3] < 0.01, "{depth}-bit: nothing outside the shape");
        // The canvas shows it too.
        let shown = photocraft_compose::render(&s.active().unwrap().doc, Rect::new(10, 8, 11, 9)).px[0];
        assert!(near(shown, RED), "{depth}-bit composite: {shown:?}");
        // Moving the shape by one pixel moves the pattern with it.
        s.execute("shape.edit", json!({"layer": id.0, "move": [1, 0]})).unwrap();
        assert!(near(cached(&s, id, 11, 8), RED), "{depth}-bit after move: {:?}", cached(&s, id, 11, 8));
        assert!(near(cached(&s, id, 12, 8), BLUE), "{depth}-bit after move: {:?}", cached(&s, id, 12, 8));
    }
}

#[test]
fn pattern_stroke_draws_the_pattern_along_the_path() {
    let mut s = session(8);
    let stroke = json!({"width": 2, "fill": {"pattern": "Stripes"}, "align": "inside"});
    let id = create(&mut s, json!({"kind": "rect", "rect": [10, 5, 8, 6], "fill": null, "stroke": stroke}));
    assert!(near(cached(&s, id, 10, 8), RED), "{:?}", cached(&s, id, 10, 8));
    assert!(near(cached(&s, id, 11, 8), BLUE), "{:?}", cached(&s, id, 11, 8));
    assert!(cached(&s, id, 14, 8)[3] < 0.01, "no fill inside the stroke");
}
