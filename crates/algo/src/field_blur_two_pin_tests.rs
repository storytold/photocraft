//! #29872: between two Field Blur pins the blur changes evenly from one to the other.

use super::*;

const B: Rect = Rect { x0: 0, y0: 0, x1: 400, y1: 300 };

/// A pin at this pixel of the 400 x 300 test document.
fn pin(x: f32, y: f32, blur: f32) -> FieldPin {
    FieldPin { x: x / 400.0, y: y / 300.0, blur }
}

/// How much is blurred at a pixel, 255 being the largest pin's amount, as in the mask that was measured.
fn mask(pins: &[FieldPin], x: usize, y: usize) -> f32 {
    let map = FieldMap::new(pins, B).unwrap();
    map.amount(x as f32 + 0.5, y as f32 + 0.5) / map.most * 255.0
}

#[test]
fn the_measured_ramps() {
    let xs = [0, 25, 50, 75, 100, 125, 150, 175, 200, 225, 250, 275, 300, 325, 350, 375, 399];
    for (pins, y, want) in [
        ([pin(50.0, 150.0, 0.0), pin(350.0, 150.0, 20.0)], 150, [0, 0, 0, 22, 42, 64, 85, 106, 127, 150, 170, 191, 213, 234, 255, 255, 255]),
        ([pin(50.0, 150.0, 10.0), pin(350.0, 150.0, 20.0)], 150, [128, 128, 129, 139, 148, 160, 170, 180, 191, 203, 212, 223, 234, 245, 255, 255, 255]),
        // Read 100 px above the pins.
        ([pin(100.0, 150.0, 0.0), pin(300.0, 150.0, 20.0)], 50, [0, 0, 0, 0, 0, 32, 63, 96, 127, 159, 192, 223, 255, 255, 255, 255, 255]),
    ] {
        for (x, want) in xs.into_iter().zip(want) {
            let got = mask(&pins, x, y);
            assert!((got - want as f32).abs() <= 3.0, "{pins:?} at {x}, {y}: {got}, not {want}");
        }
    }
    let slanted = [pin(200.0, 150.0, 0.0), pin(350.0, 75.0, 30.0)];
    assert!(mask(&slanted, 160, 75) <= 3.0 && mask(&slanted, 175, 75) > 3.0);
    assert!(mask(&slanted, 340, 75) < 252.0 && mask(&slanted, 352, 75) >= 252.0);
}

#[test]
fn pins_on_one_spot_and_other_numbers_of_pins() {
    let same = mask(&[pin(200.0, 150.0, 10.0), pin(200.0, 150.0, 20.0)], 40, 60);
    assert!((127.0..=255.0).contains(&same), "{same}");
    for (x, y) in [(0, 0), (200, 150), (399, 299)] {
        assert_eq!(mask(&[pin(200.0, 150.0, 10.0)], x, y), 255.0, "one pin");
    }
    // Not measured: a third pin brings the inverse squared distance back, which is not even between the two.
    let three = [pin(50.0, 150.0, 0.0), pin(350.0, 150.0, 20.0), pin(350.0, 151.0, 20.0)];
    assert!((mask(&three, 100, 150) - 42.0).abs() > 3.0);
}
