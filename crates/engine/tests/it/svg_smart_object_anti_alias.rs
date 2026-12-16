//! A placed SVG with anti-aliasing off (`"antiAlias": false`, `layer.smartObjects.antiAlias`) is
//! drawn in the drawing's own flat colours only: no pixel is partly covered, wherever the
//! placement lands and after a later transform, a save and a reopen. Screen-print separations
//! need that; with anti-aliasing on the same placement has blended edge pixels.

use photocraft_doc::LayerContent;
use photocraft_engine::Session;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Three flat colours. The rotated rectangle asks for smooth edges itself, which the option
/// has to override.
const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"30\">\
  <circle cx=\"13\" cy=\"14\" r=\"9.3\" fill=\"#ff0000\"/>\
  <rect x=\"22\" y=\"6\" width=\"11\" height=\"15\" fill=\"#0000ff\" transform=\"rotate(17 27 13)\" shape-rendering=\"geometricPrecision\"/>\
  <path d=\"M3 27 L20.5 21.2 L37 28.4 Z\" fill=\"#00ff00\"/>\
</svg>";

/// Off the pixel grid on purpose: a fractional scale and centre.
fn off_grid(extra: Value) -> Value {
    let mut p = json!({"scale": 313.7, "center": [150.3, 120.6]});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    p
}

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 300, "height": 240, "background": "transparent"})).unwrap();
    s
}

fn place(s: &mut Session, params: Value) -> u64 {
    let r = photocraft_engine::file_cmds::place_bytes(s, "logo.svg", SVG.as_bytes().to_vec(), None, &params).unwrap();
    r["layer"].as_u64().unwrap()
}

/// The smart object's rendered pixels: how many are partly transparent, and the distinct colours
/// of the rest (8-bit, transparent pixels left out).
fn census(s: &Session) -> (usize, BTreeSet<[u8; 3]>) {
    let doc = &s.active().unwrap().doc;
    let layer = doc.layers.last().unwrap();
    assert!(matches!(layer.content, LayerContent::Smart(_)), "{}", layer.content.kind_name());
    let surface = layer.surface().expect("rendered");
    let px = surface.read_region(surface.content_bounds());
    let (mut partial, mut colours) = (0, BTreeSet::new());
    for p in px.as_chunks::<4>().0 {
        if p[3] <= 0.0 {
            continue;
        }
        if p[3] < 1.0 {
            partial += 1;
        }
        colours.insert([p[0], p[1], p[2]].map(|v| (v * 255.0).round() as u8));
    }
    (partial, colours)
}

fn anti_alias(s: &Session) -> bool {
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layers.last().unwrap().content else { panic!("smart object") };
    sm.anti_alias
}

#[track_caller]
fn assert_flat(s: &Session, what: &str) {
    let (partial, colours) = census(s);
    assert_eq!(partial, 0, "{what}: partly covered pixels");
    assert_eq!(colours.len(), 3, "{what}: only the drawing's three colours, got {colours:?}");
}

#[test]
fn an_svg_placed_without_anti_aliasing_keeps_only_its_own_colours() {
    let mut smooth = session();
    place(&mut smooth, off_grid(json!({})));
    let (partial, colours) = census(&smooth);
    assert!(partial > 0 && colours.len() > 3, "the same placement is blended when anti-aliased: {partial} {}", colours.len());

    let mut s = session();
    let id = place(&mut s, off_grid(json!({"antiAlias": false})));
    assert_flat(&s, "placed");
    // A later transform re-renders with hard edges too, whatever interpolation it asks for.
    s.execute("edit.transform", json!({"layer": id, "scaleX": 83, "scaleY": 83, "rotate": 23.5, "interpolation": "bicubic"})).unwrap();
    assert_flat(&s, "rotated");
    s.execute("layer.translate", json!({"dx": 3, "dy": -2})).unwrap();
    assert_flat(&s, "moved");
}

#[test]
fn the_command_turns_anti_aliasing_off_and_on_in_one_undo_step() {
    let mut s = session();
    let id = place(&mut s, off_grid(json!({})));
    let smooth = census(&s);
    let r = s.execute("layer.smartObjects.antiAlias", json!({"layer": id, "antiAlias": false})).unwrap();
    assert_eq!(r["antiAlias"], json!(false), "{r}");
    assert_flat(&s, "turned off");
    let inspected = s.execute("document.inspect", json!({})).unwrap();
    assert_eq!(inspected["layers"][0]["smartAntiAlias"], json!(false), "{inspected}");
    s.execute("edit.undo", json!({})).unwrap();
    assert!(anti_alias(&s));
    assert_eq!(census(&s), smooth, "undo restores the smoothed render");
    s.execute("edit.redo", json!({})).unwrap();
    s.execute("layer.smartObjects.antiAlias", json!({"antiAlias": true})).unwrap();
    // Re-rendered at the exact placement, so not pixel for pixel the place's own render.
    assert!(census(&s).0 > 0, "turned back on, the edges are smoothed again");
}

#[test]
fn hard_edges_are_refused_where_they_cannot_be_drawn() {
    // Pixels have no shapes to draw hard: the object stays as it was.
    let mut s = session();
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": [255, 0, 0]})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let error = s.execute("layer.smartObjects.antiAlias", json!({"antiAlias": false})).unwrap_err();
    assert!(error.to_string().contains("SVG"), "{error}");
    assert!(anti_alias(&s));
    assert!(s.execute("layer.smartObjects.antiAlias", json!({})).is_err(), "the value is required");

    // A place that can't honour the request places nothing.
    let layers = s.active().unwrap().doc.layers.len();
    let png = {
        let image = photocraft_codecs::Image::from_u8(2, 2, photocraft_codecs::ChannelLayout::Rgb, vec![200; 12]).unwrap();
        photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()
    };
    let error = photocraft_engine::file_cmds::place_bytes(&mut s, "dot.png", png, None, &json!({"antiAlias": false})).unwrap_err();
    assert!(error.to_string().contains("SVG"), "{error}");
    let flat = json!({"antiAlias": false, "smartObject": false});
    assert!(photocraft_engine::file_cmds::place_bytes(&mut s, "logo.svg", SVG.as_bytes().to_vec(), None, &flat).is_err());
    assert_eq!(s.active().unwrap().doc.layers.len(), layers);
}

#[test]
fn anti_aliasing_off_survives_a_save_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    for extension in ["pcraft", "psd"] {
        let mut s = session();
        place(&mut s, off_grid(json!({"antiAlias": false})));
        let path = dir.path().join(format!("flat.{extension}"));
        s.execute("file.saveACopy", json!({"path": path.to_string_lossy()})).unwrap();

        let mut reopened = Session::new();
        let bytes = std::fs::read(&path).unwrap();
        photocraft_engine::file_cmds::open_bytes_as(&mut reopened, &format!("flat.{extension}"), &bytes, None, None).unwrap();
        assert!(!anti_alias(&reopened), "{extension}: the option is saved");
        assert_flat(&reopened, extension);
        // Still hard after a re-render in the reopened document.
        let id = reopened.active().unwrap().doc.layers.last().unwrap().id.0;
        reopened.execute("edit.transform", json!({"layer": id, "scaleX": 141, "scaleY": 141, "rotate": -9})).unwrap();
        assert_flat(&reopened, &format!("{extension}, transformed"));
    }
}

/// The option belongs to the layer: a duplicate and a copy into another document keep it, and
/// stay hard-edged when they are re-rendered there.
#[test]
fn anti_aliasing_off_follows_a_duplicate_and_a_copy_to_another_document() {
    let mut s = session();
    let id = place(&mut s, off_grid(json!({"antiAlias": false})));
    s.execute("layer.duplicate", json!({})).unwrap();
    assert!(!anti_alias(&s), "duplicate");
    assert_flat(&s, "duplicate");

    s.execute("file.new", json!({"width": 500, "height": 400, "background": "transparent"})).unwrap();
    s.execute("layer.copyToDocument", json!({"source": 0, "document": 1, "layers": [id], "offset": [7, 5]})).unwrap();
    assert!(!anti_alias(&s), "copy");
    assert_flat(&s, "copy");
    let copy = s.active().unwrap().doc.layers.last().unwrap().id.0;
    s.execute("edit.transform", json!({"layer": copy, "scaleX": 120, "scaleY": 120, "rotate": 11})).unwrap();
    assert_flat(&s, "copy, transformed");
}
