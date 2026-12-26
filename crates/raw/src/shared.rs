//! Format-neutral adapter from craft-raw metadata into PhotoCraft's develop model.

use crate::RawFormat;
use crate::color::{Calibration, IDENTITY, illuminant_temperature};
use crate::opcodes::{GainMap, MAX_WARPS, MapPolynomial, WarpRectilinear};
use crate::sensor::{BlackLevels, Cfa, Rect, Sensor};

pub(crate) fn format(f: craft_raw::RawFormat) -> RawFormat {
    use craft_raw::RawFormat as F;
    match f {
        F::Dng => RawFormat::Dng,
        F::Cr2 => RawFormat::Cr2,
        F::Cr3 => RawFormat::Cr3,
        F::Nef | F::Nrw => RawFormat::Nef,
        F::Arw => RawFormat::Arw,
        F::Pef => RawFormat::Pef,
        F::Orf => RawFormat::Orf,
        F::Rw2 => RawFormat::Rw2,
        F::Raf => RawFormat::Raf,
        F::CfaTiff => RawFormat::Fff,
        F::Crw | F::Mrw | F::X3f | F::KodakDcs | F::Erf | F::Mef | F::Srw | F::OtherTiff => RawFormat::TiffEp,
    }
}

fn rect(r: craft_raw::Rect) -> Rect {
    Rect::new(r.x, r.y, r.width, r.height)
}

fn gain_map(op: &craft_raw::Opcode) -> Option<GainMap> {
    let craft_raw::Opcode::GainMap { area, points_v, points_h, spacing, origin, map_planes, gains } = op else { return None };
    Some(GainMap {
        top: area.top as usize,
        left: area.left as usize,
        bottom: area.bottom as usize,
        right: area.right as usize,
        plane: area.plane as usize,
        planes: area.planes as usize,
        row_pitch: area.row_pitch as usize,
        col_pitch: area.col_pitch as usize,
        points_v: *points_v as usize,
        points_h: *points_h as usize,
        spacing_v: spacing[0],
        spacing_h: spacing[1],
        origin_v: origin[0],
        origin_h: origin[1],
        map_planes: *map_planes as usize,
        gains: gains.clone(),
        order: 0,
    })
}

fn polynomial(op: &craft_raw::Opcode) -> Option<MapPolynomial> {
    let craft_raw::Opcode::MapPolynomial { area, coefficients } = op else { return None };
    Some(MapPolynomial {
        top: area.top as usize,
        left: area.left as usize,
        bottom: area.bottom as usize,
        right: area.right as usize,
        plane: area.plane as usize,
        planes: area.planes as usize,
        row_pitch: area.row_pitch as usize,
        col_pitch: area.col_pitch as usize,
        coefficients: coefficients.clone(),
        order: 0,
    })
}

/// One axis of an OpcodeList1 area, moved from stored-image coordinates to the active-area
/// coordinates development uses: the end shifts by the active area's origin, and the start
/// shifts to the first row or column at or after that origin the pitch selects, so a pitch
/// above 1 keeps its phase. An area ending at or before the origin becomes empty.
fn shift_axis(start: usize, end: usize, origin: usize, pitch: usize) -> (usize, usize) {
    let pitch = pitch.max(1);
    let start = if start >= origin {
        start - origin
    } else {
        // The first selected position at or after `origin`, relative to it.
        (pitch - (origin - start) % pitch) % pitch
    };
    (start, end.saturating_sub(origin))
}

/// The gain maps and polynomials development applies, each in list and entry
/// order among themselves and numbered by `order` across both kinds, so a gain
/// map listed before a polynomial is not executed after it. OpcodeList2/3 areas
/// are already in active-area coordinates; a leftover OpcodeList1 opcode (one
/// decode did not apply to the stored codes) is in stored-image coordinates, so
/// its area is shifted and a gain map's points, placed relative to the stored
/// image, are re-placed relative to the active area.
fn corrections(image: &craft_raw::RawImage) -> (Vec<GainMap>, Vec<MapPolynomial>) {
    let a = image.active_area;
    let (mut gain_maps, mut polynomials, mut order) = (Vec::new(), Vec::new(), 0);
    for (list, leftover) in [(&image.opcodes.list1, true), (&image.opcodes.list2, false), (&image.opcodes.list3, false)] {
        for op in list {
            if let Some(mut m) = gain_map(op) {
                if leftover {
                    (m.top, m.bottom) = shift_axis(m.top, m.bottom, a.y, m.row_pitch);
                    (m.left, m.right) = shift_axis(m.left, m.right, a.x, m.col_pitch);
                    if a.width > 0 && a.height > 0 {
                        // Multiply by the stored-to-active ratio before subtracting the
                        // normalized offset: `origin * stored` overflows for a huge finite
                        // origin even when the active area is the whole stored image,
                        // where the ratio is 1 and the map must pass through unchanged.
                        let ratio_v = image.height as f64 / a.height as f64;
                        m.origin_v = m.origin_v * ratio_v - a.y as f64 / a.height as f64;
                        m.spacing_v *= ratio_v;
                        let ratio_h = image.width as f64 / a.width as f64;
                        m.origin_h = m.origin_h * ratio_h - a.x as f64 / a.width as f64;
                        m.spacing_h *= ratio_h;
                    }
                }
                m.order = order;
                order += 1;
                gain_maps.push(m);
            } else if let Some(mut p) = polynomial(op) {
                if leftover {
                    (p.top, p.bottom) = shift_axis(p.top, p.bottom, a.y, p.row_pitch);
                    (p.left, p.right) = shift_axis(p.left, p.right, a.x, p.col_pitch);
                }
                p.order = order;
                order += 1;
                polynomials.push(p);
            }
        }
    }
    (gain_maps, polynomials)
}

/// Apply the OpcodeList1 GainMap and MapPolynomial opcodes of integer data to the stored codes,
/// in list order, and drop them from the list so development does not apply them again. This runs
/// only when a nonempty LinearizationTable is still to be applied; without one, the opcodes stay in
/// the list and development applies them to the normalized values.
///
/// DNG applies OpcodeList1 to the raw image as read from the file, before the LinearizationTable
/// and the black and white levels (DNG 1.7, chapter 7). Its areas and gain-map positions are in
/// the stored image's coordinates, and its values run from 0 to 1 over the 16-bit code range.
/// A GainMap with a gain, spacing or origin that is not finite, or a spacing that is not positive,
/// stays in the list and is handed on to development with the other lists' maps. Other opcodes
/// stay in the list, where [`warnings`] reports them. Floating-point data is left as it is.
pub(crate) fn apply_opcode_list1(image: &mut craft_raw::RawImage) {
    if image.linearized || image.linearization_table.as_deref().is_none_or(<[u16]>::is_empty) {
        return;
    }
    let craft_raw::RawData::U16(data) = &mut image.data else { return };
    let (width, height, cpp) = (image.width, image.height, image.cpp);
    if width == 0 || height == 0 || cpp == 0 || data.len() != width * height * cpp {
        return;
    }
    let max = f64::from(u16::MAX);
    image.opcodes.list1.retain(|op| {
        if let Some(p) = polynomial(op) {
            let map = |v: u16| (p.eval(f64::from(v) / max) * max).round() as u16;
            let (rows, cols) = (p.bottom.min(height).saturating_sub(p.top), p.right.min(width).saturating_sub(p.left));
            let span = rows.saturating_mul(cols).saturating_mul(p.plane.saturating_add(p.planes).min(cpp).saturating_sub(p.plane));
            // A table of every code pays off only when the area holds more samples than there are codes.
            let table: Option<Vec<u16>> = (span > usize::from(u16::MAX)).then(|| (0..=u16::MAX).map(map).collect());
            for y in p.top..p.bottom.min(height) {
                for x in p.left..p.right.min(width) {
                    for s in p.plane..p.plane.saturating_add(p.planes).min(cpp) {
                        if p.covers(x, y, s) {
                            let v = &mut data[(y * width + x) * cpp + s];
                            *v = table.as_ref().and_then(|t| t.get(usize::from(*v)).copied()).unwrap_or_else(|| map(*v));
                        }
                    }
                }
            }
            false
        } else if let Some(m) = gain_map(op).filter(|m| {
            m.gains.iter().all(|g| g.is_finite())
                && [m.spacing_v, m.spacing_h, m.origin_v, m.origin_h].iter().all(|v| v.is_finite())
                && m.spacing_v > 0.0
                && m.spacing_h > 0.0
        }) {
            for y in m.top..m.bottom.min(height) {
                let rv = (y as f64 + 0.5) / height as f64;
                for x in m.left..m.right.min(width) {
                    if !m.covers(x, y) {
                        continue;
                    }
                    let rh = (x as f64 + 0.5) / width as f64;
                    for s in m.plane..m.plane.saturating_add(m.planes).min(cpp) {
                        let v = &mut data[(y * width + x) * cpp + s];
                        // In f64 a finite gain times a 16-bit code stays finite; the code saturates.
                        let out = f64::from(*v) * f64::from(m.at_rv(rv, s - m.plane, rh));
                        if !out.is_nan() {
                            *v = out.round().clamp(0.0, max) as u16;
                        }
                    }
                }
            }
            false
        } else {
            true
        }
    });
}

/// The `WarpRectilinear` opcodes of `OpcodeList3` the develop applies: those with coefficients, at
/// most [`MAX_WARPS`]. One that follows an optional `WarpRectilinear2` is its fallback for readers
/// that don't apply opcode 14, as PhotoCraft doesn't, so it is applied too.
fn warps(image: &craft_raw::RawImage) -> Vec<WarpRectilinear> {
    image
        .opcodes
        .list3
        .iter()
        .filter_map(|op| {
            let craft_raw::Opcode::WarpRectilinear { planes, center } = op else { return None };
            (!planes.is_empty()).then(|| WarpRectilinear { planes: planes.clone(), center: *center })
        })
        .take(MAX_WARPS)
        .collect()
}

fn warnings(image: &craft_raw::RawImage) -> Vec<String> {
    let mut out = Vec::new();
    if image.notices.default_crop_adjusted {
        out.push("raw default crop was invalid, incomplete or out-of-range; adjusted within the active area".into());
    }
    if image.notices.assumed_cfa {
        out.push("raw colour filter phase (Bayer phase) was not recorded or recognized; the decoder's fallback pattern was used".into());
    }
    // Unknown means the decoder has not annotated provenance; it does not mean
    // the file omitted its levels. Report only an explicit fallback decision.
    if image.format != craft_raw::RawFormat::Dng {
        if image.level_sources.black == craft_raw::LevelSource::Fallback {
            out.push("raw black level not recorded in a documented tag; assumed default".into());
        }
        // Panasonic RW2 files have no usable linearity-limit tag; craft-raw derives
        // white from a clipped highlight plateau and falls back to the full bit-depth
        // range by design when nothing clipped, so that fallback is expected.
        if image.format != craft_raw::RawFormat::Rw2 && image.level_sources.white == craft_raw::LevelSource::Fallback {
            out.push("raw white level not recorded in a documented tag; assumed full sample range".into());
        }
    }
    if image.notices.gain_table_omitted {
        out.push("the raw camera profile's invalid gain table map was omitted".to_string());
    }
    // GainMap and MapPolynomial are applied from every list; WarpRectilinear from OpcodeList3, up
    // to the cap.
    let is_warp = |op: &craft_raw::Opcode| matches!(op, craft_raw::Opcode::WarpRectilinear { .. });
    let is_applied = |op: &craft_raw::Opcode| matches!(op, craft_raw::Opcode::GainMap { .. } | craft_raw::Opcode::MapPolynomial { .. });
    let list3_warps = image.opcodes.list3.iter().filter(|op| is_warp(op)).count();
    let unapplied = list3_warps > warps(image).len()
        || image.opcodes.list1.iter().chain(&image.opcodes.list2).any(|op| !is_applied(op))
        || image.opcodes.list3.iter().any(|op| !is_applied(op) && !is_warp(op));
    if unapplied {
        out.push("some raw correction opcodes are not applied by PhotoCraft".to_string());
    }
    // Gain maps and polynomials run on the sensor samples, before any warp: one that OpcodeList3
    // places after a warp is applied out of its list order.
    if image.opcodes.list3.iter().skip_while(|op| !is_warp(op)).any(is_applied) {
        out.push("a raw OpcodeList3 gain map or polynomial listed after the lens correction is applied before it".to_string());
    }
    if image.notices.gain_table_omitted || image.color.profile.gain_table_map.is_some() {
        out.push("the raw camera profile's ProfileGainTableMap is not applied by PhotoCraft".to_string());
    }
    out
}

/// Convert a validated craft-raw image into the app's neutral processing model.
pub(crate) fn adapt(image: craft_raw::RawImage) -> Sensor {
    let (gain_maps, polynomials) = corrections(&image);
    let warps = warps(&image);
    let warnings = warnings(&image);
    let white = [0, 1, 2].map(|i| image.white.get(i).or_else(|| image.white.first()).copied().unwrap_or(65535.0));
    let black = BlackLevels {
        rows: image.black.repeat_rows,
        cols: image.black.repeat_cols,
        values: image.black.values,
        delta_h: image.black.delta_h,
        delta_v: image.black.delta_v,
    };
    let active = rect(image.active_area);
    let crop_rel = image.crop.clipped(active.width, active.height);
    let crop = Rect::new(active.x + crop_rel.x, active.y + crop_rel.y, crop_rel.width, crop_rel.height);
    let cfa = image.cfa.as_ref().map(|c| Cfa { width: c.width, height: c.height, colors: c.pattern.clone(), origin_x: c.origin_x, origin_y: c.origin_y });
    let calibrations = (0..2)
        .filter_map(|i| {
            let color_matrix = image.color.color_matrix[i]?;
            Some(Calibration {
                temperature: illuminant_temperature(u32::from(image.color.illuminant[i])).unwrap_or(5000.0),
                color_matrix,
                forward_matrix: image.color.forward_matrix[i],
                camera_calibration: image.color.camera_calibration[i].unwrap_or(IDENTITY),
            })
        })
        .collect();
    let color = crate::color::ColorInfo {
        calibrations,
        analog_balance: image.color.analog_balance,
        as_shot_neutral: image.color.as_shot_neutral,
        as_shot_white_xy: image.color.as_shot_white_xy,
    };
    let tone_curve = image.color.profile.tone_curve.map_or_else(Vec::new, |c| c.points);
    // Non-DNG TIFF/EP bodies can state their balance through AsShotNeutral.
    // Keep the public camera-WB field populated without changing DNG color policy.
    let camera_wb = image.wb_multipliers.map(|v| v.map(f64::from)).or_else(|| {
        (image.format != craft_raw::RawFormat::Dng)
            .then_some(image.color.as_shot_neutral)
            .flatten()
            .filter(|values| values.iter().all(|value| value.is_finite() && *value > 0.0 && (1.0 / value).is_finite()))
            .map(|values| values.map(|value| 1.0 / value))
    });
    let (data, float_data) = match image.data {
        craft_raw::RawData::U16(v) => (v, None),
        craft_raw::RawData::F32(v) => (Vec::new(), Some(v)),
    };
    let mut sensor = Sensor {
        format: format(image.format),
        make: image.camera.make,
        model: image.camera.model.or(image.camera.unique_model),
        width: image.width,
        height: image.height,
        samples: image.cpp,
        data,
        float_data,
        cfa,
        linearization: None,
        black,
        white,
        active,
        crop,
        color,
        camera_wb,
        orientation: image.orientation.to_exif(),
        baseline_exposure: image.color.baseline_exposure,
        gain_maps,
        polynomials,
        warps,
        tone_curve,
        black_point: 0.0,
        warnings,
    };
    crate::cameras::apply(&mut sensor, image.bits);
    // DNG's declared white can exceed the stored clipping plateau. Other raw
    // decoders have already chosen their camera-specific or measured levels;
    // their decoded samples must not be silently rescaled a second time.
    if sensor.float_data.is_none() && sensor.format == RawFormat::Dng {
        sensor.lift_clipped_samples();
    }
    sensor
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw_image() -> craft_raw::RawImage {
        let mut spec = crate::testgen::DngSpec::cfa(64, 64, (0..64 * 64).map(|i| (528 + ((i % 64) * 60 + (i / 64) * 7) as u16 % 4000).min(3567)).collect());
        spec.black = vec![528];
        spec.white = 4095;
        let mut image = craft_raw::decode_with(&spec.build(), &Default::default()).unwrap();
        image.camera.make = None;
        image.camera.model = None;
        image.camera.unique_model = None;
        image
    }

    #[test]
    fn only_declared_fallback_level_provenance_produces_missing_level_notices() {
        let mut image = raw_image();
        image.format = craft_raw::RawFormat::Nef;
        for source in
            [craft_raw::LevelSource::Unknown, craft_raw::LevelSource::Metadata, craft_raw::LevelSource::MaskedPixels, craft_raw::LevelSource::Inferred]
        {
            image.level_sources.black = source;
            image.level_sources.white = source;
            assert!(warnings(&image).iter().all(|warning| !warning.contains("level")), "{source:?}");
        }
        image.level_sources.black = craft_raw::LevelSource::Fallback;
        image.level_sources.white = craft_raw::LevelSource::Fallback;
        let notices = warnings(&image);
        assert!(notices.iter().any(|warning| warning.contains("black level")));
        assert!(notices.iter().any(|warning| warning.contains("white level")));
        image.format = craft_raw::RawFormat::Rw2;
        let rw2_notices = warnings(&image);
        assert!(rw2_notices.iter().any(|warning| warning.contains("black level")));
        assert!(
            rw2_notices.iter().all(|warning| !warning.contains("white level")),
            "RW2 full-range white fallback is expected when nothing clipped: {rw2_notices:?}"
        );
        image.format = craft_raw::RawFormat::Dng;
        assert!(warnings(&image).iter().all(|warning| !warning.contains("level")), "DNG's documented defaults are not missing camera metadata");
    }

    #[test]
    fn non_dng_decode_preserves_samples_while_dng_clipping_policy_still_applies() {
        let image = raw_image();
        let craft_raw::RawData::U16(stored) = &image.data else { panic!("integer fixture") };
        let original = stored.clone();
        let mut other = image.clone();
        other.format = craft_raw::RawFormat::Nef;
        assert_eq!(adapt(other).data, original, "camera-specific levels must not trigger a second sample rewrite");
        let dng = adapt(image);
        assert_ne!(dng.data, original, "independent early saturation fixture exercises DNG lifting");
        assert!(dng.data.iter().zip(original).all(|(actual, source)| *actual == source || *actual == 4095));
    }

    #[test]
    fn non_dng_as_shot_neutral_populates_camera_balance_and_model_keeps_its_own_identity() {
        let mut image = raw_image();
        image.format = craft_raw::RawFormat::CfaTiff;
        image.camera.model = Some("X2D II 100C".into());
        image.camera.unique_model = Some("Hasselblad X2D II 100C".into());
        image.wb_multipliers = None;
        image.color.as_shot_neutral = Some([0.375, 1., 0.617]);
        let sensor = adapt(image.clone());
        assert_eq!(sensor.model.as_deref(), Some("X2D II 100C"));
        assert_eq!(sensor.camera_wb, Some([1. / 0.375, 1., 1. / 0.617]));
        image.color.as_shot_neutral = Some([0., 1., f64::NAN]);
        assert_eq!(adapt(image).camera_wb, None, "invalid neutral must not create nonfinite balance");
    }

    #[test]
    fn decoder_notices_remain_visible_without_inventing_loss_for_absent_metadata() {
        let mut image = raw_image();
        image.notices = Default::default();
        assert!(warnings(&image).is_empty());
        image.notices.default_crop_adjusted = true;
        assert!(warnings(&image).iter().any(|warning| warning.contains("default crop") && warning.contains("out-of-range")));
        image.notices.default_crop_adjusted = false;
        image.notices.assumed_cfa = true;
        assert!(warnings(&image).iter().any(|warning| warning.contains("colour filter phase") && warning.contains("Bayer phase")));
        image.notices.assumed_cfa = false;
        image.notices.gain_table_omitted = true;
        assert!(warnings(&image).iter().any(|warning| warning.contains("ProfileGainTableMap")));
    }

    #[test]
    fn list3_warps_are_applied_and_out_of_order_gains_are_reported() {
        let warp = craft_raw::Opcode::WarpRectilinear { planes: vec![[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]], center: [0.5, 0.5] };
        let gain = craft_raw::Opcode::MapPolynomial { area: Default::default(), coefficients: vec![0.0, 1.0] };
        let mut image = raw_image();
        image.notices = Default::default();
        image.opcodes.list3 = vec![gain.clone(), warp.clone()];
        assert!(warnings(&image).is_empty(), "{:?}", warnings(&image));
        assert_eq!(adapt(image.clone()).warps.len(), 1);
        image.opcodes.list3 = vec![warp.clone(), gain];
        assert!(warnings(&image).iter().any(|w| w.contains("listed after the lens correction")));
        // A warp outside OpcodeList3, an empty one and those past the cap are not applied.
        image.opcodes.list3 = vec![warp.clone(); MAX_WARPS + 1];
        assert_eq!(adapt(image.clone()).warps.len(), MAX_WARPS);
        assert!(warnings(&image).iter().any(|w| w.contains("not applied")));
        image.opcodes.list3 = vec![craft_raw::Opcode::WarpRectilinear { planes: Vec::new(), center: [0.5, 0.5] }];
        assert!(warnings(&image).iter().any(|w| w.contains("not applied")));
        image.opcodes.list3.clear();
        image.opcodes.list2 = vec![warp];
        assert!(warnings(&image).iter().any(|w| w.contains("not applied")));
    }

    /// A leftover OpcodeList1 opcode is handed to development, which reads areas in
    /// active-area coordinates, so adapt moves its stored-image area there: one over the
    /// masked rows alone becomes empty instead of landing on the first active rows, a
    /// pitched area keeps its phase, and a gain map's points are re-placed relative to
    /// the active area. An OpcodeList2 area is already active-relative and stays put.
    #[test]
    fn a_leftover_opcode_list1_area_moves_to_active_area_coordinates() {
        let area = |top, bottom, row_pitch| craft_raw::opcodes::Area { top, left: 0, bottom, right: 64, plane: 0, planes: 1, row_pitch, col_pitch: 1 };
        let poly = |top, bottom, row_pitch| craft_raw::Opcode::MapPolynomial { area: area(top, bottom, row_pitch), coefficients: vec![0.0, 2.0] };
        let mut image = raw_image();
        image.active_area = craft_raw::Rect { x: 16, y: 16, width: 32, height: 32 };
        image.opcodes.list1 = vec![
            poly(15, 20, 2),
            poly(0, 2, 1),
            craft_raw::Opcode::GainMap {
                area: area(0, 64, 1),
                points_v: 2,
                points_h: 2,
                spacing: [1.0, 1.0],
                origin: [0.0, 0.0],
                map_planes: 1,
                gains: vec![2.0; 4],
            },
        ];
        image.opcodes.list2 = vec![poly(15, 20, 2)];
        let sensor = adapt(image);
        let (pitched, masked, list2) = (&sensor.polynomials[0], &sensor.polynomials[1], &sensor.polynomials[2]);
        assert_eq!((pitched.top, pitched.bottom, pitched.left, pitched.right), (1, 4, 0, 48), "stored rows 17 and 19 are active rows 1 and 3");
        assert!(pitched.covers(0, 1, 0) && !pitched.covers(0, 0, 0), "the pitch phase survives the shift");
        assert_eq!(masked.bottom, 0, "an area over masked rows alone covers no active row");
        assert!(!masked.covers(0, 0, 0));
        assert_eq!((list2.top, list2.bottom), (15, 20), "OpcodeList2 areas are not shifted");
        let map = &sensor.gain_maps[0];
        assert_eq!((map.top, map.bottom, map.left, map.right), (0, 48, 0, 48));
        assert_eq!((map.origin_v, map.spacing_v, map.origin_h, map.spacing_h), (-0.5, 2.0, -0.5, 2.0), "points re-placed on the active area");
    }

    /// A full-frame leftover List1 gain map passes through unchanged, however huge
    /// its finite origin and spacing: rescaling by the stored size first would
    /// overflow the origin to infinity. Corrections are also numbered across
    /// kinds in list and entry order, so development can execute that order.
    #[test]
    fn a_full_frame_leftover_gain_map_is_unchanged_and_corrections_keep_list_order() {
        let area = || craft_raw::opcodes::Area { top: 0, left: 0, bottom: 64, right: 64, plane: 0, planes: 1, row_pitch: 1, col_pitch: 1 };
        let gain = craft_raw::Opcode::GainMap {
            area: area(),
            points_v: 2,
            points_h: 2,
            spacing: [1e308, 1e308],
            origin: [-1e307, -1e307],
            map_planes: 1,
            gains: vec![1.0, 1.0, 2.0, 2.0],
        };
        let poly = craft_raw::Opcode::MapPolynomial { area: area(), coefficients: vec![0.0, 0.0, 1.0] };
        let mut image = raw_image();
        image.active_area = craft_raw::Rect { x: 0, y: 0, width: 64, height: 64 };
        image.opcodes.list1 = vec![gain, poly.clone()];
        image.opcodes.list2 = vec![poly];
        let sensor = adapt(image);
        let map = &sensor.gain_maps[0];
        assert_eq!((map.origin_v, map.spacing_v, map.origin_h, map.spacing_h), (-1e307, 1e308, -1e307, 1e308), "unchanged, not infinite");
        assert_eq!(map.order, 0, "the List1 gain map is listed first");
        assert_eq!(sensor.polynomials.iter().map(|p| p.order).collect::<Vec<_>>(), [1, 2], "then the List1 and List2 polynomials");
    }
}
