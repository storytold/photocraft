//! Link Layers with a layer that is linked already adds the others to its link group (#30571).

use serde_json::json;

use crate::{LayerId, Session};

/// Four layers, bottom to top.
fn four_layers() -> (Session, [LayerId; 4]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let ids = ["Base", "Clip", "Top", "Other"].map(|name| LayerId(s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap()));
    (s, ids)
}

fn link(s: &mut Session, ids: &[LayerId]) {
    crate::layer_multi_cmds::set_selection(s, ids.to_vec(), ids.last().copied(), None).unwrap();
    s.execute("layer.linkLayers", json!({})).unwrap();
}

fn groups(s: &Session, ids: [LayerId; 4]) -> [Option<u64>; 4] {
    ids.map(|id| s.active().unwrap().doc.layer(id).unwrap().link_group)
}

#[test]
fn a_new_layer_joins_the_link_group() {
    let (mut s, ids) = four_layers();
    let [base, clip, top, _] = ids;
    link(&mut s, &[base, top]);
    let before = s.active().unwrap().history.past_len();
    link(&mut s, &[top, clip]);
    let joined = groups(&s, ids);
    let [b, c, t, other] = joined;
    assert!(b.is_some() && b == c && c == t, "{b:?} {c:?} {t:?}");
    assert_eq!(other, None);
    assert_eq!(s.active().unwrap().history.past_len(), before + 1);
    s.execute("edit.undo", json!({})).unwrap();
    let [b, c, t, _] = groups(&s, ids);
    assert!(b.is_some() && b == t && c.is_none(), "one undo brings the old pair back");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(groups(&s, ids), joined);
    // All of them selected are one link group: the same command unlinks them.
    link(&mut s, &[base, clip, top]);
    assert_eq!(groups(&s, ids), [None; 4]);
}

#[test]
fn unlinked_layers_get_a_group_of_their_own() {
    let (mut s, ids) = four_layers();
    let [base, clip, top, other] = ids;
    link(&mut s, &[base, top]);
    link(&mut s, &[clip, other]);
    let [b, c, t, o] = groups(&s, ids);
    assert!(b.is_some() && c.is_some() && b == t && c == o && b != c);
}

/// Not measured in the issue: layers from two link groups still leave both for a new one.
#[test]
fn layers_of_two_link_groups_get_a_new_one() {
    let (mut s, ids) = four_layers();
    let [base, clip, top, other] = ids;
    link(&mut s, &[base, top]);
    link(&mut s, &[clip, other]);
    link(&mut s, &[top, other]);
    let [b, c, t, o] = groups(&s, ids);
    assert_eq!((b, c), (None, None));
    assert!(t.is_some() && t == o);
}
