//! Auto slices around a layer-based slice use the same layout as around a user slice (#30834).
use super::{Slice, SliceOrigin, resolve};
use crate::{ColorMode, Document, Rect, SampleType, Size};

fn document(slices: &[(Rect, SliceOrigin)]) -> Document {
    let mut doc = Document::new("page.psd", Size::new(600, 400), ColorMode::Rgb, SampleType::U8);
    doc.slices.list = slices.iter().enumerate().map(|(i, &(rect, origin))| Slice { id: i as u32 + 1, rect, origin, ..Default::default() }).collect();
    doc
}

fn rects(doc: &Document) -> Vec<(Option<u32>, Rect)> {
    resolve(doc).iter().map(|s| (s.id, s.rect)).collect()
}

#[test]
fn a_layer_slice_leaves_the_user_slice_layout() {
    let rect = Rect::new(300, 200, 420, 260);
    let doc = document(&[(rect, SliceOrigin::Layer)]);
    assert_eq!(
        rects(&doc),
        [
            (None, Rect::new(0, 0, 600, 200)),
            (None, Rect::new(0, 200, 300, 400)),
            (Some(1), rect),
            (None, Rect::new(420, 200, 600, 400)),
            (None, Rect::new(300, 260, 420, 400)),
        ]
    );
}

#[test]
fn promoting_a_layer_slice_changes_no_auto_slice() {
    let mut doc = document(&[(Rect::new(300, 200, 420, 260), SliceOrigin::Layer)]);
    let before = rects(&doc);
    doc.slices.list[0].origin = SliceOrigin::User;
    assert_eq!(rects(&doc), before);
}

#[test]
fn user_and_layer_slices_in_one_document_share_the_rule() {
    let user = Rect::new(60, 50, 160, 120);
    let layer = Rect::new(300, 200, 420, 260);
    let mixed = document(&[(user, SliceOrigin::User), (layer, SliceOrigin::Layer)]);
    let all_user = document(&[(user, SliceOrigin::User), (layer, SliceOrigin::User)]);
    assert_eq!(rects(&mixed), rects(&all_user));
    assert!(rects(&mixed).contains(&(None, Rect::new(300, 260, 420, 400))));
}

#[test]
fn overlapping_and_edge_layer_slices_keep_the_general_layout() {
    let edge = document(&[(Rect::new(0, 200, 120, 260), SliceOrigin::Layer)]);
    assert_eq!(rects(&edge).last(), Some(&(None, Rect::new(0, 260, 600, 400))));
    let overlap = document(&[(Rect::new(300, 200, 420, 260), SliceOrigin::Layer), (Rect::new(380, 230, 460, 300), SliceOrigin::Layer)]);
    assert!(rects(&overlap).iter().any(|&(id, r)| id.is_none() && r == Rect::new(0, 300, 600, 400)));
}
