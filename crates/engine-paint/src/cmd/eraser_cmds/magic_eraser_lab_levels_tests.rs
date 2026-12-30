//! #18067: Magic Eraser tolerance uses stored Lab levels in an 8-bit document.

use photocraft_algo::selection::{ColorDistance, WandBound, WandMatch, WandPixels, wand_region_on};
use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use serde_json::json;

use crate::{EngineError, Result, Session};

fn scene(samples: &[[u8; 3]]) -> Result<Session> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": samples.len(), "height": 3, "mode": "lab", "depth": 8, "background": "transparent"}))?;
    s.edit("Stored Lab samples", |doc, active| {
        let id = active.ok_or(EngineError::NoDocument)?;
        let surface = doc.layer_mut(id).and_then(|layer| layer.surface_mut()).ok_or(EngineError::NoLayer(id))?;
        assert_eq!(surface.format().mode, ColorMode::Lab);
        assert!(surface.format().alpha);
        for (x, [l, a, b]) in samples.iter().copied().enumerate() {
            let pixel = [l, a, b, 255].map(|level| f32::from(level) / 255.0);
            surface.fill_rect(Rect::new(x as i32, 0, x as i32 + 1, 3), &pixel[..surface.channels()]);
        }
        Ok(())
    })?;
    Ok(s)
}

fn erase(s: &mut Session, tolerance: i32) -> Result<Vec<bool>> {
    s.execute("paint.magicEraser", json!({"x": 0, "y": 1, "tolerance": tolerance, "antiAlias": false, "contiguous": false}))?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let id = st.active_layer.ok_or(EngineError::NoDocument)?;
    let surface = st.doc.layer(id).and_then(|layer| layer.surface()).ok_or(EngineError::NoLayer(id))?;
    let bounds = st.doc.bounds();
    Ok((bounds.x0..bounds.x1).map(|x| surface.rgba(x, 1)[3] == 0.0).collect())
}

#[test]
fn selected_lab_levels_include_exact_bounds_and_count_opposite_changes_twice() -> Result<()> {
    let samples = [[128, 128, 128], [128, 138, 128], [128, 128, 118], [128, 140, 128], [78, 128, 128], [76, 128, 128], [128, 138, 118], [128, 140, 116]];
    for (tolerance, expected) in [
        (10, [true, true, true, false, false, false, false, false]),
        (20, [true, true, true, true, false, false, true, false]),
        (50, [true, true, true, true, true, false, true, true]),
    ] {
        assert_eq!(erase(&mut scene(&samples)?, tolerance)?, expected, "tolerance {tolerance}");
    }
    Ok(())
}

#[test]
fn the_erase_set_matches_the_lab_rule_around_a_non_neutral_seed() -> Result<()> {
    let seed = [90, 170, 100];
    let mut random = 92_684_417u32;
    let mut samples = vec![seed];
    samples.extend((0..225).map(|_| {
        seed.map(|value| {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (i32::from(value) + ((random >> 16) % 61) as i32 - 30) as u8
        })
    }));
    for tolerance in [12, 33] {
        // The reference's halved-pair rule (#23972): every channel within T and every halved
        // channel pair within ⌊T/2⌋, halves rounding towards minus infinity.
        let half = |c: [i32; 3], i: usize, j: usize| (c[i] - c[j]).div_euclid(2);
        let want: Vec<_> = samples
            .iter()
            .map(|&sample| {
                let sample = std::array::from_fn(|i| i32::from(sample[i]));
                let seed3 = std::array::from_fn(|i| i32::from(seed[i]));
                let largest = (0..3).map(|i| (sample[i] - seed3[i]).abs()).max().unwrap_or(0);
                let pairs = [(0, 1), (1, 2), (2, 0)].map(|(i, j)| (half(sample, i, j) - half(seed3, i, j)).abs());
                largest.max(2 * pairs.into_iter().max().unwrap_or(0)) <= tolerance
            })
            .collect();
        assert_eq!(erase(&mut scene(&samples)?, tolerance)?, want, "tolerance {tolerance}");
    }
    Ok(())
}

#[test]
fn an_opaque_lab_picture_matches_the_same_level_spread() -> Result<()> {
    let levels = [[128, 128, 128], [128, 138, 118], [128, 140, 116]];
    let pixels = WandPixels { area: Rect::new(0, 0, 3, 1), data: levels.as_flattened(), channels: 3, alpha: None };
    let mut matcher = WandMatch::new(20.0, false, false, WandBound::AtMost);
    matcher.distance = ColorDistance::Spread;
    let region = wand_region_on(&pixels, (0, 0), &matcher).ok_or_else(|| EngineError::Other("Lab match missed its seed".into()))?;
    assert_eq!([0, 1, 2].map(|x| region.at(x, 0)), [1.0, 1.0, 0.0]);
    Ok(())
}
