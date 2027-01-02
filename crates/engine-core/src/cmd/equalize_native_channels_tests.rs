//! #30383: Equalize works on the document's own channels: all four inks in CMYK, only the lightness in Lab.

use serde_json::{Value, json};

use crate::Session;

const EQUALIZE: &str = "image.adjustments.equalize";

/// A document of vertical bands, 10 px wide, with these stored channels.
fn bands<const N: usize>(mode: &str, depth: u32, bands: &[[f32; N]]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 10 * bands.len(), "height": 20, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("bands", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, y) in (0..20).flat_map(|y| (0..10 * bands.len()).map(move |x| (x, y))) {
            let mut pixel = bands[x / 10].to_vec();
            pixel.push(1.0);
            surf.write_pixel(x as i32, y, &pixel);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The stored channels in the middle of every band, a smart object's as rendered.
fn stored<const N: usize>(s: &Session) -> Vec<[f32; N]> {
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..st.doc.bounds().x1 / 10).map(|i| surf.read_region(photocraft_geom::Rect::new(i * 10 + 5, 10, i * 10 + 6, 11))[..N].try_into().unwrap()).collect()
}

fn run(s: &mut Session, params: Value) {
    s.execute(EQUALIZE, params).unwrap();
}

/// Black ink counts like the others, and all four share one table: each ink has a different mix of the values here, so tables
/// of their own, or one without black, would give other numbers. Counted in RGB, the black ink would be made anew.
#[test]
fn the_four_inks_share_one_table_and_white_stays_white() {
    const INKS: [[f32; 4]; 4] = [[0.0, 0.0, 0.0, 0.0], [0.2, 0.2, 0.4, 0.2], [0.2, 0.4, 0.8, 0.2], [0.2, 0.4, 0.2, 0.8]];
    // Of 16 values, 0.8 comes twice, 0.4 three times, 0.2 seven times and 0 four times. 8 bits go by the middle of each step
    // from the first to the last.
    let table = [0.0, 1.0 - 7.5 / 13.0, 1.0 - 2.5 / 13.0, 1.0];
    let mut s = bands("cmyk", 8, &INKS);
    run(&mut s, json!({}));
    for (after, before) in stored::<4>(&s).iter().zip(&INKS) {
        for (after, before) in after.iter().zip(before) {
            let want = table[[0.0, 0.2, 0.4, 0.8].iter().position(|ink| ink == before).unwrap()];
            assert!((after - want).abs() < 0.003, "ink {before}: {after}, not {want}");
        }
    }
    assert_eq!(stored::<4>(&s)[0], [0.0; 4], "white");
}

/// 16 and 32 bits were not measured: their stored channels are left to the RGB result they had.
#[test]
fn deeper_samples_are_not_equalized_on_their_stored_channels() {
    for (mode, depth) in [("cmyk", 16), ("lab", 16), ("lab", 32)] {
        let mut s = if mode == "cmyk" {
            bands(mode, depth, &[[0.3f32, 0.7, 0.3, 0.2], [0.5, 0.4, 0.6, 0.4], [0.8, 0.55, 0.2, 0.1]])
        } else {
            bands(mode, depth, &[[0.3f32, 0.7, 0.3], [0.5, 0.4, 0.6], [0.8, 0.55, 0.2]])
        };
        let mut changed = true;
        s.edit("stored", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let area = photocraft_geom::Rect::new(0, 0, 30, 20);
            let before = surf.read_region(area);
            changed = crate::extra_cmds::equalize_stored(surf, area, &[1.0; 600], None);
            assert_eq!(surf.read_region(area), before, "{mode} {depth}-bit");
            Ok(())
        })
        .unwrap();
        assert!(!changed, "{mode} {depth}-bit");
    }
}

/// Not measured, so a and b, targeted alone, still change through RGB.
#[test]
fn a_targeted_channel_keeps_the_result_it_had() {
    const LAB: [[f32; 3]; 3] = [[0.3, 0.7, 0.3], [0.5, 0.4, 0.6], [0.8, 0.55, 0.2]];
    let mut s = bands("lab", 8, &LAB);
    let before = stored::<3>(&s);
    run(&mut s, json!({"target": {"color": 1}}));
    let after = stored::<3>(&s);
    assert!(after.iter().zip(&before).any(|(after, before)| after[1] != before[1]), "a changes: {after:?}");
    assert!(after.iter().zip(&before).all(|(after, before)| (after[0], after[2]) == (before[0], before[2])), "nothing else does: {after:?}");
}

/// A script can name them all, which is the same as naming none.
#[test]
fn all_channels_targeted_are_the_composite() {
    fn check<const N: usize>(mode: &str, colors: &[[f32; N]]) {
        let [untargeted, targeted] = [json!({}), json!({"target": {"colors": (0..N).collect::<Vec<_>>()}})].map(|params| {
            let mut s = bands(mode, 8, colors);
            run(&mut s, params);
            stored::<N>(&s)
        });
        assert_eq!(targeted, untargeted, "{mode}");
    }
    check("cmyk", &[[0.0, 0.1, 0.5, 0.0], [0.2, 0.4, 0.8, 0.3], [0.9, 0.2, 0.4, 0.6]]);
    check("lab", &[[0.3, 0.7, 0.3], [0.5, 0.4, 0.6], [0.8, 0.55, 0.2]]);
}

#[test]
fn only_the_lightness_of_lab_changes() {
    const LAB: [[f32; 3]; 4] = [[0.46, 0.7, 0.3], [0.71, 0.4, 0.6], [0.31, 0.55, 0.2], [1.0, 0.5, 0.5]];
    let mut s = bands("lab", 8, &LAB);
    let before = stored::<3>(&s);
    run(&mut s, json!({}));
    let after = stored::<3>(&s);
    for (after, before) in after.iter().zip(&before) {
        assert_eq!(after[1..], before[1..], "a and b stay");
    }
    let lightness: Vec<f32> = after.iter().map(|lab| lab[0]).collect();
    assert_eq!((lightness[2], lightness[3]), (0.0, 1.0));
    assert!(lightness[0] < lightness[1] && lightness[0] != before[0][0], "{lightness:?}");
}

/// The histogram counts the selected pixels, and only they change unless the whole image is asked for.
#[test]
fn a_selection_limits_what_is_counted_and_what_changes() {
    const INKS: [[f32; 4]; 4] = [[0.1; 4], [0.3; 4], [0.5; 4], [0.1; 4]];
    for whole in [false, true] {
        let mut s = bands("cmyk", 8, &INKS);
        let before = stored::<4>(&s);
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 30, "height": 20})).unwrap();
        run(&mut s, json!({"selectedAreaOnly": !whole}));
        let after = stored::<4>(&s);
        assert_eq!((after[0], after[2]), ([0.0; 4], [1.0; 4]), "whole: {whole}");
        assert!(after[1].iter().all(|ink| (ink - 0.5).abs() < 0.003), "the fourth band does not count, whole: {whole}: {after:?}");
        assert_eq!(after[3], if whole { after[0] } else { before[3] }, "whole: {whole}");
    }
}

/// On a smart object Equalize is a smart filter; it renders what the command gives on pixels.
#[test]
fn a_smart_object_gets_the_same_result() {
    const INKS: [[f32; 4]; 3] = [[0.0, 0.1, 0.5, 0.0], [0.2, 0.4, 0.8, 0.3], [0.9, 0.2, 0.4, 0.6]];
    let mut layer = bands("cmyk", 8, &INKS);
    run(&mut layer, json!({}));
    let mut smart = bands("cmyk", 8, &INKS);
    smart.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    run(&mut smart, json!({}));
    assert_eq!(stored::<4>(&smart), stored::<4>(&layer));
}
