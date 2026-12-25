//! #25812: a new Pattern Fill layer is named "Pattern Fill N" with N one above the highest
//! existing "Pattern Fill <number>", not the first free number.

use photocraft_doc::{Document, LayerId};
use serde_json::json;

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s
}

/// Adds a Pattern Fill layer and returns its id and name.
fn add_pattern_fill(s: &mut Session) -> (LayerId, String) {
    let r = s.execute("layer.newFillLayer.pattern", json!({"pattern": "Checkerboard"})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    (id, doc(s).layer(id).unwrap().name.clone())
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn rename(s: &mut Session, id: LayerId, name: &str) {
    s.edit("rename", |d, _| {
        d.layer_mut(id).unwrap().name = name.into();
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_first_pattern_fill_is_number_one_and_the_next_counts_up() {
    let mut s = session();
    assert_eq!(add_pattern_fill(&mut s).1, "Pattern Fill 1");
    assert_eq!(add_pattern_fill(&mut s).1, "Pattern Fill 2");
}

#[test]
fn only_pattern_fill_5_gives_pattern_fill_6() {
    let mut s = session();
    let (id, _) = add_pattern_fill(&mut s);
    rename(&mut s, id, "Pattern Fill 5");
    assert_eq!(add_pattern_fill(&mut s).1, "Pattern Fill 6");
}

#[test]
fn names_that_are_not_exactly_pattern_fill_number_do_not_count() {
    let mut s = session();
    let (id, _) = add_pattern_fill(&mut s);
    rename(&mut s, id, "Pattern Fill 9 copy");
    for name in ["pattern fill 7", "Pattern Fill x", "Pattern Fill  8", "Pattern Fill 05", "Pattern Fill +4", "Pattern Fill 99999999999999999999999"] {
        let (id, _) = add_pattern_fill(&mut s);
        rename(&mut s, id, name);
    }
    assert_eq!(add_pattern_fill(&mut s).1, "Pattern Fill 1");
}

#[test]
fn the_highest_number_wins_over_gaps() {
    let mut s = session();
    let (a, _) = add_pattern_fill(&mut s);
    let (b, _) = add_pattern_fill(&mut s);
    rename(&mut s, a, "Pattern Fill 3");
    rename(&mut s, b, "Pattern Fill 7");
    assert_eq!(add_pattern_fill(&mut s).1, "Pattern Fill 8");
}

#[test]
fn a_number_at_the_u64_limit_still_gives_a_unique_name() {
    let mut s = session();
    let (id, _) = add_pattern_fill(&mut s);
    rename(&mut s, id, &format!("Pattern Fill {}", u64::MAX));
    let name = add_pattern_fill(&mut s).1;
    assert_eq!(name, "Pattern Fill 1");
}

#[test]
fn next_layer_name_keeps_the_first_free_number() {
    let mut s = session();
    let (id, _) = add_pattern_fill(&mut s);
    rename(&mut s, id, "Pattern Fill 5");
    assert_eq!(doc(&s).next_layer_name("Pattern Fill"), "Pattern Fill 1");
    // Gradient Fill counts from the highest number too (#27118).
    let r = s.execute("layer.newFillLayer.gradient", json!({"from": "#000000", "to": "#ffffff"})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    rename(&mut s, id, "Gradient Fill 5");
    let r = s.execute("layer.newFillLayer.gradient", json!({"from": "#000000", "to": "#ffffff"})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    assert_eq!(doc(&s).layer(id).unwrap().name, "Gradient Fill 6");
}
