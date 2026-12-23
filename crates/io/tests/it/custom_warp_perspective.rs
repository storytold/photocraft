//! #16445: a smart object with a custom warp, placed in perspective (Distort / Perspective corners
//! in `nonAffineTransform`), as mockups with several objects in one scene are. The corners Photoshop
//! stores frame the warp's control points, as they do for affine corners (#3677) and cylinders
//! (#4112). Reading them as the frame of the source rect put the art smaller and shifted inside
//! them on every re-render, so Replace Contents with the object's own contents changed the picture.

use std::sync::Arc;

use craft_psd::PsdFile;
use craft_psd::descriptor::{Descriptor, Value, VersionedDescriptor};
use photocraft_algo::transform::Homography;
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, SmartObject, SmartSource};
use photocraft_geom::warp::{BezierMesh, Warp};
use photocraft_geom::{Affine, Rect, Size};
use photocraft_io::{ExportOptions, export, smart_map};
use photocraft_raster::Surface;

/// The contents are `SIDE` × `SIDE` px.
const SIDE: i32 = 100;
/// The warp's control-point box in the contents' pixels: an envelope pulled in from their edges.
const BOX: [f64; 4] = [20.0, 10.0, 80.0, 90.0];
/// The placed corners, clockwise from the top-left: not a parallelogram, so a projective placement.
const QUAD: [[f64; 2]; 4] = [[30.0, 20.0], [170.0, 40.0], [160.0, 180.0], [40.0, 170.0]];

/// Opaque green contents.
fn contents() -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(Rect::new(0, 0, SIDE, SIDE), &[0.0, 1.0, 0.0, 1.0]);
    s
}

/// A custom warp over the whole contents whose control points span only [`BOX`], its top edge
/// bent down a little between the corners.
fn warp() -> Warp {
    let mut mesh = BezierMesh::identity(BOX, 1, 1);
    mesh.points[1][1] += 8.0;
    mesh.points[2][1] += 8.0;
    Warp::custom(mesh, [0.0, 0.0, f64::from(SIDE), f64::from(SIDE)])
}

/// The smart object drawn from its contents through projective placement `h`, as the engine
/// re-renders it.
fn render(h: [f64; 9], warp: Option<&Warp>) -> Surface {
    photocraft_algo::warp::place_source_projective(&contents(), Rect::new(0, 0, SIDE, SIDE), &Homography(h), warp).unwrap()
}

/// A 200 × 200 document holding the warped contents as smart object "label", placed by `h`.
fn document(h: [f64; 9]) -> Document {
    let mut source = Document::new("label", Size::new(SIDE.unsigned_abs(), SIDE.unsigned_abs()), ColorMode::Rgb, SampleType::U8);
    source.layers.push(Layer::new("art", LayerContent::Raster(contents())));
    let bytes = photocraft_format::save_to_bytes(&source, &Default::default()).unwrap();
    let mut sm = SmartObject::new(SmartSource::Embedded { file_name: "label.pcraft".into(), bytes: Arc::new(bytes) }, Affine::IDENTITY, None);
    sm.warp = Some(warp());
    sm.perspective = Some(h);
    sm.cache = Some(render(h, sm.warp.as_ref()));
    let mut doc = Document::new("mug", Size::new(200, 200), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::new("label", LayerContent::Smart(sm)));
    doc
}

/// The PSD of `doc`, as the file the layer is read back from.
fn psd(doc: &Document) -> PsdFile {
    PsdFile::from_bytes(&export(doc, "psd", &ExportOptions::default()).unwrap().bytes).unwrap()
}

/// The placed-layer descriptor of layer "label".
fn label_sold(file: &PsdFile) -> Descriptor {
    let layer = file.layers().iter().find(|l| l.name() == "label").expect("the label layer");
    smart_map::sold_descriptor(&layer.block(b"SoLd").expect("a SoLd block").data).expect("a placed-layer descriptor")
}

/// The eight numbers of corner list `key` in `d`.
fn corners(d: &Descriptor, key: &str) -> Vec<f64> {
    let Some(Value::List(q)) = d.get(key) else { panic!("no {key}") };
    q.iter()
        .filter_map(|v| match v {
            Value::Double(x) => Some(*x),
            _ => None,
        })
        .collect()
}

/// A file laid out as Photoshop saves it, whose corners are the image of the control-point box,
/// opens with that box on the corners, and the re-rendered art fills them instead of sitting
/// smaller and higher inside them.
#[test]
fn a_custom_warp_in_perspective_rerenders_on_its_corners() {
    // Any placement: the corners are set below, as Photoshop stores them.
    let any = Homography::rect_to_quad([0.0, 0.0, f64::from(SIDE), f64::from(SIDE)], QUAD).unwrap();
    let mut file = psd(&document(any.0));
    let quad = Value::List(QUAD.iter().flatten().map(|v| Value::Double(*v)).collect());
    let record = file.layers_mut().iter_mut().find(|l| l.name() == "label").expect("the label layer");
    let block = record.blocks.iter_mut().find(|b| &b.key == b"SoLd").expect("a SoLd block");
    let mut d = smart_map::sold_descriptor(&block.data).expect("a placed-layer descriptor");
    for (key, value) in d.items.iter_mut() {
        if key.is("Trnf") || key.is("nonAffineTransform") {
            *value = quad.clone();
        }
    }
    let mut data = b"soLD".to_vec();
    data.extend_from_slice(&4u32.to_be_bytes());
    data.extend(VersionedDescriptor::new(d).to_bytes());
    block.data = data;

    let (doc, _) = photocraft_io::psd_to_document(&file);
    let LayerContent::Smart(sm) = &doc.layers[0].content else { panic!("not a smart object") };
    assert!(sm.warp.is_some(), "the custom warp is read");
    let p = sm.perspective.expect("still projective");
    let [x0, y0, x1, y1] = BOX;
    for ((x, y), [qx, qy]) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].into_iter().zip(QUAD) {
        let (px, py) = Homography(p).apply(x, y);
        assert!((px - qx).abs() < 1e-6 && (py - qy).abs() < 1e-6, "control-box corner {x},{y} lands on {px},{py}, not on {qx},{qy}");
    }
    // The art reaches the corners' extent: (30, 20) to (170, 180).
    let b = render(p, sm.warp.as_ref()).content_bounds();
    let near = |got: i32, want: i32| (got - want).abs() <= 3;
    assert!(near(b.x0, 30) && near(b.y0, 20) && near(b.x1, 170) && near(b.y1, 180), "the art fills its corners: {b:?}");
}

/// Saved to PSD, the same object is written the way Photoshop reads it: its corners are the image
/// of the control-point box, so the reference application opens it in place.
#[test]
fn a_custom_warp_in_perspective_saves_its_control_box_corners() {
    let h = Homography::rect_to_quad(BOX, QUAD).unwrap();
    let d = label_sold(&psd(&document(h.0)));
    let want: Vec<f64> = QUAD.iter().flatten().copied().collect();
    for key in ["Trnf", "nonAffineTransform"] {
        let got = corners(&d, key);
        assert!(got.len() == 8 && got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-6), "{key}: {got:?}, not {want:?}");
    }
}
