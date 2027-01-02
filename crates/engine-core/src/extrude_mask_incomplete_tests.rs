//! #29803: Mask Incomplete Blocks in Extrude leaves out blocks cut off by the image or selection edge (including
//! cells ending exactly at the right/bottom edge), while keeping the grid and centre anchored to the image.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const EXTRUDE: &str = "filter.stylize.extrude";

fn grey_session(width: u32, height: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "depth": 8, "mode": "rgb"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("fill grey", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let g = 128.0 / 255.0;
        surface.fill_rect(Rect::new(0, 0, width as i32, height as i32), &[g, g, g, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn half_grey_half_white(width: u32, height: u32) -> Session {
    let mut s = grey_session(width, height);
    s.edit("fill white", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let x_mid = (width / 2) as i32;
        surface.fill_rect(Rect::new(x_mid, 0, width as i32, height as i32), &[1.0, 1.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn pixels(s: &Session, rect: Rect) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(rect)
}

fn extrude_params(kind: &str, size: u32, depth: u32, mask_incomplete: bool) -> Value {
    json!({
        "type": kind,
        "size": size,
        "depth": depth,
        "depthMode": "levelBased",
        "solidFrontFaces": false,
        "maskIncompleteBlocks": mask_incomplete,
        "seed": 3,
    })
}

#[test]
fn mask_incomplete_drops_cells_ending_at_image_edge() {
    let rect240 = Rect::new(0, 0, 240, 240);
    // Pyramids stay strictly inside their cell, so every pixel of the cut-off 210..239 border stays untouched.
    let mut s = grey_session(240, 240);
    let before = pixels(&s, rect240);
    s.execute(EXTRUDE, extrude_params("pyramids", 30, 30, true)).unwrap();
    let after = pixels(&s, rect240);
    for y in 0..240 {
        for x in 0..240 {
            let i = (y * 240 + x) * 4;
            if x >= 210 || y >= 210 {
                assert_eq!(&after[i..i + 4], &before[i..i + 4], "pyramids: edge pixel ({x},{y}) should stay unchanged");
            }
        }
    }
    assert!(
        (0..210).any(|y| (0..210).any(|x| {
            let i = (y * 240 + x) * 4;
            after[i..i + 4] != before[i..i + 4]
        })),
        "pyramids: interior 0..209 cells should change",
    );

    // Blocks also preserves the entire 210..239 border cells without neighbouring overhang.
    let mut sb = grey_session(240, 240);
    let before_b = pixels(&sb, rect240);
    sb.execute(EXTRUDE, extrude_params("blocks", 30, 30, true)).unwrap();
    let after_b = pixels(&sb, rect240);
    for y in 0..240 {
        for x in 0..240 {
            if x >= 210 || y >= 210 {
                let i = (y * 240 + x) * 4;
                assert_eq!(&after_b[i..i + 4], &before_b[i..i + 4], "blocks: edge pixel ({x},{y}) should stay unchanged");
            }
        }
    }

    // 241 x 241: all 8 x 8 = 64 cells end before 241, so all 240 x 240 covered pixels change.
    let rect241 = Rect::new(0, 0, 241, 241);
    let mut s = grey_session(241, 241);
    let before = pixels(&s, rect241);
    s.execute(EXTRUDE, extrude_params("pyramids", 30, 30, true)).unwrap();
    let after = pixels(&s, rect241);
    for y in 0..240 {
        for x in 0..240 {
            let i = (y * 241 + x) * 4;
            assert_ne!(&after[i..i + 4], &before[i..i + 4], "241x241 ({x},{y}) should be extruded");
        }
    }

    // 100 x 100 at Size 255: no cell fits inside the image.
    let rect100 = Rect::new(0, 0, 100, 100);
    let mut s100 = half_grey_half_white(100, 100);
    let before100 = pixels(&s100, rect100);
    s100.execute(EXTRUDE, extrude_params("blocks", 255, 30, true)).unwrap();
    assert_eq!(pixels(&s100, rect100), before100);
}

#[test]
fn mask_incomplete_respects_image_grid_and_selection_edges() {
    let full = Rect::new(0, 0, 64, 64);
    for kind in ["blocks", "pyramids"] {
        let mut s = half_grey_half_white(64, 64);
        s.execute("select.rect", json!({"x": 20, "y": 20, "width": 24, "height": 24})).unwrap();
        let before = pixels(&s, full);
        s.execute(EXTRUDE, extrude_params(kind, 16, 30, true)).unwrap();
        assert_eq!(pixels(&s, full), before, "{kind}: selection 20..43 matches no complete 16px cell of the image grid");
    }

    // Selection 16..47: cell 16..31 fits completely inside 16..48; cells ending at 48 keep original pixels.
    for kind in ["pyramids", "blocks"] {
        let mut s = grey_session(64, 64);
        s.execute("select.rect", json!({"x": 16, "y": 16, "width": 32, "height": 32})).unwrap();
        let before = pixels(&s, full);
        s.execute(EXTRUDE, extrude_params(kind, 16, 30, true)).unwrap();
        let after = pixels(&s, full);
        let mut changed = 0usize;
        for y in 0..64 {
            for x in 0..64 {
                let i = (y * 64 + x) * 4;
                let diff = after[i..i + 4] != before[i..i + 4];
                let inside_cell = (16..32).contains(&x) && (16..32).contains(&y);
                if !inside_cell {
                    assert!(!diff, "{kind}: pixel ({x},{y}) outside 16..31 must stay unchanged");
                } else if diff {
                    changed += 1;
                }
            }
        }
        if kind == "pyramids" {
            assert_eq!(changed, 256, "pyramids: expected all 256 pixels in 16..31 to change");
        } else {
            assert!(changed > 0, "blocks: expected interior cell 16..31 to change");
        }
    }

    // Selection 64..95 in 128x128: complete cell 64..79 shifts away from centre (64,64) toward the
    // right/bottom incomplete cells (80..95), which must still preserve their original pixels.
    let big = Rect::new(0, 0, 128, 128);
    let mut sb = grey_session(128, 128);
    sb.execute("select.rect", json!({"x": 64, "y": 64, "width": 32, "height": 32})).unwrap();
    let before_big = pixels(&sb, big);
    sb.execute(EXTRUDE, extrude_params("blocks", 16, 60, true)).unwrap();
    let after_big = pixels(&sb, big);
    let mut changed_big = 0usize;
    for y in 0..128 {
        for x in 0..128 {
            let i = (y * 128 + x) * 4;
            let diff = after_big[i..i + 4] != before_big[i..i + 4];
            let inside_cell = (64..80).contains(&x) && (64..80).contains(&y);
            if !inside_cell {
                assert!(!diff, "blocks overhang: pixel ({x},{y}) outside 64..79 must stay unchanged");
            } else if diff {
                changed_big += 1;
            }
        }
    }
    assert!(changed_big > 0, "blocks overhang: expected cell 64..79 to change");
}

#[test]
fn only_a_hard_rectangle_moves_the_grid_to_the_image() {
    let params = crate::filters::params_for(EXTRUDE, &extrude_params("blocks", 16, 30, true)).unwrap();
    let canvas = Rect::new(0, 0, 64, 64);
    let by_canvas = |s: &Session| {
        let selection = s.active().unwrap().doc.selection.clone();
        crate::filters::frame_by_canvas(&params, selection.as_ref(), canvas)
    };
    let mut s = grey_session(64, 64);
    assert!(by_canvas(&s), "no selection");
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 24, "height": 24})).unwrap();
    assert!(by_canvas(&s), "hard rectangle");
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 24, "height": 24, "feather": 4})).unwrap();
    assert!(!by_canvas(&s), "soft rectangle keeps the selection's bounds as its frame");
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 40, "ellipse": true})).unwrap();
    assert!(!by_canvas(&s), "an ellipse keeps the selection's bounds as its frame");
}

#[test]
fn selection_without_mask_incomplete_matches_full_image_run_inside_selection() {
    let full = Rect::new(0, 0, 64, 64);
    let sel = Rect::new(11, 13, 47, 51);
    let pattern_session = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 64, "depth": 8, "mode": "rgb"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("pattern", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..64 {
                for x in 0..64 {
                    surface.write_pixel(x, y, &[x as f32 / 63.0, y as f32 / 63.0, ((x + y) % 11) as f32 / 10.0, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
        s
    };
    for kind in ["blocks", "pyramids"] {
        let mut full_run = pattern_session();
        let mut sel_run = pattern_session();
        let before = pixels(&sel_run, full);
        full_run.execute(EXTRUDE, extrude_params(kind, 16, 40, false)).unwrap();

        sel_run.execute("select.rect", json!({"x": sel.x0, "y": sel.y0, "width": sel.width(), "height": sel.height()})).unwrap();
        sel_run.execute(EXTRUDE, extrude_params(kind, 16, 40, false)).unwrap();

        assert_eq!(pixels(&sel_run, sel), pixels(&full_run, sel), "{kind}: selection interior must match unmasked full-image extrude");
        let after_sel = pixels(&sel_run, full);
        for y in 0..64 {
            for x in 0..64 {
                if !sel.contains(x, y) {
                    let i = (y as usize * 64 + x as usize) * 4;
                    assert_eq!(&after_sel[i..i + 4], &before[i..i + 4], "{kind}: outside selection ({x},{y}) changed");
                }
            }
        }
    }
}
