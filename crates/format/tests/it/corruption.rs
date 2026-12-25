//! Damaged or hostile bundles must fail cleanly, never panic.

use crate::common;
use common::*;
use photocraft_color::{ColorMode, SampleType};
use photocraft_format::*;
use proptest::prelude::*;
use std::io::Read;

fn sample() -> Vec<u8> {
    save_to_bytes(&rich_doc(ColorMode::Rgb, SampleType::U8), &SaveOptions::default()).unwrap()
}

fn rebuild(bytes: &[u8], f: impl Fn(&str, Vec<u8>) -> Option<Vec<u8>>) -> Vec<u8> {
    let r = zip::ZipReader::new(bytes).unwrap();
    let mut z = zip::ZipWriter::new();
    for e in &r.entries {
        if let Some(d) = f(&e.name, r.read(e, usize::MAX).unwrap()) {
            z.add(&e.name, &d).unwrap();
        }
    }
    z.finish().unwrap()
}

#[test]
fn older_bundles_without_text_metadata_still_load() {
    let mut doc = rich_doc(ColorMode::Rgb, SampleType::U8);
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    let old = rebuild(&bytes, |name, data| {
        if name != "manifest.json" {
            return Some(data);
        }
        let mut manifest: serde_json::Value = serde_json::from_slice(&data).unwrap();
        assert!(manifest["document"]["metadata"].as_object_mut().unwrap().remove("text").is_some());
        Some(serde_json::to_vec(&manifest).unwrap())
    });
    doc.metadata.text.clear();
    assert_eq!(load_from_bytes(&old).unwrap(), doc);
}

#[test]
fn older_selected_areas_channels_keep_the_selection_they_loaded() {
    // #17641: a Selected Areas alpha used to store selection strength; it now stores the gray it shows.
    let mut doc = rich_doc(ColorMode::Rgb, SampleType::U8);
    // An empty one too: its conversion must not allocate the canvas.
    let mut empty = photocraft_doc::AlphaChannel::new("Empty", photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8));
    empty.indicates = photocraft_doc::ColorIndicates::SelectedAreas;
    doc.channels.push(empty);
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    let old = rebuild(&bytes, |name, data| {
        if name != "manifest.json" {
            return Some(data);
        }
        let mut manifest: serde_json::Value = serde_json::from_slice(&data).unwrap();
        for ch in manifest["document"]["channels"].as_array_mut().unwrap() {
            assert!(ch.as_object_mut().unwrap().remove("shown_gray").is_some(), "saved channels carry the marker");
        }
        Some(serde_json::to_vec(&manifest).unwrap())
    });
    let loaded = load_from_bytes(&old).unwrap();
    let area = doc.bounds();
    assert!(doc.channels.iter().any(|c| c.indicates == photocraft_doc::ColorIndicates::SelectedAreas && c.spot.is_none()));
    for (was, now) in doc.channels.iter().zip(&loaded.channels) {
        let (before, after) = (was.surface.read_region(area), now.surface.read_region(area));
        if was.indicates == photocraft_doc::ColorIndicates::SelectedAreas && was.spot.is_none() {
            assert!(before.iter().zip(&after).all(|(b, a)| (a + b - 1.0).abs() <= 0.5 / 255.0), "{}: the old strength becomes the shown gray", was.name);
        } else {
            assert_eq!(before, after, "{}: unchanged", was.name);
        }
    }
    assert_eq!(loaded.quick_mask, doc.quick_mask, "the Quick Mask keeps storing selection strength");
    let empty = loaded.channels.last().unwrap();
    assert_eq!(empty.surface.tile_count(), 0, "the empty channel stays unallocated");
    assert_eq!(empty.surface.sample_channel(0, 0, 0), 1.0, "and reads white, nothing selected");
}

#[test]
fn truncation_never_panics_and_fails() {
    let b = sample();
    let step = (b.len() / 200).max(1);
    for cut in (0..b.len()).step_by(step) {
        assert!(load_from_bytes(&b[..cut]).is_err(), "cut at {cut}");
    }
}

#[test]
fn byte_flips_detected() {
    let b = sample();
    let mut rng = common::Rng::new(9);
    let mut failures = 0;
    for _ in 0..300 {
        let mut c = b.clone();
        let i = (rng.next() as usize) % c.len();
        c[i] ^= 0x20;
        if load_from_bytes(&c).is_err() {
            failures += 1;
        }
    }
    // Some flips hit unused header fields; most must be caught (CRC + hashes).
    assert!(failures > 200, "{failures}");
}

#[test]
fn missing_tile_is_error() {
    let b = rebuild(&sample(), |n, d| (!n.starts_with("tiles/")).then_some(d));
    assert!(matches!(load_from_bytes(&b), Err(FormatError::Corrupt(_))));
}

/// The entry names of a bundle's tiles.
fn tile_names(bytes: &[u8]) -> Vec<String> {
    zip::ZipReader::new(bytes).unwrap().entries.iter().filter(|e| e.name.starts_with("tiles/")).map(|e| e.name.clone()).collect()
}

fn salvage(bytes: &[u8]) -> Result<(photocraft_doc::Document, Vec<Damage>)> {
    load_from_bytes_salvaging(bytes, &LoadOptions::default())
}

/// A damaged tile costs its own area of the parts that use it, and nothing else.
#[test]
fn salvaging_leaves_a_damaged_tile_blank_and_names_what_it_belongs_to() {
    let mut doc = photocraft_doc::Document::new("Work", photocraft_geom::Size::new(600, 300), ColorMode::Rgb, SampleType::U8);
    for (name, at, value) in [("Sky", 10, 0.2), ("Sea", 20, 0.4)] {
        let mut layer = photocraft_doc::Layer::raster(name, doc.pixel_format());
        let surface = layer.surface_mut().unwrap();
        for x in [at, at + 300] {
            surface.write_pixel(x, 5, &[value, x as f32 / 600.0, 1.0, 1.0]);
        }
        doc.layers.push(layer);
    }
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    let whole = load_from_bytes(&bytes).unwrap();
    assert_eq!(salvage(&bytes).unwrap(), (whole.clone(), Vec::new()), "an undamaged file loads as usual");

    let tiles = tile_names(&bytes);
    assert_eq!(tiles.len(), 4);
    let mut hit = Vec::new();
    for bad in &tiles {
        let missing = rebuild(&bytes, |n, d| (n != bad).then_some(d));
        let garbage = rebuild(&bytes, |n, d| Some(if n == bad { vec![7; d.len()] } else { d }));
        let swapped = rebuild(&bytes, |n, d| Some(if n == bad { entry_bytes(&bytes, tiles.iter().find(|t| *t != bad).unwrap()) } else { d }));
        for damaged in [missing, garbage, swapped] {
            assert!(load_from_bytes(&damaged).is_err(), "a plain load still refuses it");
            let (doc, damage) = salvage(&damaged).unwrap();
            assert_eq!(damage.len(), 1, "{damage:?}");
            assert_eq!(damage[0].tiles, 1);
            let blank: Vec<_> = (0..2)
                .flat_map(|i| [0, 1].map(|tx| (i, photocraft_geom::TileCoord::new(tx, 0))))
                .filter(|&(i, c)| {
                    let (now, then) = (doc.layers[i].surface().unwrap(), whole.layers[i].surface().unwrap());
                    assert!(now.tile(c).is_none() || now.tile(c) == then.tile(c));
                    now.tile(c).is_none()
                })
                .collect();
            assert_eq!(blank.len(), 1, "only the damaged tile is blank");
            assert_eq!(damage[0].part, format!("layer \"{}\"", whole.layers[blank[0].0].name));
            hit.push(blank[0]);
        }
    }
    hit.dedup();
    assert_eq!(hit.len(), 4, "each tile was tried");
}

/// A damaged area of a mask takes the mask's default value, so it reveals or hides all of it.
#[test]
fn a_damaged_mask_area_takes_the_masks_default() {
    for (default, painted) in [(1.0, 0.25), (0.0, 0.75)] {
        let mut doc = photocraft_doc::Document::new("Work", photocraft_geom::Size::new(300, 20), ColorMode::Rgb, SampleType::U8);
        let mut layer = photocraft_doc::Layer::raster("Sky", doc.pixel_format());
        let mut mask = if default == 1.0 { photocraft_doc::LayerMask::reveal_all() } else { photocraft_doc::LayerMask::hide_all() };
        for x in [5, 280] {
            mask.surface.write_pixel(x, 5, &[painted]);
        }
        layer.mask = Some(mask);
        doc.layers.push(layer);
        let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
        for bad in tile_names(&bytes) {
            let (now, damage) = salvage(&rebuild(&bytes, |n, d| (n != bad).then_some(d))).unwrap();
            assert_eq!(damage, [Damage { part: "the mask of layer \"Sky\"".into(), tiles: 1 }]);
            let value = |doc: &photocraft_doc::Document, x| doc.layers[0].mask.as_ref().unwrap().value(x, 5);
            let kept = [5, 280].into_iter().filter(|&x| value(&now, x) == value(&doc, x)).count();
            let blank = [5, 280].into_iter().filter(|&x| value(&now, x) == default).count();
            assert_eq!((kept, blank), (1, 1));
        }
    }
}

/// What was salvaged is a document like any other for crash recovery.
#[test]
fn a_salvaged_document_is_recovered_as_it_was() {
    let bytes = sample();
    let bad = tile_names(&bytes).swap_remove(0);
    let (doc, damage) = salvage(&rebuild(&bytes, |n, d| (n != bad).then_some(d))).unwrap();
    assert!(!damage.is_empty());
    let dir = temp_dir("salvaged-recovery");
    let saver = Autosaver::new(&dir, "work");
    saver.request(std::sync::Arc::new(doc.clone()), 1, None, SaveOptions::default());
    saver.flush().unwrap().unwrap();
    let entries = list_recovery(&dir);
    assert_eq!(entries.len(), 1);
    assert_eq!(recover(&entries[0]).unwrap(), doc);
    std::fs::remove_dir_all(dir).unwrap();
}

fn entry_bytes(bytes: &[u8], name: &str) -> Vec<u8> {
    zip::ZipReader::new(bytes).unwrap().read_by_name(name, usize::MAX).unwrap()
}

/// Whichever tile of a document that uses every kind of content is damaged, the rest opens.
#[test]
fn salvaging_opens_a_rich_document_whichever_tile_is_damaged() {
    let bytes = sample();
    let mut parts = std::collections::BTreeSet::new();
    for bad in tile_names(&bytes) {
        let (doc, damage) = salvage(&rebuild(&bytes, |n, d| (n != bad).then_some(d))).unwrap();
        assert!(!damage.is_empty(), "{bad} is reported");
        parts.extend(damage.into_iter().map(|d| d.part));
        // What opened can be saved and opened again.
        assert_eq!(load_from_bytes(&save_to_bytes(&doc, &SaveOptions::default()).unwrap()).unwrap(), doc);
    }
    assert!(parts.iter().any(|p| p.starts_with("the mask of layer")) && parts.iter().any(|p| p.starts_with("channel")), "{parts:?}");
    // With every tile gone, each of them is counted, and it is still not an error.
    let (_, damage) = salvage(&rebuild(&bytes, |n, d| (!n.starts_with("tiles/")).then_some(d))).unwrap();
    assert!(damage.len() >= parts.len());
}

/// Salvaging is only for pixels: a file whose structure or embedded data is damaged, or that goes
/// past a limit, still fails.
#[test]
fn salvaging_does_not_cover_other_damage_or_limits() {
    let bytes = sample();
    assert!(matches!(salvage(&rebuild(&bytes, |n, d| (!n.starts_with("blobs/")).then_some(d))), Err(FormatError::Corrupt(_))));
    assert!(salvage(&rebuild(&bytes, |n, d| (n != "manifest.json").then_some(d))).is_err());
    assert!(salvage(&bytes[..bytes.len() / 2]).is_err());
    let tight = LoadOptions { max_total_bytes: 1000, ..LoadOptions::default() };
    assert!(matches!(load_from_bytes_salvaging(&bytes, &tight), Err(FormatError::LimitExceeded(_))));
}

/// `bytes` with its manifest changed by `f`.
fn with_manifest(bytes: &[u8], f: impl Fn(&mut serde_json::Value)) -> Vec<u8> {
    rebuild(bytes, |n, d| {
        Some(if n == "manifest.json" {
            let mut manifest = serde_json::from_slice(&d).unwrap();
            f(&mut manifest);
            serde_json::to_vec(&manifest).unwrap()
        } else {
            d
        })
    })
}

/// One layer with two different tiles side by side.
fn two_tiles() -> Vec<u8> {
    let mut doc = photocraft_doc::Document::new("Work", photocraft_geom::Size::new(600, 20), ColorMode::Rgb, SampleType::U8);
    let mut layer = photocraft_doc::Layer::raster("Sky", doc.pixel_format());
    for (x, value) in [(5, 0.25), (300, 0.75)] {
        layer.surface_mut().unwrap().write_pixel(x, 5, &[value, 0.0, 1.0, 1.0]);
    }
    doc.layers.push(layer);
    save_to_bytes(&doc, &SaveOptions::default()).unwrap()
}

/// The file names each tile by its hash; a name that is no hash is damage to the manifest, not to a tile.
#[test]
fn salvaging_refuses_a_malformed_tile_hash() {
    for hash in ["", "../manifest", "xyz"] {
        let bytes = with_manifest(&two_tiles(), |m| m["document"]["layers"][0]["content"]["surface"]["tiles"][0]["hash"] = hash.into());
        let result = salvage(&bytes);
        assert!(matches!(&result, Err(FormatError::Corrupt(why)) if why.contains("invalid tile hash")), "{hash:?}: {result:?}");
    }
}

/// Two tiles at one place are refused whichever of them is damaged: no part is reported blank and then filled.
#[test]
fn salvaging_refuses_two_tiles_at_one_place() {
    let bytes = with_manifest(&two_tiles(), |m| {
        let tiles = &mut m["document"]["layers"][0]["content"]["surface"]["tiles"];
        tiles[1]["tx"] = tiles[0]["tx"].clone();
    });
    let tiles = tile_names(&bytes);
    assert_eq!(tiles.len(), 2);
    for bad in &tiles {
        let result = salvage(&rebuild(&bytes, |n, d| (n != bad).then_some(d)));
        assert!(matches!(&result, Err(FormatError::Corrupt(why)) if why.contains("duplicate tile")), "{result:?}");
    }
    // Also when both name the same damaged tile.
    let twice = with_manifest(&bytes, |m| {
        let tiles = &mut m["document"]["layers"][0]["content"]["surface"]["tiles"];
        tiles[1]["hash"] = tiles[0]["hash"].clone();
    });
    let result = salvage(&rebuild(&twice, |n, d| (!n.starts_with("tiles/")).then_some(d)));
    assert!(matches!(&result, Err(FormatError::Corrupt(why)) if why.contains("duplicate tile")), "{result:?}");
}

/// A tile that is intact but of another size than its surface needs is a manifest that is wrong, not a damaged tile.
#[test]
fn salvaging_refuses_an_intact_tile_of_another_size() {
    let mut doc = photocraft_doc::Document::new("Work", photocraft_geom::Size::new(300, 20), ColorMode::Rgb, SampleType::U8);
    let mut layer = photocraft_doc::Layer::raster("Sky", doc.pixel_format());
    layer.surface_mut().unwrap().write_pixel(5, 5, &[0.25, 0.0, 1.0, 1.0]);
    let mut mask = photocraft_doc::LayerMask::reveal_all();
    mask.surface.write_pixel(5, 5, &[0.5]);
    layer.mask = Some(mask);
    doc.layers.push(layer);
    let bytes = with_manifest(&save_to_bytes(&doc, &SaveOptions::default()).unwrap(), |m| {
        let layer = &mut m["document"]["layers"][0];
        // The mask's tile is smaller than a layer's.
        layer["content"]["surface"]["tiles"][0]["hash"] = layer["mask"]["surface"]["tiles"][0]["hash"].clone();
    });
    let result = salvage(&bytes);
    assert!(matches!(&result, Err(FormatError::Corrupt(why)) if why.contains("expected")), "{result:?}");
}

/// One tile can't have two sizes: that is a wrong manifest, also when the tile itself is damaged.
#[test]
fn salvaging_refuses_a_damaged_tile_of_two_sizes() {
    let mut doc = photocraft_doc::Document::new("Work", photocraft_geom::Size::new(300, 20), ColorMode::Rgb, SampleType::U8);
    let mut layer = photocraft_doc::Layer::raster("Sky", doc.pixel_format());
    layer.surface_mut().unwrap().write_pixel(5, 5, &[0.25, 0.0, 1.0, 1.0]);
    let mut mask = photocraft_doc::LayerMask::reveal_all();
    mask.surface.write_pixel(5, 5, &[0.5]);
    layer.mask = Some(mask);
    doc.layers.push(layer);
    let bytes = with_manifest(&save_to_bytes(&doc, &SaveOptions::default()).unwrap(), |m| {
        let layer = &mut m["document"]["layers"][0];
        layer["mask"]["surface"]["tiles"][0]["hash"] = layer["content"]["surface"]["tiles"][0]["hash"].clone();
    });
    let result = salvage(&rebuild(&bytes, |n, d| (!n.starts_with("tiles/")).then_some(d)));
    assert!(matches!(&result, Err(FormatError::Corrupt(why)) if why.contains("different sizes")), "{result:?}");
}

/// The recorded Color Table indices stay unless their own layer is damaged.
#[test]
fn color_indices_are_dropped_only_with_their_own_layer() {
    let mut doc = photocraft_doc::Document::new("Work", photocraft_geom::Size::new(20, 20), ColorMode::Rgb, SampleType::U8);
    for (name, value) in [("Indexed", 0.25), ("Other", 0.75)] {
        let mut layer = photocraft_doc::Layer::raster(name, doc.pixel_format());
        layer.surface_mut().unwrap().write_pixel(5, 5, &[value, 0.0, 1.0, 1.0]);
        doc.layers.push(layer);
    }
    // Indices are saved only beside a Color Table.
    doc.color_table = Some(photocraft_doc::ColorTable { colors: vec![[0, 0, 0]; 4], transparent: None });
    let canvas = photocraft_geom::Rect::new(0, 0, 20, 20);
    let indexed = &doc.layers[0];
    doc.color_indices = photocraft_doc::ColorIndices::new(indexed.id, indexed.surface().unwrap(), canvas, &[3; 400]);
    let mut mask = photocraft_doc::LayerMask::reveal_all();
    mask.surface.write_pixel(5, 5, &[0.5]);
    doc.layers[0].mask = Some(mask);
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    let manifest: serde_json::Value = serde_json::from_slice(&entry_bytes(&bytes, "manifest.json")).unwrap();
    let layers = &manifest["document"]["layers"];
    for (surface, part, kept) in [
        (&layers[1]["content"]["surface"], "layer \"Other\"", true),
        (&layers[0]["mask"]["surface"], "the mask of layer \"Indexed\"", true),
        (&layers[0]["content"]["surface"], "layer \"Indexed\"", false),
    ] {
        let hash = surface["tiles"][0]["hash"].as_str().unwrap();
        let (doc, damage) = salvage(&rebuild(&bytes, |n, d| (!n.contains(hash)).then_some(d))).unwrap();
        assert_eq!(damage, [Damage { part: part.into(), tiles: 1 }]);
        assert_eq!(doc.color_indices.is_some(), kept, "{part}");
        if let Some(indices) = &doc.color_indices {
            let known = indices.known(doc.layers[0].id, doc.layers[0].surface().unwrap(), canvas);
            assert_eq!(known, Some(vec![3; 400]), "they still hold for the layer");
        }
    }
}

/// A damaged area of a Smart Filter mask is reported as the mask's, not as the layer's pixels.
#[test]
fn a_damaged_smart_filter_mask_is_named() {
    let mut doc = photocraft_doc::Document::new("Work", photocraft_geom::Size::new(300, 20), ColorMode::Rgb, SampleType::U8);
    let mut mask = photocraft_doc::LayerMask::reveal_all();
    mask.surface.write_pixel(5, 5, &[0.5]);
    let mut smart = rich_doc(ColorMode::Rgb, SampleType::U8).walk().iter().find_map(|(_, _, l)| match &l.content {
        photocraft_doc::LayerContent::Smart(smart) => Some(smart.clone()),
        _ => None,
    });
    let smart = smart.as_mut().expect("the sample has a smart object");
    smart.cache = None;
    smart.filter_mask = Some(mask);
    let mut layer = photocraft_doc::Layer::raster("Logo", doc.pixel_format());
    layer.content = photocraft_doc::LayerContent::Smart(smart.clone());
    doc.layers.push(layer);
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    assert_eq!(tile_names(&bytes).len(), 1);
    let (_, damage) = salvage(&rebuild(&bytes, |n, d| (!n.starts_with("tiles/")).then_some(d))).unwrap();
    assert_eq!(damage, [Damage { part: "the smart filter mask of layer \"Logo\"".into(), tiles: 1 }]);
}

/// A missing tile takes nothing from the load's memory budget; what was decompressed does, damaged or not.
#[test]
fn a_missing_tile_leaves_its_share_of_the_budget() {
    let bytes = two_tiles();
    let one_tile = LoadOptions { max_total_bytes: 256 * 256 * 4, ..LoadOptions::default() };
    assert!(matches!(load_from_bytes_with(&bytes, &one_tile), Err(FormatError::LimitExceeded(_))), "two tiles don't fit");
    let tiles = tile_names(&bytes);
    for bad in &tiles {
        let (doc, damage) = load_from_bytes_salvaging(&rebuild(&bytes, |n, d| (n != bad).then_some(d)), &one_tile).unwrap();
        assert_eq!(damage, [Damage { part: "layer \"Sky\"".into(), tiles: 1 }]);
        assert_eq!(doc.layers[0].surface().unwrap().tile_count(), 1, "the other tile is read");
    }
    // Swapped contents are decompressed before the hash shows it.
    let swapped = rebuild(&bytes, |n, d| Some(if n == tiles[0] { entry_bytes(&bytes, &tiles[1]) } else { d }));
    assert!(matches!(load_from_bytes_salvaging(&swapped, &one_tile), Err(FormatError::LimitExceeded(_))));
}

#[test]
fn missing_manifest_is_error() {
    let b = rebuild(&sample(), |n, d| (n != "manifest.json").then_some(d));
    assert!(load_from_bytes(&b).is_err());
}

#[test]
fn swapped_tile_content_fails_hash_check() {
    let b = sample();
    let r = zip::ZipReader::new(&b).unwrap();
    let tiles: Vec<_> = r.entries.iter().filter(|e| e.name.starts_with("tiles/")).map(|e| e.name.clone()).collect();
    let other = r.read_by_name(&tiles[1], usize::MAX).unwrap();
    let first = tiles[0].clone();
    let b2 = rebuild(&b, |n, d| Some(if n == first { other.clone() } else { d }));
    let e = load_from_bytes(&b2).unwrap_err();
    assert!(e.to_string().contains("hash"), "{e}");
}

#[test]
fn bad_manifest_json() {
    let b = rebuild(&sample(), |n, d| Some(if n == "manifest.json" { b"{not json".to_vec() } else { d }));
    assert!(matches!(load_from_bytes(&b), Err(FormatError::Json(_))));
}

/// A number past f32's range would load as infinity, and every later save would then fail
/// (#6862): it is refused when the file is opened, naming the value.
#[test]
fn out_of_range_number_refused_on_open() {
    let b = rebuild(&sample(), |n, d| {
        Some(if n == "manifest.json" {
            let mut v: serde_json::Value = serde_json::from_slice(&d).unwrap();
            v["document"]["layers"][0]["opacity"] = serde_json::json!(1e39);
            serde_json::to_vec(&v).unwrap()
        } else {
            d
        })
    });
    let Err(e) = load_from_bytes(&b) else { panic!("a manifest with opacity 1e39 opened") };
    assert!(matches!(e, FormatError::Corrupt(_)), "{e}");
    assert!(e.to_string().contains("document.layers[0].opacity"), "{e}");
}

/// Hostile nesting fails with an error instead of overflowing the stack; nesting as deep as the
/// deepest groups a bundle may hold (three JSON levels each) parses, and is then rejected for
/// lacking a format version.
#[test]
fn over_deep_manifest_fails_cleanly() {
    let nested = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n)).into_bytes();
    let with_manifest = |m: Vec<u8>| rebuild(&sample(), |n, d| Some(if n == "manifest.json" { m.clone() } else { d }));
    let e = load_from_bytes(&with_manifest(nested(100_000))).unwrap_err();
    assert!(matches!(e, FormatError::LimitExceeded(_)), "{e}");
    let e = load_from_bytes(&with_manifest(nested(3 * MAX_GROUP_DEPTH))).unwrap_err();
    assert!(matches!(e, FormatError::Corrupt(_)), "{e}");
    // Brackets inside strings (escaped quotes included) don't count.
    let e = load_from_bytes(&with_manifest(format!(r#"{{"x":"{}\"{}"}}"#, "[".repeat(100_000), "{".repeat(10)).into_bytes())).unwrap_err();
    assert!(matches!(e, FormatError::Corrupt(_)), "{e}");
}

/// A manifest of millions of tiny values (`[0,0,…]` deflates about 1000:1) is refused before
/// it is parsed into a JSON tree, which would cost about 16 bytes of memory per input byte.
#[test]
fn manifest_with_too_many_values_is_refused() {
    let n = (4 << 20) + 16;
    let mut m = Vec::with_capacity(2 * n + 1);
    m.push(b'[');
    for i in 0..n {
        m.extend_from_slice(if i == 0 { b"0" } else { b",0" });
    }
    m.push(b']');
    let b = rebuild(&sample(), |name, d| Some(if name == "manifest.json" { m.clone() } else { d }));
    let e = load_from_bytes(&b).unwrap_err();
    assert!(matches!(e, FormatError::LimitExceeded(_)), "{e}");
    let e = read_manifest(&b).unwrap_err();
    assert!(matches!(e, FormatError::LimitExceeded(_)), "{e}");
}

#[test]
fn too_new_version_rejected() {
    let b = rebuild(&sample(), |n, d| {
        Some(if n == "manifest.json" {
            let mut v: serde_json::Value = serde_json::from_slice(&d).unwrap();
            v["format_version"] = 999.into();
            serde_json::to_vec(&v).unwrap()
        } else {
            d
        })
    });
    assert!(matches!(load_from_bytes(&b), Err(FormatError::TooNew { found: 999, .. })));
}

// In-tree-generated manifest mutations; no third-party files or user documents.
#[test]
fn newer_format_keeps_the_reported_prerelease_identity() {
    let writer = "photocraft-format 0.23.1-nightly.20261121.17.1.g0123456789ab";
    let bytes = rebuild(&sample(), |name, original| {
        Some(if name == "manifest.json" {
            let mut manifest: serde_json::Value = serde_json::from_slice(&original).unwrap();
            manifest["format_version"] = 999.into();
            manifest["generator"] = writer.into();
            serde_json::to_vec(&manifest).unwrap()
        } else {
            original
        })
    });
    let error = load_from_bytes(&bytes).unwrap_err();
    match &error {
        FormatError::TooNew { found, supported, generator } => {
            assert!(found > supported);
            assert_eq!(generator.as_deref(), Some(writer));
        }
        other => panic!("expected newer-format refusal, got {other}"),
    }
    assert!(error.to_string().contains(writer), "the person must be able to identify the reported build");
}

#[test]
fn hostile_writer_text_cannot_expand_or_inject_lines_into_newer_file_diagnostics() {
    let writer = format!("reported nightly\n\r\t\u{202e}{}", "x".repeat(100_000));
    let bytes = rebuild(&sample(), |name, original| {
        Some(if name == "manifest.json" {
            let mut manifest: serde_json::Value = serde_json::from_slice(&original).unwrap();
            manifest["format_version"] = 999.into();
            manifest["generator"] = writer.clone().into();
            serde_json::to_vec(&manifest).unwrap()
        } else {
            original
        })
    });
    let error = load_from_bytes(&bytes).unwrap_err();
    assert!(matches!(&error, FormatError::TooNew { generator: Some(value), .. } if value.len() < writer.len() / 10));
    let display = error.to_string();
    assert!(display.len() < writer.len() / 10 && format!("{error:?}").len() < writer.len() / 10);
    assert!(!display.contains(['\n', '\r', '\t', '\u{202e}']), "reported metadata must not inject lines or directional controls");
}

#[test]
fn same_format_damage_is_not_reclassified_from_its_prerelease_generator() {
    let bytes = rebuild(&sample(), |name, original| {
        Some(if name == "manifest.json" {
            let mut manifest: serde_json::Value = serde_json::from_slice(&original).unwrap();
            manifest["generator"] = "photocraft-format 99.0.0-nightly.20990101.1.1.g0123456789ab".into();
            manifest["document"] = false.into();
            serde_json::to_vec(&manifest).unwrap()
        } else {
            original
        })
    });
    assert!(!matches!(load_from_bytes(&bytes).unwrap_err(), FormatError::TooNew { .. }), "only format compatibility, not a writer label, decides TooNew");
}

#[test]
fn invalid_hash_strings_rejected() {
    let b = rebuild(&sample(), |n, d| {
        Some(if n == "manifest.json" {
            let s = String::from_utf8(d).unwrap();
            let i = s.find("\"hash\": \"").unwrap() + 9;
            let mut s = s.into_bytes();
            s[i] = b'/';
            s
        } else {
            d
        })
    });
    assert!(load_from_bytes(&b).is_err());
}

#[test]
fn manifest_size_limit() {
    let b = sample();
    let opts = LoadOptions { max_manifest_bytes: 100, ..Default::default() };
    assert!(matches!(load_from_bytes_with(&b, &opts), Err(FormatError::LimitExceeded(_))));
}

#[test]
fn total_size_limit() {
    let b = sample();
    let opts = LoadOptions { max_total_bytes: 1000, ..Default::default() };
    assert!(matches!(load_from_bytes_with(&b, &opts), Err(FormatError::LimitExceeded(_))));
}

/// A hostile manifest may name one stored tile at very many coordinates. The load decodes and
/// charges it once, each reference only clones the shared tile, and the budget still bounds the
/// distinct bytes (#3315).
#[test]
fn many_references_to_one_tile_load_within_the_budget() {
    let mut doc = photocraft_doc::Document::new("d", photocraft_doc::Size::new(256, 256), ColorMode::Rgb, SampleType::U8);
    let mut l = photocraft_doc::Layer::raster("solid", doc.pixel_format());
    l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 256, 256), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(l);
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    let hostile = rebuild(&bytes, |name, data| {
        if name != "manifest.json" {
            return Some(data);
        }
        let mut m: serde_json::Value = serde_json::from_slice(&data).unwrap();
        let tiles = m["document"]["layers"][0]["content"]["surface"]["tiles"].as_array_mut().unwrap();
        let hash = tiles[0]["hash"].clone();
        *tiles = (0..256 * 256).map(|i| serde_json::json!({ "tx": i % 256, "ty": i / 256, "hash": hash })).collect();
        Some(serde_json::to_vec(&m).unwrap())
    });
    let one_tile = 256 * 256 * 4;
    let back = load_from_bytes_with(&hostile, &LoadOptions { max_total_bytes: one_tile, ..Default::default() }).unwrap();
    let s = back.layers[0].surface().unwrap();
    assert_eq!(s.tile_count(), 256 * 256);
    let first = s.tiles().next().unwrap().1;
    assert!(s.tiles().all(|(_, t)| std::sync::Arc::ptr_eq(t, first)));
    // The one distinct tile is still charged against the budget.
    let opts = LoadOptions { max_total_bytes: one_tile - 1, ..Default::default() };
    assert!(matches!(load_from_bytes_with(&hostile, &opts), Err(FormatError::LimitExceeded(_))));
}

#[test]
fn directory_bundle_resave_repairs_tampered_objects() {
    // Keep two distinct objects of each kind, so a repair leaves healthy objects alone.
    let mut doc = photocraft_doc::Document::new("Recovery", photocraft_doc::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    doc.icc_profile = Some(blob(1, 500));
    let mut layer = photocraft_doc::Layer::raster("Paint", doc.pixel_format());
    let pixels = layer.surface_mut().unwrap();
    pixels.write_pixel(2, 3, &[1.0, 0.0, 0.0, 1.0]);
    pixels.write_pixel(-1, 3, &[0.0, 1.0, 0.0, 1.0]);
    layer.psd_blocks.push((*b"lnsr", blob(2, 4)));
    doc.layers.push(layer);

    let dir = temp_dir("tamper");
    let mut writer = PcraftWriter::new();
    let saved = writer.save_dir(&doc, &dir, &SaveOptions::default()).unwrap();
    assert_eq!((saved.tiles_written, saved.blobs_written), (2, 2));

    for (object_dir, expected_writes) in [("tiles", (1, 0)), ("blobs", (0, 1))] {
        let object = std::fs::read_dir(dir.join(object_dir)).unwrap().next().unwrap().unwrap().path();
        let original = std::fs::read(&object).unwrap();
        let mut decoder = ruzstd::decoding::StreamingDecoder::new(&original[..]).unwrap();
        let mut decoded = Vec::new();
        decoder.read_to_end(&mut decoded).unwrap();
        if let Some(first) = decoded.first_mut() {
            *first ^= 1;
        } else {
            decoded.push(1);
        }
        let hash_mismatched = ruzstd::encoding::compress_to_vec(decoded.as_slice(), ruzstd::encoding::CompressionLevel::Fastest);

        for damaged in [hash_mismatched, b"garbage".to_vec()] {
            std::fs::write(&object, damaged).unwrap();
            assert!(load_path(&dir).is_err());

            let stats = writer.save_dir(&doc, &dir, &SaveOptions::default()).unwrap();
            assert_eq!((stats.tiles_written, stats.blobs_written), expected_writes, "repair in {object_dir}");
            assert_eq!(load_path(&dir).unwrap(), doc);
        }
    }

    std::fs::remove_dir_all(dir).unwrap();
}

/// Damages one object in place without changing its length or modification time, the case a
/// size-and-mtime cache alone would trust. Returns the damaged file's path.
fn damage_in_place_keeping_size_and_mtime(dir: &std::path::Path) -> std::path::PathBuf {
    let object = std::fs::read_dir(dir.join("tiles")).unwrap().next().unwrap().unwrap().path();
    let original = std::fs::read(&object).unwrap();
    let mtime = std::fs::metadata(&object).unwrap().modified().unwrap();
    // Flip one byte of the compressed payload; try positions until the bundle no longer loads.
    for at in (original.len() / 2..original.len()).chain(0..original.len() / 2) {
        let mut damaged = original.clone();
        damaged[at] ^= 0x5a;
        std::fs::write(&object, &damaged).unwrap();
        std::fs::File::options().write(true).open(&object).unwrap().set_modified(mtime).unwrap();
        if load_path(dir).is_err() {
            assert_eq!(std::fs::metadata(&object).unwrap().len(), original.len() as u64);
            assert_eq!(std::fs::metadata(&object).unwrap().modified().unwrap(), mtime);
            return object;
        }
    }
    panic!("no single-byte change made the bundle fail to load");
}

#[test]
fn same_size_same_mtime_tamper_is_repaired_on_the_next_save() {
    let doc = rich_doc(ColorMode::Rgb, SampleType::U8);
    let dir = temp_dir("tamper-same-size");
    let mut writer = PcraftWriter::new();
    writer.save_dir(&doc, &dir, &SaveOptions::default()).unwrap();
    // A second save trusts every object it verified in the first one.
    writer.save_dir(&doc, &dir, &SaveOptions::default()).unwrap();

    damage_in_place_keeping_size_and_mtime(&dir);
    // The sample bundle is far below DEFAULT_REVERIFY_BUDGET, so the rolling re-check reads
    // every cached object again (and on Unix the change time differs as well).
    let stats = writer.save_dir(&doc, &dir, &SaveOptions::default()).unwrap();
    assert_eq!(stats.tiles_written, 1);
    assert_eq!(load_path(&dir).unwrap(), doc);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rolling_reverify_reaches_every_object_with_a_tiny_budget() {
    let doc = rich_doc(ColorMode::Rgb, SampleType::U8);
    let dir = temp_dir("tamper-rolling");
    let mut writer = PcraftWriter::new();
    writer.save_dir(&doc, &dir, &SaveOptions::default()).unwrap();
    let objects = ["tiles", "blobs"].iter().map(|d| std::fs::read_dir(dir.join(d)).unwrap().count()).sum::<usize>();

    // One object per save: the oldest-checked one.
    writer.set_reverify_budget(1);
    damage_in_place_keeping_size_and_mtime(&dir);
    let mut repaired = false;
    for _ in 0..=objects {
        let stats = writer.save_dir(&doc, &dir, &SaveOptions::default()).unwrap();
        if stats.tiles_written == 1 {
            repaired = true;
            break;
        }
    }
    assert!(repaired, "a damaged object was not re-verified within {objects} saves");
    assert_eq!(load_path(&dir).unwrap(), doc);

    // A zero budget re-reads nothing whose signature is unchanged; a fresh writer still verifies
    // everything on its first save.
    let mut fresh = PcraftWriter::new();
    fresh.set_reverify_budget(0);
    damage_in_place_keeping_size_and_mtime(&dir);
    assert_eq!(fresh.save_dir(&doc, &dir, &SaveOptions::default()).unwrap().tiles_written, 1);
    assert_eq!(load_path(&dir).unwrap(), doc);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn deflated_zip_entries_are_readable() {
    // Re-zip with DEFLATE (as a user's zip tool might) — must still load.
    use std::io::Write;
    let b = sample();
    let r = zip::ZipReader::new(&b).unwrap();
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in &r.entries {
        let data = r.read(e, usize::MAX).unwrap();
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&data).unwrap();
        let comp = enc.finish().unwrap();
        let crc = crc32fast::hash(&data);
        let off = out.len() as u32;
        let name = e.name.as_bytes();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&[20, 0, 0, 0, 8, 0, 0, 0, 0x21, 0]);
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(name);
        out.extend_from_slice(&comp);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 8, 0, 0, 0, 0x21, 0]);
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&off.to_le_bytes());
        central.extend_from_slice(name);
    }
    let cd_off = out.len() as u32;
    let n = r.entries.len() as u16;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    assert_eq!(load_from_bytes(&out).unwrap(), rich_doc_ids_from(&b));
}

fn rich_doc_ids_from(b: &[u8]) -> photocraft_doc::Document {
    load_from_bytes(b).unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, .. ProptestConfig::default() })]

    #[test]
    fn random_bytes_never_panic(data in proptest::collection::vec(any::<u8>(), 0..4096)) {
        let _ = load_from_bytes(&data);
        let _ = read_manifest(&data);
    }

    #[test]
    fn random_manifest_never_panics(json in "\\PC{0,300}") {
        let mut z = zip::ZipWriter::new();
        z.add("manifest.json", json.as_bytes()).unwrap();
        let _ = load_from_bytes(&z.finish().unwrap());
    }

    #[test]
    fn random_tile_payload_never_panics(data in proptest::collection::vec(any::<u8>(), 0..512), which in 0usize..8) {
        let b = sample_cached();
        let r = zip::ZipReader::new(b).unwrap();
        let tiles: Vec<String> = r.entries.iter().filter(|e| e.name.starts_with("tiles/")).map(|e| e.name.clone()).collect();
        let target = tiles[which % tiles.len()].clone();
        let b2 = rebuild(b, |n, d| Some(if n == target { data.clone() } else { d }));
        prop_assert!(load_from_bytes(&b2).is_err());
    }
}

fn sample_cached() -> &'static [u8] {
    static S: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    S.get_or_init(sample)
}

/// Moves the first tile of the first top-level layer that has pixels to `(tx, ty)`; returns that
/// layer's index.
fn move_first_tile(v: &mut serde_json::Value, tx: i64, ty: i64) -> Option<usize> {
    let layers = v["document"]["layers"].as_array_mut()?;
    let (i, tile) = layers.iter_mut().enumerate().find_map(|(i, l)| l["content"]["surface"]["tiles"].get_mut(0).map(|t| (i, t)))?;
    tile["tx"] = tx.into();
    tile["ty"] = ty.into();
    Some(i)
}

#[test]
fn tile_coordinates_outside_the_i32_pixel_range_are_rejected() {
    // #938: a tile index whose rectangle overflows i32 loaded fine and panicked later, in
    // `TileCoord::rect`, wherever the layer's bounds were asked for (wrapping in release).
    let with_tile_at = |tx: i64, ty: i64| {
        let layer = std::cell::Cell::new(None);
        let b = rebuild(&sample(), |n, d| {
            Some(if n == "manifest.json" {
                let mut v: serde_json::Value = serde_json::from_slice(&d).unwrap();
                layer.set(move_first_tile(&mut v, tx, ty));
                serde_json::to_vec(&v).unwrap()
            } else {
                d
            })
        });
        (b, layer.get().expect("the sample has a raster layer with a tile"))
    };
    let (lo, hi) = (i64::from(i32::MIN / 256), i64::from(i32::MAX / 256 - 1));
    for (tx, ty) in [(hi + 1, 0), (0, hi + 1), (lo - 1, 0), (0, lo - 1), (i64::from(i32::MAX), 0), (0, i64::from(i32::MIN))] {
        let err = load_from_bytes(&with_tile_at(tx, ty).0).unwrap_err();
        assert!(err.to_string().contains("outside the coordinate range"), "({tx}, {ty}): {err}");
    }
    // The extreme valid indices still load, and the layer's bounds can be computed.
    for (tx, ty) in [(hi, hi), (lo, lo), (hi, lo)] {
        let (b, i) = with_tile_at(tx, ty);
        let doc = load_from_bytes(&b).unwrap_or_else(|e| panic!("({tx}, {ty}): {e}"));
        let s = doc.layers[i].surface().expect("raster layer");
        assert!(s.tiles().any(|(c, _)| (i64::from(c.tx), i64::from(c.ty)) == (tx, ty)), "({tx}, {ty})");
        assert!(!s.content_bounds().is_empty());
    }
}

#[test]
fn an_unlimited_blob_budget_still_loads_blobs() {
    // `max_blob_bytes + 1` overflowed (debug panic; release read zero bytes, failing every blob).
    let doc = rich_doc(ColorMode::Rgb, SampleType::U8);
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    let opts = LoadOptions { max_blob_bytes: usize::MAX, ..LoadOptions::default() };
    assert_eq!(load_from_bytes_with(&bytes, &opts).unwrap(), doc);
}

/// Rewrites the first pattern's declared size (its tiles stay as saved).
fn with_pattern_size(w: u64, h: u64) -> Vec<u8> {
    rebuild(sample_cached(), |n, d| {
        if n != "manifest.json" {
            return Some(d);
        }
        let mut v: serde_json::Value = serde_json::from_slice(&d).unwrap();
        let p = &mut v["document"]["patterns"][0];
        assert!(p.is_object(), "the sample has a pattern");
        p["width"] = w.into();
        p["height"] = h.into();
        Some(serde_json::to_vec(&v).unwrap())
    })
}

#[test]
fn pattern_sizes_from_the_file_are_checked() {
    // A pattern can claim any size without tiles; painting it allocated per pixel (abort).
    let huge = load_from_bytes(&with_pattern_size(65_535, 65_535));
    assert!(matches!(huge, Err(FormatError::LimitExceeded(_))), "{huge:?}");
    let empty = load_from_bytes(&with_pattern_size(0, 24));
    assert!(matches!(empty, Err(FormatError::Corrupt(_))), "{empty:?}");
    let ordinary = load_from_bytes(&with_pattern_size(32, 24)).unwrap();
    // Storage preserves imported pattern declarations; dense painting has a separate budget.
    let retained = load_from_bytes(&with_pattern_size(30_000, 30_000)).unwrap();
    let pattern = &retained.patterns[0];
    assert!(!pattern.is_paintable());
    assert_eq!(pattern.surface.tile_count(), ordinary.patterns[0].surface.tile_count());
}

/// A canvas is a few bytes of manifest JSON; one past the budget is refused before any work (#2935).
/// The default budget is the largest canvas the app creates (300000 × 300000, as `file.new`,
/// Canvas Size and PSB import allow), so everything a user can save reopens.
#[test]
fn declared_canvas_outside_the_budget_is_refused() {
    let with_size = |w: u64, h: u64| {
        rebuild(&sample(), |name, data| {
            if name != "manifest.json" {
                return Some(data);
            }
            let mut manifest: serde_json::Value = serde_json::from_slice(&data).unwrap();
            manifest["document"]["size"] = serde_json::json!({ "width": w, "height": h });
            Some(serde_json::to_vec(&manifest).unwrap())
        })
    };
    for (w, h) in [(300_001, 1), (1, 300_001), (300_001, 300_001), (u64::from(u32::MAX), u64::from(u32::MAX))] {
        let r = load_from_bytes(&with_size(w, h)).map(|d| d.size);
        assert!(matches!(r, Err(FormatError::LimitExceeded(_))), "{w}x{h}: {r:?}");
    }
    assert!(load_from_bytes(&with_size(0, 64)).is_err());
    // The largest creatable canvas loads, without allocating anything for its area: the layers
    // keep only the tiles the bundle holds.
    let edge = with_size(300_000, 300_000);
    let small = load_from_bytes(&sample()).unwrap();
    let big = load_from_bytes(&edge).unwrap();
    assert_eq!(big.size, photocraft_geom::Size::new(300_000, 300_000));
    let tiles = |d: &photocraft_doc::Document| d.layers.iter().filter_map(|l| l.surface()).map(|s| s.tile_count()).sum::<usize>();
    assert_eq!(tiles(&big), tiles(&small));
    // A caller may lower the budget.
    let opts = LoadOptions { max_canvas_pixels: 1 << 20, ..Default::default() };
    assert!(matches!(load_from_bytes_with(&edge, &opts), Err(FormatError::LimitExceeded(_))));
    let opts = LoadOptions { max_canvas_side: 65_536, ..Default::default() };
    assert!(matches!(load_from_bytes_with(&with_size(65_537, 1), &opts), Err(FormatError::LimitExceeded(_))));
}

/// #8595: the default decode budget follows the machine: the format's cap, lowered to the
/// available RAM plus the scratch disk's room, never below 1 GiB. A bundle that expands past the
/// budget a machine gets stops with an error instead of running it out of memory.
#[test]
fn the_default_decode_budget_follows_the_machines_memory() {
    let cap = 16 << 30;
    assert_eq!(total_budget(cap, None, None), cap, "nothing known: the format's cap");
    assert_eq!(total_budget(cap, Some(4 << 30), None), 4 << 30);
    assert_eq!(total_budget(cap, Some(4 << 30), Some(8 << 30)), 12 << 30, "spilled tiles count too");
    assert_eq!(total_budget(cap, Some(64 << 30), None), cap);
    assert_eq!(total_budget(cap, Some(0), None), MIN_TOTAL_BUDGET, "a brief shortage doesn't refuse every load");
    assert_eq!(total_budget(1 << 20, Some(4 << 30), None), 1 << 20, "never above the cap");
    // The budget a machine gets is enforced: a bundle that expands past it is refused.
    let b = sample();
    assert!(load_from_bytes(&b).is_ok());
    let opts = LoadOptions { max_total_bytes: total_budget(1000, Some(4 << 30), Some(4 << 30)), ..Default::default() };
    assert!(matches!(load_from_bytes_with(&b, &opts), Err(FormatError::LimitExceeded(_))));
}
