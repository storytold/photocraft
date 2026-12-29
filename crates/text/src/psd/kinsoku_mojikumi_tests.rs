//! #31542: a paragraph's kinsoku and mojikumi through the PSD type data, with the keys and lists measured in the
//! reference application's files.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Kerning, Kinsoku, Mojikumi, Orientation, ParagraphRun, ParagraphStyle, TextAlign, TextRun, TextShape};
use photocraft_doc::vector::Subpath;

use super::E;
use crate::psd::{apply_txt2, build_txt2, build_tysh, engine_data, keep_txt2, needs_txt2, parse_txt2, parse_tysh, text_layer_from_tysh, write_tysh};

fn layer(sets: [(Kinsoku, Mojikumi); 3]) -> TextLayer {
    let paragraphs = sets
        .into_iter()
        .zip([4, 4, 3])
        .map(|((kinsoku, mojikumi), len)| ParagraphRun { len, style: ParagraphStyle { kinsoku, mojikumi, ..Default::default() } });
    TextLayer { text: "One\nTwo\nSix".into(), paragraphs: paragraphs.collect(), ..Default::default() }
}

fn sets(layer: &TextLayer) -> Vec<(Kinsoku, Mojikumi)> {
    layer.paragraph_runs().into_iter().map(|p| (p.style.kinsoku, p.style.mojikumi)).collect()
}

/// The layer of the type data `file`, which an edit then builds on.
fn opened(file: Vec<u8>) -> TextLayer {
    let layer = text_layer_from_tysh(&file, 72.0).unwrap();
    TextLayer { psd_raw: Some(file.into()), ..layer }
}

fn reopened(layer: &TextLayer) -> TextLayer {
    opened(build_tysh(layer, 72.0, None).unwrap())
}

#[test]
fn engine_data_keeps_the_sets_of_each_paragraph_and_a_files_own_set() {
    let want = [
        (Kinsoku::JisMaximum, Mojikumi::Set4),
        (Kinsoku::None, Mojikumi::None),
        (Kinsoku::Other("House rules".into()), Mojikumi::Other("YakumonoHankaku".into())),
    ];
    let mut open = reopened(&layer(want.clone()));
    assert_eq!(sets(&open), want);
    // An edit of one paragraph leaves the others' sets.
    open.paragraphs[0].style = ParagraphStyle::default();
    assert_eq!(sets(&reopened(&open)), [(Kinsoku::None, Mojikumi::None), want[1].clone(), want[2].clone()]);
}

#[test]
fn none_wins_over_the_set_of_the_files_normal_sheet() {
    let mut t = parse_tysh(&build_tysh(&layer([(); 3].map(|()| (Kinsoku::JisWeak, Mojikumi::Set1))), 72.0, None).unwrap()).unwrap();
    let mut e = engine_data(&t.text).unwrap();
    let Some(E::Array(sheets)) = e.get_mut("ResourceDict").and_then(|r| r.get_mut("ParagraphSheetSet")) else { panic!("sheets") };
    let props = sheets[0].get_mut("Properties").unwrap();
    props.set("Kinsoku", E::Int(0));
    props.set("MojiKumi", E::Int(1));
    t.text.items.iter_mut().find(|(k, _)| k.is("EngineData")).unwrap().1 = craft_psd::descriptor::Value::RawData(crate::engine_data::write(&e));
    let mut open = opened(write_tysh(&t).unwrap());
    open.paragraphs[1].style = ParagraphStyle::default();
    let weak = (Kinsoku::JisWeak, Mojikumi::Set1);
    assert_eq!(sets(&reopened(&open)), [weak.clone(), (Kinsoku::None, Mojikumi::None), weak]);
}

/// The document's block is where the reference reads both sets, and the only place it reads the kinsoku from.
#[test]
fn the_text_block_carries_the_sets_and_wins_over_engine_data() {
    let want = [(Kinsoku::JisWeak, Mojikumi::None), (Kinsoku::None, Mojikumi::Set3), (Kinsoku::JisMaximum, Mojikumi::Set1)];
    let set = layer(want.clone());
    let plain = layer([(); 3].map(|()| (Kinsoku::None, Mojikumi::None)));
    assert!(needs_txt2(&[(0, &set)]) && !needs_txt2(&[(0, &plain)]));
    let block = build_txt2(&[(0, &set)], None);
    // What the reference refuses a file without: a named paragraph sheet, document settings before the objects, and
    // properties in every paragraph run, also one without a set.
    let e = parse_txt2(&block).unwrap();
    assert!(e.path(&["0", "6", "0"]).and_then(E::as_array).is_some_and(|s| s[0].path(&["0", "0"]).is_some()));
    assert!(matches!(e.get("1"), Some(E::Dict(items)) if items[0].0 == "0" && items[1].0 == "1"));
    let runs = e.path(&["1", "1"]).and_then(E::as_array).unwrap()[0].path(&["0", "5", "0"]).and_then(E::as_array).unwrap();
    assert!(runs.len() == 3 && runs.iter().all(|r| matches!(r.path(&["0", "0", "5"]), Some(E::Dict(p)) if !p.is_empty())));
    // The block's sets reach a layer whose own data has none.
    let tysh = crate::psd::set_text_index(&build_tysh(&plain, 72.0, None).unwrap(), 0).unwrap();
    let read = |block: &[u8]| {
        let mut open = text_layer_from_tysh(&tysh, 72.0).unwrap();
        apply_txt2(&mut open, &tysh, &parse_txt2(block).unwrap());
        sets(&open)
    };
    assert_eq!(read(&block), want);
    // Saved again unedited, not a byte changes; a changed set replaces the old one there.
    assert_eq!(build_txt2(&[(0, &set)], Some(&block)), block);
    let changed = [(Kinsoku::None, Mojikumi::Set2), (Kinsoku::JisMaximum, Mojikumi::None), want[2].clone()];
    assert_eq!(read(&build_txt2(&[(0, &layer(changed.clone()))], Some(&block))), changed);
}

/// The reference takes the paragraph's other properties, the box and the direction from the block as well.
#[test]
fn a_new_text_block_says_the_paragraphs_box_and_direction() {
    let mut set = layer([(); 3].map(|()| (Kinsoku::JisWeak, Mojikumi::None)));
    let style = &mut set.paragraphs[1].style;
    (style.align, style.hyphenate, style.auto_leading) = (TextAlign::JustifyRight, true, 1.5);
    (style.first_line_indent_pt, style.start_indent_pt, style.end_indent_pt) = (1.0, 2.0, 3.0);
    (style.space_before_pt, style.space_after_pt) = (4.0, 5.0);
    let vertical = TextLayer { orientation: Orientation::Vertical, ..set.clone() };
    let boxed = TextLayer { shape: TextShape::Box { x: 0.0, y: 0.0, width: 70.0, height: 40.0 }, ..set.clone() };
    let e = parse_txt2(&build_txt2(&[(0, &set), (1, &vertical), (2, &boxed)], None)).unwrap();
    let run = e.path(&["1", "1"]).and_then(E::as_array).unwrap()[0].path(&["0", "5", "0"]).and_then(E::as_array).unwrap()[1].clone();
    let props = run.path(&["0", "0", "5"]).unwrap();
    let number = |key: &str| props.get(key).and_then(E::as_f64).unwrap();
    assert_eq!(["0", "1", "2", "3", "4", "5", "7"].map(number), [4.0, 1.0, 2.0, 3.0, 4.0, 5.0, 1.5]);
    assert_eq!(props.get("9"), Some(&E::Bool(true)));
    let frames = e.path(&["0", "8", "0"]).and_then(E::as_array).unwrap();
    let direction = |i: usize| frames[i].path(&["0", "2", "1"]).and_then(E::as_i64);
    assert_eq!([0, 1, 2].map(direction), [None, Some(2), None]);
    assert_eq!([0, 1, 2].map(|i: usize| crate::psd_path::frame_kind(frames[i].get("0").unwrap())), [0, 0, crate::psd_path::BOX_FRAME]);
}

/// The reference reads all that from the block, so one of our own follows every later edit.
#[test]
fn a_block_of_our_own_follows_later_edits() {
    let set = layer([(); 3].map(|()| (Kinsoku::JisWeak, Mojikumi::Set1)));
    let block = build_txt2(&[(0, &set)], None);
    let mut centered = set.clone();
    centered.paragraphs[1].style.align = TextAlign::Center;
    let vertical = TextLayer { orientation: Orientation::Vertical, ..set.clone() };
    let boxed = TextLayer { shape: TextShape::Box { x: 0.0, y: 0.0, width: 70.0, height: 40.0 }, ..set.clone() };
    for edited in [centered, vertical, boxed] {
        let saved = build_txt2(&[(0, &edited), (1, &set)], Some(&block));
        assert_eq!(saved, build_txt2(&[(0, &edited), (1, &set)], None));
        assert_ne!(saved, build_txt2(&[(0, &set), (1, &set)], None));
    }
}

/// The first layer deleted, the others keep their numbers: its slot is no empty object.
#[test]
fn a_deleted_layers_slot_holds_an_empty_text() {
    let set = layer([(); 3].map(|()| (Kinsoku::JisWeak, Mojikumi::Set1)));
    let block = build_txt2(&[(0, &set), (1, &set)], None);
    let e = parse_txt2(&build_txt2(&[(1, &set)], Some(&block))).unwrap();
    let objects = e.path(&["1", "1"]).and_then(E::as_array).unwrap();
    let text = |i: usize| objects[i].path(&["0", "0"]).and_then(E::as_str).unwrap();
    assert_eq!([text(0), text(1)], ["\r", "One\rTwo\rSix\r"]);
    for (i, object) in objects.iter().enumerate() {
        assert!(["5", "6"].iter().all(|k| object.path(&["0", k, "0"]).and_then(E::as_array).is_some_and(|r| !r.is_empty())));
        assert_eq!(super::super::import::object_frame(object, true), Some(i));
    }
}

/// More vacant places than one save fills stay empty, and the save counts them, so the export can say so; at the limit, all are filled.
#[test]
fn vacant_places_past_the_fill_limit_are_counted() {
    let set = layer([(); 3].map(|()| (Kinsoku::JisWeak, Mojikumi::Set1)));
    let full = |index: i32| crate::psd::build_txt2_full(&[(index, &set)], None, 72.0).unwrap();
    let (_, counts) = full(1024);
    assert_eq!(counts.unfilled, 0, "1024 vacant places are filled");
    let (block, counts) = full(1025);
    assert_eq!(counts.unfilled, 1025, "one more than the limit stays empty");
    let e = parse_txt2(&block).unwrap();
    assert!(e.path(&["1", "1"]).and_then(E::as_array).unwrap().iter().take(1025).all(|o| matches!(o, E::Dict(items) if items.is_empty())));
    // A file's own block (one with more than PhotoCraft writes) keeps its empty places as they are and counts none.
    let mut file = parse_txt2(&block).unwrap();
    file.set("77", E::Int(1));
    let E::Dict(items) = file else { panic!("block") };
    let file = crate::engine_data::write_bare(&items);
    let (_, counts) = crate::psd::build_txt2_full(&[(1025, &set)], Some(&file), 72.0).unwrap();
    assert_eq!(counts.unfilled, 0);
}

/// An index past the file's list, of a paragraph or of the normal sheet, names no set after a pick made the list longer.
#[test]
fn an_index_to_no_set_stays_none_after_a_pick_elsewhere() {
    let plain = layer([(); 3].map(|()| (Kinsoku::None, Mojikumi::None)));
    for inherited in [false, true] {
        let mut t = parse_tysh(&build_tysh(&plain, 72.0, None).unwrap()).unwrap();
        let mut e = engine_data(&t.text).unwrap();
        let props = if inherited {
            let Some(E::Array(sheets)) = e.get_mut("ResourceDict").and_then(|r| r.get_mut("ParagraphSheetSet")) else { panic!("sheets") };
            sheets[0].get_mut("Properties")
        } else {
            let Some(E::Array(runs)) = e.get_mut("EngineDict").and_then(|d| d.get_mut("ParagraphRun")).and_then(|r| r.get_mut("RunArray")) else {
                panic!("runs")
            };
            runs[0].get_mut("ParagraphSheet").and_then(|s| s.get_mut("Properties"))
        };
        props.unwrap().set("Kinsoku", E::Int(1));
        t.text.items.iter_mut().find(|(k, _)| k.is("EngineData")).unwrap().1 = craft_psd::descriptor::Value::RawData(crate::engine_data::write(&e));
        let mut open = opened(write_tysh(&t).unwrap());
        assert_eq!(sets(&open), sets(&plain));
        open.paragraphs[1].style.kinsoku = Kinsoku::JisWeak;
        let want = [Kinsoku::None, Kinsoku::JisWeak, Kinsoku::None].map(|k| (k, Mojikumi::None));
        assert_eq!(sets(&reopened(&open)), want, "inherited: {inherited}");
    }
}

/// A block an earlier version wrote, which the reference refuses, is written anew by the next save.
#[test]
fn an_incomplete_block_of_our_own_is_repaired() {
    let set = layer([(); 3].map(|()| (Kinsoku::JisWeak, Mojikumi::Set1)));
    let whole = build_txt2(&[(0, &set)], None);
    let mut e = parse_txt2(&whole).unwrap();
    let drop = |e: &mut E, key: &str| {
        if let E::Dict(items) = e {
            items.retain(|(k, _)| k != key)
        }
    };
    for key in ["3", "4", "6"] {
        drop(e.get_mut("0").unwrap(), key);
    }
    drop(e.get_mut("1").unwrap(), "0");
    let E::Dict(items) = e else { panic!("block") };
    assert_eq!(build_txt2(&[(0, &set)], Some(&crate::engine_data::write_bare(&items))), whole);
}

/// One run of a file over several paragraphs is split where a pick makes their sets differ, and an index that named no
/// set does not come to name one that the pick adds.
#[test]
fn a_pick_reaches_its_own_paragraph_only() {
    let none = (Kinsoku::None, Mojikumi::None);
    let block = |index: E| {
        let mut e = parse_txt2(&build_txt2(&[(0, &layer([none.clone(), none.clone(), (Kinsoku::JisWeak, Mojikumi::None)]))], None)).unwrap();
        if let Some(resources @ E::Dict(_)) = e.get_mut("0") {
            resources.set("4", E::dict());
        }
        let Some(E::Array(objects)) = e.get_mut("1").and_then(|o| o.get_mut("1")) else { panic!("objects") };
        let Some(E::Array(runs)) = objects[0].get_mut("0").and_then(|m| m.get_mut("5")).and_then(|p| p.get_mut("0")) else { panic!("runs") };
        runs.truncate(1);
        runs[0].set("1", E::Int(12));
        runs[0].get_mut("0").and_then(|r| r.get_mut("0")).and_then(|r| r.get_mut("5")).unwrap().set("27", index);
        // A key PhotoCraft does not write: the block is a file's own.
        e.set("97", E::Int(0));
        let E::Dict(items) = e else { panic!("block") };
        crate::engine_data::write_bare(&items)
    };
    let plain = layer([none.clone(), none.clone(), none.clone()]);
    let tysh = crate::psd::set_text_index(&build_tysh(&plain, 72.0, None).unwrap(), 0).unwrap();
    for index in [E::Name("nil".into()), E::Int(1)] {
        let file = block(index);
        assert_eq!(build_txt2(&[(0, &plain)], Some(&file)), file, "unedited");
        let want = [none.clone(), (Kinsoku::JisMaximum, Mojikumi::Set2), none.clone()];
        let saved = parse_txt2(&build_txt2(&[(0, &layer(want.clone()))], Some(&file))).unwrap();
        let mut open = text_layer_from_tysh(&tysh, 72.0).unwrap();
        apply_txt2(&mut open, &tysh, &saved);
        assert_eq!(sets(&open), want);
        // The block that is kept when a restyle was refused gets the sets too.
        let kept = parse_txt2(&keep_txt2(&[(0, &layer(want.clone()))], Some(&file))).unwrap();
        let mut open = text_layer_from_tysh(&tysh, 72.0).unwrap();
        apply_txt2(&mut open, &tysh, &kept);
        assert_eq!(sets(&open), want);
    }
}

/// A run over many paragraphs with alternating sets is cut at each one, and the pieces' lengths (in UTF-16 units, so a
/// character outside the basic plane counts twice) add up to the run's.
#[test]
fn a_run_cut_at_many_paragraphs_keeps_exact_lengths() {
    let words = ["あ😀", "x", "😀😀い", "う", "😀", "え"];
    let paragraphs = |kinsoku: &dyn Fn(usize) -> Kinsoku| {
        words
            .iter()
            .enumerate()
            .map(|(i, w)| ParagraphRun { len: w.len() + 1, style: ParagraphStyle { kinsoku: kinsoku(i), ..Default::default() } })
            .collect::<Vec<_>>()
    };
    let text = words.join("\n");
    let plain = TextLayer { text: text.clone(), paragraphs: paragraphs(&|_| Kinsoku::None), ..Default::default() };
    let alternating = TextLayer { text, paragraphs: paragraphs(&|i| if i % 2 == 0 { Kinsoku::JisWeak } else { Kinsoku::None }), ..Default::default() };
    // Each paragraph's length with its break; the last one also has the text's final break.
    let lens: Vec<i64> = words.iter().map(|w| w.encode_utf16().count() as i64 + 1).collect();
    let mut e = parse_txt2(&build_txt2(&[(0, &plain)], None)).unwrap();
    {
        let Some(E::Array(runs)) = e
            .get_mut("1")
            .and_then(|o| o.get_mut("1"))
            .and_then(|o| match o {
                E::Array(objects) => objects.get_mut(0),
                _ => None,
            })
            .and_then(|o| o.get_mut("0"))
            .and_then(|m| m.get_mut("5"))
            .and_then(|p| p.get_mut("0"))
        else {
            panic!("runs")
        };
        runs.truncate(1);
        runs[0].set("1", E::Int(lens.iter().sum()));
    }
    // A key PhotoCraft does not write: the block is a file's own.
    e.set("97", E::Int(0));
    let E::Dict(items) = e else { panic!("block") };
    let file = crate::engine_data::write_bare(&items);
    let saved = parse_txt2(&build_txt2(&[(0, &alternating)], Some(&file))).unwrap();
    let runs = saved.path(&["1", "1"]).and_then(E::as_array).and_then(|o| o.first()).and_then(|o| o.path(&["0", "5", "0"])).and_then(E::as_array).unwrap();
    let got: Vec<i64> = runs.iter().filter_map(|r| r.get("1").and_then(E::as_i64)).collect();
    assert_eq!(got, lens);
}

/// A block that looks like ours but whose paragraph sheet has other values (a word spacing of its own) is a file's, and an
/// unedited save keeps it as it is.
#[test]
fn a_block_with_other_sheet_values_is_kept_as_it_is() {
    let set = layer([(Kinsoku::JisWeak, Mojikumi::None), (Kinsoku::None, Mojikumi::None), (Kinsoku::None, Mojikumi::None)]);
    let own = build_txt2(&[(0, &set)], None);
    assert_eq!(build_txt2(&[(0, &set)], Some(&own)), own, "ours is rebuilt the same");
    let mut e = parse_txt2(&own).unwrap();
    let Some(E::Array(sheets)) = e.get_mut("0").and_then(|r| r.get_mut("6")).and_then(|s| s.get_mut("0")) else { panic!("sheets") };
    sheets[0].get_mut("0").and_then(|s| s.get_mut("5")).unwrap().set("17", E::Array(vec![E::Int(0), E::Int(1), E::Int(2)]));
    let E::Dict(items) = e else { panic!("block") };
    let file = crate::engine_data::write_bare(&items);
    assert_eq!(build_txt2(&[(0, &set)], Some(&file)), file);
}

/// The value at `path` of `e`: a key of a dictionary, or an item of an array.
fn value_at<'a>(e: &'a mut E, path: &[&str]) -> &'a mut E {
    path.iter().fold(e, |e, step| match e {
        E::Array(items) => &mut items[step.parse::<usize>().unwrap()],
        e => e.get_mut(step).unwrap_or_else(|| panic!("no {step} in {path:?}")),
    })
}

/// A rebuild drops whatever a block written from nothing does not have, at any depth: a block with more is a file's.
#[test]
fn a_block_with_data_a_rebuild_would_drop_is_kept_as_it_is() {
    let set = layer([(Kinsoku::JisWeak, Mojikumi::Set1), (Kinsoku::None, Mojikumi::None), (Kinsoku::None, Mojikumi::None)]);
    let boxed = TextLayer { shape: TextShape::Box { x: 0.0, y: 0.0, width: 70.0, height: 40.0 }, ..set.clone() };
    let objects: [(i32, &TextLayer); 1] = [(0, &boxed)];
    let own = build_txt2(&objects, None);
    let kept = |path: &[&str], change: &dyn Fn(&mut E)| {
        let mut e = parse_txt2(&own).unwrap();
        change(value_at(&mut e, path));
        let E::Dict(items) = e else { panic!("block") };
        let file = crate::engine_data::write_bare(&items);
        assert_eq!(build_txt2(&objects, Some(&file)), file, "{path:?}");
    };
    let more = |v: &mut E| {
        assert!(matches!(v, E::Dict(_)));
        v.set("97", E::Dict(vec![("0".into(), E::Int(1))]));
    };
    let dictionaries: &[&str] = &[
        "",
        "98",
        "0",
        "0 1",
        "0 1 0 0",
        "0 1 0 0 0",
        "0 1 0 0 0 0",
        "0 3",
        "0 3 0 0",
        "0 4",
        "0 4 0 0 0",
        "0 4 1 0",
        "0 6",
        "0 8",
        "0 8 0 0",
        "0 8 0 0 0",
        "0 8 0 0 0 1",
        "0 8 0 0 0 2",
        "0 8 0 0 0 2 11",
        "1",
        "1 0",
        "1 1 0",
        "1 1 0 0",
        "1 1 0 1",
        "1 1 0 1 0 0",
        "1 1 0 0 5",
        "1 1 0 0 5 0 0",
        "1 1 0 0 5 0 0 0",
        "1 1 0 0 5 0 0 0 0",
        "1 1 0 0 5 0 0 0 0 5",
        "1 1 0 0 6",
        "1 1 0 0 6 0 0",
        "1 1 0 0 6 0 0 0",
        "1 1 0 0 6 0 0 0 0",
        "1 1 0 0 6 0 0 0 0 6",
        "1 1 0 0 6 0 0 0 0 6 53",
        "1 1 0 0 6 0 0 0 0 6 53 0",
    ];
    for path in dictionaries {
        kept(&path.split_whitespace().collect::<Vec<_>>(), &more);
    }
    let other: &[(&str, E)] = &[
        ("0 1 0 0 0 0 2", E::Int(1)),
        ("1 0 2", E::Int(1)),
        ("1 1 0 0 5 0 0 0 0 0", E::String("Mine".into())),
        ("1 1 0 0 6 0 0 0 0 0", E::String("Mine".into())),
        ("1 1 0 0 5 0 0 0 0 5 1", E::Dict(vec![("0".into(), E::Int(1))])),
        ("1 1 0 0 6 0 0 0 0 6 1", E::Array(vec![E::Int(1)])),
    ];
    for (path, value) in other {
        kept(&path.split_whitespace().collect::<Vec<_>>(), &|v| *v = value.clone());
    }
}

/// What the layers put into a block of our own, fonts, features, sets of a file, frames of every kind and the empty text of
/// a deleted layer, leaves it ours: a later edit reaches it.
#[test]
fn a_block_of_our_own_with_every_setting_is_rebuilt() {
    let mut rich = layer([
        (Kinsoku::Other("House rules".into()), Mojikumi::Other("YakumonoHankaku".into())),
        (Kinsoku::JisMaximum, Mojikumi::Set2),
        (Kinsoku::None, Mojikumi::None),
    ]);
    let feature = |tag: &str| photocraft_doc::text::FontFeature { tag: tag.into(), value: 1 };
    let style = CharStyle { kerning: Kerning::Optical, features: vec![feature("ss02"), feature("swsh")], ..Default::default() };
    rich.runs = vec![TextRun { len: 4, style }, TextRun { len: 7, style: CharStyle { postscript_name: Some("Other-Regular".into()), ..Default::default() } }];
    let path = TextShape::Path { path: Subpath::polyline(&[(0.0, 0.0), (90.0, 20.0)]), start: 0.0, end: None, flip: false, lower_half: false };
    let on_path = TextLayer { shape: path, ..rich.clone() };
    let vertical = TextLayer { shape: TextShape::Box { x: 1.0, y: 2.0, width: 70.0, height: 40.0 }, orientation: Orientation::Vertical, ..rich.clone() };
    let block = build_txt2(&[(0, &on_path), (1, &vertical), (3, &rich)], None);
    let mut edited = rich.clone();
    edited.paragraphs[1].style.align = TextAlign::Center;
    let objects: [(i32, &TextLayer); 3] = [(0, &on_path), (1, &vertical), (3, &edited)];
    assert_eq!(build_txt2(&objects, Some(&block)), build_txt2(&objects, None));
}

/// The copies of all the runs a save splits count together: a run past that keeps no set, so the layer's own data does.
#[test]
fn split_runs_share_one_copy_budget() {
    let paragraphs = (0..40).map(|i| {
        let kinsoku = if i % 2 == 0 { Kinsoku::JisWeak } else { Kinsoku::None };
        ParagraphRun { len: 2, style: ParagraphStyle { kinsoku, ..Default::default() } }
    });
    let layer = TextLayer { text: "a\n".repeat(40), paragraphs: paragraphs.collect(), ..Default::default() };
    let props = E::Dict(vec![("27".into(), E::Name("nil".into())), ("99".into(), E::String("x".repeat(1 << 20)))]);
    let sheet = E::Dict(vec![("0".into(), E::Dict(vec![("5".into(), props)]))]);
    let run = E::Dict(vec![("0".into(), sheet), ("1".into(), E::Int(81))]);
    let model = E::Dict(vec![("5".into(), E::Dict(vec![("0".into(), E::Array(vec![run]))]))]);
    let mut sets = super::Txt2Sets::default();
    let mut split = || {
        let mut model = model.clone();
        let refused = sets.set(&mut model, &layer);
        (model.path(&["5", "0"]).and_then(E::as_array).unwrap().to_vec(), refused)
    };
    let (runs, refused) = split();
    assert_eq!(runs.len(), 40);
    assert!(!refused, "a split that fits is not reported");
    let (past, refused) = split();
    assert_eq!(past.len(), 1);
    assert!(past[0].path(&["0", "0", "5", "27"]).is_none());
    assert!(refused, "a run that keeps no set is reported");
}

/// A custom set whose name a PSD reads as no set or a built-in set is found, as one that is read back as itself is not.
#[test]
fn a_custom_set_named_like_a_reserved_one_is_found() {
    let with = |kinsoku: Kinsoku, mojikumi: Mojikumi| {
        let mut l = layer([(); 3].map(|()| (Kinsoku::None, Mojikumi::None)));
        l.paragraphs[0].style = ParagraphStyle { kinsoku, mojikumi, ..Default::default() };
        l
    };
    let other = |n: &str| (Kinsoku::Other(n.into()), Mojikumi::Other(n.into()));
    let (k, m) = other("My set");
    assert!(!crate::psd::has_unreadable_set_name(&with(k, m)));
    for name in ["None", "", "Soft", "PhotoshopKinsokuHard"] {
        let (k, _) = other(name);
        assert!(crate::psd::has_unreadable_set_name(&with(k, Mojikumi::None)), "kinsoku {name:?}");
    }
    for name in ["None", "", "Photoshop6MojiKumiSet3"] {
        let (_, m) = other(name);
        assert!(crate::psd::has_unreadable_set_name(&with(Kinsoku::None, m)), "mojikumi {name:?}");
    }
    assert!(!crate::psd::has_unreadable_set_name(&with(Kinsoku::None, Mojikumi::Other("Soft".into()))), "Soft is only a kinsoku name");
}

/// The export gets the layers that lost their sets counted, on the full build and on the one that keeps a file's block.
#[test]
fn a_refused_split_is_counted_for_the_export() {
    let paragraphs = (0..40).map(|i| {
        let kinsoku = if i % 2 == 0 { Kinsoku::JisWeak } else { Kinsoku::None };
        ParagraphRun { len: 2, style: ParagraphStyle { kinsoku, ..Default::default() } }
    });
    let many = TextLayer { text: "a\n".repeat(40), paragraphs: paragraphs.collect(), ..Default::default() };
    // A file's block with two objects, each one large run over the 40 paragraphs: the first split uses up the allowance
    // the two share, so the second layer loses its sets.
    let props = E::Dict(vec![("27".into(), E::Name("nil".into())), ("99".into(), E::String("x".repeat(1 << 20)))]);
    let sheet = E::Dict(vec![("0".into(), E::Dict(vec![("5".into(), props)]))]);
    let run = E::Dict(vec![("0".into(), sheet), ("1".into(), E::Int(81))]);
    let runs = E::Dict(vec![("0".into(), E::Array(vec![run]))]);
    let model = E::Dict(vec![("0".into(), E::String(format!("{}\r", "a\r".repeat(40)))), ("5".into(), runs)]);
    let object = E::Dict(vec![("0".into(), model)]);
    let E::Dict(items) = E::Dict(vec![("1".into(), E::Dict(vec![("1".into(), E::Array(vec![object.clone(), object]))]))]) else { panic!("block") };
    let file = crate::engine_data::write_bare(&items);
    let (_, counts) = crate::psd::keep_txt2_full(&[(0, &many), (1, &many)], Some(&file));
    assert_eq!(counts.sets_lost, 1);
    let (_, counts) = crate::psd::build_txt2_full(&[(0, &many), (1, &many)], Some(&file), 72.0).unwrap();
    assert_eq!(counts.sets_lost, 1);
    // A layer with one choice for all its paragraphs has nothing to split.
    let (_, counts) = crate::psd::keep_txt2_full(&[(0, &layer([(); 3].map(|()| (Kinsoku::None, Mojikumi::None))))], Some(&file));
    assert_eq!(counts.sets_lost, 0);
}
