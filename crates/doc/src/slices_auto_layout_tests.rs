//! Original layouts exercising the column and numbering rules from #26594.
use super::{Slice, SliceOrigin, resolve, resolve_named};
use crate::{ColorMode, Document, Rect, SampleType, Size};

fn document(rects: &[Rect]) -> Document {
    let mut doc = Document::new("tiles.psd", Size::new(67, 49), ColorMode::Rgb, SampleType::U8);
    doc.slices.list = rects.iter().enumerate().map(|(i, &rect)| Slice { id: i as u32 + 1, rect, ..Default::default() }).collect();
    doc
}

#[test]
fn only_the_width_of_the_user_slice_is_left_below_it() {
    let user = Rect::new(11, 12, 26, 23);
    let mut doc = document(&[user]);
    let pieces = resolve(&doc);
    assert_eq!(
        pieces.iter().map(|s| (s.id, s.rect)).collect::<Vec<_>>(),
        [
            (None, Rect::new(0, 0, 67, 12)),
            (None, Rect::new(0, 12, 11, 49)),
            (Some(1), user),
            (None, Rect::new(26, 12, 67, 49)),
            (None, Rect::new(11, 23, 26, 49)),
        ]
    );
    // Layer slices keep their full-width bottom band.
    doc.slices.list[0].origin = SliceOrigin::Layer;
    assert_eq!(resolve(&doc).last().unwrap().rect, Rect::new(0, 23, 67, 49));
}

#[test]
fn only_the_columns_interrupted_by_later_slices_split_and_renumber() {
    let top = Rect::new(32, 5, 38, 10);
    let middle = Rect::new(11, 12, 26, 23);
    let right = Rect::new(47, 31, 59, 39);
    let left = Rect::new(5, 37, 8, 41);
    let doc = document(&[middle, left, right, top]);
    let pieces = resolve_named(&doc, "export");
    assert_eq!(
        pieces.iter().map(|s| (s.id, s.rect)).collect::<Vec<_>>(),
        [
            (None, Rect::new(0, 0, 67, 5)),
            (None, Rect::new(0, 5, 32, 12)),
            (Some(4), top),
            (None, Rect::new(38, 5, 67, 31)),
            (None, Rect::new(32, 10, 38, 49)),
            (None, Rect::new(0, 12, 11, 37)),
            (Some(1), middle),
            (None, Rect::new(26, 12, 32, 49)),
            (None, Rect::new(11, 23, 26, 49)),
            (None, Rect::new(38, 31, 47, 49)),
            (Some(3), right),
            (None, Rect::new(59, 31, 67, 49)),
            (None, Rect::new(0, 37, 5, 49)),
            (Some(2), left),
            (None, Rect::new(8, 37, 11, 49)),
            (None, Rect::new(47, 39, 59, 49)),
            (None, Rect::new(5, 41, 8, 49)),
        ]
    );
    for (i, piece) in pieces.iter().enumerate() {
        assert_eq!(piece.number, i + 1);
        assert_eq!(piece.name, format!("export_{:02}", i + 1));
    }
}

#[test]
fn a_slice_spanning_multiple_columns_leaves_each_pixel_covered_once() {
    let doc = document(&[Rect::new(9, 4, 24, 12), Rect::new(27, 4, 41, 12), Rect::new(4, 12, 38, 18), Rect::new(4, 23, 57, 30)]);
    let pieces = resolve(&doc);
    let mut area = 0;
    for (i, piece) in pieces.iter().enumerate() {
        let r = piece.rect;
        assert!(!r.is_empty() && doc.bounds().contains_rect(&r));
        assert!(pieces[..i].iter().all(|p| r.intersect(&p.rect).is_empty()));
        area += r.width() * r.height();
    }
    assert_eq!(area, doc.size.width * doc.size.height);
}
