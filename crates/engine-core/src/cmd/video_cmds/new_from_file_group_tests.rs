//! Where New Video Layer from File puts the layer when a group is active (#31253).

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use super::*;

fn id(result: Value) -> LayerId {
    LayerId(result["layer"].as_u64().unwrap())
}

/// A two-frame 10x10 GIF.
fn footage() -> String {
    use photocraft_codecs::web::{GifFrame, encode_gif_animated};
    let path = std::env::temp_dir().join(format!("pc-video-group-{}-{:?}.gif", std::process::id(), std::thread::current().id()));
    let frame = |level: u8| GifFrame { indices: vec![0; 100], palette: vec![[level; 3]], transparent: None, delay_cs: 10 };
    std::fs::write(&path, encode_gif_animated(10, 10, &[frame(50), frame(200)], true).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

/// Background, then the open group `Grp` holding `lower` and `upper`.
fn session() -> (Session, [LayerId; 3]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    let group = id(s.execute("layer.new.group", json!({"name": "Grp"})).unwrap());
    let lower = id(s.execute("layer.new.layer", json!({})).unwrap());
    let upper = id(s.execute("layer.new.layer", json!({})).unwrap());
    assert_eq!(children(&s, group), [lower, upper]);
    (s, [group, lower, upper])
}

fn top(s: &Session) -> Vec<LayerId> {
    s.active().unwrap().doc.layers.iter().skip(1).map(|layer| layer.id).collect()
}

fn children(s: &Session, group: LayerId) -> Vec<LayerId> {
    s.active().unwrap().doc.layer(group).unwrap().children().unwrap().iter().map(|layer| layer.id).collect()
}

fn select(s: &mut Session, layer: LayerId) {
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
}

fn add_video(s: &mut Session, active: LayerId) -> LayerId {
    select(s, active);
    let video = id(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": footage()})).unwrap());
    assert_eq!(s.active().unwrap().active_layer, Some(video));
    video
}

#[test]
fn an_active_group_gets_the_layer_above_it_open_or_closed() {
    for expanded in [true, false] {
        let (mut s, [group, lower, upper]) = session();
        s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": expanded})).unwrap();
        let video = add_video(&mut s, group);
        assert_eq!((top(&s), children(&s, group)), (vec![group, video], vec![lower, upper]), "expanded: {expanded}");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!((top(&s), children(&s, group)), (vec![group], vec![lower, upper]));
    }
}

#[test]
fn a_nested_group_gets_the_layer_above_it_in_its_parent() {
    let (mut s, [outer, lower, upper]) = session();
    let inner = id(s.execute("layer.new.group", json!({})).unwrap());
    let video = add_video(&mut s, inner);
    assert_eq!((top(&s), children(&s, outer)), (vec![outer], vec![lower, upper, inner, video]));
    assert!(children(&s, inner).is_empty());
}

#[test]
fn a_layer_in_the_group_gets_the_layer_above_it_inside_the_group() {
    let (mut s, [group, lower, upper]) = session();
    let video = add_video(&mut s, lower);
    assert_eq!((top(&s), children(&s, group)), (vec![group], vec![lower, video, upper]));
}

/// Not measured, so as before: above a locked group, unlocked.
#[test]
fn a_locked_group_gets_the_layer_above_it() {
    let (mut s, [group, lower, upper]) = session();
    select(&mut s, group);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let video = add_video(&mut s, group);
    assert_eq!((top(&s), children(&s, group)), (vec![group, video], vec![lower, upper]));
}

/// A board takes footage centred on it and stays free of footage centred elsewhere, whether the
/// board or a group on it is active.
#[test]
fn artboards_take_only_footage_centred_on_them() {
    for (rect, on_board) in [([0, 0, 50, 50], true), ([50, 50, 100, 100], false)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
        let board = id(s.execute("layer.new.artboard", json!({"rect": rect})).unwrap());
        select(&mut s, board);
        let group = id(s.execute("layer.new.group", json!({})).unwrap());
        for active in [board, group] {
            let video = add_video(&mut s, active);
            assert_eq!(children(&s, board).contains(&video), on_board, "{rect:?}");
            assert!(children(&s, group).is_empty());
            s.execute("edit.undo", json!({})).unwrap();
        }
    }
}

#[test]
fn a_new_layer_still_goes_inside_the_group() {
    let (mut s, [group, lower, upper]) = session();
    select(&mut s, group);
    let layer = id(s.execute("layer.new.layer", json!({})).unwrap());
    assert_eq!(children(&s, group), [lower, upper, layer]);
}
