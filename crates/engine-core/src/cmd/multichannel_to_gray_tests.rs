use super::*;

fn triplet() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "mode": "rgb", "depth": 8})).unwrap();
    crate::tests::fill_active(&mut s, None, "#ff0000");
    crate::tests::fill_active(&mut s, Some(photocraft_geom::Rect::new(8, 0, 16, 8)), "#0000ff");
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

#[test]
fn gray_uses_the_first_plate_and_keeps_the_other_two() {
    let mut s = triplet();
    let before = s.active().unwrap().doc.clone();
    let view = s.active().unwrap().channel_view.clone();
    let steps = s.active().unwrap().history.past_len();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    let d = s.active().unwrap();
    assert_eq!(d.doc.mode, ColorMode::Grayscale);
    assert_eq!(d.doc.channels.as_slice(), &before.channels[1..]);
    let gray = d.doc.layers[0].surface().unwrap();
    assert_eq!(gray.pixel(2, 2)[0], 1.0);
    assert_eq!(gray.pixel(12, 2)[0], 0.0);
    assert_eq!(d.channel_view.target, ChannelTarget::Composite);
    assert!(!d.channel_view.all_inks);
    assert_eq!(d.channel_view.alpha_visible.as_slice(), &view.alpha_visible[1..]);
    assert_eq!(d.history.past_len(), steps + 1);
    assert_eq!(d.history.undo_label(), Some("Grayscale"));
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc, before);
    let restored = &s.active().unwrap().channel_view;
    assert_eq!(restored.target, view.target);
    assert_eq!(restored.all_inks, view.all_inks);
    assert_eq!(restored.alpha_visible, view.alpha_visible);
    // An eye switched off after the undo stays off on the plate that survives the redo.
    s.execute("channel.setVisible", json!({"channel": "Magenta", "visible": false})).unwrap();
    assert!(s.redo());
    let redone = &s.active().unwrap().channel_view;
    assert_eq!(redone.alpha_visible.as_slice(), [false, view.alpha_visible[2]]);
    assert!(s.undo());
    s.execute("image.mode.rgb", json!({})).unwrap();
    let rgb = s.active().unwrap().doc.layers[0].surface().unwrap();
    assert_eq!(rgb.rgba(2, 2)[..3], [1.0, 0.0, 0.0]);
    assert_eq!(rgb.rgba(12, 2)[..3], [0.0, 0.0, 1.0]);
}

#[test]
fn a_history_jump_over_the_step_keeps_each_plate_targeted() {
    let mut s = triplet();
    let steps = s.active().unwrap().history.past_len();
    let view = s.active().unwrap().channel_view.clone();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    assert!(s.undo());
    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    s.execute("history.selectState", json!({"state": steps + 1})).unwrap();
    // Magenta is the first channel left, and still the target.
    let d = s.active().unwrap();
    assert_eq!(d.doc.channels[0].name, "Magenta");
    assert_eq!(d.channel_view.target, ChannelTarget::Alpha(0));
    // Back to the three channels: the view is the one Undo brings back, not an index of the two.
    s.execute("history.selectState", json!({"state": steps})).unwrap();
    let d = s.active().unwrap();
    assert_eq!(d.doc.channels.len(), 3);
    assert_eq!(d.channel_view.target, view.target);
    assert_eq!(d.channel_view.all_inks, view.all_inks);
}

fn multichannel_from(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "mode": mode, "depth": depth})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

/// Grayscale from `s`: the conversion that prints every ink into the picture reports `appearance`
/// and leaves no ink behind, so only the alpha channels stay.
fn assert_old_conversion(mut s: Session, alpha_left: usize) {
    let out = s.execute("image.mode.grayscale", json!({})).unwrap();
    assert_eq!(out["converted"], "appearance");
    let d = s.active().unwrap();
    assert_eq!(d.doc.mode, ColorMode::Grayscale);
    assert_eq!(d.doc.channels.len(), alpha_left);
    assert!(d.doc.channels.iter().all(|c| c.spot.is_none()));
}

#[test]
fn other_documents_keep_the_conversion_of_the_printed_look() {
    // Four inks (made from CMYK).
    assert_old_conversion(multichannel_from("cmyk", 8), 0);
    // Two inks.
    let mut two = triplet();
    two.execute("channel.delete", json!({"channel": "Yellow"})).unwrap();
    assert_old_conversion(two, 0);
    // The triplet with an alpha channel.
    let mut alpha = triplet();
    alpha.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
    assert_old_conversion(alpha, 1);
    // One ink targeted instead of all of them.
    let mut single = triplet();
    single.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    assert_old_conversion(single, 0);
    // Sixteen bits per channel.
    assert_old_conversion(multichannel_from("rgb", 16), 0);
}
