//! Vector data ⇄ PSD: synthetic round trips of paths, shape layers and vector masks, plus a
//! corpus check (`corpus/psd`: its sample in `photocraft_testkit::corpus`, every file with
//! `PHOTOCRAFT_FULL_SWEEP=1`; feature `corpus`) that compares our rasterization of every plain
//! shape layer with the pixels Photoshop stored for it.

#[cfg(feature = "corpus")]
use std::sync::Arc;

#[cfg(feature = "corpus")]
use craft_psd::PsdFile;
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{
    Document, Fill, GradientStyle, Knot, Layer, LayerContent, LineCap, LineJoin, LiveShape, NamedPath, Path, PathOp, Pattern, ShapeLayer, ShapeStroke, Size,
    StrokeAlign, Subpath, VectorMask,
};
use photocraft_geom::{Point, Rect};
use photocraft_io::*;

fn roundtrip(d: &Document) -> Document {
    let r = export(d, "x.psd", &ExportOptions::default()).unwrap();
    import("x.psd", &r.bytes).unwrap().document
}

/// Coordinates on a 64-px grid are exact in PSD's 8.24 fixed point for a 256-px canvas.
fn path() -> Path {
    Path::new(vec![
        Subpath {
            closed: true,
            op: PathOp::Combine,
            knots: vec![
                Knot::corner(16.0, 16.0),
                Knot::smooth(Point::new(128.0, 32.0), Point::new(96.0, 16.0), Point::new(160.0, 48.0)),
                Knot::corner(64.0, 192.0),
            ],
        },
        Subpath::polygon(&[(32.0, 32.0), (64.0, 32.0), (64.0, 64.0)]).with_op(PathOp::Subtract),
        Subpath::polyline(&[(200.0, 10.0), (250.0, 60.0)]).with_op(PathOp::Exclude),
    ])
}

fn doc() -> Document {
    Document::with_background("v", Size::new(256, 256), ColorMode::Rgb, SampleType::U8, Color::WHITE)
}

fn shape_layer(sh: ShapeLayer) -> Layer {
    let mut sh = sh;
    sh.cache = Some(photocraft_vector::render_shape(&sh, photocraft_color::PixelFormat::RGBA8, Rect::new(0, 0, 256, 256)));
    Layer::new("Shape", LayerContent::Shape(sh))
}

#[test]
fn saved_paths_work_path_and_clipping_roundtrip() {
    let mut d = doc();
    d.paths.push(NamedPath { name: "Outline".into(), path: path(), psd_raw: None, symmetry: None });
    let mut inv = path();
    inv.inverted = true;
    d.paths.push(NamedPath { name: "Inverted".into(), path: inv, psd_raw: None, symmetry: None });
    d.work_path = Some(Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (128.0, 0.0), (128.0, 128.0)])]));
    d.clipping_path = Some(photocraft_doc::ClippingPath { name: "Outline".into(), flatness: 0.0 });
    let b = roundtrip(&d);
    assert_eq!(b.paths.len(), 2);
    assert_eq!(b.paths[0].name, "Outline");
    assert_eq!(b.paths[0].path, d.paths[0].path);
    assert_eq!(b.paths[1].path, d.paths[1].path);
    assert_eq!(b.work_path, d.work_path);
    assert_eq!(b.clipping_path.as_ref().map(|c| c.name.as_str()), Some("Outline"));
    // Unedited paths are written back byte-identical; edited ones are regenerated.
    let raw0 = b.paths[0].psd_raw.clone().unwrap();
    let mut b2 = b.clone();
    b2.paths[1].path.subpaths.pop();
    let c = roundtrip(&b2);
    assert_eq!(c.paths[0].psd_raw.as_deref(), Some(&*raw0));
    assert_eq!(c.paths[1].path, b2.paths[1].path);
    // Removing the clipping path drops the preserved resource.
    let mut b3 = c.clone();
    b3.clipping_path = None;
    assert!(roundtrip(&b3).clipping_path.is_none());
}

#[test]
fn clipping_path_resource_2999_unchanged_flatness_only_and_new_export() {
    let mut d = doc();
    d.paths.push(NamedPath { name: "Outline".into(), path: path(), psd_raw: None, symmetry: None });
    d.clipping_path = Some(photocraft_doc::ClippingPath { name: "Outline".into(), flatness: 2.5 });

    // New export: writes Pascal name + 16.16 fixed flatness.
    let fresh_bytes = export(&d, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let fresh_file = craft_psd::PsdFile::from_bytes(&fresh_bytes).unwrap();
    let fresh_2999 = fresh_file.resources.iter().find(|r| r.id == 2999).expect("2999 resource");
    assert_eq!(fresh_2999.data, b"\x07Outline\x00\x02\x80\x00");

    // Imported 2999 with extra trailing bytes (e.g. fill-rule) is preserved unchanged when name matches.
    let mut custom_file = fresh_file.clone();
    let custom_payload = b"\x07Outline\x00\x01\x00\x00\x00\x00\x00\x01".to_vec();
    custom_file.resources.iter_mut().find(|r| r.id == 2999).unwrap().data = custom_payload.clone();
    let mut imported = import("x.psd", &custom_file.to_bytes().unwrap()).unwrap().document;
    assert_eq!(imported.clipping_path.as_ref().unwrap().flatness, 1.0);
    let reexported = export(&imported, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let reexported_2999 = craft_psd::PsdFile::from_bytes(&reexported).unwrap().resources.into_iter().find(|r| r.id == 2999).unwrap();
    assert_eq!(reexported_2999.data, custom_payload);

    // A flatness-only edit changes only the fixed-point field, not the Pascal name or suffix.
    imported.clipping_path.as_mut().unwrap().flatness = 5.0;
    let flatness_edit = export(&imported, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let flatness_2999 = craft_psd::PsdFile::from_bytes(&flatness_edit).unwrap().resources.into_iter().find(|r| r.id == 2999).unwrap();
    assert_eq!(flatness_2999.data, b"\x07Outline\x00\x05\x00\x00\x00\x00\x00\x01");
    let mut edited = import("x.psd", &flatness_edit).unwrap().document;
    assert_eq!(edited.clipping_path.as_ref().unwrap().flatness, 5.0);

    // Printer default (zero) is also an explicit edit and retains the fill rule and tail.
    edited.clipping_path.as_mut().unwrap().flatness = 0.0;
    let reset = export(&edited, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let reset_2999 = craft_psd::PsdFile::from_bytes(&reset).unwrap().resources.into_iter().find(|r| r.id == 2999).unwrap();
    assert_eq!(reset_2999.data, b"\x07Outline\x00\x00\x00\x00\x00\x00\x00\x01");

    // Legacy resources without a flatness field keep their bytes unless flatness is edited.
    let resource = custom_file.resources.iter_mut().find(|r| r.id == 2999).unwrap();
    resource.data = b"\x07Outline".to_vec();
    let mut legacy = import("x.psd", &custom_file.to_bytes().unwrap()).unwrap().document;
    let legacy_unchanged = export(&legacy, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let legacy_2999 = craft_psd::PsdFile::from_bytes(&legacy_unchanged).unwrap().resources.into_iter().find(|r| r.id == 2999).unwrap();
    assert_eq!(legacy_2999.data, b"\x07Outline");
    legacy.clipping_path.as_mut().unwrap().flatness = 1.5;
    let legacy_edit = export(&legacy, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let legacy_2999 = craft_psd::PsdFile::from_bytes(&legacy_edit).unwrap().resources.into_iter().find(|r| r.id == 2999).unwrap();
    assert_eq!(legacy_2999.data, b"\x07Outline\x00\x01\x80\x00");
}

#[test]
fn clipping_path_resource_2999_duplicate_and_rename_parity() {
    let mut d = doc();
    d.paths.push(NamedPath { name: "Outline".into(), path: path(), psd_raw: None, symmetry: None });
    d.paths.push(NamedPath { name: "Other".into(), path: path(), psd_raw: None, symmetry: None });
    d.clipping_path = Some(photocraft_doc::ClippingPath { name: "Outline".into(), flatness: 1.0 });

    let fresh_bytes = export(&d, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let mut file = craft_psd::PsdFile::from_bytes(&fresh_bytes).unwrap();
    let last_payload = b"\x07Outline\x00\x03\x00\x00\x00\x00\x00\x01".to_vec();
    file.resources.push(craft_psd::ImageResource::new(2999, last_payload.clone()));

    let mut imported = import("x.psd", &file.to_bytes().unwrap()).unwrap().document;
    assert_eq!(imported.clipping_path.as_ref().unwrap().flatness, 3.0);

    // Unchanged relative to the last matching 2999 resource preserves its bytes.
    let unchanged = export(&imported, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let unchanged_2999: Vec<_> = craft_psd::PsdFile::from_bytes(&unchanged).unwrap().resources.into_iter().filter(|r| r.id == 2999).map(|r| r.data).collect();
    assert_eq!(unchanged_2999.last().unwrap(), &last_payload);

    // Flatness edit updates the fixed-point field while preserving the trailing fill-rule bytes.
    imported.clipping_path.as_mut().unwrap().flatness = 4.0;
    let edited = export(&imported, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let edited_2999: Vec<_> = craft_psd::PsdFile::from_bytes(&edited).unwrap().resources.into_iter().filter(|r| r.id == 2999).map(|r| r.data).collect();
    assert_eq!(edited_2999.last().unwrap(), b"\x07Outline\x00\x04\x00\x00\x00\x00\x00\x01");

    // Renaming the clipping path drops the old 2999 resources and emits a fresh one.
    imported.clipping_path = Some(photocraft_doc::ClippingPath { name: "Other".into(), flatness: 2.0 });
    let renamed = export(&imported, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let renamed_2999: Vec<_> = craft_psd::PsdFile::from_bytes(&renamed).unwrap().resources.into_iter().filter(|r| r.id == 2999).map(|r| r.data).collect();
    assert_eq!(renamed_2999, vec![b"\x05Other\x00\x02\x00\x00".to_vec()]);
}

#[test]
fn shape_layer_typed_roundtrip() {
    let mut d = doc();
    let sh = ShapeLayer {
        path: path(),
        fill: Some(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))),
        stroke: Some(ShapeStroke {
            width: 4.0,
            paint: Fill::Solid(Color::rgb(0.0, 0.0, 1.0)),
            opacity: 0.5,
            align: StrokeAlign::Inside,
            cap: LineCap::Round,
            join: LineJoin::Round,
            miter_limit: 100.0,
            dashes: vec![2.0, 1.0],
            dash_offset: 0.0,
        }),
        live: None,
        ..Default::default()
    };
    d.layers.push(shape_layer(sh.clone()));
    let mut ell = ShapeLayer {
        path: photocraft_vector::shapes::ellipse(64.0, 64.0, 128.0, 64.0),
        fill: None,
        stroke: Some(ShapeStroke::default()),
        live: Some(LiveShape::Ellipse { rect: [64.0, 64.0, 128.0, 64.0] }),
        ..Default::default()
    };
    ell.path.subpaths[0].op = PathOp::Combine;
    d.layers.push(shape_layer(ell.clone()));
    let b = roundtrip(&d);
    let LayerContent::Shape(s) = &b.layers[1].content else { panic!("not a shape") };
    assert_eq!(s.path, sh.path);
    assert_eq!(s.fill, sh.fill);
    let st = s.stroke.as_ref().unwrap();
    let want = sh.stroke.as_ref().unwrap();
    assert_eq!((st.width, st.align, st.cap, st.join, &st.dashes), (want.width, want.align, want.cap, want.join, &want.dashes));
    assert!((st.opacity - 0.5).abs() < 1e-6);
    assert!(s.cache.is_some());
    let LayerContent::Shape(e) = &b.layers[2].content else { panic!() };
    assert_eq!(e.fill, None);
    assert_eq!(e.live, ell.live);
    // Kappa handles are quantized to PSD's 8.24 fixed point (1/65536 of 256 px).
    let pts = |p: &Path| p.subpaths.iter().flat_map(|s| s.knots.iter().flat_map(|k| [k.anchor, k.in_ctrl, k.out_ctrl])).collect::<Vec<_>>();
    for (a, b) in pts(&e.path).iter().zip(pts(&ell.path)) {
        assert!((a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4);
    }
    // A second round trip keeps every vector block byte-identical.
    let c = roundtrip(&b);
    for i in 1..3 {
        let keys = |l: &Layer| {
            l.psd_blocks.iter().filter(|(k, _)| matches!(k, b"vmsk" | b"vsms" | b"vstk" | b"vogk" | b"vscg" | b"SoCo")).cloned().collect::<Vec<_>>()
        };
        assert_eq!(keys(&c.layers[i]), keys(&b.layers[i]), "layer {i}");
    }
}

/// The pixels the unstroked shape `layer` renders over the 256-px canvas. `render_shape` leaves a
/// pattern fill transparent (it has no pattern table), so a pattern is laid out from `d`'s
/// patterns by the compositor's fill-layer renderer and clipped to the shape's coverage.
fn shape_pixels(d: &Document, layer: &Layer) -> photocraft_raster::Surface {
    let (fmt, canvas) = (photocraft_color::PixelFormat::RGBA8, Rect::new(0, 0, 256, 256));
    let LayerContent::Shape(sh) = &layer.content else { panic!("not a shape") };
    assert!(sh.stroke.is_none(), "shape_pixels renders the fill only");
    let Some(f @ Fill::Pattern { .. }) = &sh.fill else { return photocraft_vector::render_shape(sh, fmt, canvas) };
    let coverage = photocraft_vector::render_shape(&ShapeLayer { fill: Some(Fill::Solid(Color::WHITE)), ..sh.clone() }, fmt, canvas);
    let paint = photocraft_compose::render_fill_content(layer, f, canvas, &d.patterns);
    assert_eq!(paint.rect, canvas);
    let mut data = Vec::with_capacity(paint.px.len() * 4);
    for (i, p) in paint.px.iter().enumerate() {
        let (x, y) = ((i % 256) as i32, (i / 256) as i32);
        data.extend_from_slice(&[p[0], p[1], p[2], p[3] * coverage.pixel(x, y)[3]]);
    }
    let mut out = photocraft_raster::Surface::new(fmt);
    out.write_region(canvas, &data);
    out
}

/// Saves `d` with a "Shape" layer whose fill `fill` lives in a kept `vscg` block, as PSD and
/// as PSB, first unedited and then with the fill changed to `edited` (a fill of the same type).
/// Each save must keep the fill in `vscg` alone, with no `SoCo`/`GdFl`/`PtFl` next to it, and
/// reopen as a shape with the fill it was saved with (#1281).
fn assert_vscg_fill_is_not_doubled(mut d: Document, fill: Fill, edited: Fill) {
    let fill_keys = |bytes: &[u8]| -> Vec<[u8; 4]> {
        let f = craft_psd::PsdFile::from_bytes(bytes).unwrap();
        let l = f.layers().iter().find(|l| l.name() == "Shape").expect("shape record");
        l.blocks.iter().map(|b| b.key).filter(|k| matches!(k, b"vscg" | b"SoCo" | b"GdFl" | b"PtFl")).collect()
    };
    let sh = ShapeLayer { path: path(), fill: Some(fill.clone()), ..Default::default() };
    let mut layer = shape_layer(sh);
    layer.psd_blocks.push((*b"vscg", std::sync::Arc::new(photocraft_io::vector_map::vscg_bytes(&fill))));
    let at = d.layers.len();
    d.layers.push(layer);
    for (step, want) in [("unedited", fill), ("edited", edited)] {
        // The edited step changes the model only: the kept `vscg` still holds the old fill and
        // must be rewritten.
        let LayerContent::Shape(s) = &mut d.layers[at].content else { panic!("not a shape") };
        s.fill = Some(want.clone());
        // Re-render the layer pixels too, as an edit does, so the save carries the new fill's
        // pixels. Sample a point inside the path, outside its subtracted triangle: every fixture
        // fill is opaque there, so a blank sample would make the pixel check below vacuous.
        let fresh = shape_pixels(&d, &d.layers[at]);
        let expected = fresh.pixel(60, 80);
        assert!(expected.get(3).is_some_and(|a| *a > 0.0), "{step}: the rendered fill is blank: {expected:?}");
        let LayerContent::Shape(s) = &mut d.layers[at].content else { panic!("not a shape") };
        s.cache = Some(fresh);
        for psb in [false, true] {
            let name = if psb { "x.psb" } else { "x.psd" };
            let out = export(&d, name, &ExportOptions { force_psb: psb, ..Default::default() }).unwrap();
            assert_eq!(out.bytes.get(4..6), Some(&[0, u8::from(psb) + 1][..]), "{name}: version");
            assert_eq!(fill_keys(&out.bytes), vec![*b"vscg"], "{name}: {step}");
            let back = import(name, &out.bytes).unwrap().document;
            let LayerContent::Shape(s) = &back.layers[at].content else { panic!("{name}: {step}: not a shape") };
            assert_eq!(s.fill.as_ref(), Some(&want), "{name}: {step}");
            // The saved layer pixels are the rendering of the fill that was saved.
            assert_eq!(s.cache.as_ref().expect("stored pixels").pixel(60, 80), expected, "{name}: {step}: pixels");
        }
    }
}

/// #1281: a solid-colour shape whose fill lives in `vscg`, as in every shape Photoshop writes,
/// saves that fill in `vscg` alone (also after the fill is edited), never with an added `SoCo`
/// next to it.
#[test]
fn vscg_shape_fill_is_not_doubled_by_a_fill_block() {
    assert_vscg_fill_is_not_doubled(doc(), Fill::Solid(Color::rgb(1.0, 0.0, 0.0)), Fill::Solid(Color::rgb(0.0, 0.0, 1.0)));
}

/// #1281: a gradient shape whose fill lives in `vscg` saves it there alone, never with an added
/// `GdFl`, and reopens with the same gradient, also after the gradient is edited.
#[test]
fn vscg_gradient_shape_fill_is_not_doubled_by_a_fill_block() {
    let (red, blue, green) = (Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0), Color::rgb(0.0, 1.0, 0.0));
    let fill = Fill::gradient(vec![(0.0, red), (1.0, blue)], 45.0, 0.5, GradientStyle::Radial, true);
    let edited = Fill::gradient(vec![(0.0, green), (0.25, red), (1.0, blue)], 30.0, 1.0, GradientStyle::Linear, false);
    assert_vscg_fill_is_not_doubled(doc(), fill, edited);
}

/// #1281: a pattern shape whose fill lives in `vscg` saves it there alone, never with an added
/// `PtFl`, and reopens with the same pattern reference, scale and placement, also after they
/// are edited.
#[test]
fn vscg_pattern_shape_fill_is_not_doubled_by_a_fill_block() {
    let mut surface = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
    surface.fill_rect(Rect::new(0, 0, 4, 4), &[0.2, 0.4, 0.9, 1.0]);
    let id = "059289fb-0000-4000-8000-000000001281".to_string();
    let mut d = doc();
    d.patterns.push(Pattern { id: id.clone(), name: "Blue".into(), width: 4, height: 4, source_mode: None, source_table: None, surface });
    let fill = Fill::Pattern { name: "Blue".into(), scale: 0.5, id: id.clone(), angle: 30.0, link: true, phase: (2.0, 3.0) };
    let edited = Fill::Pattern { name: "Blue".into(), scale: 2.0, id, angle: 0.0, link: false, phase: (0.0, 0.0) };
    assert_vscg_fill_is_not_doubled(d, fill, edited);
}

/// #1281: a shape saved by an earlier PhotoCraft keeps its fill in `vscg` and also in a standalone
/// `SoCo`/`GdFl` block. After the fill is edited, PSD and PSB saves hold the edited fill in
/// `vscg` alone: the standalone block, which would still hold the old fill, is dropped.
#[test]
fn vscg_shape_drops_a_stale_standalone_fill_block() {
    let (red, blue, green) = (Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0), Color::rgb(0.0, 1.0, 0.0));
    let gradient = Fill::gradient(vec![(0.0, red), (1.0, blue)], 45.0, 0.5, GradientStyle::Radial, true);
    for (fill, edited) in [(Fill::Solid(red), Fill::Solid(blue)), (gradient, Fill::Solid(green))] {
        let mut d = doc();
        let mut layer = shape_layer(ShapeLayer { path: path(), fill: Some(fill.clone()), ..Default::default() });
        layer.psd_blocks.push((*b"vscg", std::sync::Arc::new(photocraft_io::vector_map::vscg_bytes(&fill))));
        let (key, mut stale) = photocraft_io::blocks::write_fill(&fill);
        stale.resize(stale.len().next_multiple_of(4), 0);
        layer.psd_blocks.push((key, std::sync::Arc::new(stale)));
        let at = d.layers.len();
        d.layers.push(layer);
        let LayerContent::Shape(s) = &mut d.layers[at].content else { panic!("not a shape") };
        s.fill = Some(edited.clone());
        let fresh = shape_pixels(&d, &d.layers[at]);
        let LayerContent::Shape(s) = &mut d.layers[at].content else { panic!("not a shape") };
        s.cache = Some(fresh);
        for psb in [false, true] {
            let name = if psb { "x.psb" } else { "x.psd" };
            let out = export(&d, name, &ExportOptions { force_psb: psb, ..Default::default() }).unwrap();
            let f = craft_psd::PsdFile::from_bytes(&out.bytes).unwrap();
            let l = f.layers().iter().find(|l| l.name() == "Shape").expect("shape record");
            let fills: Vec<_> = l.blocks.iter().filter(|b| matches!(&b.key, b"vscg" | b"SoCo" | b"GdFl" | b"PtFl")).collect();
            assert_eq!(fills.iter().map(|b| b.key).collect::<Vec<_>>(), vec![*b"vscg"], "{name}: {key:?}");
            assert_eq!(photocraft_io::vector_map::fill_from_vscg(&fills[0].data).as_ref(), Some(&edited), "{name}: vscg");
            let back = import(name, &out.bytes).unwrap().document;
            let LayerContent::Shape(s) = &back.layers[at].content else { panic!("{name}: not a shape") };
            assert_eq!(s.fill.as_ref(), Some(&edited), "{name}");
        }
    }
}

/// `vogk` as the reference application writes it for a rectangle on `rect` (`[x, y, w, h]`, where
/// it is now) with `radii`, after a move or scale recorded as `trnf` (`[xx, xy, yx, yy, tx, ty]`).
fn transformed_vogk(rect: [f64; 4], radii: f64, trnf: [f64; 6]) -> Vec<u8> {
    use craft_psd::descriptor::{Descriptor, Value, VersionedDescriptor};
    let px = |v: f64| Value::UnitFloat { unit: *b"#Pxl", value: v };
    let [x, y, w, h] = rect;
    let bbox = Descriptor::new("unitRect")
        .with("unitValueQuadVersion", Value::Integer(1))
        .with("Top ", px(y))
        .with("Left", px(x))
        .with("Btom", px(y + h))
        .with("Rght", px(x + w));
    let pnt = |p: [f64; 2]| Value::Descriptor(Descriptor::new("Pnt ").with("Hrzn", Value::Double(p[0])).with("Vrtc", Value::Double(p[1])));
    let corners = [("rectangleCornerA", [x, y]), ("rectangleCornerB", [x + w, y]), ("rectangleCornerC", [x + w, y + h]), ("rectangleCornerD", [x, y + h])]
        .into_iter()
        .fold(Descriptor::new("null"), |d, (k, p)| d.with(k, pnt(p)));
    let rounded = ["topRight", "topLeft", "bottomLeft", "bottomRight"]
        .into_iter()
        .fold(Descriptor::new("radii").with("unitValueQuadVersion", Value::Integer(1)), |d, k| d.with(k, px(radii)));
    let t = ["xx", "xy", "yx", "yy", "tx", "ty"].into_iter().zip(trnf).fold(Descriptor::new("Trnf"), |d, (k, v)| d.with(k, Value::Double(v)));
    let o = Descriptor::new("null")
        .with("keyOriginType", Value::Integer(if radii > 0.0 { 2 } else { 1 }))
        .with("keyOriginResolution", Value::Double(72.0))
        .with("keyOriginRRectRadii", Value::Descriptor(rounded))
        .with("keyOriginShapeBBox", Value::Descriptor(bbox))
        .with("keyOriginBoxCorners", Value::Descriptor(corners))
        .with("Trnf", Value::Descriptor(t))
        .with("keyOriginIndex", Value::Integer(0));
    let d = Descriptor::new("null").with("keyDescriptorList", Value::List(vec![Value::Descriptor(o)]));
    let mut out = 1u32.to_be_bytes().to_vec();
    out.extend(VersionedDescriptor::new(d).to_bytes());
    out
}

/// The shape a PSD shape layer opens as, from its path (`vsms`) and its origination (`vogk`).
fn opened(path: &Path, vogk: &[u8]) -> ShapeLayer {
    let vsms = vector_map::vmsk_bytes(path, 0, 256, 256);
    let mut sh = ShapeLayer::default();
    let block = |k: &[u8; 4]| match k {
        b"vsms" => Some(vsms.clone()),
        b"vogk" => Some(vogk.to_vec()),
        _ => None,
    };
    vector_map::shape_from_blocks(&mut sh, &block, 256, 256, 72.0);
    sh
}

/// #22755: a rectangle moved or scaled after it was drawn opens as a live rectangle on the box
/// its path fills, so Properties shows its Shape section and corner radii, and saving keeps its
/// `vogk`. A rotated one stays a plain path.
#[test]
fn moved_and_scaled_rectangles_open_live() {
    let close = |a: f64, b: f64| (a - b).abs() < 1e-3;
    let on_path = |live: &Option<LiveShape>, path: &Path| {
        let (l, t, r, b) = path.control_bounds().unwrap();
        matches!(live, Some(LiveShape::Rect { rect, .. }) if close(rect[0], l) && close(rect[1], t) && close(rect[0] + rect[2], r) && close(rect[1] + rect[3], b))
    };
    // Drawn at 10,20 40x30 with 4 px corners, then scaled 2x and moved to 25,34 80x60.
    let path = photocraft_vector::shapes::rounded_rect(25.0, 34.0, 80.0, 60.0, [8.0; 4]);
    let vogk = transformed_vogk([25.0, 34.0, 80.0, 60.0], 8.0, [2.0, 0.0, 0.0, 2.0, 5.0, -6.0]);
    let sh = opened(&path, &vogk);
    assert!(on_path(&sh.live, &path), "a scaled, moved rounded rectangle is live on its path's box: {:?}", sh.live);
    assert!(matches!(sh.live, Some(LiveShape::Rect { radii, .. }) if radii.iter().all(|r| close(*r, 8.0))), "{:?}", sh.live);
    let mut raw = vec![(*b"vogk", vogk.clone())];
    vector_map::shape_blocks(&sh, &mut raw, 256, 256, 72.0);
    assert!(raw.iter().any(|(k, d)| k == b"vogk" && *d == vogk), "an unedited origination saves unchanged");

    // Moved only, square corners.
    let path = photocraft_vector::shapes::rect(8.0, -14.0, 22.0, 22.0);
    let sh = opened(&path, &transformed_vogk([8.0, -14.0, 22.0, 22.0], 0.0, [1.0, 0.0, 0.0, 1.0, 3.0, -8.0]));
    assert!(on_path(&sh.live, &path), "a moved rectangle is live on its path's box: {:?}", sh.live);

    // A rotation, or round corners scaled unevenly, has no live rectangle.
    let rotated = transformed_vogk([8.0, -14.0, 22.0, 22.0], 0.0, [0.0, 1.0, -1.0, 0.0, 60.0, 0.0]);
    assert_eq!(opened(&path, &rotated).live, None);
    let uneven = transformed_vogk([8.0, -14.0, 22.0, 22.0], 4.0, [2.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    assert_eq!(opened(&path, &uneven).live, None);
}

/// Moving or transforming a PSD shape whose `vogk` does not decode to a `LiveShape` (for example a
/// rotated shape, a multi-subpath shape, or an unevenly scaled rounded rectangle) updates `vsms` /
/// `vmsk`. Keeping the old `vogk` beside the moved path causes Photoshop to snap the shape back to
/// its pre-move coordinates (or outside its artboard) when selected or nudged.
#[test]
fn moving_non_live_shape_drops_stale_vogk_instead_of_preserving_it() {
    use craft_psd::descriptor::{Descriptor, Value, VersionedDescriptor};

    let path = photocraft_vector::shapes::rect(8.0, 14.0, 22.0, 22.0);
    let rotated_vogk = transformed_vogk([8.0, 14.0, 22.0, 22.0], 0.0, [0.0, 1.0, -1.0, 0.0, 60.0, 0.0]);
    let vsms = vector_map::vmsk_bytes(&path, 0, 256, 256);

    // 1. Unedited non-live shape keeps `vogk` byte-identical.
    let mut sh = opened(&path, &rotated_vogk);
    assert_eq!(sh.live, None);
    let mut raw = vec![(*b"vsms", vsms.clone()), (*b"vogk", rotated_vogk.clone())];
    vector_map::shape_blocks(&sh, &mut raw, 256, 256, 72.0);
    assert!(raw.iter().any(|(k, d)| k == b"vogk" && *d == rotated_vogk), "unedited non-live shape keeps vogk");

    // 2. Moving the path updates `vsms` and drops the now-stale `vogk`.
    sh.path = sh.path.transform(&photocraft_geom::Affine::translate(80.0, 20.0));
    sh.psd_raw = None;
    vector_map::shape_blocks(&sh, &mut raw, 256, 256, 72.0);
    assert!(!raw.iter().any(|(k, _)| k == b"vogk"), "moved non-live shape must not keep stale vogk");
    let saved_vsms = raw.iter().find(|(k, _)| k == b"vsms").expect("vsms kept").1.as_slice();
    assert_eq!(vector_map::path_from_vmsk(saved_vsms, 256, 256).unwrap().0, sh.path);

    // 3. Multi-subpath `vogk` (2 entries in `keyDescriptorList`) behaves the same way.
    let multi_desc = Descriptor::new("null").with(
        "keyDescriptorList",
        Value::List(vec![
            Value::Descriptor(Descriptor::new("null").with("keyOriginType", Value::Integer(1)).with("keyOriginIndex", Value::Integer(0))),
            Value::Descriptor(Descriptor::new("null").with("keyOriginType", Value::Integer(1)).with("keyOriginIndex", Value::Integer(1))),
        ]),
    );
    let mut multi_vogk = 1u32.to_be_bytes().to_vec();
    multi_vogk.extend(VersionedDescriptor::new(multi_desc).to_bytes());
    let mut multi_sh = opened(&path, &multi_vogk);
    assert_eq!(multi_sh.live, None);
    let mut multi_raw = vec![(*b"vsms", vsms.clone()), (*b"vogk", multi_vogk.clone())];
    vector_map::shape_blocks(&multi_sh, &mut multi_raw, 256, 256, 72.0);
    assert!(multi_raw.iter().any(|(k, d)| k == b"vogk" && *d == multi_vogk));
    multi_sh.path = multi_sh.path.transform(&photocraft_geom::Affine::translate(40.0, 0.0));
    multi_sh.psd_raw = None;
    vector_map::shape_blocks(&multi_sh, &mut multi_raw, 256, 256, 72.0);
    assert!(!multi_raw.iter().any(|(k, _)| k == b"vogk"), "moved multi-subpath shape must drop stale vogk");

    // 4. End-to-end PSD export of a layer whose preserved `psd_blocks` hold `vsms` + `vogk`.
    let mut d = doc();
    let mut layer = shape_layer(opened(&path, &rotated_vogk));
    layer.psd_blocks.push((*b"vsms", std::sync::Arc::new(vsms)));
    layer.psd_blocks.push((*b"vogk", std::sync::Arc::new(rotated_vogk.clone())));
    d.layers.push(layer);
    let unedited = document_to_psd(&d).unwrap();
    assert_eq!(unedited.layers()[1].block(b"vogk").map(|b| &b.data), Some(&rotated_vogk));
    if let LayerContent::Shape(s) = &mut d.layers[1].content {
        s.path = s.path.transform(&photocraft_geom::Affine::translate(64.0, 32.0));
        s.psd_raw = None;
    }
    let moved = document_to_psd(&d).unwrap();
    assert!(moved.layers()[1].block(b"vogk").is_none(), "moved PSD shape layer must not export stale vogk");
}

/// Editing or removing a non-shape layer's vector mask must drop any preserved `vogk` block so
/// Photoshop does not keep stale origination coordinates beside the updated or removed mask.
#[test]
fn editing_or_removing_vector_mask_drops_stale_vogk() {
    let path = photocraft_vector::shapes::rect(10.0, 10.0, 40.0, 40.0);
    let vogk = transformed_vogk([10.0, 10.0, 40.0, 40.0], 0.0, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let vm = VectorMask::new(path.clone());
    let vmsk = vector_map::vector_mask_bytes(&vm, 256, 256);

    let mut d = doc();
    let mut raster = Layer::new("masked", LayerContent::Raster(photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8)));
    raster.vector_mask = Some(vm);
    raster.psd_blocks.push((*b"vmsk", std::sync::Arc::new(vmsk)));
    raster.psd_blocks.push((*b"vogk", std::sync::Arc::new(vogk.clone())));
    d.layers.push(raster);

    let unedited = document_to_psd(&d).unwrap();
    assert_eq!(unedited.layers()[1].block(b"vogk").map(|b| &b.data), Some(&vogk), "unedited vector mask keeps vogk");

    let mut moved_doc = d.clone();
    moved_doc.layers[1].vector_mask.as_mut().unwrap().path = path.transform(&photocraft_geom::Affine::translate(30.0, 15.0));
    let moved = document_to_psd(&moved_doc).unwrap();
    assert!(moved.layers()[1].block(b"vogk").is_none(), "moved vector mask must drop stale vogk");

    let mut removed_doc = d;
    removed_doc.layers[1].vector_mask = None;
    let removed = document_to_psd(&removed_doc).unwrap();
    assert!(removed.layers()[1].block(b"vmsk").is_none());
    assert!(removed.layers()[1].block(b"vogk").is_none(), "removed vector mask must drop vogk");
}

/// #6180: Appearance fill and stroke alphas survive PSD save/load, and a redraw
/// (move/crop) uses those values instead of snapping to opaque.
#[test]
fn rectangle_appearance_alphas_survive_psd_and_redraw() {
    let mut d = doc();
    let sh = ShapeLayer {
        path: photocraft_vector::shapes::rect(16.0, 16.0, 128.0, 96.0),
        fill: Some(Fill::Solid(Color::rgba(1.0, 0.0, 0.0, 0.5))),
        stroke: Some(ShapeStroke { width: 4.0, paint: Fill::Solid(Color::rgba(0.0, 0.0, 1.0, 0.4)), opacity: 0.5, ..ShapeStroke::default() }),
        live: Some(LiveShape::Rect { rect: [16.0, 16.0, 128.0, 96.0], radii: [0.0; 4] }),
        ..Default::default()
    };
    d.layers.push(shape_layer(sh));
    let b = roundtrip(&d);
    let LayerContent::Shape(s) = &b.layers[1].content else { panic!("not a shape") };
    let Fill::Solid(fill) = s.fill.as_ref().unwrap() else { panic!("solid fill") };
    assert!((fill.alpha - 0.5).abs() < 1e-4, "fill appearance alpha {}", fill.alpha);
    let st = s.stroke.as_ref().unwrap();
    let Fill::Solid(stroke_c) = &st.paint else { panic!("solid stroke") };
    assert!((stroke_c.alpha - 0.4).abs() < 1e-4, "stroke colour alpha {}", stroke_c.alpha);
    assert!((st.opacity - 0.5).abs() < 1e-4, "stroke opacity {}", st.opacity);
    let mut redrawn = s.clone();
    redrawn.cache = Some(photocraft_vector::render_shape(&redrawn, photocraft_color::PixelFormat::RGBA8, Rect::new(0, 0, 256, 256)));
    let Fill::Solid(fill2) = redrawn.fill.as_ref().unwrap() else { panic!("solid fill") };
    assert!((fill2.alpha - 0.5).abs() < 1e-4);
    let st2 = redrawn.stroke.as_ref().unwrap();
    let Fill::Solid(stroke2) = &st2.paint else { panic!("solid stroke") };
    assert!((stroke2.alpha - 0.4).abs() < 1e-4);
    assert!((st2.opacity - 0.5).abs() < 1e-4);
}

#[test]
fn custom_stroke_styles_roundtrip_through_psd_vstk() {
    let base = doc();
    let clip = base.bounds();
    for align in [StrokeAlign::Inside, StrokeAlign::Center, StrokeAlign::Outside] {
        for (cap, join) in [(LineCap::Butt, LineJoin::Miter), (LineCap::Round, LineJoin::Round), (LineCap::Square, LineJoin::Bevel)] {
            let want = ShapeStroke {
                width: 5.0,
                paint: Fill::Solid(Color::rgb(0.0, 0.0, 1.0)),
                opacity: 0.5,
                align,
                cap,
                join,
                miter_limit: 2.0,
                dashes: vec![0.0, 2.0, 4.0, 1.0],
                dash_offset: -0.5,
            };
            let shape = ShapeLayer {
                path: Path::new(vec![Subpath::polygon(&[(32.0, 32.0), (160.0, 32.0), (96.0, 160.0)])]),
                stroke: Some(want.clone()),
                ..Default::default()
            };
            // The RGBA8 cache and the reference pixels are independent of PSD sample depth.
            let before = photocraft_vector::CompiledShape::new(&shape, 0.01, clip).render_rgba(clip);
            let cached = shape_layer(shape).content;
            for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
                let mut d = base.clone();
                d.depth = depth;
                d.layers.push(Layer::new("Shape", cached.clone()));
                let back = roundtrip(&d);
                let LayerContent::Shape(result) = &back.layers[1].content else { panic!("not a shape") };
                assert_eq!(result.stroke.as_ref().unwrap(), &want);
                let after = photocraft_vector::CompiledShape::new(result, 0.01, clip).render_rgba(clip);
                assert_eq!(before, after);
            }
        }
    }
}

#[test]
fn shape_layers_write_pixel_data_irrelevance_flag() {
    let mut d = doc();
    let solid = ShapeLayer {
        path: photocraft_vector::shapes::rect(16.0, 16.0, 96.0, 96.0),
        fill: Some(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))),
        ..ShapeLayer::default()
    };
    let gradient = ShapeLayer {
        path: photocraft_vector::shapes::rect(128.0, 128.0, 96.0, 96.0),
        fill: Some(Fill::gradient(vec![(0.0, Color::rgb(1.0, 0.0, 0.0)), (1.0, Color::rgb(0.0, 0.0, 1.0))], 90.0, 1.0, Default::default(), false)),
        ..ShapeLayer::default()
    };
    d.layers.push(shape_layer(solid));
    d.layers.push(shape_layer(gradient));

    let bytes = export(&d, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let file = craft_psd::PsdFile::from_bytes(&bytes).unwrap();

    for record in file.layers().iter().rev().take(2) {
        assert_eq!(record.flags.0 & 0x10, 0x10, "shape layer flags");
    }
}

/// A shape layer's Density and Feather (#5846) live in the PSD mask parameters, as Photoshop
/// writes a shape's vector-mask density and feather; with and without a vector stroke, at 8 and
/// 16 bits, the shape comes back a shape with both and renders its soft fill again.
#[test]
fn shape_density_and_feather_roundtrip_through_mask_parameters() {
    let square = Path::new(vec![Subpath::polygon(&[(64.0, 64.0), (192.0, 64.0), (192.0, 192.0), (64.0, 192.0)])]);
    for depth in [SampleType::U8, SampleType::U16] {
        for stroke in [None, Some(ShapeStroke { width: 2.0, ..ShapeStroke::default() })] {
            let mut d = Document::with_background("v", Size::new(256, 256), ColorMode::Rgb, depth, Color::WHITE);
            let mut sh = ShapeLayer {
                path: square.clone(),
                fill: Some(Fill::Solid(Color::BLACK)),
                stroke: stroke.clone(),
                density: 0.5,
                feather: 6.0,
                ..ShapeLayer::default()
            };
            sh.cache = Some(photocraft_vector::render_shape(&sh, d.pixel_format(), d.bounds()));
            d.layers.push(Layer::new("Shape", LayerContent::Shape(sh)));
            let bytes = export(&d, "x.psd", &ExportOptions::default()).unwrap().bytes;
            let file = craft_psd::PsdFile::from_bytes(&bytes).unwrap();
            let rec = file.layers().last().unwrap();
            let p = rec.layer_mask().and_then(|m| m.parameters).expect("mask parameters");
            assert_eq!((p.vector_density, p.vector_feather), (Some(128), Some(6.0)), "{depth:?}");
            assert!(rec.channel(-2).is_none(), "no user mask channel");
            let b = import("x.psd", &bytes).unwrap().document;
            let LayerContent::Shape(back) = &b.layers[1].content else { panic!("{depth:?} {stroke:?}: {}", b.layers[1].content.kind_name()) };
            assert_eq!((back.density, back.feather), (128.0 / 255.0, 6.0), "{depth:?} {stroke:?}");
            assert_eq!(back.stroke, stroke);
            assert!(b.layers[1].mask.is_none() && b.layers[1].vector_mask.is_none());
            let f = photocraft_compose::flatten(&b);
            assert!(f.get(128, 128)[0] < 0.01, "inside: black");
            assert!((f.get(4, 4)[0] - 127.0 / 255.0).abs() < 0.01, "{depth:?}: beyond the path at half density: {:?}", f.get(4, 4));
        }
    }
    // Defaults write no parameters.
    let mut d = doc();
    d.layers.push(shape_layer(ShapeLayer { path: square, fill: Some(Fill::Solid(Color::BLACK)), ..ShapeLayer::default() }));
    let bytes = export(&d, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let file = craft_psd::PsdFile::from_bytes(&bytes).unwrap();
    assert!(file.layers().last().unwrap().layer_mask().and_then(|m| m.parameters).is_none());
    let LayerContent::Shape(back) = &import("x.psd", &bytes).unwrap().document.layers[1].content else { panic!("a shape") };
    assert_eq!((back.density, back.feather), (1.0, 0.0));
}

#[test]
fn vector_mask_roundtrip_and_removal() {
    let mut d = doc();
    let mut l = Layer::raster("pix", d.pixel_format());
    l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 256, 256), &[0.0, 0.0, 0.0, 1.0]);
    let mut vm = VectorMask::new(Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (128.0, 0.0), (128.0, 256.0), (0.0, 256.0)])]));
    vm.linked = false;
    l.vector_mask = Some(vm.clone());
    d.layers.push(l);
    let b = roundtrip(&d);
    assert_eq!(b.layers[1].vector_mask.as_ref(), Some(&vm));
    assert!(b.layers[1].psd_blocks.iter().any(|(k, _)| k == b"vmsk"));
    // The composite honours it (left half black, right half white).
    let f = photocraft_compose::flatten(&b);
    assert!(f.get(10, 10)[0] < 0.01 && f.get(200, 10)[0] > 0.99);
    // Removing the vector mask removes the block.
    let mut c = b.clone();
    c.layers[1].vector_mask = None;
    let e = roundtrip(&c);
    assert!(e.layers[1].vector_mask.is_none());
    assert!(!e.layers[1].psd_blocks.iter().any(|(k, _)| k == b"vmsk" || k == b"vsms"));
    // Groups carry vector masks too.
    let mut g = doc();
    let mut grp = Layer::group("G", vec![Layer::raster("in", g.pixel_format())]);
    grp.vector_mask = Some(vm);
    g.layers.push(grp);
    assert!(roundtrip(&g).layers[1].vector_mask.is_some());
}

/// Every plain shape layer in the corpus (solid fill, no stroke, no effects, visible fill):
/// our fill coverage vs the alpha of Photoshop's pixels. Reported; asserted loosely.
#[cfg(feature = "corpus")]
#[test]
fn corpus_shape_coverage_matches_photoshop() {
    let root = photocraft_testkit::corpus::root().join("psd");
    let files = photocraft_testkit::corpus::psd_files("psd");
    let (mut n, mut good) = (0, 0);
    for p in &files {
        let name = p.strip_prefix(&root).unwrap_or(p).display().to_string();
        let bytes = std::fs::read(p).unwrap_or_default();
        let Ok(file) = PsdFile::from_bytes(&bytes) else { continue };
        let (d, _) = psd_to_document(&file);
        for (_, _, l) in d.walk() {
            let LayerContent::Shape(sh) = &l.content else { continue };
            let Some(cache) = &sh.cache else { continue };
            if sh.stroke.is_some() || !matches!(sh.fill, Some(Fill::Solid(_))) || !l.effects.items.is_empty() || sh.path.is_empty() {
                continue;
            }
            let r =
                cache.content_bounds().union(&photocraft_vector::fill_rasterizer(&sh.path, 0.01).pixel_bounds().unwrap_or(Rect::EMPTY)).intersect(&d.bounds());
            if r.is_empty() {
                continue;
            }
            let ours = photocraft_vector::path_coverage(&sh.path, r);
            let mut theirs = vec![[0.0f32; 4]; ours.len()];
            cache.read_rgba_into(r, &mut theirs);
            let (mut inter, mut uni, mut max) = (0.0f64, 0.0f64, 0.0f32);
            for (a, b) in ours.iter().zip(&theirs) {
                inter += f64::from(a.min(b[3]));
                uni += f64::from(a.max(b[3]));
                max = max.max((a - b[3]).abs());
            }
            let iou = inter / uni.max(1e-9);
            n += 1;
            if iou > 0.97 {
                good += 1;
            }
            eprintln!("{name:<55} {:<20} IoU {iou:.4} max {max:.3} subpaths {}", l.name.chars().take(20).collect::<String>(), sh.path.subpaths.len());
        }
    }
    eprintln!("vector corpus: {good}/{n} plain shape layers with IoU > 0.97");
    assert!(n > 0, "no plain shape layers in the corpus files of this run");
    assert!(good * 10 >= n * 9, "{good}/{n}");
}

/// (layer name, block key, data).
#[cfg(feature = "corpus")]
type NamedBlock = (String, [u8; 4], Arc<Vec<u8>>);

/// Unedited corpus shapes and vector masks export with byte-identical vector blocks.
#[cfg(feature = "corpus")]
#[test]
fn corpus_vector_blocks_survive_roundtrip() {
    let files = photocraft_testkit::corpus::psd_files("psd");
    let keys: [&[u8; 4]; 6] = [b"vmsk", b"vsms", b"vogk", b"vstk", b"vscg", b"SoCo"];
    let mut checked = 0;
    for p in &files {
        let bytes = std::fs::read(p).unwrap_or_default();
        let Ok(file) = PsdFile::from_bytes(&bytes) else { continue };
        let (d, _) = psd_to_document(&file);
        let Ok(out) = export(&d, "x.psd", &ExportOptions::default()) else { continue };
        let back = PsdFile::from_bytes(&out.bytes).unwrap();
        let blocks = |f: &PsdFile| -> Vec<NamedBlock> {
            f.layers()
                .iter()
                .flat_map(|l| {
                    let n = l.name();
                    l.blocks.iter().filter(|b| keys.contains(&&b.key)).map(move |b| (n.clone(), b.key, Arc::new(b.data.clone())))
                })
                .collect()
        };
        let (a, b) = (blocks(&file), blocks(&back));
        checked += a.len();
        let summary = |v: &[NamedBlock]| v.iter().map(|(n, k, d)| format!("{n}/{}:{}", String::from_utf8_lossy(k), d.len())).collect::<Vec<_>>();
        for x in &a {
            assert!(
                b.contains(x),
                "{}: {}/{} changed or missing; before {:?} after {:?}",
                p.display(),
                x.0,
                String::from_utf8_lossy(&x.1),
                summary(&a),
                summary(&b)
            );
        }
        // Saved paths too.
        for r in file.resources.iter().filter(|r| (2000..=2997).contains(&r.id)) {
            assert!(back.resources.iter().any(|q| q.id == r.id && q.data == r.data), "{}: path resource {}", p.display(), r.id);
        }
    }
    eprintln!("vector corpus: {checked} vector blocks byte-identical after round trip");
    assert!(checked > 0, "no vector blocks in the corpus files of this run");
}
