//! #31357: placing a linked file into a frame names the frame after the file and selects the new content.

use photocraft_codecs::{ChannelLayout, Format, Image, encode};
use photocraft_doc::SmartSource;

use super::{LayerContent, LayerId, Session, json};

fn png(width: u32, height: u32) -> Vec<u8> {
    let image = Image::from_u8(width, height, ChannelLayout::Rgb, [0, 0, 255].repeat((width * height) as usize)).unwrap();
    encode(&image, Format::Png, &Default::default()).unwrap()
}

fn frame_session() -> (Session, LayerId) {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 480, "height": 340, "background": "white"})).unwrap();
    let frame = session.execute("layer.new.frame", json!({"x":40,"y":50,"width":320,"height":200,"name":"Original frame"})).unwrap();
    (session, LayerId(frame["layer"].as_u64().unwrap()))
}

#[test]
fn a_linked_placement_names_the_frame_and_selects_the_new_content() {
    let (mut session, frame) = frame_session();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.png");
    std::fs::write(&path, png(200, 100)).unwrap();
    let history = session.active().unwrap().history.past_len();

    let placed = session.execute("file.placeLinked", json!({"path": path})).unwrap();
    let child_id = LayerId(placed["layer"].as_u64().unwrap());
    let st = session.active().unwrap();
    let container = st.doc.layer(frame).unwrap();
    assert_eq!(container.name, "photo Frame");
    let child = &container.children().unwrap()[0];
    assert_eq!(child.id, child_id);
    assert!(matches!(&child.content, LayerContent::Smart(object) if matches!(&object.source, SmartSource::Linked { .. })));
    assert_eq!(st.active_layer, Some(child_id));
    assert_eq!(st.selected_layers(), [child_id]);
    // One undo step that keeps the linked label.
    assert_eq!(st.history.past_len(), history + 1);
    assert_eq!(st.history.undo_label(), Some("Place Linked Smart Object"));

    session.execute("edit.undo", json!({})).unwrap();
    let st = session.active().unwrap();
    assert_eq!(st.doc.layer(frame).unwrap().name, "Original frame");
    assert!(st.doc.layer(frame).unwrap().children().unwrap().is_empty());
}
