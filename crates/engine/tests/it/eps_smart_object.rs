//! EPS files open as documents and serve as smart-object contents (#11631): File › Open and
//! Replace Contents accept one, and both render what the PostScript paints.

use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::Session;
use photocraft_engine::file_cmds::open_bytes_as;
use photocraft_engine::smart_cmds::{decode_source, source_bytes};
use photocraft_geom::Rect;
use serde_json::json;

/// A 2:1 EPS that paints its left half red and leaves the right half empty.
const EPS: &str = "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 72 36\n%%EndComments\n1 0 0 setrgbcolor\n0 0 36 36 rectfill\nshowpage\n%%EOF\n";

#[test]
fn replace_contents_takes_an_eps_and_renders_what_it_paints() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 40, 20), &[0.0, 0.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    let path = std::env::temp_dir().join(format!("photocraft-eps-contents-{}.eps", std::process::id()));
    std::fs::write(&path, EPS).unwrap();
    let replaced = s.execute("layer.smartObjects.replaceContents", json!({"layer": id, "path": path}));
    std::fs::remove_file(&path).unwrap();
    replaced.unwrap();

    let doc = &s.active().unwrap().doc;
    let LayerContent::Smart(sm) = &doc.layer(LayerId(id)).unwrap().content else { panic!("smart object") };
    let (name, bytes) = source_bytes(&doc.metadata, &sm.source).unwrap();
    assert!(name.ends_with(".eps"), "{name}");
    let contents = photocraft_compose::flatten(&decode_source(&name, &bytes, None).unwrap());
    let (w, h) = ((contents.rect.x1 - contents.rect.x0) as usize, (contents.rect.y1 - contents.rect.y0) as usize);
    assert!(w > h, "the 2:1 bounding box stays wider than tall: {w}x{h}");
    let at = |x: usize, y: usize| contents.px[y * w + x];
    let (left, right) = (at(w / 4, h / 2), at(w * 3 / 4, h / 2));
    assert!(left[0] > 0.9 && left[1] < 0.1 && left[3] > 0.9, "the painted half is red: {left:?}");
    assert!(right[3] < 0.1, "the unpainted half stays empty: {right:?}");

    // The placed layer shows the artwork with no page colour around it: what it paints covers
    // the painted half of the contents only, where a page background would fill all of it.
    let surf = doc.layer(LayerId(id)).unwrap().surface().expect("rendered");
    let painted = surf.content_bounds();
    assert!(!painted.is_empty(), "the placed EPS paints something");
    assert!(((painted.x1 - painted.x0) as usize) < w * 3 / 4, "painted {painted:?} of a {w} px wide contents");
    let (x, y) = ((painted.x0 + painted.x1) / 2, (painted.y0 + painted.y1) / 2);
    let red = surf.read_region(Rect::new(x, y, x + 1, y + 1));
    assert!(red[0] > 0.9 && red[2] < 0.1 && red[3] > 0.9, "the painted part is red: {red:?}");
}

/// File › Open reads an EPS as a document of its bounding box's shape, painted where the
/// PostScript paints and empty elsewhere (no page colour).
#[test]
fn file_open_reads_an_eps_as_a_document() {
    let mut s = Session::new();
    open_bytes_as(&mut s, "art.eps", EPS.as_bytes(), None, Some("/art/art.eps".into())).unwrap();
    let doc = &s.active().unwrap().doc;
    let (w, h) = (doc.size.width, doc.size.height);
    assert!(w > h, "the 2:1 bounding box stays wider than tall: {w}x{h}");
    let flat = photocraft_compose::flatten(doc);
    let fw = (flat.rect.x1 - flat.rect.x0) as usize;
    let at = |x: u32, y: u32| flat.px[(y as i32 - flat.rect.y0) as usize * fw + (x as i32 - flat.rect.x0) as usize];
    let (left, right) = (at(w / 4, h / 2), at(w * 3 / 4, h / 2));
    assert!(left[0] > 0.9 && left[1] < 0.1 && left[3] > 0.9, "the painted half is red: {left:?}");
    assert!(right[3] < 0.1, "the unpainted half stays empty: {right:?}");
}
