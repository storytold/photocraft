//! #27118: a new Gradient Fill layer is named "Gradient Fill N" with N one above the highest number among layers named
//! exactly "Gradient Fill <number>", from the menu command and from the Gradient tool's.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::Session;

/// The two commands that make a Gradient Fill layer, with params.
fn commands() -> [(&'static str, Value); 2] {
    [("layer.newFillLayer.gradient", json!({})), (crate::gradient_fill_cmds::CREATE, json!({"from": [0, 16], "to": [32, 16]}))]
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s
}

/// Runs `command`: the new layer and its name.
fn add(s: &mut Session, (command, params): &(&'static str, Value)) -> (LayerId, String) {
    let r = s.execute(command, params.clone()).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    (id, s.active().unwrap().doc.layer(id).unwrap().name.clone())
}

fn delete(s: &mut Session, id: LayerId) {
    s.execute("layer.delete", json!({"layer": id.0})).unwrap();
}

#[test]
fn a_deleted_number_below_the_highest_is_not_used_again() {
    for command in commands() {
        let mut s = session();
        let made: Vec<_> = (0..3).map(|_| add(&mut s, &command)).collect();
        assert_eq!(made.iter().map(|m| m.1.as_str()).collect::<Vec<_>>(), ["Gradient Fill 1", "Gradient Fill 2", "Gradient Fill 3"], "{}", command.0);
        delete(&mut s, made[1].0);
        assert_eq!(add(&mut s, &command).1, "Gradient Fill 4", "{}", command.0);
    }
}

#[test]
fn the_number_is_compared_as_a_number_not_as_text() {
    for command in commands() {
        let mut s = session();
        let (first, _) = add(&mut s, &command);
        for _ in 2..=10 {
            add(&mut s, &command);
        }
        delete(&mut s, first);
        assert_eq!(add(&mut s, &command).1, "Gradient Fill 11", "{}", command.0);
    }
}

#[test]
fn without_a_numbered_gradient_fill_the_next_one_is_number_one() {
    for command in commands() {
        let mut s = session();
        let made: Vec<_> = (0..3).map(|_| add(&mut s, &command).0).collect();
        for id in made {
            delete(&mut s, id);
        }
        let (id, name) = add(&mut s, &command);
        assert_eq!(name, "Gradient Fill 1", "{}", command.0);
        s.execute("layer.setProps", json!({"layer": id.0, "name": "Gradient Fill 7 copy"})).unwrap();
        assert_eq!(add(&mut s, &command).1, "Gradient Fill 1", "{}: a copy's name is not a number", command.0);
    }
}
