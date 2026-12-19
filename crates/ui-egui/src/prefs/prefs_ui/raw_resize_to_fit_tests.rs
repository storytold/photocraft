//! The Resize to Fit size field's range against what the setting keeps (#17775).

use photocraft_engine::prefs::{RawDefaults, RawResizeUnit};

use super::{pixels_per, size_range, size_to_write, to_pixels};

#[test]
fn the_lowest_size_a_field_takes_is_the_size_it_shows_next() {
    let (least, _) = RawDefaults::RESIZE_PIXELS.into_inner();
    for unit in [RawResizeUnit::Inches, RawResizeUnit::Centimeters] {
        for resolution in [1.0, 2.0, 3.0, 72.0, 300.0, 999.0] {
            let ((low, high), _) = size_range(unit, resolution);
            let per = pixels_per(unit, resolution);
            assert!(low * per >= least * (1.0 - 1e-9), "{unit:?} at {resolution} ppi: the lowest size is below the smallest pixel size kept");
            for shown in [low, high] {
                // The field shows 3 decimals, so a value is kept to within half of the last one.
                let kept = to_pixels(shown, per) / per;
                assert!((kept - shown).abs() <= 5e-4 + shown * 1e-9, "{unit:?} at {resolution} ppi: {shown} is kept as {kept}");
            }
        }
    }
}

/// The range alert prints the ends with the field's 3 decimals and the field compares what is typed with the end itself,
/// so an end that is not a whole thousandth names a value the field then refuses (216.667 at 300 ppi against 216.666...).
#[test]
fn the_ends_of_a_size_field_are_whole_thousandths_so_the_alert_names_values_it_takes() {
    for unit in [RawResizeUnit::Inches, RawResizeUnit::Centimeters] {
        for resolution in [1.0, 2.0, 72.0, 300.0, 725.0, 999.0] {
            let ((low, high), decimals) = size_range(unit, resolution);
            assert_eq!(decimals, 3);
            for end in [low, high] {
                assert!((end * 1000.0 - (end * 1000.0).round()).abs() < 1e-6, "{unit:?} at {resolution} ppi: {end} is not a whole thousandth");
            }
        }
    }
    // The largest pixel size shown (65000 px at 300 ppi is 216.667 in) is the upper end, and the issue's 725 ppi case holds.
    let ((_, high), _) = size_range(RawResizeUnit::Inches, 300.0);
    assert_eq!(high, 216.667);
    assert_eq!(size_range(RawResizeUnit::Inches, 725.0).0.1, 89.655);
}

/// Escape in a size field lands on the value it started from; in inches that is `pixels / per`, and writing it back as
/// `shown * per` would not always be the stored pixels (1000 / 300 * 300 is not 1000 to the last bit for every size).
#[test]
fn a_cancelled_size_edit_writes_nothing_and_a_changed_one_writes_its_pixels() {
    let per = pixels_per(RawResizeUnit::Inches, 300.0);
    for pixels in [1000.0, 1234.5, 777.0, 65000.0, 3.0, 0.001] {
        assert_eq!(size_to_write(pixels / per, pixels, per), None, "{pixels} px: the cancelled edit lands on the stored size");
    }
    assert_eq!(size_to_write(4.0, 1000.0, per), Some(1200.0));
    // Typed back with the shown 3 decimals: 1000 px is 3.333 in, which is 999.9 px, a change.
    assert!(size_to_write(3.333, 1000.0, per).is_some_and(|px| (px - 999.9).abs() < 1e-9));
    // Pixels have a factor of 1 and are exact.
    assert_eq!(size_to_write(1000.0, 1000.0, 1.0), None);
    assert_eq!(size_to_write(999.0, 1000.0, 1.0), Some(999.0));
}
