//! #31815: Save Selection combines soft strengths with a channel the way Load Selection does.

use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{AlphaChannel, ColorIndicates};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use crate::Session;

/// The measured stripes, and the selection that is their opposite.
const STRIPES: [u8; 5] = [0, 64, 128, 191, 249];
const INVERTED: [u8; 5] = [255, 191, 127, 64, 6];

/// A mask with these strengths, one column each.
fn mask(columns: [u8; 5]) -> Surface {
    let mut surface = Surface::new(PixelFormat::GRAY8);
    for (x, v) in (0..).zip(columns) {
        surface.fill_rect(Rect::new(x, 0, x + 1, 4), &[f32::from(v) / 255.0]);
    }
    surface
}

fn select(s: &mut Session, columns: [u8; 5]) {
    s.edit("select", |doc, _| {
        doc.selection = Some(mask(columns));
        Ok(())
    })
    .unwrap();
}

/// The strengths of the first channel, made into the `kind` to test, after `operation` with the selection `columns` over
/// `channel`.
fn saved(kind: impl Fn(&mut AlphaChannel), channel: [u8; 5], operation: &str, columns: [u8; 5]) -> [u8; 5] {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 5, "height": 4})).unwrap();
    select(&mut s, channel);
    s.execute("select.saveSelection", json!({"channel": "new"})).unwrap();
    s.edit("kind", |doc, _| {
        kind(&mut doc.channels[0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.saveSelection", json!({"channel": {"alpha": 0}, "operation": "replace"})).unwrap();
    select(&mut s, columns);
    s.execute("select.saveSelection", json!({"channel": {"alpha": 0}, "operation": operation})).unwrap();
    let channel = &s.active().unwrap().doc.channels[0];
    std::array::from_fn(|x| (channel.selection_strength(channel.surface.pixel(x as i32, 2)[0]) * 255.0).round() as u8)
}

#[test]
fn soft_strengths_combine_as_measured() {
    for indicates in [ColorIndicates::MaskedAreas, ColorIndicates::SelectedAreas] {
        for (operation, same, opposite) in [
            ("replace", STRIPES, INVERTED),
            ("add", [0, 112, 192, 239, 255], [255, 207, 191, 207, 249]),
            ("subtract", [0, 48, 64, 48, 6], [0, 16, 64, 143, 243]),
            ("intersect", [0, 16, 64, 143, 243], [0, 48, 64, 48, 6]),
        ] {
            for (columns, want) in [(STRIPES, same), (INVERTED, opposite)] {
                let got = saved(|channel| channel.indicates = indicates, STRIPES, operation, columns);
                assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1), "{indicates:?}, {operation} {columns:?}: {got:?}, not {want:?}");
            }
        }
    }
}

#[test]
fn hard_selections_combine_as_before() {
    let (channel, columns) = ([255, 255, 0, 0, 255], [255, 0, 255, 0, 0]);
    for (operation, want) in [("replace", columns), ("add", [255, 255, 255, 0, 255]), ("subtract", [0, 255, 0, 0, 255]), ("intersect", [255, 0, 0, 0, 0])] {
        assert_eq!(saved(|_| (), channel, operation, columns), want, "{operation}");
    }
}

/// Not measured, so as before: the larger, the difference and the smaller of both.
#[test]
fn a_spot_channel_and_a_selection_with_more_bits_keep_their_arithmetic() {
    for (operation, want) in [("add", [255, 191, 128, 191, 249]), ("subtract", [0, 0, 1, 127, 243]), ("intersect", [0, 64, 127, 64, 6])] {
        let near = |got: [u8; 5]| assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1), "{operation}: {got:?}, not {want:?}");
        near(saved(|channel| channel.spot = Some((Color::WHITE, 1.0)), STRIPES, operation, INVERTED));

        let mut s = crate::session();
        s.execute("file.new", json!({"width": 5, "height": 4})).unwrap();
        select(&mut s, STRIPES);
        s.execute("select.saveSelection", json!({"channel": "new"})).unwrap();
        s.edit("a selection with 16 bits", |doc, _| {
            doc.selection = Some(mask(INVERTED).convert(PixelFormat::new(ColorMode::Grayscale, SampleType::U16, false)));
            Ok(())
        })
        .unwrap();
        s.execute("select.saveSelection", json!({"channel": {"alpha": 0}, "operation": operation})).unwrap();
        let channel = &s.active().unwrap().doc.channels[0];
        near(std::array::from_fn(|x| (channel.surface.pixel(x as i32, 2)[0] * 255.0).round() as u8));
    }
}
