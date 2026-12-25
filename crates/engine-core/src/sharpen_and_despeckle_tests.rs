//! The commands of Sharpen, Sharpen More (#30248), Sharpen Edges (#30249) and Despeckle (#30193) on a layer: with a
//! selection, with locked transparency and as a smart filter. The values of the filters are tested in photocraft-algo.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 20 };
const COMMANDS: [&str; 4] = ["filter.sharpen.sharpen", "filter.sharpen.sharpenMore", "filter.sharpen.sharpenEdges", "filter.noise.despeckle"];

/// An 8-bit document with a layer that shows `base` and in `area` `inside`, as levels of gray and alpha.
fn session(base: [u8; 2], area: Rect, inside: [u8; 2]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": CANVAS.x1, "height": CANVAS.y1})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (rect, levels) in [(CANVAS, base), (area, inside)] {
            let [gray, alpha] = levels.map(|v| f32::from(v) / 255.0);
            surface.fill_rect(rect, &[gray, gray, gray, alpha]);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The gray and the alpha of a pixel of the active layer.
fn at(s: &Session, x: i32, y: i32) -> [i32; 2] {
    let state = s.active().unwrap();
    let px = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y);
    [px[0], px[3]].map(|v| (v * 255.0).round() as i32)
}

#[test]
fn every_command_runs_its_own_filter() {
    let pixel = Rect::new(10, 9, 11, 10);
    for (command, own, beside, diagonal) in [(COMMANDS[0], 128, 56, 64), (COMMANDS[1], 160, 56, 56), (COMMANDS[2], 96, 64, 64), (COMMANDS[3], 69, 69, 66)] {
        let mut s = session([64, 255], pixel, [96, 255]);
        s.execute(command, json!({})).unwrap();
        let got = [at(&s, 10, 9)[0], at(&s, 11, 9)[0], at(&s, 11, 10)[0]];
        assert!(got.iter().zip([own, beside, diagonal]).all(|(got, want)| (got - want).abs() <= 1), "{command}: {got:?}");
        // As a smart filter it is the same one.
        let mut smart = session([64, 255], pixel, [96, 255]);
        smart.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        smart.execute(command, json!({})).unwrap();
        smart.execute("layer.rasterize.layer", json!({})).unwrap();
        assert_eq!([at(&smart, 10, 9)[0], at(&smart, 11, 9)[0], at(&smart, 11, 10)[0]], got, "{command}");
    }
}

#[test]
fn a_selection_limits_what_changes_but_not_what_is_read() {
    let right = Rect::new(20, 0, 40, 20);
    for command in &COMMANDS[..3] {
        let (mut whole, mut part) = (session([64, 255], right, [164, 255]), session([64, 255], right, [164, 255]));
        whole.execute(command, json!({})).unwrap();
        part.execute("select.rect", json!({"x": 20, "y": 0, "width": 20, "height": 20})).unwrap();
        part.execute(command, json!({})).unwrap();
        assert!(at(&whole, 19, 9)[0] < 64 && at(&whole, 20, 9)[0] > 164, "{command}");
        assert_eq!((at(&part, 19, 9)[0], at(&part, 20, 9)), (64, at(&whole, 20, 9)), "{command}");
    }
    // A white pixel on the soft edge of a selection, with the value measured for Despeckle.
    let mut s = session([0, 255], Rect::new(10, 9, 11, 10), [255, 255]);
    s.execute("select.rect", json!({"x": 10, "y": 0, "width": 20, "height": 20})).unwrap();
    s.execute("select.modify.feather", json!({"radius": 3})).unwrap();
    s.execute(COMMANDS[3], json!({})).unwrap();
    assert!((at(&s, 10, 9)[0] - 131).abs() <= 4, "{:?}", at(&s, 10, 9));
}

#[test]
fn a_layer_with_locked_transparency_keeps_its_alpha() {
    for command in COMMANDS {
        for locked in [false, true] {
            let mut s = session([90, 230], Rect::new(20, 0, 40, 20), [90, 255]);
            s.edit("lock", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().locks.transparency = locked;
                Ok(())
            })
            .unwrap();
            s.execute(command, json!({})).unwrap();
            let changed = (at(&s, 19, 9)[1], at(&s, 20, 9)[1]) != (230, 255);
            // Sharpen Edges sees no real edge in 25 levels of alpha, but moves it a little.
            assert_eq!(changed, !locked, "{command}, locked {locked}: {:?} {:?}", at(&s, 19, 9), at(&s, 20, 9));
            assert_eq!((at(&s, 19, 9)[0], at(&s, 20, 9)[0]), (90, 90), "{command}");
        }
    }
}
