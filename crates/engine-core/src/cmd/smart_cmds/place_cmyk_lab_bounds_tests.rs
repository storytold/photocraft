//! #30969: A 200 × 150 opaque image placed into an 800 × 600 CMYK 8-bit or Lab 8-bit document
//! keeps its real bounds (300,225..500,375) instead of expanding to the 256 × 256 tile size,
//! before and after commit, so Properties shows W 200 and H 150, aligning horizontal centres to
//! the canvas leaves the layer at X 300, and visible pixels stay unchanged.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::damage::layer_bounds;
use crate::transform_cmds::transform_bounds;

const EXPECTED_RECT: Rect = Rect::new(300, 225, 500, 375);
const RGB_SAMPLE: [u8; 3] = [210, 65, 40];

fn opaque_png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((w * h * 3) as usize);
    for _ in 0..(w * h) {
        pixels.extend_from_slice(&rgb);
    }
    let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, pixels).unwrap();
    photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

fn png_file(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("photocraft-place-cmyk-lab-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("art.png");
    std::fs::write(&path, opaque_png(200, 150, RGB_SAMPLE)).unwrap();
    path
}

fn listed_bounds(s: &mut Session, id: LayerId) -> serde_json::Value {
    let listed = s.execute("layer.list", json!({})).unwrap();
    listed["layers"].as_array().unwrap().iter().find(|row| row["id"] == json!(id.0)).unwrap_or_else(|| panic!("layer {id:?} missing from layer.list"))["bounds"]
        .clone()
}

fn expected_converted_pixel(doc: &photocraft_doc::Document) -> Vec<u8> {
    let dst_profile = crate::color_cmds::document_profile(doc);
    let transform = craft_cms::Transform::new(craft_cms::Builtin::Srgb.profile(), &dst_profile, craft_cms::Intent::RelativeColorimetric, true).unwrap();
    let src = [RGB_SAMPLE[0], RGB_SAMPLE[1], RGB_SAMPLE[2], 255];
    let ds = doc.pixel_format().channels();
    let mut dst = vec![0u8; ds];
    transform.convert_bytes_many(craft_cms::SampleKind::U8, vec![(&src[..], &mut dst[..])], 4, ds, true).unwrap();
    dst
}

fn assert_placed_bounds_and_pixels(s: &mut Session, id: LayerId, mode: ColorMode, label: &str) {
    let expected_px = {
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.mode, mode, "{label}: document mode changed");
        assert_eq!(doc.depth, SampleType::U8, "{label}: document depth changed");
        let layer = doc.layer(id).expect("placed layer");
        assert_eq!(layer_bounds(layer), Some(EXPECTED_RECT), "{label}: layer_bounds");
        assert_eq!(transform_bounds(doc, layer), EXPECTED_RECT, "{label}: Properties transform_bounds");
        let surf = layer.surface().expect("placed smart object cache");
        assert!(surf.default_pixel().iter().all(|&v| v == 0.0), "{label}: default pixel must stay all zeros");
        assert_eq!(surf.content_bounds(), EXPECTED_RECT, "{label}: surface content_bounds");
        expected_converted_pixel(doc)
    };
    assert_eq!(listed_bounds(s, id), json!([300, 225, 200, 150]), "{label}: Properties/layer.list bounds");

    let doc = &s.active().unwrap().doc;
    let surf = doc.layer(id).unwrap().surface().unwrap();
    let ds = doc.pixel_format().channels();
    // Every visible pixel inside the 200 × 150 placement matches the ICC-converted colour with full alpha.
    let region = surf.read_region(EXPECTED_RECT);
    assert_eq!(region.len(), (EXPECTED_RECT.width() * EXPECTED_RECT.height()) as usize * ds);
    for (i, px) in region.chunks_exact(ds).enumerate() {
        let bytes: Vec<u8> = px.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
        assert_eq!(bytes, expected_px, "{label}: visible pixel #{i} changed");
    }
    // Padding outside 300,225..500,375 (inside the old 256 × 256 tile) is clear.
    for (x, y) in [(500, 225), (555, 480), (300, 375)] {
        let px = surf.read_region(Rect::new(x, y, x + 1, y + 1));
        assert_eq!(*px.last().unwrap(), 0.0, "{label}: pixel at ({x},{y}) should be transparent");
    }
}

#[test]
fn placed_image_in_cmyk_and_lab_8bit_keeps_exact_bounds_before_and_after_commit_and_align() {
    let path = png_file("sync");
    for (mode_str, mode) in [("cmyk", ColorMode::Cmyk), ("lab", ColorMode::Lab)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 800, "height": 600, "mode": mode_str, "depth": 8, "background": "white"})).unwrap();
        let placed = s.execute("file.placeEmbedded", json!({"path": path.to_string_lossy(), "smartObject": true})).unwrap();
        let id = LayerId(placed["layer"].as_u64().unwrap());

        // Before commit (initial placed cache from PlaceSteps / composite_in_blocks).
        assert_placed_bounds_and_pixels(&mut s, id, mode, &format!("{mode_str} before commit"));

        // After commit (direct smart-object render and a committed non-identity Free Transform round trip
        // that drops and regenerates the layer's cache at 300,225..500,375).
        let rendered = {
            let doc = &s.active().unwrap().doc;
            let LayerContent::Smart(sm) = &doc.layer(id).unwrap().content else {
                panic!("{mode_str}: expected Smart Object");
            };
            crate::smart_cmds::render(doc, sm).unwrap().expect("rendered smart object cache")
        };
        assert_eq!(rendered.content_bounds(), EXPECTED_RECT, "{mode_str} after commit render");
        s.execute("edit.transform", json!({"dx": 10.0, "dy": 0.0})).unwrap();
        assert_eq!(layer_bounds(s.active().unwrap().doc.layer(id).unwrap()), Some(Rect::new(310, 225, 510, 375)), "{mode_str} shifted");
        s.execute("edit.transform", json!({"dx": -10.0, "dy": 0.0})).unwrap();
        assert_placed_bounds_and_pixels(&mut s, id, mode, &format!("{mode_str} after commit"));

        // Aligning horizontal centres to canvas (both directly and with everything selected) leaves X at 300.
        s.execute("layer.align.horizontalCenters", json!({"to": "canvas"})).unwrap();
        assert_placed_bounds_and_pixels(&mut s, id, mode, &format!("{mode_str} after align to canvas"));
        s.execute("select.all", json!({})).unwrap();
        s.execute("layer.align.horizontalCenters", json!({})).unwrap();
        assert_placed_bounds_and_pixels(&mut s, id, mode, &format!("{mode_str} after select-all align"));
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn place_bytes_in_cmyk_and_lab_8bit_keeps_exact_bounds() {
    let bytes = opaque_png(200, 150, RGB_SAMPLE);
    for (mode_str, mode) in [("cmyk", ColorMode::Cmyk), ("lab", ColorMode::Lab)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 800, "height": 600, "mode": mode_str, "depth": 8, "background": "white"})).unwrap();
        let placed = crate::file_cmds::place_bytes(&mut s, "art.png", bytes.clone(), None, &json!({"smartObject": true})).unwrap();
        let id = LayerId(placed["layer"].as_u64().unwrap());
        assert_placed_bounds_and_pixels(&mut s, id, mode, &format!("{mode_str} place_bytes"));
    }
}

#[test]
fn placed_cmyk_and_lab_smart_object_with_twirl_keeps_bounds_inside_canvas() {
    let bytes = opaque_png(200, 150, RGB_SAMPLE);
    for mode_str in ["cmyk", "lab"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 800, "height": 600, "mode": mode_str, "depth": 8, "background": "white"})).unwrap();
        let placed = crate::file_cmds::place_bytes(&mut s, "art.png", bytes.clone(), None, &json!({"smartObject": true})).unwrap();
        let id = LayerId(placed["layer"].as_u64().unwrap());
        s.execute("filter.distort.twirl", json!({"angle": 50})).unwrap();

        let doc = &s.active().unwrap().doc;
        let bounds = layer_bounds(doc.layer(id).unwrap()).expect("filtered layer bounds");
        assert!(bounds.x0 > 0 && bounds.y0 > 0 && bounds.x1 < 800 && bounds.y1 < 600, "{mode_str} twirl bounds expanded to canvas: {bounds:?}");
    }
}

#[test]
fn placed_cmyk_and_lab_smart_object_with_average_keeps_visible_colour() {
    let bytes = opaque_png(200, 150, RGB_SAMPLE);
    for mode_str in ["cmyk", "lab"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 800, "height": 600, "mode": mode_str, "depth": 8, "background": "white"})).unwrap();
        let placed = crate::file_cmds::place_bytes(&mut s, "art.png", bytes.clone(), None, &json!({"smartObject": true})).unwrap();
        let id = LayerId(placed["layer"].as_u64().unwrap());
        let (fmt, before) = {
            let doc = &s.active().unwrap().doc;
            let surf = doc.layer(id).unwrap().surface().unwrap();
            (surf.format(), surf.read_region(Rect::new(400, 300, 401, 301)))
        };
        s.execute("filter.blur.average", json!({})).unwrap();

        let doc = &s.active().unwrap().doc;
        let surf = doc.layer(id).unwrap().surface().unwrap();
        assert_eq!(surf.content_bounds(), EXPECTED_RECT, "{mode_str} average bounds");
        let after = surf.read_region(Rect::new(400, 300, 401, 301));
        let before_rgba = photocraft_raster::to_rgba(&fmt, &before);
        let after_rgba = photocraft_raster::to_rgba(&fmt, &after);
        for (ch, (&g, &e)) in after_rgba.iter().zip(&before_rgba).enumerate() {
            assert!((g - e).abs() < 0.02, "{mode_str} average RGBA channel {ch}: got {after_rgba:?}, before {before_rgba:?}");
        }
    }
}
