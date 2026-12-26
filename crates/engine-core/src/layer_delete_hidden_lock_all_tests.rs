//! #30491: Layer › Delete › Hidden Layers is off while Lock All protects a hidden layer, and then removes nothing.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::{EngineError, Session};

const DELETE_HIDDEN: &str = "layer.delete.hiddenLayers";

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

/// Over a visible Background: the layer `inside` in the group `group`, and the unlocked hidden layer `other`.
struct Stack {
    s: Session,
    inside: LayerId,
    group: LayerId,
    other: LayerId,
}

fn stack() -> Stack {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let other = active(&s);
    s.execute("layer.new.layer", json!({})).unwrap();
    let inside = active(&s);
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = active(&s);
    let mut stack = Stack { s, inside, group, other };
    stack.hide(other);
    stack
}

impl Stack {
    fn hide(&mut self, id: LayerId) {
        self.s.execute("layer.setProps", json!({"layer": id.0, "visible": false})).unwrap();
    }

    fn lock(&mut self, id: LayerId, lock: &str) {
        self.s
            .edit("lock", |doc, _| {
                assert!(doc.layer_mut(id).unwrap().locks.set(lock, true));
                Ok(())
            })
            .unwrap();
    }

    fn assert_refused(&mut self, case: &str) {
        let layers = self.s.active().unwrap().doc.layer_count();
        assert!(!self.s.is_enabled(DELETE_HIDDEN), "{case}: greyed");
        let result = self.s.execute(DELETE_HIDDEN, json!({}));
        assert!(matches!(&result, Err(EngineError::Disabled(_, why)) if why.contains("locked")), "{case}: {result:?}");
        assert_eq!(self.s.active().unwrap().doc.layer_count(), layers, "{case}: nothing is removed");
    }

    /// Runs the command and checks which of `inside`, `group` and `other` are left.
    fn assert_left(&mut self, left: [bool; 3], case: &str) {
        assert!(self.s.is_enabled(DELETE_HIDDEN), "{case}: live");
        self.s.execute(DELETE_HIDDEN, json!({})).unwrap();
        let doc = &self.s.active().unwrap().doc;
        assert_eq!([self.inside, self.group, self.other].map(|id| doc.layer(id).is_some()), left, "{case}");
    }
}

#[test]
fn lock_all_on_a_hidden_layer_refuses_the_whole_command() {
    let mut t = stack();
    t.hide(t.inside);
    t.lock(t.inside, "all");
    t.assert_refused("its own lock, beside a hidden layer without one");

    let mut t = stack();
    t.hide(t.inside);
    t.lock(t.group, "all");
    t.assert_refused("the lock of its visible group");

    let mut t = stack();
    t.hide(t.group);
    t.lock(t.group, "all");
    t.assert_refused("a hidden group with the lock");
}

#[test]
fn other_locks_and_visible_locked_layers_do_not_stop_it() {
    for lock in ["position", "pixels", "transparency"] {
        let mut t = stack();
        t.hide(t.inside);
        t.lock(t.inside, lock);
        t.assert_left([false, true, false], lock);
    }

    let mut t = stack();
    t.lock(t.inside, "all");
    t.assert_left([true, true, false], "a visible layer with Lock All stays");

    // Not measured, so as before: a locked layer whose own eye is on, in a hidden group.
    let mut t = stack();
    t.hide(t.group);
    t.lock(t.inside, "all");
    t.assert_left([false, false, false], "only the group's eye is off");

    // Not measured, so as before: layers of an artboard.
    let mut t = stack();
    t.s.execute("layer.new.artboardFromLayers", json!({})).unwrap();
    t.hide(t.inside);
    t.lock(t.inside, "all");
    t.assert_left([false, true, false], "in an artboard");
}
