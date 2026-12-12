//! App-owned print-mark composition in points from the sheet's top-left.
use super::{MARK_GAP, MARK_LEN, Marks, STAR_RADIUS, corner_crop_segments, star_centres, star_wedges};
use craft_print::rgb::{Primitive, Shape};

pub(super) fn primitives(marks: Marks, (x, y, w, h): (f64, f64, f64, f64)) -> Vec<Primitive> {
    let mut out = Vec::with_capacity(24);
    let line = |out: &mut Vec<Primitive>, x0, y0, x1, y1| {
        out.push(Primitive { shape: Shape::Line { from: (x0, y0), to: (x1, y1) }, width: 0.3, color: [0; 3] });
    };
    let (gap, len) = (MARK_GAP, MARK_LEN);
    if marks.corner_crop {
        for ((x0, y0), (x1, y1)) in corner_crop_segments(marks.bleed, (x, y, w, h)) {
            line(&mut out, x0, y0, x1, y1);
        }
    }
    if marks.center_crop {
        let (mx, my) = (x + w / 2.0, y + h / 2.0);
        line(&mut out, mx, y - gap, mx, y - gap - len);
        line(&mut out, mx, y + h + gap, mx, y + h + gap + len);
        line(&mut out, x - gap, my, x - gap - len, my);
        line(&mut out, x + w + gap, my, x + w + gap + len, my);
    }
    if marks.registration {
        let (r, off) = (5.0, gap + len / 2.0);
        for (cx, cy) in [(x + w / 2.0, y - off), (x + w / 2.0, y + h + off), (x - off, y + h / 2.0), (x + w + off, y + h / 2.0)] {
            out.push(Primitive { shape: Shape::Ellipse { bounds: (cx - r, cy - r, 2.0 * r, 2.0 * r) }, width: 0.3, color: [0; 3] });
            line(&mut out, cx - r * 1.6, cy, cx + r * 1.6, cy);
            line(&mut out, cx, cy - r * 1.6, cx, cy + r * 1.6);
        }
    }
    out
}

/// The center crop marks' cross bars and the registration marks' star targets, which `primitives`
/// leaves out. GDI strokes only lines and unfilled ellipses, so a star target is its rim and one
/// spoke through the middle of each black wedge. `emulsion_down` puts the stars at the top-right
/// and bottom-left, as the mirrored page prints them (`rect` is already the mirrored box).
pub(super) fn cross_and_star_primitives(marks: Marks, rect: (f64, f64, f64, f64), emulsion_down: bool) -> Vec<Primitive> {
    let (x, y, w, h) = rect;
    let mut out = Vec::new();
    let line = |out: &mut Vec<Primitive>, x0, y0, x1, y1| {
        out.push(Primitive { shape: Shape::Line { from: (x0, y0), to: (x1, y1) }, width: 0.3, color: [0; 3] });
    };
    if marks.center_crop {
        let (mx, my, off, half) = (x + w / 2.0, y + h / 2.0, MARK_GAP + MARK_LEN / 2.0, MARK_LEN / 2.0);
        line(&mut out, mx - half, y - off, mx + half, y - off);
        line(&mut out, mx - half, y + h + off, mx + half, y + h + off);
        line(&mut out, x - off, my - half, x - off, my + half);
        line(&mut out, x + w + off, my - half, x + w + off, my + half);
    }
    if marks.registration {
        for (cx, cy) in star_centres(rect, false, emulsion_down) {
            let r = STAR_RADIUS;
            out.push(Primitive { shape: Shape::Ellipse { bounds: (cx - r, cy - r, 2.0 * r, 2.0 * r) }, width: 0.3, color: [0; 3] });
            for [_, a, _, b] in star_wedges((cx, cy)) {
                // The wedge's middle spoke, as thick as the wedge at mid radius.
                let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                let width = (a.0 - b.0).hypot(a.1 - b.1) / 2.0;
                out.push(Primitive { shape: Shape::Line { from: (cx, cy), to: (mx, my) }, width, color: [0; 3] });
            }
        }
    }
    out
}

/// The Border frame: four black strokes `border` points wide, centred on the image edge and
/// reaching half a width past each corner so the corners fill. None without a border.
pub(super) fn border_primitives(border: f64, (x, y, w, h): (f64, f64, f64, f64)) -> Vec<Primitive> {
    if border <= 0.0 {
        return Vec::new();
    }
    let e = border / 2.0;
    let side = |from, to| Primitive { shape: Shape::Line { from, to }, width: border, color: [0; 3] };
    vec![side((x - e, y), (x + w + e, y)), side((x - e, y + h), (x + w + e, y + h)), side((x, y - e), (x, y + h + e)), side((x + w, y - e), (x + w, y + h + e))]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marks_surround_the_final_image_box_in_physical_points() {
        let out = primitives(Marks { corner_crop: true, center_crop: true, registration: true, bleed: 0.0 }, (100.0, 200.0, 144.0, 72.0));
        assert_eq!(out.len(), 24);
        assert_eq!(out[0].shape, Shape::Line { from: (94.0, 200.0), to: (76.0, 200.0) });
        assert_eq!(out[12].shape, Shape::Ellipse { bounds: (167.0, 180.0, 10.0, 10.0) });
        assert!(out.iter().all(|p| p.width == 0.3 && p.color == [0; 3]));
        assert!(primitives(Marks::default(), (0.0, 0.0, 10.0, 10.0)).is_empty());
    }

    #[test]
    fn bleed_moves_corner_crop_marks_onto_the_trim_line_in_top_down_coordinates() {
        let rect = (100.0, 200.0, 144.0, 72.0);
        let out = primitives(Marks { corner_crop: true, bleed: 9.0, ..Marks::default() }, rect);
        assert_eq!(out.len(), 8);
        // Top-left corner: still outside the image, but on the trim line 9 pt in (y down here).
        assert_eq!(out[0].shape, Shape::Line { from: (94.0, 209.0), to: (76.0, 209.0) });
        assert_eq!(out[1].shape, Shape::Line { from: (109.0, 194.0), to: (109.0, 176.0) });
        // Bottom-right corner, mirrored.
        assert_eq!(out[6].shape, Shape::Line { from: (250.0, 263.0), to: (268.0, 263.0) });
        assert_eq!(out[7].shape, Shape::Line { from: (235.0, 278.0), to: (235.0, 296.0) });
    }
}
