//! The document's text block (`Txt2`) as PhotoCraft writes it: what Photoshop is reported to need to
//! open the file, and what must not be touched in a block another program wrote.

use std::sync::Arc;

use crate::common::psd_check::psd_errors;
use photocraft_doc::text::{CharStyle, Kerning, TextRun};
use photocraft_doc::{Document, Layer, LayerContent, TextLayer};
use photocraft_text::engine_data::Value as E;
use photocraft_text::psd::{build_tysh, engine_data, parse_txt2, parse_tysh, set_text_index, text_index};

/// A type layer in one style, rendered.
fn type_layer(text: &str, kerning: Kerning) -> TextLayer {
    let style = CharStyle { font_family: "Inter".into(), size_pt: 24.0, kerning, ..Default::default() };
    let mut t = TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() };
    t.sync_summary();
    photocraft_text::TextEngine::new().render_layer(&mut t, 72.0, photocraft_color::PixelFormat::RGBA8);
    t
}

/// `tysh` as a file holds it: a layer block's length is a multiple of 4.
fn padded(mut tysh: Vec<u8>) -> Option<Arc<Vec<u8>>> {
    tysh.resize(tysh.len().next_multiple_of(4), 0);
    Some(Arc::new(tysh))
}

/// `t` as a layer of an opened file, naming text object `index`.
fn from_file(mut t: TextLayer, index: i32) -> TextLayer {
    let tysh = build_tysh(&t, 72.0, None).unwrap();
    t.psd_raw = padded(set_text_index(&tysh, index).unwrap());
    t
}

fn document(layers: Vec<TextLayer>, txt2: Option<Vec<u8>>) -> Document {
    let mut doc = Document::new("t", photocraft_geom::Size::new(64, 32), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    for t in layers {
        doc.layers.push(Layer::new(t.text.clone(), LayerContent::Text(t)));
    }
    doc.metadata.psd_global_blocks = txt2.map(|d| (*b"8BIM", *b"Txt2", Arc::new(d))).into_iter().collect();
    doc
}

fn save(doc: &Document) -> Vec<u8> {
    photocraft_io::export(doc, "t.psd", &Default::default()).unwrap().bytes
}

fn open(bytes: &[u8]) -> Document {
    photocraft_io::import("t.psd", bytes).unwrap().document
}

/// The saved file's `Txt2` block.
fn txt2_of(bytes: &[u8]) -> Option<Vec<u8>> {
    let file = craft_psd::PsdFile::from_bytes(bytes).unwrap();
    file.global_blocks.iter().find(|b| &b.key == b"Txt2").map(|b| b.data.clone())
}

/// The text of every object of a `Txt2` block, `None` for one without a text.
fn object_texts(txt2: &[u8]) -> Vec<Option<String>> {
    let block = parse_txt2(txt2).unwrap();
    let objects = block.path(&["1", "1"]).and_then(E::as_array).unwrap();
    objects.iter().map(|o| o.path(&["0", "0"]).and_then(E::as_str).map(|s| s.trim_end_matches('\r').to_string())).collect()
}

fn texts(doc: &Document) -> impl Iterator<Item = &TextLayer> {
    doc.layers.iter().filter_map(|l| if let LayerContent::Text(t) = &l.content { Some(t) } else { None })
}

/// Text, object number and kerning mode of every type layer, bottom first.
fn summary(doc: &Document) -> Vec<(String, i32, Kerning)> {
    texts(doc).map(|t| (t.text.clone(), text_index(t.psd_raw.as_deref().unwrap()).unwrap(), t.char_runs()[0].style.kerning)).collect()
}

/// A block another program wrote for `objects`, with the document settings, style sheets and
/// paragraph styles it would have, each object styled as [`foreign_layer`]'s layers are.
fn foreign_txt2(objects: &[&str]) -> Vec<u8> {
    let bom = "\u{fe}\u{ff}";
    let wide = |s: &str| -> String { s.chars().flat_map(|c| ['\0', c]).collect() };
    let mut body = String::new();
    for (i, text) in objects.iter().enumerate() {
        let (utf16, len) = (wide(&format!("{text}\r")), text.len() + 1);
        body.push_str(&format!(
            "<< /0 << /0 ({bom}{utf16}) /5 << /0 [ << /0 << /0 << /0 ({bom}) /5 << /7 1.2 >> /6 1 >> >> /1 {len} >> ] >> /6 << /0 [ << /0 << /0 << /0 ({bom}) /6 << /0 0 /1 12.0 /11 1 /53 << /99 /SimplePaint /0 << /0 1 /1 [ 1.0 0.0 0.0 0.0 ] >> >> >> >> >> /1 {len} >> ] >> >> /1 << /0 [ << /0 {i} >> ] >> >> "
        ));
    }
    let frames = "<< /0 << /2 << /2 [ 1.0 0.0 0.0 1.0 5.0 6.0 ] >> >> >> ".repeat(objects.len());
    let font = wide("MyriadPro-Regular");
    let text = format!(
        "\n\n/98 << /0 14 >> /0 << /1 << /0 [ << /0 << /99 /CoolTypeFont /0 << /0 ({bom}{font}) /2 1 >> >> >> ] >> /5 << /0 [ << /0 << /0 ({bom}) >> >> ] >> /6 << /0 [ << /0 << /0 ({bom}) >> >> ] >> /8 << /0 [ {frames}] >> >> /1 << /0 << /2 0 >> /1 [ {body}] >>"
    );
    text.chars().map(|c| c as u32 as u8).collect()
}

/// A layer of a file holding [`foreign_txt2`], styled as its object says.
fn foreign_layer(text: &str, index: i32, txt2: &[u8]) -> TextLayer {
    let style = CharStyle { postscript_name: Some("MyriadPro-Regular".into()), size_pt: 12.0, ..Default::default() };
    let mut t = TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() };
    t.sync_summary();
    photocraft_text::TextEngine::new().render_layer(&mut t, 72.0, photocraft_color::PixelFormat::RGBA8);
    let mut t = from_file(t, index);
    let tysh = t.psd_raw.clone().unwrap();
    photocraft_text::psd::apply_txt2(&mut t, &tysh, &parse_txt2(txt2).unwrap());
    t
}

/// A number no layer has became an empty object, with which Photoshop 2020 refuses the file, as the
/// author of #29964 reports: a deleted layer's number is closed up in a block written from scratch.
#[test]
fn deleting_the_first_type_layer_leaves_no_empty_text_object() {
    let kept = |t, i| from_file(type_layer(t, Kerning::Optical), i);
    // Objects 0 and 2 belonged to layers deleted since; "new" has no number yet.
    let doc = document(vec![type_layer("new", Kerning::Metrics), kept("four", 4), kept("one", 1), kept("three", 3)], None);
    let bytes = save(&doc);
    let names = |t: &[&str]| t.iter().map(|t| Some((*t).to_string())).collect::<Vec<_>>();
    assert_eq!(object_texts(&txt2_of(&bytes).unwrap()), names(&["one", "three", "four", "new"]));
    let back = open(&bytes);
    let want = [("new", 3, Kerning::Metrics), ("four", 2, Kerning::Optical), ("one", 0, Kerning::Optical), ("three", 1, Kerning::Optical)]
        .map(|(t, i, k)| (t.to_string(), i, k));
    assert_eq!(summary(&back), want);

    // The first layer of the reopened file deleted: its object stays, so no number is free.
    let mut back = back;
    back.layers.remove(2);
    let again = save(&back);
    assert_eq!(object_texts(&txt2_of(&again).unwrap()), names(&["one", "three", "four", "new"]));
    let want = [("new", 3, Kerning::Metrics), ("four", 2, Kerning::Optical), ("three", 1, Kerning::Optical)].map(|(t, i, k)| (t.to_string(), i, k));
    assert_eq!(summary(&open(&again)), want);
}

/// Numbers in a file that gets no `Txt2` block stay as the file has them: they name nothing, and an
/// unedited type layer is written back byte for byte.
#[test]
fn numbers_without_a_text_block_are_left_alone() {
    let doc = document(vec![from_file(type_layer("AV", Kerning::Metrics), 7)], None);
    let bytes = save(&doc);
    assert!(txt2_of(&bytes).is_none());
    assert_eq!(texts(&open(&bytes)).next().unwrap().psd_raw, texts(&doc).next().unwrap().psd_raw);
}

/// A type layer copied from another document names an object the file's block doesn't have. It
/// gets the next number; the file's own objects and their layers keep theirs.
#[test]
fn a_layer_from_another_document_follows_the_files_objects() {
    let txt2 = foreign_txt2(&["AV", "BC"]);
    let doc =
        document(vec![foreign_layer("BC", 1, &txt2), from_file(type_layer("in", Kerning::Optical), 9), foreign_layer("AV", 0, &txt2)], Some(txt2.clone()));
    let bytes = save(&doc);
    let saved = txt2_of(&bytes).unwrap();
    assert_eq!(object_texts(&saved), ["AV", "BC", "in"].map(|t| Some(t.to_string())));
    let objects = |d: &[u8]| parse_txt2(d).unwrap().path(&["1", "1"]).and_then(E::as_array).unwrap()[..2].to_vec();
    assert_eq!(objects(&saved), objects(&txt2), "the file's objects are kept");
    assert_eq!(summary(&open(&bytes)).iter().map(|(t, i, _)| (t.as_str(), *i)).collect::<Vec<_>>(), [("BC", 1), ("in", 2), ("AV", 0)]);
}

/// What a `Txt2` block needs beside the text objects, as the author of #11296 reports from building
/// one up in Photoshop 27: without the paragraph runs' style, the paragraph style sheet or the
/// document settings it refuses the file; without the character style sheet it can't draw the text.
#[test]
fn a_text_block_from_scratch_has_what_photoshop_needs() {
    let bytes = save(&document(vec![type_layer("AV\nWA", Kerning::Optical)], None));
    let block = parse_txt2(&txt2_of(&bytes).unwrap()).unwrap();
    assert!(block.path(&["1", "0", "2"]).is_some(), "document settings");
    for (sheets, properties) in [("5", "6"), ("6", "5")] {
        let list = block.path(&["0", sheets, "0"]).and_then(E::as_array).unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].path(&["0", "0"]).and_then(E::as_str).is_some() && list[0].path(&["0", properties]).is_some(), "{list:?}");
    }
    let object = &block.path(&["1", "1"]).and_then(E::as_array).unwrap()[0];
    let paragraphs = object.path(&["0", "5", "0"]).and_then(E::as_array).unwrap();
    assert_eq!(paragraphs.iter().map(|p| p.get("1").and_then(E::as_i64).unwrap()).collect::<Vec<_>>(), [3, 3]);
    for p in paragraphs {
        let style = p.path(&["0", "0"]).unwrap();
        assert!(style.get("0").is_some() && style.get("5").is_some() && style.get("6").is_some(), "{style:?}");
    }
}

/// Photoshop 27 hangs on superscript in a type layer whose EngineData doesn't say how large it is, as
/// the author of #11296 reports.
#[test]
fn a_new_type_layer_says_how_large_superscript_is() {
    let mut t = type_layer("x2", Kerning::Metrics);
    t.runs[0].style.baseline = photocraft_doc::text::FontBaseline::Superscript;
    let data = engine_data(&parse_tysh(&build_tysh(&t, 72.0, None).unwrap()).unwrap().text).unwrap();
    for resources in ["ResourceDict", "DocumentResources"] {
        for key in ["SuperscriptSize", "SuperscriptPosition", "SubscriptSize", "SubscriptPosition", "SmallCapSize"] {
            assert!(data.path(&[resources, key]).and_then(E::as_f64).is_some_and(|v| v > 0.0 && v < 1.0), "{resources} {key}");
        }
    }
}

/// A `Txt2` block as PhotoCraft wrote it from scratch before it knew what Photoshop needs (copied
/// from a saved file): an object for each text with its kerning mode, an empty one for each `None`.
fn old_own_txt2(objects: &[Option<(&str, i64)>]) -> Vec<u8> {
    let bom = "\u{fe}\u{ff}";
    let wide = |s: &str| -> String { s.chars().flat_map(|c| ['\0', c]).collect() };
    let mut body = String::new();
    for (i, object) in objects.iter().enumerate() {
        let Some((text, mode)) = object else {
            body.push_str("<< >> ");
            continue;
        };
        let (utf16, len) = (wide(&format!("{text}\r")), text.len() + 1);
        body.push_str(&format!(
            "<< /0 << /0 ({bom}{utf16}) /5 << /0 [ << /0 << >> /1 {len} >> ] >> /6 << /0 [ << /0 << /0 << /0 ({bom}) /6 << /0 0 /11 {mode} /53 << /99 /SimplePaint /0 << /0 1 /1 [ 1.0 0.0 0.0 0.0 ] >> >> /1 24.0 /2 false /3 false /4 true /5 0.0 /6 1.0 /7 1.0 /8 0 /20 true /23 false /24 false /25 false /26 false /28 false /29 false /85 0 >> >> >> /1 {len} >> ] >> >> /1 << /0 [ << /0 {i} >> ] >> >> "
        ));
    }
    let frames = "<< /0 << /2 << /6 [ -1.0 -1.0 ] /11 << /4 -1 /7 false >> >> >> >> ".repeat(objects.len());
    let font = wide("Inter-Regular");
    let text = format!(
        "\n\n/98 << /0 14 >> /0 << /8 << /0 [ {frames}] >> /1 << /0 [ << /0 << /99 /CoolTypeFont /0 << /0 ({bom}{font}) /2 0 >> >> >> ] >> >> /1 << /1 [ {body}] >>"
    );
    text.chars().map(|c| c as u32 as u8).collect()
}

const SIZES: [&str; 5] = ["SuperscriptSize", "SuperscriptPosition", "SubscriptSize", "SubscriptPosition", "SmallCapSize"];

/// `t` with its EngineData changed by `change`.
fn with_engine_data(mut t: TextLayer, change: impl Fn(&mut E)) -> TextLayer {
    let mut block = parse_tysh(t.psd_raw.as_deref().unwrap()).unwrap();
    let mut data = engine_data(&block.text).unwrap();
    change(&mut data);
    let (_, value) = block.text.items.iter_mut().find(|(k, _)| k.is("EngineData")).unwrap();
    *value = craft_psd::descriptor::Value::RawData(photocraft_text::engine_data::write(&data));
    t.psd_raw = padded(photocraft_text::psd::write_tysh(&block).unwrap());
    t
}

fn drop_sizes(data: &mut E) {
    for resources in ["ResourceDict", "DocumentResources"] {
        let Some(E::Dict(items)) = data.get_mut(resources) else { panic!("no {resources}") };
        items.retain(|(k, _)| !SIZES.contains(&k.as_str()));
    }
}

fn sizes(t: &TextLayer) -> usize {
    let data = engine_data(&parse_tysh(t.psd_raw.as_deref().unwrap()).unwrap().text).unwrap();
    ["ResourceDict", "DocumentResources"].iter().map(|r| SIZES.iter().filter(|k| data.path(&[r, k]).is_some()).count()).sum()
}

/// A layer as a file saved by an earlier version holds it.
fn old_own_layer(text: &str, kerning: Kerning, index: i32) -> TextLayer {
    with_engine_data(from_file(type_layer(text, kerning), index), drop_sizes)
}

/// Whether a block has the parts [`a_text_block_from_scratch_has_what_photoshop_needs`] checks.
fn complete(txt2: &[u8]) -> bool {
    let block = parse_txt2(txt2).unwrap();
    let objects = block.path(&["1", "1"]).and_then(E::as_array).unwrap();
    block.path(&["1", "0", "2"]).is_some()
        && block.path(&["0", "5", "0"]).is_some()
        && block.path(&["0", "6", "0"]).is_some()
        && objects.iter().all(|o| o.path(&["0", "5", "0"]).and_then(E::as_array).is_some_and(|p| p.iter().all(|p| p.path(&["0", "0", "6"]).is_some())))
}

/// A file an earlier version saved without what Photoshop needs is repaired by saving it again,
/// with every layer's settings; from then on its bytes stay as they are.
#[test]
fn saving_an_old_file_again_repairs_its_text_block() {
    let txt2 = old_own_txt2(&[None, Some(("two", 2)), Some(("three", 1))]);
    assert!(photocraft_text::psd::is_incomplete_own_txt2(&txt2));
    let doc = document(vec![old_own_layer("three", Kerning::Metrics, 2), old_own_layer("two", Kerning::Optical, 1)], Some(txt2));
    let bytes = save(&doc);
    let saved = txt2_of(&bytes).unwrap();
    assert!(complete(&saved));
    assert_eq!(object_texts(&saved), [Some("two".to_string()), Some("three".to_string())]);
    let back = open(&bytes);
    assert_eq!(summary(&back), [("three".to_string(), 1, Kerning::Metrics), ("two".to_string(), 0, Kerning::Optical)]);
    assert!(texts(&back).all(|t| sizes(t) == 10));

    let again = save(&back);
    assert_eq!(txt2_of(&again).unwrap(), saved);
    assert!(texts(&open(&again)).zip(texts(&back)).all(|(a, b)| a.psd_raw == b.psd_raw));
}

/// What only the block holds survives the repair: Stylistic Sets, and type on a path.
#[test]
fn a_repaired_text_block_keeps_stylistic_sets_and_the_type_path() {
    let mut sets = type_layer("sets", Kerning::Metrics);
    sets.runs[0].style.features = vec![photocraft_doc::text::FontFeature { tag: "ss03".into(), value: 1 }];
    let mut on_path = type_layer("path", Kerning::Metrics);
    let path = photocraft_doc::vector::Subpath { closed: false, ..photocraft_doc::vector::Subpath::polygon(&[(0.0, 20.0), (60.0, 20.0), (60.0, 30.0)]) };
    on_path.shape = photocraft_doc::text::TextShape::Path { path, start: 0.0, end: None, flip: false, lower_half: false };
    // The block this version writes, less what an earlier one left out.
    let first = save(&document(vec![sets, on_path], None));
    let mut block = parse_txt2(&txt2_of(&first).unwrap()).unwrap();
    let without = |v: &mut E, keys: &[&str]| {
        let E::Dict(items) = v else { panic!("not a dictionary") };
        items.retain(|(k, _)| !keys.contains(&k.as_str()));
    };
    without(block.get_mut("0").unwrap(), &["5", "6"]);
    without(block.get_mut("1").unwrap(), &["0"]);
    let Some(E::Array(objects)) = block.get_mut("1").and_then(|o| o.get_mut("1")) else { panic!("no objects") };
    for object in objects {
        let Some(E::Array(runs)) = object.get_mut("0").and_then(|m| m.get_mut("5")).and_then(|r| r.get_mut("0")) else { panic!("no paragraph runs") };
        runs.iter_mut().for_each(|r| r.set("0", E::dict()));
    }
    let E::Dict(items) = &block else { panic!("not a dictionary") };
    let old = photocraft_text::engine_data::write_bare(items);
    assert!(photocraft_text::psd::is_incomplete_own_txt2(&old), "{block:?}");

    let mut doc = open(&first);
    for (_, key, data) in &mut doc.metadata.psd_global_blocks {
        if key == b"Txt2" {
            *data = Arc::new(old.clone());
        }
    }
    let bytes = save(&doc);
    assert!(complete(&txt2_of(&bytes).unwrap()));
    let back = open(&bytes);
    let layers: Vec<_> = texts(&back).collect();
    assert!(layers[0].char_runs()[0].style.features.iter().any(|f| f.tag == "ss03" && f.value == 1));
    let photocraft_doc::text::TextShape::Path { path, .. } = &layers[1].shape else { panic!("no path: {:?}", layers[1].shape) };
    assert_eq!(path.knots.len(), 3);
}

/// An old file whose layers no longer need the block (Optical turned off) is saved without one.
#[test]
fn an_old_text_block_nothing_needs_is_dropped() {
    let doc = document(vec![old_own_layer("AV", Kerning::Metrics, 0)], Some(old_own_txt2(&[Some(("AV", 1))])));
    let bytes = save(&doc);
    assert!(txt2_of(&bytes).is_none());
    assert_eq!(summary(&open(&bytes)), [("AV".to_string(), 0, Kerning::Metrics)]);
}

/// Replaces the only `from` in `data` with `to`.
fn swap(data: &[u8], from: &str, to: &str) -> Vec<u8> {
    let at: Vec<usize> = data.windows(from.len()).enumerate().filter(|(_, w)| *w == from.as_bytes()).map(|(i, _)| i).collect();
    assert_eq!(at.len(), 1, "{from}");
    [&data[..at[0]], to.as_bytes(), &data[at[0] + from.len()..]].concat()
}

/// A block that lacks what Photoshop needs is not ours for that: another program's is written
/// back byte for byte, whichever part is missing, and so are its layers.
#[test]
fn a_foreign_text_block_that_lacks_something_is_kept_byte_for_byte() {
    let full = foreign_txt2(&["AV"]);
    let sheet = "<< /0 [ << /0 << /0 (";
    let mut cases = vec![("complete", full.clone())];
    cases.push(("no document settings", swap(&full, "/0 << /2 0 >> /1 [", "/1 [")));
    cases.push(("no paragraph style", swap(&full, "/5 << /7 1.2 >> /6 1 ", "")));
    let as_latin1 = |d: &[u8]| d.iter().map(|b| char::from(*b)).collect::<String>();
    let as_bytes = |s: &str| s.chars().map(|c| c as u32 as u8).collect::<Vec<u8>>();
    let sheets = |key: &str| format!("/{key} {sheet}\u{fe}\u{ff}) >> >> ] >> ");
    let lean = as_latin1(&full).replace(&sheets("5"), "").replace(&sheets("6"), "");
    assert!(!lean.contains("/5 << /0 [ << /0 << /0 (\u{fe}\u{ff}) >>") && lean.len() < full.len());
    cases.push(("no style sheets", as_bytes(&lean)));
    // Everything our old blocks lacked, in a block with another program's keys.
    let lean = lean.replace("/0 << /2 0 >> /1 [", "/1 [").replace("<< /0 << /0 (\u{fe}\u{ff}) /5 << /7 1.2 >> /6 1 >> >> /1 3", "<< >> /1 3");
    assert!(!lean.contains("/7 1.2") && lean.contains("<< /0 << >> /1 3 >>"));
    cases.push(("none of it", as_bytes(&lean)));
    for (name, txt2) in cases {
        assert!(!photocraft_text::psd::is_incomplete_own_txt2(&txt2), "{name}");
        // Its layer lacks the sizes too, but has a key of its own.
        let layer = with_engine_data(foreign_layer("AV", 0, &txt2), |data| {
            drop_sizes(data);
            data.get_mut("ResourceDict").unwrap().set("KinsokuSet", E::Array(vec![]));
        });
        let tysh = layer.psd_raw.clone();
        let bytes = save(&document(vec![layer], Some(txt2.clone())));
        assert_eq!(txt2_of(&bytes).unwrap(), txt2, "{name}");
        assert_eq!(texts(&open(&bytes)).next().unwrap().psd_raw, tysh, "{name}");
    }
}

/// One item that our writer never wrote, or wrote in another order, and the block is not ours.
#[test]
fn an_almost_own_text_block_is_not_taken_for_ours() {
    let own = old_own_txt2(&[Some(("AV", 2))]);
    assert!(photocraft_text::psd::is_incomplete_own_txt2(&own));
    let changes = [
        ("/98 << /0 14 >>", "/98 << /0 7 >>"),
        ("/0 1 /1 [ 1.0 0.0", "/1 [ 1.0 0.0"),
        ("/2 false /3 false", "/3 false /2 false"),
        ("/85 0", "/85 0 /86 0"),
        ("/4 -1 /7 false", "/4 -1"),
        ("/2 0 >> >> >> ]", "/2 0 /3 0 >> >> >> ]"),
        ("/0 << >> /1 3", "/0 << /0 << >> >> /1 3"),
        ("/8 << /0 [", "/9 << >> /8 << /0 ["),
    ];
    for (from, to) in changes {
        assert!(!photocraft_text::psd::is_incomplete_own_txt2(&swap(&own, from, to)), "{from} -> {to}");
    }
    assert!(!photocraft_text::psd::is_incomplete_own_txt2(&old_own_txt2(&[None, None])), "no object to tell by");
    for data in [&b""[..], b"\n\n/98", b"\n\n/98 << /0 14 >> /0 << >> /1 << >>", &own[..own.len() / 2]] {
        assert!(!photocraft_text::psd::is_incomplete_own_txt2(data));
    }
}

/// A Photoshop file with a type layer an earlier version added: the file's block and its own
/// layers stay byte for byte, only our layer is completed.
#[test]
fn an_old_layer_beside_a_foreign_block_is_the_only_thing_repaired() {
    let txt2 = foreign_txt2(&["AV", "BC"]);
    let theirs = with_engine_data(foreign_layer("AV", 0, &txt2), |data| {
        drop_sizes(data);
        data.get_mut("EngineDict").unwrap().set("GridInfo", E::dict());
    });
    let ours = with_engine_data(foreign_layer("BC", 1, &txt2), drop_sizes);
    let tysh = theirs.psd_raw.clone();
    let bytes = save(&document(vec![theirs, ours], Some(txt2.clone())));
    assert_eq!(txt2_of(&bytes).unwrap(), txt2);
    let back = open(&bytes);
    let layers: Vec<_> = texts(&back).collect();
    assert_eq!(layers[0].psd_raw, tysh);
    assert_eq!((sizes(layers[0]), sizes(layers[1])), (0, 10));

    // A new layer joins the file's block, whose own objects stay as they are.
    let mut doc = back.clone();
    doc.layers.push(Layer::new("new", LayerContent::Text(type_layer("new", Kerning::Optical))));
    let bytes = save(&doc);
    let saved = txt2_of(&bytes).unwrap();
    let objects = |d: &[u8]| parse_txt2(d).unwrap().path(&["1", "1"]).and_then(E::as_array).unwrap()[..2].to_vec();
    assert_eq!(objects(&saved), objects(&txt2));
    assert_eq!(object_texts(&saved)[2].as_deref(), Some("new"));
    assert_eq!(texts(&open(&bytes)).next().unwrap().psd_raw, tysh);
}

/// The saves above, read by the strict checker: nothing Photoshop is reported to refuse is left, also
/// after the file is opened, changed and saved again.
#[test]
fn saved_type_layers_pass_the_strict_check() {
    let superscript = || {
        let mut t = type_layer("x2", Kerning::Optical);
        t.runs[0].style.baseline = photocraft_doc::text::FontBaseline::Superscript;
        t
    };
    let mut boxed = type_layer("some text\nin a box", Kerning::Optical);
    boxed.shape = photocraft_doc::text::TextShape::Box { x: 0.0, y: 0.0, width: 60.0, height: 30.0 };
    let old = || old_own_txt2(&[None, Some(("two", 2)), Some(("three", 1))]);
    let old_layers = || vec![old_own_layer("three", Kerning::Metrics, 2), old_own_layer("two", Kerning::Optical, 1)];
    let foreign = foreign_txt2(&["AV", "BC"]);
    let docs = [
        document(vec![type_layer("a (b) \\ \u{5c28}", Kerning::Metrics), type_layer("", Kerning::Metrics)], None),
        document(vec![superscript(), boxed, type_layer("\u{1f600}\n\nc", Kerning::Optical)], None),
        document(old_layers(), Some(old())),
        document(vec![foreign_layer("BC", 1, &foreign), type_layer("new", Kerning::Optical)], Some(foreign.clone())),
    ];
    for (i, doc) in docs.into_iter().enumerate() {
        let bytes = save(&doc);
        assert_eq!(psd_errors(&bytes), Vec::<String>::new(), "document {i}");
        let mut doc = open(&bytes);
        assert_eq!(psd_errors(&save(&doc)), Vec::<String>::new(), "document {i} saved again");
        doc.layers.remove(0);
        doc.layers.insert(0, Layer::new("more", LayerContent::Text(type_layer("more", Kerning::Optical))));
        assert_eq!(psd_errors(&save(&doc)), Vec::<String>::new(), "document {i} changed");
    }

    // The checker sees what was wrong with the old files.
    let mut file = craft_psd::PsdFile::from_bytes(&save(&document(old_layers(), Some(old())))).unwrap();
    let block = file.global_blocks.iter_mut().find(|b| &b.key == b"Txt2").unwrap();
    block.data = old();
    block.padding = None;
    let errors = psd_errors(&file.to_bytes().unwrap()).join("\n");
    for part in ["no character style sheets", "no paragraph style sheets", "no document settings", "text object 0 is empty", "a run /5 without a style"] {
        assert!(errors.contains(part), "{part}: {errors}");
    }
}

/// A block that can't be read (cut off, nested too deep, a syntax of its own) is written back as
/// it is, whatever changed in the layers, and the save says so. Their numbers stay too: they name
/// objects of that block.
#[test]
fn an_unreadable_text_block_is_kept_byte_for_byte() {
    let full = foreign_txt2(&["AV", "BC"]);
    let deep = [&full[..], b" /9 ", "<< /0 ".repeat(80).as_bytes(), ">> ".repeat(80).as_bytes()].concat();
    let cases = [("cut off", full[..full.len() - 40].to_vec()), ("nested deep", deep), ("unknown token", [&full[..], b" /9 @future"].concat())];
    for (name, txt2) in cases {
        assert!(parse_txt2(&txt2).is_none(), "{name}");
        // The layer of object 1 was deleted, "AV" is untouched and "new" was added.
        let kept = foreign_layer("AV", 0, &full);
        let tysh = kept.psd_raw.clone();
        let doc = document(vec![kept, type_layer("new", Kerning::Optical)], Some(txt2.clone()));
        let saved = photocraft_io::export(&doc, "t.psd", &Default::default()).unwrap();
        assert!(txt2_of(&saved.bytes).unwrap() == txt2, "{name}");
        let said = |w: &String| ["any new or edited text", "kerning", "type on a path", "can't be read"].iter().all(|s| w.contains(s));
        assert!(saved.warnings.iter().any(said), "{name}: {:?}", saved.warnings);
        let back = open(&saved.bytes);
        assert_eq!(texts(&back).next().unwrap().psd_raw, tysh, "{name}");
        // How many objects the block has isn't known; "new" must not name the deleted layer's.
        let numbers: Vec<_> = summary(&back).into_iter().map(|(t, i, _)| (t, i)).collect();
        assert!(matches!(&numbers[..], [(av, 0), (new, 2..)] if av == "AV" && new == "new"), "{name}: {numbers:?}");
    }
}

/// A file's block without a single text object (all its type layers deleted by the program that
/// wrote it, or only empty dictionaries left of them): the layers added here start at 0, with no
/// empty object before them.
#[test]
fn layers_added_to_a_block_without_objects_start_at_zero() {
    let empty = foreign_txt2(&[]);
    let hollow = swap(&empty, "/1 [ ] >>", "/1 [ << >> << >> << >> ] >>");
    let no_list = swap(&empty, "/1 << /0 << /2 0 >> /1 [ ] >>", "/1 << /0 << /2 0 >> >>");
    // The list of fonts emptied with the objects, or gone.
    let fonts = |list: &str| {
        let find = |s: &str| empty.windows(s.len()).position(|w| w == s.as_bytes()).unwrap();
        [&empty[..find("/1 << /0 [ << /0 << /99")], list.as_bytes(), &empty[find("/5 << /0 [")..]].concat()
    };
    for txt2 in [fonts("/1 << /0 [ ] >> "), fonts(""), empty, hollow, no_list] {
        assert!(parse_txt2(&txt2).is_some());
        let layers = vec![from_file(type_layer("b", Kerning::Optical), 4), from_file(type_layer("a", Kerning::Optical), 2)];
        let bytes = save(&document(layers, Some(txt2)));
        assert_eq!(object_texts(&txt2_of(&bytes).unwrap()), ["a", "b"].map(|t| Some(t.to_string())));
        // Whole objects, as in a block from scratch, not a bare text with its runs.
        assert_eq!(psd_errors(&bytes), Vec::<String>::new());
        let block = parse_txt2(&txt2_of(&bytes).unwrap()).unwrap();
        let named = |o: &E| {
            let font = o.path(&["0", "6", "0"])?.as_array()?.first()?.path(&["0", "0", "6", "0"])?.as_i64()?;
            block.path(&["0", "1", "0"])?.as_array()?.get(usize::try_from(font).ok()?).cloned()
        };
        assert!(block.path(&["1", "1"]).and_then(E::as_array).unwrap().iter().all(|o| named(o).is_some()), "a font of the list");
        let want = [("b", 1, Kerning::Optical), ("a", 0, Kerning::Optical)].map(|(t, i, k)| (t.to_string(), i, k));
        assert_eq!(summary(&open(&bytes)), want);
    }
}

/// A type path longer than the import reads opens as plain type. The block, its only copy, is
/// kept as it is, although it is an old one of ours that lacks what Photoshop needs.
#[test]
fn an_old_text_block_with_a_path_too_long_to_read_is_kept() {
    let point = "/0 << /2 << /6 [ -1.0 -1.0 ] /11 << /4 -1 /7 false >> >> >>";
    let on_path = |segments: usize| {
        let points: String = (0..segments).map(|i| format!("{i}.0 0.0 {i}.0 0.0 {0}.0 0.0 {0}.0 0.0 ", i + 1)).collect();
        let frame = format!("/0 << /1 << /0 [ {points}] >> /2 << /6 [ -1.0 -1.0 ] /0 2 /2 [ 1.0 0.0 0.0 1.0 0.0 0.0 ] >> >>");
        swap(&old_own_txt2(&[Some(("AV", 2))]), point, &frame)
    };
    assert!(photocraft_text::psd::is_incomplete_own_txt2(&on_path(3)), "a path the layer has");
    let txt2 = on_path(5000);
    assert!(!photocraft_text::psd::is_incomplete_own_txt2(&txt2));
    let bytes = save(&document(vec![old_own_layer("AV", Kerning::Optical, 0)], Some(txt2.clone())));
    let saved = txt2_of(&bytes).unwrap();
    let frame = |d: &[u8]| parse_txt2(d).unwrap().path(&["0", "8", "0"]).and_then(E::as_array).unwrap()[0].clone();
    assert!(frame(&saved) == frame(&txt2), "the path is still there");
}

/// A `Txt2` block as versions before 2026-11-04 (v0.9.0 too) wrote it: a text and its kerning
/// mode for each object, an empty object for each `None`, and nothing else.
fn oldest_own_txt2(objects: &[Option<(&str, i64)>]) -> Vec<u8> {
    let mut body = String::new();
    for object in objects {
        let Some((text, mode)) = object else {
            body.push_str("<< >> ");
            continue;
        };
        let utf16: String = text.chars().chain(['\r']).flat_map(|c| ['\0', c]).collect();
        let len = text.len() + 1;
        body.push_str(&format!(
            "<< /0 << /0 (\u{fe}\u{ff}{utf16}) /6 << /0 [ << /0 << /0 << /0 (\u{fe}\u{ff}) /6 << /0 0 /11 {mode} >> >> >> /1 {len} >> ] >> >> >> "
        ));
    }
    format!("\n\n/98 << /0 14 >> /0 << >> /1 << /1 [ {body}] >>").chars().map(|c| c as u32 as u8).collect()
}

/// The oldest files are repaired like the later ones; a block that differs in one item is not
/// taken for ours and stays as it is.
#[test]
fn saving_one_of_the_oldest_files_again_repairs_its_text_block() {
    let txt2 = oldest_own_txt2(&[None, Some(("two", 2)), Some(("three", 1))]);
    assert!(photocraft_text::psd::is_incomplete_own_txt2(&txt2));
    let layers = || vec![old_own_layer("three", Kerning::Metrics, 2), old_own_layer("two", Kerning::Optical, 1)];
    let bytes = save(&document(layers(), Some(txt2)));
    let saved = txt2_of(&bytes).unwrap();
    assert!(complete(&saved));
    assert_eq!(object_texts(&saved), [Some("two".to_string()), Some("three".to_string())]);
    assert_eq!(psd_errors(&bytes), Vec::<String>::new());
    let back = open(&bytes);
    assert_eq!(summary(&back), [("three".to_string(), 1, Kerning::Metrics), ("two".to_string(), 0, Kerning::Optical)]);
    assert_eq!(txt2_of(&save(&back)).unwrap(), saved);

    let own = oldest_own_txt2(&[Some(("AV", 2))]);
    let changes = [
        ("/98 << /0 14 >>", "/98 << /0 7 >>"),
        ("/0 << >> /1", "/0 << /2 0 >> /1"),
        ("/11 2", "/11 2 /12 0"),
        ("/0 0 /11 2", "/11 2 /0 0"),
        ("/11 2", "/11 7"),
        ("/1 3 >>", "/1 3 /2 0 >>"),
        ("/1 << /1 [", "/1 << /0 << >> /1 ["),
    ];
    for (from, to) in changes {
        let other = swap(&own, from, to);
        assert!(parse_txt2(&other).is_some() && !photocraft_text::psd::is_incomplete_own_txt2(&other), "{from} -> {to}");
    }
    assert!(!photocraft_text::psd::is_incomplete_own_txt2(&oldest_own_txt2(&[None, None])));
}

/// The kind (0 point text, 1 box) and the corners of the frame the text object `index` is drawn in.
fn frame_of(txt2: &[u8], index: usize) -> (i64, Vec<f64>) {
    let block = parse_txt2(txt2).unwrap();
    let object = &block.path(&["1", "1"]).and_then(E::as_array).unwrap()[index];
    let view = &object.path(&["1", "0"]).and_then(E::as_array).unwrap()[0];
    let frame = &block.path(&["0", "8", "0"]).and_then(E::as_array).unwrap()[view.get("0").and_then(E::as_i64).unwrap() as usize];
    let points = frame.path(&["0", "1", "0"]).and_then(E::as_array).unwrap_or(&[]);
    // Four straight segments of four points each: the first point of each is a corner.
    let corners = points.chunks(8).flat_map(|c| [c[0].as_f64().unwrap(), c[1].as_f64().unwrap()]).collect();
    (frame.path(&["0", "2", "0"]).and_then(E::as_i64).unwrap_or(0), corners)
}

/// Paragraph type is drawn in a frame with its box, as Photoshop writes it, not in the small
/// frame of point type; the box follows a resize, and the file's own frames stay as they are.
#[test]
fn paragraph_type_gets_a_frame_with_its_box() {
    let boxed = |text: &str, x: f32, width: f32| {
        let mut t = type_layer(text, Kerning::Optical);
        t.shape = photocraft_doc::text::TextShape::Box { x, y: 2.5, width, height: 20.3 };
        t
    };
    let near = |got: &(i64, Vec<f64>), want: [f64; 4]| {
        let [l, t, r, b] = want;
        let want = [l, t, r, t, r, b, l, b];
        got.0 == 1 && got.1.len() == 8 && got.1.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3)
    };
    let bytes = save(&document(vec![boxed("some text in a box", 1.1, 40.7), type_layer("point", Kerning::Optical)], None));
    let saved = txt2_of(&bytes).unwrap();
    assert!(near(&frame_of(&saved, 0), [1.1, 2.5, 41.8, 22.8]), "{:?}", frame_of(&saved, 0));
    assert_eq!(frame_of(&saved, 1), (0, vec![]));

    // Unedited, the block keeps its bytes, and the box its place.
    let mut back = open(&bytes);
    assert_eq!(txt2_of(&save(&back)).unwrap(), saved);
    let shape =
        |t: &TextLayer| if let photocraft_doc::text::TextShape::Box { x, y, width, height } = t.shape { [x, y, width, height] } else { panic!("no box") };
    let first = texts(&back).next().unwrap();
    assert!(shape(first).iter().zip([1.1, 2.5, 40.7, 20.3]).all(|(a, b): (&f32, f32)| (a - b).abs() < 1e-3), "{:?}", first.shape);

    // Made wider here.
    let LayerContent::Text(t) = &mut back.layers[0].content else { panic!("no type layer") };
    t.shape = photocraft_doc::text::TextShape::Box { x: 1.1, y: 2.5, width: 50.0, height: 20.3 };
    let saved = txt2_of(&save(&back)).unwrap();
    assert!(near(&frame_of(&saved, 0), [1.1, 2.5, 51.1, 22.8]), "{:?}", frame_of(&saved, 0));

    // Added to another program's file, whose own frame is not touched.
    let txt2 = foreign_txt2(&["AV"]);
    let doc = document(vec![foreign_layer("AV", 0, &txt2), boxed("new", 0.0, 30.0)], Some(txt2.clone()));
    let saved = txt2_of(&save(&doc)).unwrap();
    assert!(near(&frame_of(&saved, 1), [0.0, 2.5, 30.0, 22.8]), "{:?}", frame_of(&saved, 1));
    let frame = |d: &[u8]| parse_txt2(d).unwrap().path(&["0", "8", "0"]).and_then(E::as_array).unwrap()[0].clone();
    assert_eq!(frame(&saved), frame(&txt2));
}

/// A file without pixels for its type gets them drawn when it is opened. That is no edit: a frame
/// that doesn't show the layer's box stays as another program wrote it.
#[test]
fn opening_a_file_without_type_pixels_changes_no_frame() {
    use craft_psd::descriptor::Value as D;
    let own = foreign_txt2(&["AV"]);
    let frame = "<< /0 << /1 << /0 [ 0.0 0.0 0.0 0.0 9.0 0.0 9.0 0.0 9.0 0.0 9.0 0.0 9.0 9.0 9.0 9.0 9.0 9.0 9.0 9.0 0.0 9.0 0.0 9.0 0.0 9.0 0.0 9.0 0.0 0.0 0.0 0.0 ] >> /2 << /0 1 >> >> >>";
    let txt2 = swap(&own, "<< /0 << /2 << /2 [ 1.0 0.0 0.0 1.0 5.0 6.0 ] >> >> >>", frame);
    let mut t = foreign_layer("AV", 0, &txt2);
    t.shape = photocraft_doc::text::TextShape::Box { x: 0.0, y: 0.0, width: 30.0, height: 20.0 };
    let mut t = from_file(t, 0);
    let mut block = parse_tysh(t.psd_raw.as_deref().unwrap()).unwrap();
    // The ink is smaller than the box, as in the file of another program.
    let (_, ink) = block.text.items.iter_mut().find(|(k, _)| k.is("boundingBox")).unwrap();
    let D::Descriptor(ink) = ink else { panic!("no rectangle") };
    ink.items.iter_mut().find(|(k, _)| k.is("Rght")).unwrap().1 = D::UnitFloat { unit: *b"#Pnt", value: 7.0 };
    t.psd_raw = padded(photocraft_text::psd::write_tysh(&block).unwrap());
    t.cache = None;
    let back = open(&save(&document(vec![t], Some(txt2.clone()))));
    assert_eq!(texts(&back).next().unwrap().cache_from_file, Some(false), "drawn when opened");
    assert!(txt2_of(&save(&back)).unwrap() == txt2);
}

/// A layer added to another program's file gets a frame of its own: none that a view of the file
/// runs through, and a frame a deleted layer left behind only as a new one.
#[test]
fn an_added_layer_takes_no_frame_of_the_file_along() {
    let own = foreign_txt2(&["AV"]);
    let matrix = "<< /0 << /2 << /2 [ 1.0 0.0 0.0 1.0 5.0 6.0 ] >> >> >> ";
    let two = swap(&own, matrix, &matrix.repeat(2));
    // The deleted layer's text runs through two frames.
    let linked = swap(&foreign_txt2(&["AV", "BC"]), &matrix.repeat(2), &matrix.repeat(3));
    let linked = swap(&linked, "/1 << /0 [ << /0 1 >> ] >>", "/1 << /0 [ << /0 1 >> << /0 2 >> ] >>");
    let frames = |d: &[u8]| parse_txt2(d).unwrap().path(&["0", "8", "0"]).and_then(E::as_array).unwrap().to_vec();
    let mut boxed = type_layer("new", Kerning::Optical);
    boxed.shape = photocraft_doc::text::TextShape::Box { x: 0.0, y: 2.0, width: 30.0, height: 20.0 };
    for (added, want) in [(type_layer("new", Kerning::Optical), (0, vec![])), (boxed, (1, vec![0.0, 2.0, 30.0, 2.0, 30.0, 22.0, 0.0, 22.0]))] {
        for (txt2, number, at) in [(&two, 1, 1), (&linked, 2, 3)] {
            let doc = document(vec![foreign_layer("AV", 0, txt2), added.clone()], Some(txt2.clone()));
            let saved = txt2_of(&save(&doc)).unwrap();
            assert_eq!(frame_of(&saved, number), want);
            let (before, after) = (frames(txt2), frames(&saved));
            assert_eq!(after.len(), at + 1);
            assert_eq!(after[..at], before[..at], "the frames the file's object names");
            assert!(after[at].path(&["0", "2", "2"]).is_none(), "no matrix of another layer");
        }
    }
}

/// A file of older Photoshop lists its objects by name (`/DocumentObjects`) and none by number. A
/// layer added after the topmost one was deleted takes the next free number: the list written for
/// it has no empty object.
#[test]
fn a_layer_added_to_an_older_photoshop_file_leaves_no_empty_text_object() {
    let object = |text: &str| format!("<< /Model << /Text (\u{fe}\u{ff}{}) >> >> ", text.chars().map(|c| format!("\0{c}")).collect::<String>());
    let text = format!("\n\n/DocumentObjects << /TextObjects [ {}{}] >>", object("AV\r"), object("BC\r"));
    let txt2: Vec<u8> = text.chars().map(|c| c as u32 as u8).collect();
    // "BC", number 1, is deleted.
    let layers = vec![from_file(type_layer("AV", Kerning::Metrics), 0), type_layer("new", Kerning::Metrics)];
    let bytes = save(&document(layers, Some(txt2)));
    let numbers: Vec<_> = summary(&open(&bytes)).into_iter().map(|(t, i, _)| (t, i)).collect();
    assert_eq!(numbers, [("AV".to_string(), 0), ("new".to_string(), 1)]);
    assert_eq!(object_texts(&txt2_of(&bytes).unwrap()), ["AV", "new"].map(|t| Some(t.to_string())), "the written list");
}
