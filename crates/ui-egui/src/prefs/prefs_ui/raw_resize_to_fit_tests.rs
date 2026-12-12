//! The Resize to Fit size field's range against what the setting keeps (#17775).

use photocraft_engine::prefs::{RawDefaults, RawResizeUnit};

use super::{pixels_per, size_range, to_pixels};

#[test]
fn the_lowest_size_a_field_takes_is_the_size_it_shows_next() {
    let (least, _) = RawDefaults::RESIZE_PIXELS.into_inner();
    for unit in [RawResizeUnit::Inches, RawResizeUnit::Centimeters] {
        for resolution in [1.0, 2.0, 3.0, 72.0, 300.0, 999.0] {
            let ((low, high), _) = size_range(unit, resolution);
            let per = pixels_per(unit, resolution);
            assert!(low * per >= least * (1.0 - 1e-9), "{unit:?} at {resolution} ppi: the lowest size is below the smallest pixel size kept");
            for shown in [low, high] {
                let kept = to_pixels(shown, per) / per;
                assert!((kept - shown).abs() <= shown * 1e-9, "{unit:?} at {resolution} ppi: {shown} is kept as {kept}");
            }
        }
    }
}
