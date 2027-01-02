//! #29965: a layer named `*.svg` writes a standalone SVG wrapping the layer's PNG pixels.

use photocraft_doc::{Document, Layer};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::web_cmds::{generate_assets, parse_asset_name};

/// A transparent RGB 8-bit document with one 20 x 40 px pixel layer per name.
/// Each layer has an opaque red block in the top half, a semi-transparent green block in the
/// bottom-left, and a fully transparent region in the bottom-right so transparency is tested.
fn document(names: &[&str]) -> Document {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 60, "background": "transparent"})).unwrap();
    let mut doc = Document::clone(&s.active().unwrap().doc);
    let format = doc.pixel_format();
    let layer = |name: &&str| {
        let mut layer = Layer::raster(*name, format);
        let surf = layer.surface_mut().unwrap();
        // Bounding box: x in [5, 25) (width 20), y in [10, 50) (height 40).
        surf.fill_rect(Rect::new(5, 10, 25, 30), &[1.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(5, 30, 15, 50), &[0.0, 1.0, 0.0, 0.5]);
        // Bottom-right [15, 25) x [30, 50) remains fully transparent inside the 20 x 40 bounds.
        layer
    };
    doc.layers = names.iter().map(layer).collect::<Vec<_>>().into();
    doc
}

/// The files in the folder `dir`, with `/` between folder and name, sorted.
fn listed(dir: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().map(Result::unwrap) {
        let name = entry.file_name().into_string().unwrap();
        if entry.path().is_dir() {
            found.extend(listed(&entry.path()).into_iter().map(|file| format!("{name}/{file}")));
        } else {
            found.push(name);
        }
    }
    found.sort();
    found
}

/// Opens a written asset file through the engine's importer.
fn read(path: &std::path::Path) -> Document {
    crate::file_cmds::import(&path.to_string_lossy().to_lowercase(), &std::fs::read(path).unwrap()).unwrap_or_else(|e| panic!("{path:?}: {e}"))
}

fn size(path: &std::path::Path) -> (u32, u32) {
    let size = read(path).size;
    (size.width, size.height)
}

fn pixel(doc: &Document, x: i32, y: i32) -> [f32; 4] {
    let buf = photocraft_compose::render(doc, doc.bounds());
    let idx = (y as usize) * (doc.size.width as usize) + (x as usize);
    buf.px[idx]
}

#[test]
fn svg_layer_writes_valid_svg_and_roundtrips_pixels_with_transparency() {
    let dir = tempfile::tempdir().unwrap();
    let dir_str = dir.path().to_string_lossy().into_owned();
    let (files, errors) = generate_assets(&document(&["s.svg"]), &dir_str);
    assert_eq!(errors, Vec::<Value>::new());
    assert_eq!(listed(dir.path()), vec!["s.svg"]);
    assert_eq!(files.len(), 1);
    assert!(files[0].ends_with("s.svg"), "files: {files:?}");

    let svg_path = dir.path().join("s.svg");
    let text = std::fs::read_to_string(&svg_path).unwrap();
    assert!(text.contains(r#"width="20" height="40" viewBox="0 0 20 40""#), "{text}");
    assert!(text.contains(r#"<image id="s.svg" width="20" height="40" href="data:image/png;base64,"#), "{text}");

    let opened = read(&svg_path);
    assert_eq!((opened.size.width, opened.size.height), (20, 40));
    assert_eq!(opened.layers.len(), 1);
    assert_eq!(opened.layers[0].name, "s.svg");

    // Top-half pixel: opaque red.
    let top = pixel(&opened, 10, 10);
    assert!(top[0] > 0.95 && top[1] < 0.05 && top[2] < 0.05 && top[3] > 0.95, "top: {top:?}");
    // Bottom-left pixel: semi-transparent green.
    let bl = pixel(&opened, 5, 30);
    assert!(bl[0] < 0.05 && bl[1] > 0.9 && bl[2] < 0.05 && (bl[3] - 0.5).abs() < 0.05, "bottom-left: {bl:?}");
    // Bottom-right pixel: fully transparent.
    let br = pixel(&opened, 17, 35);
    assert!(br[3] < 0.01, "bottom-right should be transparent: {br:?}");
}

#[test]
fn svg_scale_and_size_prefixes_match_png() {
    let dir = tempfile::tempdir().unwrap();
    let names = ["200% scaled.svg", "200% scaled.png", "50x30 stretched.svg", "50x30 stretched.png", "?x20 prop.svg", "?x20 prop.png"];
    let (_, errors) = generate_assets(&document(&names), &dir.path().to_string_lossy());
    assert_eq!(errors, Vec::<Value>::new());

    for (svg, png, want) in [("scaled.svg", "scaled.png", (40, 80)), ("stretched.svg", "stretched.png", (50, 30)), ("prop.svg", "prop.png", (10, 20))] {
        let svg_path = dir.path().join(svg);
        let png_path = dir.path().join(png);
        assert_eq!(size(&svg_path), want, "{svg}");
        assert_eq!(size(&svg_path), size(&png_path), "{svg} vs {png}");
        let text = std::fs::read_to_string(&svg_path).unwrap();
        let expected_dims = format!(r#"width="{}" height="{}" viewBox="0 0 {} {}""#, want.0, want.1, want.0, want.1);
        assert!(text.contains(&expected_dims), "{svg}: {text}");
    }
}

#[test]
fn svg_layer_name_with_special_xml_characters_produces_valid_svg() {
    let dir = tempfile::tempdir().unwrap();
    let (_, errors) = generate_assets(&document(&["a&b.svg", "a'b.svg"]), &dir.path().to_string_lossy());
    assert_eq!(errors, Vec::<Value>::new());
    assert_eq!(listed(dir.path()), vec!["a&b.svg", "a'b.svg"]);

    let amp_path = dir.path().join("a&b.svg");
    let amp_text = std::fs::read_to_string(&amp_path).unwrap();
    assert!(amp_text.contains(r#"id="a&amp;b.svg""#), "{amp_text}");
    let amp_doc = read(&amp_path);
    assert_eq!((amp_doc.size.width, amp_doc.size.height), (20, 40));
    assert_eq!(amp_doc.layers[0].name, "a&b.svg");
    assert!(pixel(&amp_doc, 10, 10)[0] > 0.95);

    let apos_path = dir.path().join("a'b.svg");
    let apos_text = std::fs::read_to_string(&apos_path).unwrap();
    assert!(apos_text.contains(r#"id="a&apos;b.svg""#), "{apos_text}");
    let apos_doc = read(&apos_path);
    assert_eq!((apos_doc.size.width, apos_doc.size.height), (20, 40));
    assert_eq!(apos_doc.layers[0].name, "a'b.svg");

    #[cfg(unix)]
    {
        // Unix filenames can contain U+0001, which XML 1.0 cannot represent.
        let name = "a\u{1}b.svg";
        let path = dir.path().join(name);
        let (files, errors) = generate_assets(&document(&[name]), &dir.path().to_string_lossy());
        assert_eq!(errors, Vec::<Value>::new());
        assert_eq!(files, [path.to_string_lossy()]);
        let opened = read(&path);
        assert_eq!(opened.layers[0].name, "ab.svg");
    }
}

/// PhotoCraft opens an SVG's embedded image only up to 24,000,000 pixels and 16,384 px a side, so a larger asset is refused.
#[test]
fn svg_asset_over_the_embedded_pixel_limit_is_refused() {
    use crate::web_cmds::check_svg_pixels;
    assert!(check_svg_pixels("a.svg", 6000, 4000).is_ok(), "exactly the limit");
    assert!(check_svg_pixels("a.svg", 1, 1).is_ok());
    let err = check_svg_pixels("big.svg", 6000, 4001).unwrap_err().to_string();
    assert!(err.contains("big.svg") && err.contains("24000000"), "{err}");
    assert!(check_svg_pixels("big.svg", u32::MAX, u32::MAX).is_err(), "no overflow");
    assert!(check_svg_pixels("wide.svg", 16_384, 1_000).is_ok(), "exactly the side limit");
    assert!(check_svg_pixels("tall.svg", 1_000, 16_384).is_ok(), "exactly the side limit");
    let err = check_svg_pixels("20000x40 wide.svg", 20_000, 40).unwrap_err().to_string();
    assert!(err.contains("wide.svg") && err.contains("16384"), "{err}");
    assert!(check_svg_pixels("tall.svg", 40, 16_385).is_err(), "one past the side limit");
}

#[test]
fn command_reply_lists_svg_and_other_extensions_keep_behaviour() {
    let mut s = crate::session();
    s.execute("prefs.set", json!({"path": "plugIns.generatorEnabled", "value": true})).unwrap();
    s.execute("file.new", json!({"width": 60, "height": 60, "background": "transparent"})).unwrap();
    {
        let doc = s.active_mut().unwrap().doc_mut();
        *doc = document(&["s.svg", "upper.SVG", "keep.png", "keep.jpg", "keep.gif", "keep.webp", "notes.txt", "bad.svg2"]).into();
    }
    let dir = tempfile::tempdir().unwrap();
    let dir_str = dir.path().to_string_lossy().into_owned();
    let reply = s.execute("file.generate.imageAssets", json!({"on": true, "dir": dir_str})).unwrap();

    assert_eq!(reply["enabled"], true);
    assert_eq!(reply["errors"], json!([]));
    let reply_files: Vec<&str> = reply["files"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(reply_files.iter().any(|f| f.ends_with("s.svg")), "reply files: {reply_files:?}");
    assert!(reply_files.iter().any(|f| f.ends_with("upper.SVG")), "reply files: {reply_files:?}");
    assert_eq!(listed(dir.path()), vec!["keep.gif", "keep.jpg", "keep.png", "keep.webp", "s.svg", "upper.SVG"]);

    let head = |name: &str| std::fs::read(dir.path().join(name)).unwrap()[..12].to_vec();
    assert_eq!(&head("keep.png")[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&head("keep.jpg")[..3], &[0xff, 0xd8, 0xff]);
    assert_eq!(&head("keep.gif")[..6], b"GIF89a");
    assert_eq!(&head("keep.webp")[8..12], b"WEBP");
    assert!(std::fs::read_to_string(dir.path().join("upper.SVG")).unwrap().starts_with("<svg "));
    assert!(parse_asset_name("notes.txt", 72.0).is_empty());
    assert!(parse_asset_name("bad.svg2", 72.0).is_empty());
}
