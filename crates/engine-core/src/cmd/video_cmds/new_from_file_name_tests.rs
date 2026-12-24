//! New Video Layer from File names the layer as Layer › New › Layer does (#31247).

use photocraft_doc::LayerId;
use serde_json::json;

use super::*;

/// A one-frame GIF whose name looks nothing like "Layer N".
fn footage(test: &str) -> String {
    footage_of_gray(test, 9)
}

fn footage_of_gray(test: &str, gray: u8) -> String {
    use photocraft_codecs::web::{GifFrame, encode_gif_animated};
    let path = std::env::temp_dir().join(format!("pc-video-name-{}-{test}.gif", std::process::id()));
    let frame = GifFrame { indices: vec![0; 64], palette: vec![[gray; 3]], transparent: None, delay_cs: 10 };
    std::fs::write(&path, encode_gif_animated(8, 8, &[frame], true).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s
}

fn add_video(s: &mut Session, path: &str) -> LayerId {
    LayerId(s.execute("layer.videoLayers.newVideoLayerFromFile", json!({"path": path})).unwrap()["layer"].as_u64().unwrap())
}

fn first_frame_red(s: &Session, id: LayerId) -> f32 {
    let video = s.active().unwrap().doc.layer(id).unwrap().video.clone().unwrap();
    video.frames[0].pixel(1, 1)[0]
}

fn name(s: &Session, id: LayerId) -> String {
    s.active().unwrap().doc.layer(id).unwrap().name.to_string()
}

#[test]
fn video_layers_from_a_file_are_numbered_like_new_layers() {
    let path = footage("numbered");
    let mut s = session();
    let first = add_video(&mut s, &path);
    let second = add_video(&mut s, &path);
    assert_eq!((name(&s, first), name(&s, second)), ("Layer 1".to_string(), "Layer 2".to_string()));
    let plain = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    assert_eq!(name(&s, plain), "Layer 3");
}

/// Gaps, groups and other names count as they do for Layer › New › Layer.
#[test]
fn the_number_follows_the_rule_of_new_layer() {
    let path = footage("rule");
    for names in [&["Layer 5"][..], &["Layer 2", "Layer 9", "Sky"], &["pc-video 4"], &["layer 7"]] {
        let mut s = session();
        s.execute("layer.new.group", json!({"name": "Folder"})).unwrap();
        for name in names {
            s.execute("layer.new.layer", json!({"name": name})).unwrap();
        }
        let video = add_video(&mut s, &path);
        let video_name = name(&s, video);
        s.execute("edit.undo", json!({})).unwrap();
        let plain = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
        assert_eq!(video_name, name(&s, plain), "{names:?}");
    }
}

#[test]
fn a_layer_named_after_its_file_keeps_its_name_and_the_new_one_still_reloads() {
    let path = footage("reload");
    let mut s = session();
    let old = add_video(&mut s, &path);
    s.edit("Name", |doc, _| {
        doc.layer_mut(old).unwrap().name = "vf30 1".into();
        Ok(())
    })
    .unwrap();
    let new = add_video(&mut s, &path);
    assert_eq!((name(&s, old), name(&s, new)), ("vf30 1".to_string(), "Layer 1".to_string()));
    let before = first_frame_red(&s, new);
    footage_of_gray("reload", 200);
    s.execute("layer.videoLayers.reloadFrame", json!({})).unwrap();
    assert!(first_frame_red(&s, new) > before, "the new footage is shown");
    assert_eq!(first_frame_red(&s, old), before, "the other layer keeps its frame");
}
