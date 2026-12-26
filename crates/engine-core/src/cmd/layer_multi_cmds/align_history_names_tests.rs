//! #18283: each Layer › Align entry leaves one History state named after the entry, such as "Align Left Edges",
//! with and without a pixel selection, instead of "Align" for all six. A run that a position-locked layer refuses
//! records no state. Distribute names are covered by #30485.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// The command's last id segment and the History state the reference application records for it.
const NAMES: [(&str, &str); 6] = [
    ("topEdges", "Align Top Edges"),
    ("verticalCenters", "Align Vertical Centers"),
    ("bottomEdges", "Align Bottom Edges"),
    ("leftEdges", "Align Left Edges"),
    ("horizontalCenters", "Align Horizontal Centers"),
    ("rightEdges", "Align Right Edges"),
];

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
    s
}

/// A new pixel layer with an opaque rectangle.
fn rect_layer(s: &mut Session, r: Rect) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(r, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

fn select(s: &mut Session, ids: &[LayerId]) {
    s.execute("layer.select", json!({"layer": ids[0].0})).unwrap();
    for id in &ids[1..] {
        s.execute("layer.select", json!({"layer": id.0, "mode": "toggle"})).unwrap();
    }
}

/// Two layers that share no edge and no centre, so every Align entry moves one of them.
fn two_layers(s: &mut Session) -> [LayerId; 2] {
    [rect_layer(s, Rect::new(10, 5, 20, 15)), rect_layer(s, Rect::new(40, 30, 70, 60))]
}

/// How many History states there are, and the name of the newest.
fn history(s: &Session) -> (usize, Option<String>) {
    let history = &s.active().unwrap().history;
    (history.past_len(), history.undo_label().map(String::from))
}

#[test]
fn each_align_entry_names_its_one_history_state() {
    for (kind, name) in NAMES {
        // Several layers, aligned to each other.
        let mut s = session();
        let layers = two_layers(&mut s);
        select(&mut s, &layers);
        let states = history(&s).0;
        s.execute(&format!("layer.align.{kind}"), json!({})).unwrap();
        assert_eq!(history(&s), (states + 1, Some(name.to_string())), "{kind}");
        // One layer, aligned to a pixel selection.
        let mut s = session();
        rect_layer(&mut s, Rect::new(10, 5, 20, 15));
        s.execute("select.rect", json!({"x": 50, "y": 40, "width": 30, "height": 30})).unwrap();
        let states = history(&s).0;
        s.execute(&format!("layer.align.{kind}"), json!({})).unwrap();
        assert_eq!(history(&s), (states + 1, Some(name.to_string())), "{kind} to a selection");
    }
}

#[test]
fn a_run_refused_by_a_position_locked_layer_records_no_state() {
    for all in [false, true] {
        let mut s = session();
        let layers = two_layers(&mut s);
        // Top Edges has to move the lower rectangle, which is locked: Lock position, then Lock all.
        s.edit("lock", |doc, _| {
            let locks = &mut doc.layer_mut(layers[1]).unwrap().locks;
            (locks.position, locks.all) = (true, all);
            Ok(())
        })
        .unwrap();
        select(&mut s, &layers);
        let before = history(&s);
        assert!(s.execute("layer.align.topEdges", json!({})).is_err(), "lock all: {all}");
        assert_eq!(history(&s), before, "lock all: {all}");
    }
}

#[test]
fn each_distribute_entry_names_a_move_and_an_already_even_run() {
    for (kind, name) in [
        ("topEdges", "Distribute Top Edges"),
        ("verticalCenters", "Distribute Vertical Centers"),
        ("bottomEdges", "Distribute Bottom Edges"),
        ("leftEdges", "Distribute Left Edges"),
        ("horizontalCenters", "Distribute Horizontal Centers"),
        ("rightEdges", "Distribute Right Edges"),
        ("horizontally", "Distribute Horizontally"),
        ("vertically", "Distribute Vertically"),
    ] {
        let mut s = session();
        let middle = Rect::new(20, 15, 30, 25);
        let layers = [rect_layer(&mut s, Rect::new(0, 0, 10, 10)), rect_layer(&mut s, middle), rect_layer(&mut s, Rect::new(80, 60, 90, 70))];
        select(&mut s, &layers);
        let command = format!("layer.distribute.{kind}");
        let before = history(&s).0;
        assert_eq!(s.execute(&command, json!({})).unwrap()["moved"], 1, "{kind}");
        assert_eq!(history(&s), (before + 1, Some(name.to_string())), "{kind}");
        assert_eq!(s.execute(&command, json!({})).unwrap()["moved"], 0, "{kind}");
        assert_eq!(history(&s), (before + 2, Some(name.to_string())), "{kind}");
        s.undo();
        s.undo();
        assert_eq!(s.active().unwrap().doc.layer(layers[1]).unwrap().surface().unwrap().content_bounds(), middle, "{kind}");
    }
}
