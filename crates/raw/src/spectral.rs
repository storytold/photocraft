//! Camera colour matrices from measured spectral sensitivities (and one colour-chart fit), for
//! raws that carry no colour matrix of their own.
//!
//! The table and its make/model lookup live in craft-libs (`craft_develop::sensor::spectral`,
//! moved there from LightCraft): per model, DNG `ColorMatrix1/2` and `ForwardMatrix1/2` for two
//! calibration illuminants, fitted to the camera's measured spectral sensitivities from
//! rawtoaces-data (Academy Software Foundation, Apache-2.0). Other names of a covered camera
//! (Rebel T3i for EOS 600D) and other bodies on a covered camera's sensor find the same row. No
//! number comes from Adobe or from a GPL raw decoder. [`color_info`] turns a row into a
//! [`ColorInfo`], and the DNG model in [`crate::color`] does the rest.
//!
//! [`crate::develop`] uses them in place of the neutral fallback (camera channels as sRGB
//! primaries) when no look fitted to the camera's JPEG is used, and [`crate::fit_look`] keeps
//! their colour when the camera's JPEG is black and white and fits only its tone curve.

use crate::color::{Calibration, ColorInfo, IDENTITY, illuminant_temperature};
use crate::sensor::Sensor;

pub use craft_develop::sensor::spectral::{Camera, cameras, find};

/// A camera's matrices as a DNG colour description (no as-shot white: that stays the file's).
pub fn color_info(c: &Camera) -> ColorInfo {
    let calibrations = (0..2)
        .map(|i| Calibration {
            temperature: c.illuminant.get(i).and_then(|&code| illuminant_temperature(u32::from(code))).unwrap_or(5000.0),
            color_matrix: c.color_matrix.get(i).map_or(IDENTITY, |m| m.0),
            forward_matrix: c.forward_matrix.get(i).map(|m| m.0),
            camera_calibration: IDENTITY,
        })
        .collect();
    ColorInfo { calibrations, ..ColorInfo::default() }
}

/// The table's matrices for a colour sensor without colour calibration of its own.
pub(crate) fn for_sensor(s: &Sensor) -> Option<&'static Camera> {
    if !s.color.calibrations.is_empty() || s.is_monochrome() {
        return None;
    }
    find(s.make.as_deref(), s.model.as_deref()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{D50, apply};

    #[test]
    fn develop_uses_the_matrices_in_place_of_the_neutral_fallback() {
        let (w, h) = (64, 48);
        let data: Vec<u16> = (0..w * h).map(|i| (200 + (i * 37) % 3000) as u16).collect();
        let b = crate::testgen::tiff_ep("NIKON CORPORATION", w, h, &data, [0, 1, 1, 2], 12, vec![]);
        let mut s = crate::decode(&b, &crate::Limits::default()).unwrap();
        let fallback = |w: &String| w.contains("sRGB primaries");
        let plain = crate::develop_sensor(&s, &Default::default()).unwrap();
        assert!(plain.warnings.iter().any(fallback), "{:?}", plain.warnings);

        s.make = Some("Canon".into());
        s.model = Some("Canon EOS 600D".into());
        let d = crate::develop_sensor(&s, &Default::default()).unwrap();
        assert!(d.warnings.iter().any(|w| w.contains("measured camera matrices of the Canon EOS 600D")), "{:?}", d.warnings);
        assert!(!d.warnings.iter().any(fallback), "{:?}", d.warnings);
        assert_ne!(d.rgb, plain.rgb);

        // A file's own calibration wins; monochrome data takes none.
        let own = color_info(find(Some("SONY"), "ILCE-7M3").unwrap());
        s.color = own;
        assert!(for_sensor(&s).is_none());
        s.color = ColorInfo::default();
        s.cfa = None;
        assert!(for_sensor(&s).is_none());
    }

    #[test]
    fn every_row_keeps_white_white_through_the_dng_model() {
        for c in cameras() {
            // Daylight: the balanced camera → XYZ matrix exists and keeps white white.
            let info = color_info(c);
            assert_eq!(info.calibrations.len(), 2);
            assert!(info.calibrations.iter().all(|cal| cal.temperature < 7000.0 && cal.temperature > 2000.0), "{}", c.model);
            let n = info.xy_to_neutral(crate::color::D65_XY).unwrap();
            let m = info.balanced_to_xyz_d50(n).unwrap();
            let w = apply(&m, [1.0; 3]);
            assert!((0..3).all(|i| (w[i] - D50[i]).abs() < 2e-3), "{} {w:?}", c.model);
        }
    }
}
