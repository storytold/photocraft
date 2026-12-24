//! #30420: Image > Auto Tone, Auto Contrast and Auto Color with a mask or a channel targeted.
//! The expected numbers were measured in the reference application, or worked out by hand where a test says so.

use super::*;

const TONE: &str = "image.autoTone";
const CONTRAST: &str = "image.autoContrast";
const COLOR: &str = "image.autoColor";
const BANDS: [[u8; 3]; 4] = [[60, 50, 40], [100, 85, 70], [140, 120, 100], [180, 160, 140]];

/// 200x100 px, four vertical bands 50 px wide.
fn bands(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "depth": depth, "background": "white"})).unwrap();
    s.edit("bands", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        for (i, [r, g, b]) in BANDS.into_iter().enumerate() {
            let x = i as i32 * 50;
            surf.fill_rect(Rect::new(x, 0, x + 50, 100), &[r, g, b, 255].map(|v| f32::from(v) / 255.0));
        }
        Ok(())
    })
    .unwrap();
    s
}

fn byte(v: f32) -> i32 {
    (v * 255.0).round() as i32
}

fn colors(s: &Session) -> Vec<[i32; 3]> {
    let st = s.active().unwrap();
    let surf = st.doc.layers[0].surface().unwrap();
    (0..4).map(|i| surf.rgba(25 + i * 50, 50)).map(|p| [byte(p[0]), byte(p[1]), byte(p[2])]).collect()
}

fn unchanged() -> Vec<[i32; 3]> {
    BANDS.map(|c| c.map(i32::from)).to_vec()
}

/// The left half of a gray plane is `a`, the right half `b`.
fn halves(surf: &mut Surface, a: u8, b: u8) -> Result<()> {
    surf.fill_rect(Rect::new(0, 0, 100, 100), &[f32::from(a) / 255.0]);
    surf.fill_rect(Rect::new(100, 0, 200, 100), &[f32::from(b) / 255.0]);
    Ok(())
}

/// The plane an Auto item edits in these tests: a mask, an alpha channel or the Quick Mask, holding 80 and 160.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Plane {
    Alpha,
    LayerMask,
    QuickMask,
}
const PLANES: [Plane; 3] = [Plane::Alpha, Plane::LayerMask, Plane::QuickMask];

fn with_plane(depth: u32, plane: Plane) -> Session {
    let mut s = bands(depth);
    match plane {
        Plane::Alpha => {
            s.execute("channel.new", json!({"fill": "black"})).unwrap();
            s.edit("fill", |doc, _| halves(&mut doc.channels[0].surface, 80, 160)).unwrap();
            s.execute("channel.target", json!({"channel": 0})).unwrap();
        }
        Plane::LayerMask => {
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.edit("fill", |doc, _| halves(&mut doc.layers[0].mask.as_mut().unwrap().surface, 80, 160)).unwrap();
            s.execute("channel.target", json!({"channel": "mask"})).unwrap();
        }
        Plane::QuickMask => {
            s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
            s.edit("fill", |doc, _| halves(&mut doc.quick_mask.as_mut().unwrap().surface, 80, 160)).unwrap();
        }
    }
    s
}

fn values(s: &Session, plane: Plane) -> [i32; 2] {
    let doc = &s.active().unwrap().doc;
    let surf = match plane {
        Plane::Alpha => &doc.channels[0].surface,
        Plane::LayerMask => &doc.layers[0].mask.as_ref().unwrap().surface,
        Plane::QuickMask => &doc.quick_mask.as_ref().unwrap().surface,
    };
    [byte(surf.pixel(50, 50)[0]), byte(surf.pixel(150, 50)[0])]
}

#[test]
fn a_targeted_mask_or_channel_is_stretched_and_the_layer_stays() {
    for depth in [8, 16, 32] {
        for plane in PLANES {
            for (cmd, label) in [(TONE, "Auto Tone"), (CONTRAST, "Auto Contrast")] {
                let mut s = with_plane(depth, plane);
                let steps = s.active().unwrap().history.past_len();
                assert!(s.is_enabled(cmd), "{cmd}, {plane:?}");
                s.execute(cmd, json!({})).unwrap();
                assert_eq!(values(&s, plane), [0, 255], "{cmd}, {plane:?}, depth {depth}");
                assert_eq!(colors(&s), unchanged(), "{cmd}, {plane:?}, depth {depth}: the layer");
                let history = &s.active().unwrap().history;
                assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some(label)));
                assert!(s.undo());
                assert_eq!(values(&s, plane), [80, 160], "{cmd}, {plane:?}: undo");
            }
        }
    }
}

/// By hand: the selection covers the left half and 10 columns of the right one, so both values count but only the
/// selected pixels change.
#[test]
fn a_selection_limits_the_edit_of_an_alpha_channel() {
    let mut s = with_plane(8, Plane::Alpha);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 110, "height": 100})).unwrap();
    s.execute(TONE, json!({})).unwrap();
    let v = |x| byte(s.active().unwrap().doc.channels[0].surface.pixel(x, 50)[0]);
    assert_eq!([v(50), v(105), v(150)], [0, 255, 160]);
}

/// The target decides, not the active layer: an adjustment layer has no pixels, but the alpha channel does.
#[test]
fn an_alpha_channel_is_stretched_whatever_layer_is_active() {
    let mut s = with_plane(8, Plane::Alpha);
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    s.execute(TONE, json!({})).unwrap();
    assert_eq!(values(&s, Plane::Alpha), [0, 255]);
}

/// The Auto items are greyed on an adjustment layer, its targeted mask included.
#[test]
fn the_mask_of_an_adjustment_layer_is_not_stretched() {
    let mut s = bands(8);
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    if active_layer(&s).unwrap().mask.is_none() {
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    }
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(s.is_enabled("image.adjustments.invert"), "the mask is the target");
    assert!([TONE, CONTRAST, COLOR].iter().all(|cmd| !s.is_enabled(cmd)));
}

#[test]
fn only_a_targeted_red_channel_changes() {
    for cmd in [TONE, CONTRAST] {
        let mut s = bands(8);
        s.execute("channel.target", json!({"channel": "red"})).unwrap();
        s.execute(cmd, json!({})).unwrap();
        assert_eq!(colors(&s), [[0, 50, 40], [85, 85, 70], [170, 120, 100], [255, 160, 140]], "{cmd}");
    }
}

/// Two channels, by hand: Auto Tone takes each to its own ends, Auto Contrast both to their common ones (40 and 160).
#[test]
fn two_targeted_channels_leave_the_third_alone() {
    for (cmd, first, last) in [(TONE, [60, 0, 0], [180, 255, 255]), (CONTRAST, [60, 21, 0], [180, 255, 213])] {
        let mut s = bands(8);
        s.execute("channel.target", json!({"colors": [1, 2]})).unwrap();
        s.execute(cmd, json!({})).unwrap();
        let now = colors(&s);
        assert_eq!((now[0], now[3]), (first, last), "{cmd}");
    }
}

/// CMYK stores ink where the panel shows tone: the targeted plate still ends at no ink and full ink, the right way round.
#[test]
fn a_targeted_cmyk_plate_is_stretched_alone() {
    let mut s = bands(8);
    s.execute("image.mode.cmyk", json!({})).unwrap();
    let inks = |s: &Session| -> Vec<Vec<f32>> {
        let st = s.active().unwrap();
        (0..4).map(|i| st.doc.layers[0].surface().unwrap().pixel(25 + i * 50, 50)).collect()
    };
    let before = inks(&s);
    s.execute("channel.target", json!({"channel": "cyan"})).unwrap();
    s.execute(TONE, json!({})).unwrap();
    let after = inks(&s);
    let most = |v: &[Vec<f32>]| (0..4).max_by(|a, b| v[*a][0].total_cmp(&v[*b][0])).unwrap();
    let least = |v: &[Vec<f32>]| (0..4).min_by(|a, b| v[*a][0].total_cmp(&v[*b][0])).unwrap();
    assert!(after[most(&before)][0] > 0.99 && after[least(&before)][0] < 0.01, "{before:?} {after:?}");
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(b[1..4], a[1..4], "the other plates");
    }
}

#[test]
fn auto_color_needs_the_composite() {
    let mut targets: Vec<Session> = PLANES.map(|p| with_plane(8, p)).into();
    for colors in [json!([0]), json!([0, 1])] {
        let mut s = bands(8);
        s.execute("channel.target", json!({"colors": colors})).unwrap();
        targets.push(s);
    }
    for mut s in targets {
        let steps = s.active().unwrap().history.past_len();
        assert!(!s.is_enabled(COLOR));
        assert!(matches!(s.execute(COLOR, json!({})), Err(EngineError::Disabled(..))));
        assert_eq!(colors(&s), unchanged());
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
    // Naming every colour channel is the composite.
    let mut s = bands(8);
    s.execute(COLOR, json!({"target": {"colors": [0, 1, 2]}})).unwrap();
    assert_ne!(colors(&s), unchanged());
}

/// An action file has no field for the target, so a step aimed at a mask or channel is not saved as one that would edit
/// the layer when it is played.
#[test]
fn an_action_file_refuses_a_step_with_a_target() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let save = |cmd: &str, params: Value| {
        let mut s = bands(8);
        s.actions_mut().list.push(Action::new("Auto", vec![ActionStep::new(cmd, params)])).unwrap();
        s.execute("actions.save", json!({"action": "Auto"}))
    };
    for cmd in [TONE, CONTRAST, COLOR] {
        assert!(save(cmd, json!({})).is_ok(), "{cmd}");
        for target in [json!("mask"), json!("quickMask"), json!({"channel": 0}), json!({"color": 0})] {
            assert!(save(cmd, json!({"target": target})).is_err(), "{cmd} on {target}");
        }
    }
}

#[test]
fn a_target_that_does_not_exist_is_refused() {
    let mut s = bands(8);
    for target in [json!("mask"), json!("quickMask"), json!("filterMask"), json!({"channel": 4}), json!({"color": 9})] {
        for cmd in [TONE, CONTRAST, COLOR] {
            assert!(s.execute(cmd, json!({"target": target})).is_err(), "{cmd} on {target}");
        }
    }
    assert_eq!(colors(&s), unchanged());
}
