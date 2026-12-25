//! #28028: a PSD whose Levels smart filter was saved with Auto keeps its look when the filter is rendered again.

use craft_psd::descriptor::{Descriptor, Value as D};
use photocraft_doc::{Document, LayerContent, SmartFilter, SmartObject};
use photocraft_geom::Rect;
use photocraft_io::smart_map::{UNSUPPORTED_FILTER, filter_from_item, item_for_filter};
use photocraft_raster::Surface;
use serde_json::json;

use super::*;

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 340, y1: 120 };

/// (half, strip, colour) at the strip centres of the issue's document.
type Strips = [(i32, i32, [i32; 3]); 10];
const SOURCE: Strips = [
    (0, 0, [60, 50, 30]),
    (0, 4, [84, 70, 46]),
    (0, 8, [108, 90, 62]),
    (0, 12, [132, 110, 78]),
    (0, 16, [156, 130, 94]),
    (1, 0, [70; 3]),
    (1, 4, [90; 3]),
    (1, 8, [130, 110, 100]),
    (1, 12, [130; 3]),
    (1, 16, [150; 3]),
];
const AUTO_CONTRAST: Strips = [
    (0, 0, [61, 40, 0]),
    (0, 4, [109, 81, 32]),
    (0, 8, [158, 121, 65]),
    (0, 12, [206, 162, 97]),
    (0, 16, [255, 202, 130]),
    (1, 0, [81; 3]),
    (1, 4, [121; 3]),
    (1, 8, [202, 162, 142]),
    (1, 12, [202; 3]),
    (1, 16, [243; 3]),
];
const AUTO: Strips = [
    (0, 0, [0, 0, 0]),
    (0, 4, [64, 51, 34]),
    (0, 8, [128, 102, 68]),
    (0, 12, [191, 153, 102]),
    (0, 16, [255, 204, 136]),
    (1, 0, [27, 51, 85]),
    (1, 4, [80, 102, 128]),
    (1, 8, [186, 153, 149]),
    (1, 12, [186, 204, 213]),
    (1, 16, [239, 255, 255]),
];

/// The issue's document as one pixel layer.
fn strips(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 340, "height": 120, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("strips", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        for i in 0..17 {
            let top = [60 + 6 * i, 50 + 5 * i, 30 + 4 * i];
            let bottom = if i == 8 { [130, 110, 100] } else { [70 + 5 * i; 3] };
            for (y, c) in [(0, top), (60, bottom)] {
                let [r, g, b] = c.map(|v| v as f32 / 255.0);
                surf.fill_rect(Rect::new(i * 20, y, i * 20 + 20, y + 60), &[r, g, b, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn smart(doc: &Document) -> &SmartObject {
    match &doc.layers[0].content {
        LayerContent::Smart(sm) => sm,
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

/// A Levels filter as the file stores it, with `flags` in its composite entry and no values.
fn saved_with_auto(flags: &[&str]) -> Descriptor {
    let levels =
        SmartFilter { command: "image.adjustments.levels".into(), params: json!({"inBlack": 0}), blend: BlendMode::Normal, opacity: 1.0, visible: true };
    let mut item = item_for_filter(&levels).unwrap();
    for (key, value) in &mut item.items {
        let D::Descriptor(filter) = value else { continue };
        let Some((_, D::List(entries))) = filter.items.iter_mut().find(|(k, _)| k.is("Adjs")) else { continue };
        assert!(key.is("Fltr"));
        for entry in entries {
            let D::Descriptor(entry) = entry else { panic!("an entry is an object") };
            entry.items.retain(|(k, _)| k.is("Chnl"));
            for flag in flags {
                *entry = entry.clone().with(flag, D::Boolean(true));
            }
        }
    }
    item
}

/// A PSD holding the document as a smart object with that filter and `picture` as its stored pixels, opened.
fn opened(depth: u32, flags: &[&str], picture: &Surface) -> Session {
    let mut s = strips(depth);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.edit("filter", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layers[0].content else { panic!("not a smart object") };
        sm.smart_filters.push(filter_from_item(&saved_with_auto(flags)));
        sm.cache = Some(picture.clone());
        Ok(())
    })
    .unwrap();
    let psd = photocraft_io::export(&s.active().unwrap().doc, "auto.psd", &Default::default()).unwrap();
    assert!(!psd.warnings.iter().any(|w| w.contains("smart filter")), "{:?}", psd.warnings);
    let mut s = crate::session();
    s.add_document(photocraft_io::import("auto.psd", &psd.bytes).unwrap().document, None);
    assert_eq!(smart(&s.active().unwrap().doc).smart_filters.len(), 1);
    s
}

/// What the Image menu command makes of the same pixels.
fn auto_picture(depth: u32, command: &str) -> Surface {
    let mut s = strips(depth);
    s.execute(command, json!({})).unwrap();
    s.active().unwrap().doc.layers[0].surface().unwrap().clone()
}

fn shown(s: &Session) -> Vec<f32> {
    smart(&s.active().unwrap().doc).cache.as_ref().unwrap().read_region(AREA)
}

fn assert_strips(s: &Session, wanted: &Strips, what: &str) {
    let cache = smart(&s.active().unwrap().doc).cache.as_ref().unwrap();
    for (half, strip, want) in wanted {
        let px = cache.pixel(strip * 20 + 10, half * 60 + 30);
        let got = [0, 1, 2].map(|c| (px[c] * 255.0).round() as i32);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1), "{what}: half {half}, strip {strip} is {got:?}, want {want:?}");
    }
}

fn stored_flags(s: &Session) -> Vec<String> {
    let item = item_for_filter(&smart(&s.active().unwrap().doc).smart_filters[0]).unwrap();
    let Some(D::Descriptor(filter)) = item.get("Fltr") else { panic!("no settings") };
    let Some(D::List(entries)) = filter.get("Adjs") else { panic!("no entries") };
    let [D::Descriptor(entry)] = &entries[..] else { panic!("one composite entry: {entries:?}") };
    entry.items.iter().filter(|(_, v)| *v == D::Boolean(true)).map(|(k, _)| String::from_utf8_lossy(k.as_bytes()).into_owned()).collect()
}

#[test]
fn hiding_and_showing_a_levels_filter_saved_with_auto_gives_the_same_picture() {
    for (flag, command, wanted) in [("autoContrast", "image.autoContrast", &AUTO_CONTRAST), ("auto", "image.autoTone", &AUTO)] {
        for depth in [8, 16] {
            let what = format!("{flag}, {depth}-bit");
            let mut s = opened(depth, &[flag], &auto_picture(depth, command));
            let before = shown(&s);
            assert_strips(&s, wanted, &format!("{what}, opened"));
            s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
            assert_strips(&s, &SOURCE, &format!("{what}, hidden"));
            s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": true})).unwrap();
            assert_strips(&s, wanted, &format!("{what}, shown again"));
            assert!(shown(&s).iter().zip(&before).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0 + 1e-4), "{what}: every pixel is the one the file had");
            assert_eq!(stored_flags(&s), [flag], "{what}: a save writes the flag");
        }
    }
}

/// Transparent pixels hide a colour that must not count as the darkest one.
#[test]
fn transparent_pixels_are_not_measured() {
    let filter = filter_from_item(&saved_with_auto(&["auto"]));
    let mut source = Surface::new(photocraft_color::PixelFormat::RGBA8);
    source.fill_rect(Rect::new(0, 0, 10, 10), &[0.2, 0.2, 0.2, 1.0]);
    source.fill_rect(Rect::new(10, 0, 20, 10), &[0.6, 0.6, 0.6, 1.0]);
    source.fill_rect(Rect::new(20, 0, 30, 10), &[1.0, 1.0, 1.0, 0.0]);
    let area = Rect::new(0, 0, 30, 10);
    let out = crate::filters::apply_filter_to_surface(&filter.command, &filter.params, &source, area, None, area).unwrap().expect("the filter runs");
    assert_eq!((out.pixel(5, 5), out.pixel(15, 5)), (vec![0.0, 0.0, 0.0, 1.0], vec![1.0; 4]));
    // Nothing to measure, and one colour only, leave the pixels as they are.
    let mut one = Surface::new(photocraft_color::PixelFormat::RGBA8);
    assert_eq!(
        crate::filters::apply_filter_to_surface(&filter.command, &filter.params, &one, area, None, area).unwrap().unwrap().read_region(area),
        one.read_region(area)
    );
    one.fill_rect(area, &[0.4, 0.2, 0.8, 1.0]);
    let same = crate::filters::apply_filter_to_surface(&filter.command, &filter.params, &one, area, None, area).unwrap().unwrap();
    assert_eq!(same.read_region(area), one.read_region(area));
}

/// Auto Contrast measures the three channels together, as Image > Auto Contrast does: the range of a single colour is that
/// of its channels. A grey has none and stays.
#[test]
fn auto_contrast_stretches_a_single_colour_like_the_menu_command() {
    let filter = filter_from_item(&saved_with_auto(&["autoContrast"]));
    let area = Rect::new(0, 0, 30, 10);
    for (colour, wanted) in [([200, 100, 50], [255, 85, 0]), ([120; 3], [120; 3])] {
        let [r, g, b] = colour.map(|v| v as f32 / 255.0);
        let mut source = Surface::new(photocraft_color::PixelFormat::RGBA8);
        source.fill_rect(area, &[r, g, b, 1.0]);
        let out = crate::filters::apply_filter_to_surface(&filter.command, &filter.params, &source, area, None, area).unwrap().expect("the filter runs");
        let px = out.pixel(5, 5);
        assert_eq!([0, 1, 2].map(|c| (px[c] * 255.0).round() as i32), wanted, "{colour:?}");
    }
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 30, "height": 10, "background": "transparent"})).unwrap();
    s.edit("one colour", |doc, _| {
        doc.layers[0].surface_mut().unwrap().fill_rect(area, &[200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.autoContrast", json!({})).unwrap();
    let px = s.active().unwrap().doc.layers[0].surface().unwrap().pixel(5, 5);
    assert_eq!([0, 1, 2].map(|c| (px[c] * 255.0).round() as i32), [255, 85, 0], "the menu command");
}

#[test]
fn a_flag_photocraft_cannot_compute_keeps_the_stored_picture_and_says_so() {
    let mut s = opened(8, &["autoMachineLearning", "autoFaces"], &auto_picture(8, "image.autoContrast"));
    assert_eq!(smart(&s.active().unwrap().doc).smart_filters[0].command, UNSUPPORTED_FILTER);
    let (before, states) = (shown(&s), s.active().unwrap().history.past_len());
    let error = s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap_err().to_string();
    assert!(error.contains("Levels"), "the message names the filter: {error}");
    assert_eq!(shown(&s), before);
    assert_eq!(s.active().unwrap().history.past_len(), states);
    assert_eq!(stored_flags(&s), ["autoMachineLearning", "autoFaces"]);
}

/// Auto is measured on what the filter gets, so a filter below it changes the result.
#[test]
fn auto_measures_the_pixels_below_it_in_the_stack() {
    let mut s = opened(8, &["auto"], &auto_picture(8, "image.autoTone"));
    s.edit("invert below", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layers[0].content else { panic!("not a smart object") };
        let invert = SmartFilter { command: "image.adjustments.invert".into(), params: json!({}), blend: BlendMode::Normal, opacity: 1.0, visible: true };
        sm.smart_filters.insert(0, invert);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
    assert_strips(&s, &AUTO, "alone");
    s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": true})).unwrap();
    let inverted: Strips = AUTO.map(|(half, strip, c)| (half, strip, c.map(|v| 255 - v)));
    assert_strips(&s, &inverted, "over Invert");
}

/// Saving edited contents draws the object again, without a filter PhotoCraft can't run: it says so, once for all copies.
#[test]
fn saving_the_contents_names_the_flag_it_could_not_apply() {
    for (flags, told) in [(&["autoBlackWhite"][..], vec!["the Levels... smart filter is not supported, so it was not applied"]), (&["auto"], vec![])] {
        let mut s = opened(8, flags, &auto_picture(8, "image.autoTone"));
        s.execute("layer.new.layerViaCopy", json!({})).unwrap();
        let child = s.execute("layer.smartObjects.editContents", json!({})).unwrap()["document"].as_u64().unwrap() as usize;
        assert_eq!(s.active_index(), Some(child));
        let saved = s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
        assert_eq!(saved, json!({"updated": true, "warnings": told}), "{flags:?}");
        s.set_active(0);
        assert_eq!(stored_flags(&s), flags, "the filter stays");
        assert_strips(&s, if told.is_empty() { &AUTO } else { &SOURCE }, &format!("{flags:?}"));
    }
}
