//! The single channel of a Bitmap document is called Bitmap (#29001).

use super::*;

fn session(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": 8})).unwrap();
    s
}

/// The composite name and the colour row names of the Channels panel.
fn names(s: &Session) -> (String, Vec<String>) {
    let v = channels_json(s.active().unwrap());
    let colors = v["colors"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str().map(String::from)).collect();
    (v["composite"].as_str().unwrap().to_string(), colors)
}

fn named(name: &str) -> (String, Vec<String>) {
    (name.to_string(), vec![name.to_string()])
}

#[test]
fn a_bitmap_document_names_its_channel_bitmap() {
    let mut s = session("grayscale");
    assert_eq!(names(&s), named("Gray"));
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    assert_eq!(names(&s), named("Bitmap"));
    assert!(s.undo());
    assert_eq!(names(&s), named("Gray"));

    let mut new = crate::session();
    new.execute("file.new", json!({"width": 16, "height": 16, "mode": "bitmap", "depth": 1})).unwrap();
    assert_eq!(names(&new), named("Bitmap"));
}

#[test]
fn channel_commands_accept_bitmap_and_still_accept_gray() {
    let mut s = session("grayscale");
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    for channel in [json!("Bitmap"), json!({"color": "Bitmap"}), json!("Gray"), json!({"color": "Gray"})] {
        assert_eq!(parse_ref(&channel, &s.active().unwrap().doc), Some(ChanRef::Composite), "{channel}");
        s.execute("channel.target", json!({"channel": channel.clone()})).unwrap();
        s.execute("channel.setVisible", json!({"channel": channel, "visible": true})).unwrap();
    }
}

#[test]
fn an_extra_channel_named_bitmap_keeps_its_plain_name_and_shortcut() {
    let mut s = session("grayscale");
    s.execute("channel.new", json!({"name": "Bitmap"})).unwrap();
    let mut doc = s.active().unwrap().doc.as_ref().clone();
    doc.mode = ColorMode::Bitmap;
    assert_eq!(parse_ref(&json!("Bitmap"), &doc), Some(ChanRef::Alpha(0)));
    assert_eq!(parse_ref(&json!({"color": "Bitmap"}), &doc), Some(ChanRef::Composite));
    // The channel shortcuts skip the single colour row: slot 2 is the composite, slot 3 the first extra channel.
    assert_eq!(targeting::slot_target(&doc, 2), Some(ChannelTarget::Composite));
    assert_eq!(targeting::slot_target(&doc, 3), Some(ChannelTarget::Alpha(0)));
}
