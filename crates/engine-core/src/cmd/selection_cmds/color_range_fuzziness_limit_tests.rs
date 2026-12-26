//! #26966: Sampled Colors takes a fuzziness above 200 as 200, the end of the dialog's range.
//! The fixture is the issue's: a 256 px gray ramp, column x = gray x, sampled at gray 128.

use super::*;

const W: i32 = 256;

fn ramp() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": 2})).unwrap();
    s.edit("paint", |doc, _| {
        let bg = doc.layers[0].surface_mut().unwrap();
        for x in 0..W {
            let v = x as f32 / 255.0;
            bg.fill_rect(Rect::new(x, 0, x + 1, 2), &[v, v, v, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The selection along the ramp, 0..255.
fn mask(s: &mut Session, params: Value) -> Vec<i32> {
    // An earlier selection would limit this one.
    s.edit("deselect", |doc, _| {
        doc.selection = None;
        Ok(())
    })
    .unwrap();
    s.execute("select.colorRange", params).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref();
    (0..W).map(|x| selection.map_or(0, |m| (m.sample_channel(x, 1, 0) * 255.0).round() as i32)).collect()
}

#[test]
fn a_fuzziness_above_200_selects_what_200_selects() {
    let mut s = ramp();
    let limit = mask(&mut s, json!({"points": [[128, 0]], "fuzziness": 200}));
    assert_eq!(mask(&mut s, json!({"points": [[128, 0]], "fuzziness": 500})), limit);
}

#[test]
fn a_fuzziness_above_200_subtracts_a_sample_as_200_does() {
    let mut s = ramp();
    let params = |fuzziness: i32| json!({"points": [[60, 0], [200, 0]], "subtractPoints": [[215, 0]], "fuzziness": fuzziness});
    let limit = mask(&mut s, params(200));
    assert_eq!(mask(&mut s, params(500)), limit);
}

#[test]
fn a_fuzziness_of_200_keeps_its_falloff() {
    let mut s = ramp();
    let got = mask(&mut s, json!({"points": [[128, 0]], "fuzziness": 200}));
    let reference = [50, 72, 113, 162, 197, 224, 242, 252, 255, 253, 243, 229, 208, 182, 153, 115];
    for (gray, want) in (0..).step_by(16).zip(reference) {
        assert!((got[gray] - want).abs() <= 3, "gray {gray}: {} for {want}", got[gray]);
    }
}

#[test]
fn a_negative_fuzziness_selects_only_the_sampled_gray() {
    let mut s = ramp();
    let got = mask(&mut s, json!({"points": [[128, 0]], "fuzziness": -5}));
    assert_eq!(got[128], 255);
    assert_eq!(got, mask(&mut s, json!({"points": [[128, 0]], "fuzziness": 0})));
}
