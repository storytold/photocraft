//! #26630: a new Solid Color fill is named "Color Fill N" with N one above the highest number among
//! layers named exactly "Color Fill <number>", as in the reference application (and as Pattern Fill
//! and New Group already do). Other users of the first-free-number name keep their behaviour.

use serde_json::json;

use crate::Session;

fn doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s
}

fn new_fill(s: &mut Session) -> String {
    let r = s.execute("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
    let id = photocraft_doc::LayerId(r["layer"].as_u64().unwrap());
    s.active().unwrap().doc.layer(id).unwrap().name.clone()
}

fn rename_active(s: &mut Session, name: &str) {
    s.execute("layer.setProps", json!({"name": name})).unwrap();
}

#[test]
fn the_first_fills_count_up_from_one() {
    let mut s = doc();
    assert_eq!(new_fill(&mut s), "Color Fill 1");
    assert_eq!(new_fill(&mut s), "Color Fill 2");
}

#[test]
fn the_number_is_one_above_the_highest() {
    let mut s = doc();
    new_fill(&mut s);
    rename_active(&mut s, "Color Fill 5");
    assert_eq!(new_fill(&mut s), "Color Fill 6", "only Color Fill 5");
    let mut s = doc();
    new_fill(&mut s);
    new_fill(&mut s);
    rename_active(&mut s, "Color Fill 5");
    assert_eq!(new_fill(&mut s), "Color Fill 6", "Color Fill 1 and Color Fill 5");
}

#[test]
fn names_that_are_not_exactly_color_fill_n_do_not_count() {
    let mut s = doc();
    new_fill(&mut s);
    new_fill(&mut s);
    rename_active(&mut s, "Fill X");
    assert_eq!(new_fill(&mut s), "Color Fill 2", "a renamed fill does not count");
    rename_active(&mut s, "Color Fill 3 copy");
    assert_eq!(new_fill(&mut s), "Color Fill 2");
}

#[test]
fn a_new_gradient_fill_keeps_the_first_free_number() {
    let mut s = doc();
    let r = s.execute("layer.newFillLayer.gradient", json!({})).unwrap();
    let id = photocraft_doc::LayerId(r["layer"].as_u64().unwrap());
    let first = s.active().unwrap().doc.layer(id).unwrap().name.clone();
    s.execute("layer.setProps", json!({"name": first.replace(" 1", " 5")})).unwrap();
    let r = s.execute("layer.newFillLayer.gradient", json!({})).unwrap();
    let id = photocraft_doc::LayerId(r["layer"].as_u64().unwrap());
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().name, first, "Gradient Fill still takes the first free number");
}
