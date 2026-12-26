//! #31542: a paragraph's kinsoku and mojikumi through the PSD type data, with the keys and lists measured in the
//! reference application's files.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{Kinsoku, Mojikumi, ParagraphRun, ParagraphStyle};

use super::E;
use crate::psd::{apply_txt2, build_txt2, build_tysh, engine_data, needs_txt2, parse_txt2, parse_tysh, text_layer_from_tysh, write_tysh};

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

fn reopened(layer: &TextLayer) -> TextLayer {
    text_layer_from_tysh(&build_tysh(layer, 72.0, None).unwrap(), 72.0).unwrap()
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
    let mut open = text_layer_from_tysh(&write_tysh(&t).unwrap(), 72.0).unwrap();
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
